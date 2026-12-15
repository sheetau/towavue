use super::*;
use std::cell::RefCell;
use windows::Win32::{
    System::{
        Com::{STGMEDIUM, STGMEDIUM_0},
        DataExchange::RegisterClipboardFormatW,
        Memory::{GHND, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    },
    UI::Shell::{CFSTR_DROPDESCRIPTION, DROPDESCRIPTION, DROPIMAGE_COPY, DROPIMAGE_INVALID},
};

/// Resolve the media summary once per DragEnter, never during DragOver.
pub(super) fn batch_label(paths: &[PathBuf], language: Language, group: bool) -> String {
    use towavue_core::MediaKind;
    let mut counts = [0usize; 3];
    for path in paths {
        let index = match MediaKind::from_path(path) {
            Some(MediaKind::Image) => 0,
            Some(MediaKind::Video) => 1,
            Some(MediaKind::Audio) => 2,
            None => continue,
        };
        if !path.is_dir() {
            counts[index] += 1;
        }
    }
    let mut parts = Vec::new();
    if counts.iter().sum::<usize>() != paths.len() {
        parts.push(format!(
            "{} ({})",
            Text::DropOpen.in_language(language),
            paths.len()
        ));
    }
    for (label, count) in [Text::GalleryImages, Text::GalleryVideos, Text::GalleryAudio]
        .into_iter()
        .zip(counts)
    {
        if count > 0 {
            let mut part = format!("{} {count}", label.in_language(language));
            if label == Text::GalleryImages && count > 1 && group {
                part.push(' ');
                part.push_str(Text::DropImageGroup.in_language(language));
            }
            parts.push(part);
        }
    }
    parts.join(" · ")
}

#[derive(Default)]
pub(super) struct Description(RefCell<Option<Hover>>);

struct Hover {
    data: IDataObject,
    single: Option<PathBuf>,
    label: Rc<str>,
    shown: Option<Rc<str>>,
    refresh_once: bool,
}

impl Description {
    pub fn enter(&self, data: &IDataObject, paths: &[PathBuf], label: impl Into<Rc<str>>) {
        let old = self.0.replace(Some(Hover {
            data: data.clone(),
            single: match paths {
                [path] => Some(path.clone()),
                _ => None,
            },
            label: label.into(),
            shown: None,
            refresh_once: true,
        }));
        drop(old);
    }

    pub fn refine(&self, path: &Path, label: &'static str) {
        if let Some(hover) = self.0.borrow_mut().as_mut()
            && hover.single.as_deref() == Some(path)
        {
            hover.label = label.into();
        }
    }

    pub fn update(&self, effect: DROPEFFECT) {
        let (data, label) = {
            let mut current = self.0.borrow_mut();
            let Some(hover) = current.as_mut() else {
                return;
            };
            let label = (effect == DROPEFFECT_COPY).then(|| Rc::clone(&hover.label));
            // The source and the Shell share this object. They can reset the
            // description between DragEnter and the first DragOver, especially
            // on re-entry. Repeat that first accepted label once, then coalesce.
            let repeat = hover.shown.is_some() && std::mem::take(&mut hover.refresh_once);
            if !repeat && hover.shown == label {
                return;
            }
            hover.shown.clone_from(&label);
            (hover.data.clone(), label)
        };
        // SetData can reenter this STA. No policy borrow survives the call.
        publish(&data, label.as_deref());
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
                refresh_drag_window(data);
                return;
            }
        }
        ReleaseStgMedium(&mut medium);
    }
}

