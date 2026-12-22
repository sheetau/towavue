use super::*;
use crate::FileOperationError;
use std::{fs, io};
use windows::Win32::{
    Storage::FileSystem::MoveFileW,
    System::Com::CoCreateGuid,
    UI::Shell::{
        FOF_NO_CONNECTED_ELEMENTS, FOF_NO_UI, FOF_NORECURSION, FOF_RENAMEONCOLLISION,
        FOFX_EARLYFAILURE, FileOperation, IFileOperation,
    },
};

pub(super) fn inspect(paths: &[PathBuf]) -> std::result::Result<Vec<FileOperationSource>, Outcome> {
    let files: Vec<_> = paths
        .iter()
        .filter(|path| path.is_absolute() && MediaKind::from_path(path).is_some())
        .filter_map(|path| FileOperationSource::capture(path).ok())
        .collect();
    if paths.is_empty() || files.len() != paths.len() {
        return Err(Outcome::Unsupported(paths.len() - files.len()));
    }
    Ok(files)
}

pub(super) fn copy(
    paths: &[PathBuf],
    folder: &Path,
    protected: &[PathBuf],
    current: impl Fn() -> bool,
    replace: impl FnOnce(&[(PathBuf, PathBuf)]) -> Result<bool>,
) -> Outcome {
    let files = match inspect(paths) {
        Ok(files) => files,
        Err(reason) => return reason,
    };
    let Ok(root) = folder.canonicalize() else {
        return Outcome::Failed;
    };
    if !folder.is_absolute() || !folder.is_dir() {
        return Outcome::Failed;
    }
    if !current() {
        return Outcome::Changed;
    }
    use crate::file_operation::{Conflicts, Decision};
    let Ok(conflicts) = Conflicts::review(&files, folder, protected, replace) else {
        return Outcome::Failed;
    };
    let mut report = Report::default();
    for (index, source) in files.iter().enumerate() {
        if !current() {
            report.skipped += files.len() - index;
            break;
        }
        let result = (|| -> std::result::Result<_, FileOperationError> {
            let path = source.path();
            let lock = source.verify_for_copy()?;
            let dest = if path
                .parent()
                .ok_or(FileOperationError::InvalidName)?
                .canonicalize()?
                == root
            {
                duplicate_name(folder, path)?
            } else {
                folder.join(path.file_name().ok_or(FileOperationError::InvalidName)?)
            };
            let previous = match conflicts.get(path) {
                Some(Decision::Protected) => {
                    report.protected += 1;
                    return Ok(None);
                }
                Some(Decision::Skip) => return Ok(None),
                Some(Decision::Replace(existing)) if existing.path() == dest => Some(existing),
                Some(Decision::Replace(_)) => return Err(FileOperationError::SourceChanged),
                None if dest.try_exists()? => return Ok(None),
                None => None,
            };
            if !current() || folder.canonicalize()? != root {
                return Err(FileOperationError::SourceChanged);
            }
            let stage = Stage::new(folder, path)?;
            stage.copy_from(path)?;
            if stage.0.metadata()?.len() != lock.metadata()?.len() || folder.canonicalize()? != root
            {
                return Err(FileOperationError::SourceChanged);
            }
            stage.publish(&dest, previous)?;
            Ok(Some(dest))
        })();
        match result {
            Ok(Some(dest)) => report.copied.push(dest),
            Ok(None) => report.skipped += 1,
            Err(_) => report.failed += 1,
        }
    }
    Outcome::Pasted(report)
}

// Folder drags use the same staged publication as clipboard replacements.
// A failed copy leaves the existing destination intact.
pub(crate) fn replace_copy(
    source: &Path,
    previous: &FileOperationSource,
    lease: &fs::File,
) -> std::result::Result<(), FileOperationError> {
    let dest = previous.path();
    let stage = Stage::new(
        dest.parent().ok_or(FileOperationError::InvalidName)?,
        source,
    )?;
    let from = wide(source)?;
    let to = wide(&stage.0)?;
    // SAFETY: the verified lease and both terminated strings span CopyFileW.
    unsafe {
        windows::Win32::Storage::FileSystem::CopyFileW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            true,
        )?;
    }
    if stage.0.metadata()?.len() != lease.metadata()?.len() {
        return Err(FileOperationError::SourceChanged);
    }
    stage.publish(dest, Some(previous))
}

fn duplicate_name(folder: &Path, path: &Path) -> io::Result<PathBuf> {
    let stem = path.file_stem().ok_or(io::ErrorKind::InvalidInput)?;
    let extension = path.extension().ok_or(io::ErrorKind::InvalidInput)?;
    for number in 1..=u32::MAX {
        let mut name = stem.to_owned();
        name.push(" - Copy");
        if number > 1 {
            name.push(format!(" ({number})"));
        }
        name.push(".");
        name.push(extension);
        let candidate = folder.join(name);
        if !candidate.try_exists()? {
            return Ok(candidate);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err(E_INVALIDARG.into());
    }
    name.push(0);
    Ok(name)
}

// Keep Shell UI suppression away from the real destination. Publish only
// completed bytes on the same volume. Never recursively remove foreign files.
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        if let Some(parent) = self.0.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
}
impl Stage {
    fn new(folder: &Path, source: &Path) -> std::result::Result<Self, FileOperationError> {
        // SAFETY: a fresh GUID has no native lifetime.
        let id = unsafe { CoCreateGuid()? };
        let directory = folder.join(format!(".towavue-{id:?}"));
        let name = source.file_name().ok_or(FileOperationError::InvalidName)?;
        fs::create_dir(&directory)?;
        Ok(Self(directory.join(name)))
    }
    fn copy_from(&self, path: &Path) -> Result<()> {
        let name = wide(self.0.parent().ok_or(E_INVALIDARG)?)?;
        let source = file_item(path)?;
        // SAFETY: Shell items, the operation and the path are STA-local.
        unsafe {
            let directory: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOperationFlags(
                FOF_NO_UI
                    | FOF_NORECURSION
                    | FOF_NO_CONNECTED_ELEMENTS
                    | FOFX_EARLYFAILURE
                    | FOF_RENAMEONCOLLISION,
            )?;
            op.CopyItem(&source, &directory, None, None)?;
            op.PerformOperations()?;
            if op.GetAnyOperationsAborted()?.as_bool() || !self.0.is_file() {
                return Err(E_HANDLE.into());
            }
        }
        Ok(())
    }
    fn publish(
        &self,
        dest: &Path,
        previous: Option<&FileOperationSource>,
    ) -> std::result::Result<(), FileOperationError> {
        if let Some(target) = previous {
            let _verified = target.verify()?;
            fs::rename(&self.0, dest)?;
        } else {
            let from = wide(&self.0)?;
            let to = wide(dest)?;
            // SAFETY: terminated buffers live throughout the call. MoveFileW
            // fails if another process created the destination meanwhile.
            unsafe {
                MoveFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()))?;
            }
        }
        Ok(())
    }
}
