//! Share a single conflict decision across separately guarded file operations.
use super::*;
use raw_window_handle::HasWindowHandle;
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
use towavue_core::localization::Language;
use windows::Win32::{Foundation::HWND, System::Ole::OleInitialize};

pub(crate) enum Decision {
    Protected,
    Skip,
    Replace(FileOperationSource),
}

pub(crate) struct Conflicts {
    root: PathBuf,
    choices: HashMap<PathBuf, Decision>,
}

fn protected(existing: &FileOperationSource, open: &[PathBuf]) -> bool {
    open.iter()
        .any(|p| p == existing.path() || existing.matches_file_at(p).unwrap_or(false))
}

impl Conflicts {
    pub(crate) fn review(
        files: &[FileOperationSource],
        folder: &Path,
        open: &[PathBuf],
        prompt: impl FnOnce(&[(PathBuf, PathBuf)]) -> windows::core::Result<bool>,
    ) -> Result<Self, FileOperationError> {
        let root = folder.canonicalize()?;
        let mut choices = HashMap::new();
        let mut collisions = Vec::new();
        for source in files {
            let path = source.path();
            if path.parent().and_then(|p| p.canonicalize().ok()).as_ref() == Some(&root) {
                continue;
            }
            let dest = folder.join(path.file_name().ok_or(FileOperationError::InvalidName)?);
            if !dest.try_exists().unwrap_or(true) {
                continue;
            }
            // No prompt can authorize a directory, link, another source, or
            // a document already in use (including aliases of that file).
            let decision = match FileOperationSource::capture(&dest) {
                Ok(existing)
                    if !files.iter().any(|f| f.stamp() == existing.stamp())
                        && !protected(&existing, open) =>
                {
                    collisions.push((path.to_owned(), dest));
                    Decision::Replace(existing)
                }
                _ => Decision::Protected,
            };
            choices.insert(path.to_owned(), decision);
        }
        if !collisions.is_empty() && !prompt(&collisions)? {
            for choice in choices.values_mut() {
                if matches!(choice, Decision::Replace(_)) {
                    *choice = Decision::Skip;
                }
            }
        }
        Ok(Self { root, choices })
    }
    pub(crate) fn get(&self, path: &Path) -> Option<&Decision> {
        self.choices.get(path)
    }
}

struct Selection {
    sources: Vec<FileOperationSource>,
    conflicts: OnceLock<Conflicts>,
}

/// The host serializes the individual operations. Clones share only this
/// selection's snapshots and decision, never a native window or file handle.
#[derive(Clone)]
pub struct FileOperationBatch(Arc<Selection>);
impl FileOperationBatch {
    pub fn new(sources: Vec<FileOperationSource>) -> Self {
        Self(Arc::new(Selection {
            sources,
            conflicts: OnceLock::new(),
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        source: FileOperationSource,
        action: FileOperationAction,
        owner: Option<Arc<impl HasWindowHandle + Send + Sync + 'static>>,
        language: Language,
        open: Vec<PathBuf>,
        notify: impl FnOnce(Result<FileOperationOutcome, FileOperationError>) + Send + 'static,
    ) -> io::Result<()> {
        let handle = owner
            .as_deref()
            .and_then(|w| crate::dialog::dialog_owner(w).ok());
        let batch = self.clone();
        worker(
            move || {
                let _owner = owner;
                let moving = matches!(action, FileOperationAction::MoveToFolder(_));
                batch.run(&source, action, &open, |pairs| {
                    let Some(handle) = handle else {
                        return Ok(false);
                    };
                    // SAFETY: this worker owns a fresh STA and retains the window
                    // until the synchronous Replace/Skip dialog has returned.
                    unsafe {
                        OleInitialize(None)?;
                    }
                    let _sta = crate::dialog::DialogApartment;
                    crate::dialog::replace_existing(
                        HWND(handle as *mut _),
                        language,
                        pairs,
                        moving,
                        batch.0.sources.iter().map(|f| f.path()),
                    )
                })
            },
            notify,
        )
    }

    pub(super) fn run(
        &self,
        source: &FileOperationSource,
        action: FileOperationAction,
        open: &[PathBuf],
        prompt: impl FnOnce(&[(PathBuf, PathBuf)]) -> windows::core::Result<bool>,
    ) -> Result<FileOperationOutcome, FileOperationError> {
        let (folder, copy) = match &action {
            FileOperationAction::MoveToFolder(f) => (f, false),
            FileOperationAction::CopyToFolder(f) => (f, true),
            _ => return Err(FileOperationError::InvalidName),
        };
        if !self.0.sources.contains(source) {
            return Err(FileOperationError::SourceChanged);
        }
        if self.0.conflicts.get().is_none() {
            let plan = Conflicts::review(&self.0.sources, folder, open, prompt)?;
            self.0
                .conflicts
                .set(plan)
                .map_err(|_| FileOperationError::SourceChanged)?;
        }
        let plan = self.0.conflicts.get().expect("reviewed selection");
        if folder.canonicalize()? != plan.root {
            return Err(FileOperationError::SourceChanged);
        }
        let previous = match plan.get(source.path()) {
            None => {
                return match perform(source, action) {
                    // Late arrivals have never been approved for replacement.
                    Err(FileOperationError::DestinationExists) => Ok(FileOperationOutcome::Skipped),
                    result => result,
                };
            }
            Some(Decision::Replace(target)) if !protected(target, open) => target,
            _ => return Ok(FileOperationOutcome::Skipped),
        };
        if previous.path().parent() != Some(folder.as_path()) || previous.verify().is_err() {
            return Ok(FileOperationOutcome::Skipped);
        }
        let dest = previous.path().to_owned();
        if copy {
            let lock = source.verify_for_copy()?;
            crate::file_clipboard::replace_copy(source.path(), previous, &lock)?;
            return Ok(FileOperationOutcome::Copied(dest));
        }
        if source.stamp().volume != previous.stamp().volume {
            return replace_across_volumes(source, previous);
        }
        let lease = source.verify()?;
        let _target = previous.verify()?;
        // Publish with the same rename primitive as staged clipboard copies.
        std::fs::rename(source.path(), &dest)?;
        drop(lease);
        move_outcome(source.path(), dest, false)
    }
}

// Publish the full copy first. If the original cannot be bound again for
// deletion, report both files and keep all source documents at their paths.
pub(super) fn replace_across_volumes(
    source: &FileOperationSource,
    previous: &FileOperationSource,
) -> Result<FileOperationOutcome, FileOperationError> {
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FILE_READ_ATTRIBUTES, FileDispositionInfo,
        SetFileInformationByHandle,
    };
    let lease = source.verify_for_copy()?;
    let dest = previous.path().to_owned();
    crate::file_clipboard::replace_copy(source.path(), previous, &lease)?;
    drop(lease);
    let retire = || -> Result<(), FileOperationError> {
        let source_handle = OpenOptions::new()
            .read(true)
            .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(source.path())?;
        if Stamp::read(&source_handle)? != source.stamp() {
            return Err(FileOperationError::SourceChanged);
        }
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: the non-reparse handle is bound to the original stamp.
        // Use that exact handle for deletion, never resolve its path again.
        unsafe {
            SetFileInformationByHandle(
                HANDLE(source_handle.as_raw_handle()),
                FileDispositionInfo,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of_val(&info) as u32,
            )?;
        }
        Ok(())
    };
    if retire().is_err() {
        return Ok(FileOperationOutcome::CopiedButSourceRetained(dest));
    }
    move_outcome(source.path(), dest, false)
}
