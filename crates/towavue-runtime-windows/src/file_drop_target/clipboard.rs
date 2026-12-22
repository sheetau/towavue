//! Shell file clipboard. No data objects, windows or apartments escape the worker.
use super::*;
use crate::{FileOperationSource, dialog};
use raw_window_handle::HasWindowHandle;
use towavue_core::MediaKind;
use windows::Win32::{
    System::{
        DataExchange::{
            GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW,
        },
        Ole::{OleFlushClipboard, OleGetClipboard, OleSetClipboard},
    },
    UI::{
        Shell::{CFSTR_PREFERREDDROPEFFECT, SHOP_FILEPATH, SHObjectProperties, ShellExecuteW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

mod paste;
pub(crate) use paste::replace_copy;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Inspect(u32),
    Copy(PathBuf),
    CopySelection(Vec<PathBuf>),
    SelectionProperties(Vec<PathBuf>),
    Properties(PathBuf),
    Explore(PathBuf),
    Paste {
        sequence: u32,
        folder: PathBuf,
        protected: Vec<PathBuf>,
    },
}

#[derive(Debug, Default)]
pub struct Report {
    pub copied: Vec<PathBuf>,
    pub skipped: usize,
    pub protected: usize,
    pub failed: usize,
}

#[derive(Debug)]
pub enum Outcome {
    Done,
    Count(usize),
    Pasted(Report),
    Unsupported(usize),
    Cut,
    Changed,
    Failed,
}

/// The UI only checks format availability. Never ask a foreign provider to
/// render its data, or open a network file, from the event loop.
pub fn sequence() -> Option<u32> {
    // SAFETY: neither call retains arguments or requires an open clipboard.
    unsafe {
        IsClipboardFormatAvailable(CF_HDROP.0.into()).ok()?;
        let sequence = GetClipboardSequenceNumber();
        (sequence != 0).then_some(sequence)
    }
}

pub fn start(
    owner: Arc<impl HasWindowHandle + Send + Sync + 'static>,
    language: Language,
    action: Action,
    prompting: impl Fn(bool) + Send + 'static,
    notify: impl FnOnce(Outcome) + Send + 'static,
) -> std::result::Result<(), dialog::DialogError> {
    let handle = dialog::dialog_owner(owner.as_ref())?;
    dialog::start_dialog_worker(
        move || {
            let _owner = owner;
            // SAFETY: this worker balances its STA after dropping all Shell objects.
            unsafe {
                OleInitialize(None)?;
            }
            let _apartment = dialog::DialogApartment;
            Ok(run(HWND(handle as *mut _), language, action, prompting).unwrap_or(Outcome::Failed))
        },
        move |result| notify(result.unwrap_or(Outcome::Failed)),
    )
}

fn run(
    owner: HWND,
    language: Language,
    action: Action,
    prompting: impl Fn(bool),
) -> Result<Outcome> {
    let explore = matches!(action, Action::Explore(_));
    match action {
        Action::SelectionProperties(paths) => {
            let data = selection_data(&paths)?;
            // SAFETY: the complete Shell selection and its apartment remain
            // live through the native property sheet call. Flags are reserved.
            unsafe {
                windows::Win32::UI::Shell::SHMultiFileProperties(&data, 0)?;
            }
        }
        Action::Copy(_) | Action::CopySelection(_) => {
            let paths = match action {
                Action::Copy(path) => vec![path],
                Action::CopySelection(paths) => paths,
                _ => unreachable!(),
            };
            let _locks = paths
                .iter()
                .map(|path| FileOperationSource::capture(path)?.verify_for_copy())
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|_| E_INVALIDARG)?;
            let data = selection_data(&paths)?;
            if !description::write_copy_effect(&data) {
                return Ok(Outcome::Failed);
            }
            // SAFETY: flush synchronously before this STA exits so Windows
            // owns the rendered file list even after the viewer closes.
            unsafe {
                OleSetClipboard(&data)?;
                OleFlushClipboard()?;
            }
        }
        Action::Properties(path) | Action::Explore(path) => {
            let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
            if !path.is_absolute() || !path.exists() || name.contains(&0) {
                return Ok(Outcome::Failed);
            }
            name.push(0);
            let target = PCWSTR(name.as_ptr());
            // SAFETY: the retained window and terminated path outlive the calls.
            unsafe {
                if explore {
                    if !path.is_dir()
                        || ShellExecuteW(
                            Some(owner),
                            windows::core::w!("open"),
                            target,
                            None,
                            None,
                            SW_SHOWNORMAL,
                        )
                        .0 as isize
                            <= 32
                    {
                        return Ok(Outcome::Failed);
                    }
                } else {
                    SHObjectProperties(Some(owner), SHOP_FILEPATH, target, None).ok()?;
                }
            }
        }
        Action::Inspect(expected)
        | Action::Paste {
            sequence: expected, ..
        } => {
            if sequence() != Some(expected) {
                return Ok(Outcome::Changed);
            }
            // SAFETY: inspect the data on this STA only, releasing it before
            // file I/O or presenting any confirmation.
            let data = unsafe { OleGetClipboard()? };
            let paths = match read(&data) {
                Ok(paths) => paths,
                Err(outcome) => return Ok(outcome),
            };
            drop(data);
            if sequence() != Some(expected) {
                return Ok(Outcome::Changed);
            }
            if let Action::Paste {
                folder, protected, ..
            } = action
            {
                return Ok(paste::copy(
                    &paths,
                    &folder,
                    &protected,
                    || sequence() == Some(expected),
                    |pairs| {
                        prompting(true);
                        let result = dialog::replace_existing(owner, language, pairs, false);
                        prompting(false);
                        result
                    },
                ));
            }
            return Ok(match paste::inspect(&paths) {
                Ok(files) => Outcome::Count(files.len()),
                Err(reason) => reason,
            });
        }
    }
    Ok(Outcome::Done)
}

fn read(data: &IDataObject) -> std::result::Result<Vec<PathBuf>, Outcome> {
    // SAFETY: a preferred effect is a DWORD. Fail closed for a malformed
    // advertised effect, including MOVE combined with another effect.
    unsafe {
        let effect = RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT);
        if effect == 0 {
            return Err(Outcome::Failed);
        }
        let format = FORMATETC {
            cfFormat: effect as u16,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        if data.QueryGetData(&format).is_ok() {
            let preferred = description::read_value::<u32>(data, CFSTR_PREFERREDDROPEFFECT)
                .ok_or(Outcome::Failed)?;
            if preferred & windows::Win32::System::Ole::DROPEFFECT_MOVE.0 != 0 {
                return Err(Outcome::Cut);
            }
            if preferred & !windows::Win32::System::Ole::DROPEFFECT_LINK.0 != DROPEFFECT_COPY.0 {
                return Err(Outcome::Unsupported(0));
            }
        }
    }
    let paths = file_paths(data);
    let invalid = paths
        .iter()
        .filter(|p| !p.is_absolute() || MediaKind::from_path(p).is_none())
        .count();
    if invalid != 0 || paths.is_empty() {
        return Err(Outcome::Unsupported(invalid));
    }
    Ok(paths)
}