// Publishing a description and refreshing the Shell image are separate
// operations, even when the drop effect stays COPY across different targets.
pub(super) fn refresh_drag_window(data: &IDataObject) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, WM_USER};
    use windows::core::w;
    const DDWM_UPDATEWINDOW: u32 = WM_USER + 3;
    // SAFETY: DragWindow contains a DWORD even for 64-bit sources. Validate
    // the medium before reading it and release it before posting any message.
    unsafe {
        let id = RegisterClipboardFormatW(w!("DragWindow"));
        if id == 0 {
            return false;
        }
        let format = FORMATETC {
            cfFormat: id as u16,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let Ok(mut medium) = data.GetData(&format) else {
            return false;
        };
        let mut value = 0;
        if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let memory = medium.u.hGlobal;
            if GlobalSize(memory) >= size_of::<u32>() {
                let ptr = GlobalLock(memory).cast::<u32>();
                if !ptr.is_null() {
                    value = ptr.read_unaligned();
                    let _ = GlobalUnlock(memory);
                }
            }
        }
        ReleaseStgMedium(&mut medium);
        let hwnd = HWND(value as usize as *mut _);
        let mut class = [0; 32];
        if value == 0 {
            return false;
        }
        // The source controls the clipboard bytes. Only notify a Shell drag
        // image, never an arbitrary application window supplied in the data.
        let len = GetClassNameW(hwnd, &mut class) as usize;
        class[..len] == *w!("SysDragImage").as_wide()
            && PostMessageW(Some(hwnd), DDWM_UPDATEWINDOW, WPARAM(0), LPARAM(0)).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_descriptions_preserve_counts_and_group_state() {
        let files =
            ["one.PNG", "two.jpg", "clip.mkv", "sound.flac", "notes.txt"].map(PathBuf::from);
        assert_eq!(
            batch_label(&files[..4], Language::English, true),
            "Image 2 (group) · Video 1 · Audio 1"
        );
        assert_eq!(
            batch_label(&files[..4], Language::English, false),
            "Image 2 · Video 1 · Audio 1"
        );
        assert_eq!(
            batch_label(&files[..2], Language::Japanese, true),
            "画像 2 (グループ)"
        );
        assert_eq!(
            batch_label(&files, Language::English, true),
            "Open in towavue (5) · Image 2 (group) · Video 1 · Audio 1"
        );
        for language in [
            Language::English,
            Language::Japanese,
            Language::Russian,
            Language::Spanish,
        ] {
            assert!(batch_label(&files, language, true).encode_utf16().count() < 260);
        }
    }

    fn read_description(data: &IDataObject) -> Result<DROPDESCRIPTION> {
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
    }

    #[test]
    fn external_descriptions_survive_local_leave_and_drop()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use windows::{
            Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_STYLE},
            core::w,
        };
        // SAFETY: the hidden fixture window and all Shell interfaces belong to this STA.
        unsafe { OleInitialize(None) }?;
        let _apartment = Apartment;
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )?
        };
        let policy = Rc::new(Policy {
            hwnd: Some(hwnd),
            ..Default::default()
        });
        let target: IDropTarget = Handler {
            policy: policy.clone(),
            subtitle: |_| false,
            notify: Box::new(|_, _| {}),
            has_files: Cell::new(false),
            only_subtitles: Cell::new(false),
        }
        .into();
        let path = std::env::current_exe()?;
        let keys = MODIFIERKEYS_FLAGS::default();
        let point = POINTL::default();
        for (local, drop_file) in [
            (false, false),
            (true, false),
            (false, true),
            (true, true),
            (false, false),
        ] {
            let data = if local {
                file_data(&path)?
            } else {
                // Bind a plain Shell object without initializing our drag source.
                let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
                unsafe {
                    let item: IShellItem =
                        SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
                    item.BindToHandler(None, &BHID_DataObject)?
                }
            };
            let visit = || -> Result<()> {
                let mut effect = DROPEFFECT_COPY;
                // SAFETY: OLE arguments and the window remain live throughout each visit.
                unsafe {
                    target.DragEnter(&data, keys, point, &mut effect)?;
                    assert!(policy.helper.borrow().is_some());
                    let label = if local {
                        "Open in new tab"
                    } else {
                        "Open in towavue"
                    };
                    policy.description.refine(&path, label);
                    target.DragOver(keys, point, &mut effect)?;
                    assert_eq!({ read_description(&data)?.szMessage }, {
                        payload(Some(label)).szMessage
                    });
                    if drop_file {
                        target.Drop(&data, keys, point, &mut effect)?;
                    } else {
                        target.DragLeave()?;
                    }
                }
                assert!(policy.helper.borrow().is_none());
                assert_eq!({ read_description(&data)?.r#type }, DROPIMAGE_INVALID);
                Ok(())
            };
            if local {
                during_local_drag(visit)?;
            } else {
                visit()?;
            }
        }
        // SAFETY: all visits have ended on the window's owning thread.
        unsafe {
            DestroyWindow(hwnd)?;
        }
        Ok(())
    }

    #[test]
    fn shell_data_object_reports_refined_and_cleared_descriptions()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        // SAFETY: the test thread owns this STA until all Shell references drop.
        unsafe { OleInitialize(None) }?;
        let _apartment = Apartment;
        let path = std::env::current_exe()?;
        let data = file_data(&path)?;
        let description = Description::default();
        let read = || read_description(&data);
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
        // Reuse the same object after a different target has handled it.
        description.enter(&data, std::slice::from_ref(&path), "Open in new tab");
        description.update(DROPEFFECT_COPY);
        assert_eq!({ read()?.r#type }, DROPIMAGE_COPY);
        publish(&data, None);
        description.update(DROPEFFECT_COPY);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("Open in new tab")).szMessage
        });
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
