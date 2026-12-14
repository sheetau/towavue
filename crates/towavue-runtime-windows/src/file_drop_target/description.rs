use super::*;
use std::cell::RefCell;
use windows::Win32::{
    System::{
        Com::{STGMEDIUM, STGMEDIUM_0},
        DataExchange::RegisterClipboardFormatW,
        Memory::{GHND, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
    UI::Shell::{CFSTR_DROPDESCRIPTION, DROPDESCRIPTION, DROPIMAGE_COPY, DROPIMAGE_INVALID},
};

#[derive(Default)]
pub(super) struct Description(RefCell<Option<Hover>>);

struct Hover {
    data: IDataObject,
    single: Option<PathBuf>,
    label: &'static str,
    shown: Option<&'static str>,
}

impl Description {
    pub fn enter(&self, data: &IDataObject, paths: &[PathBuf], label: &'static str) {
        let old = self.0.replace(Some(Hover {
            data: data.clone(),
            single: match paths {
                [path] => Some(path.clone()),
                _ => None,
            },
            label,
            shown: None,
        }));
        drop(old);
    }

    pub fn refine(&self, path: &Path, label: &'static str) {
        if let Some(hover) = self.0.borrow_mut().as_mut()
            && hover.single.as_deref() == Some(path)
        {
            hover.label = label;
        }
    }

    pub fn update(&self, effect: DROPEFFECT) {
        let (data, label) = {
            let mut current = self.0.borrow_mut();
            let Some(hover) = current.as_mut() else {
                return;
            };
            let label = (effect == DROPEFFECT_COPY).then_some(hover.label);
            if hover.shown == label {
                return;
            }
            hover.shown = label;
            (hover.data.clone(), label)
        };
        // SetData can reenter this STA. No policy borrow survives the call.
        publish(&data, label);
    }

    pub fn leave(&self) {
        let previous = self.0.take();
        if let Some(hover) = previous
            && hover.shown.is_some()
        {
            publish(&hover.data, None);
        }
    }
}

fn payload(label: Option<&str>) -> DROPDESCRIPTION {
    let mut message = [0; 260];
    if let Some(label) = label {
        for (unit, value) in message[..259].iter_mut().zip(label.encode_utf16()) {
            *unit = value;
        }
    }
    DROPDESCRIPTION {
        r#type: if label.is_some() {
            DROPIMAGE_COPY
        } else {
            DROPIMAGE_INVALID
        },
        szMessage: message,
        szInsert: [0; 260],
    }
}

/// Only change the Shell's description. The source may decline private formats.
fn publish(data: &IDataObject, label: Option<&str>) {
    // SAFETY: the registered format has a fixed-size packed UTF-16 payload.
    // Shell file objects require ownership of custom formats. Transfer the
    // medium on success and release it here only if publication fails.
    unsafe {
        let id = RegisterClipboardFormatW(CFSTR_DROPDESCRIPTION);
        if id == 0 {
            return;
        }
        let Ok(memory) = GlobalAlloc(GHND, size_of::<DROPDESCRIPTION>()) else {
            return;
        };
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        };
        let ptr = GlobalLock(memory).cast::<DROPDESCRIPTION>();
        if !ptr.is_null() {
            ptr.write_unaligned(payload(label));
            let _ = GlobalUnlock(memory);
            let format = FORMATETC {
                cfFormat: id as u16,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: medium.tymed,
                ..Default::default()
            };
            if data.SetData(&format, &medium, true).is_ok() {
                return;
            }
        }
        ReleaseStgMedium(&mut medium);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_data_object_reports_refined_and_cleared_descriptions()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        // SAFETY: the test thread owns this STA until all Shell references drop.
        unsafe { OleInitialize(None) }?;
        let _apartment = Apartment;
        let path = std::env::current_exe()?;
        let data = file_data(&path)?;
        let description = Description::default();
        let read = || -> Result<DROPDESCRIPTION> {
            // SAFETY: read back only the fixed format published on this STA.
            // Copy the structure while locked and release the returned medium.
            unsafe {
                let format = FORMATETC {
                    cfFormat: RegisterClipboardFormatW(CFSTR_DROPDESCRIPTION) as u16,
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                    ..Default::default()
                };
                let mut medium = data.GetData(&format)?;
                let memory = medium.u.hGlobal;
                let ptr = GlobalLock(memory).cast::<DROPDESCRIPTION>();
                assert!(!ptr.is_null());
                let result = ptr.read_unaligned();
                let _ = GlobalUnlock(memory);
                ReleaseStgMedium(&mut medium);
                Ok(result)
            }
        };
        description.enter(&data, std::slice::from_ref(&path), "Open in towavue");
        description.update(DROPEFFECT_COPY);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("Open in towavue")).szMessage
        });
        description.refine(&path, "新規タブで開く");
        description.update(DROPEFFECT_COPY);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("新規タブで開く")).szMessage
        });
        description.update(DROPEFFECT_NONE);
        assert_eq!({ read()?.r#type }, DROPIMAGE_INVALID);
        description.update(DROPEFFECT_COPY);
        assert_eq!({ read()?.r#type }, DROPIMAGE_COPY);
        description.leave();
        assert_eq!({ read()?.r#type }, DROPIMAGE_INVALID);
        Ok(())
    }

    #[test]
    fn descriptions_keep_copy_icon_and_clear_on_exit() {
        let copy = payload(Some("新規タブで開く"));
        let units = copy.szMessage;
        assert_eq!({ copy.r#type }, DROPIMAGE_COPY);
        assert_eq!(
            String::from_utf16_lossy(&units).trim_end_matches('\0'),
            "新規タブで開く"
        );
        let clear = payload(None);
        assert_eq!({ clear.r#type }, DROPIMAGE_INVALID);
        assert_eq!({ clear.szMessage }, [0; 260]);
    }
}
