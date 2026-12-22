use super::*;
use std::cell::RefCell;
use windows::Win32::{
    System::{
        Com::{STGMEDIUM, STGMEDIUM_0},
        DataExchange::RegisterClipboardFormatW,
        Memory::{GHND, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    },
    UI::Shell::{
        CFSTR_DROPDESCRIPTION, DROPDESCRIPTION, DROPIMAGE_COPY, DROPIMAGE_INVALID, DROPIMAGE_NONE,
    },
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
    for (label, count) in [Text::Image, Text::Video, Text::Audio]
        .into_iter()
        .zip(counts)
    {
        if count > 0 {
            let mut part = format!("{} {count}", label.in_language(language));
            if label == Text::Image && count > 1 && group {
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
    first: Option<PathBuf>,
    batch: Option<Rc<str>>,
    local_count: Option<usize>,
    label: Rc<str>,
    folder: Option<(String, bool, Language)>,
    shown: Option<(Rc<str>, bool, bool)>,
    refresh_once: bool,
}

impl Description {
    pub fn enter(&self, data: &IDataObject, paths: &[PathBuf], label: impl Into<Rc<str>>) {
        let label = label.into();
        let old = self.0.replace(Some(Hover {
            data: data.clone(),
            first: paths.first().cloned(),
            batch: (paths.len() > 1).then(|| label.clone()),
            local_count: (paths.len() > 1 && FileDropTarget::local_drag_active())
                .then_some(paths.len()),
            label,
            folder: None,
            shown: None,
            refresh_once: true,
        }));
        drop(old);
    }

    pub fn refine(&self, path: &Path, label: &'static str) {
        if let Some(hover) = self.0.borrow_mut().as_mut()
            && hover.first.as_deref() == Some(path)
        {
            if let Some(batch) = &hover.batch {
                if hover.folder.take().is_some() || hover.label != *batch {
                    hover.label = batch.clone();
                    hover.shown = None;
                }
            } else if hover.folder.take().is_some() || &*hover.label != label {
                hover.label = label.into();
            }
        }
    }

    pub fn folder(&self, path: &Path, folder: &str, copy: bool, language: Language) {
        if let Some(hover) = self.0.borrow_mut().as_mut()
            && hover.first.as_deref() == Some(path)
            && !hover
                .folder
                .as_ref()
                .is_some_and(|(name, c, l)| name == folder && *c == copy && *l == language)
        {
            let (move_to, copy_to) = match language {
                Language::English => ("Move to %1", "Copy to %1"),
                Language::Japanese => ("%1 に移動", "%1 にコピー"),
                Language::Russian => ("Переместить в %1", "Копировать в %1"),
                Language::Spanish => ("Mover a %1", "Copiar a %1"),
            };
            hover.label = if copy { copy_to } else { move_to }.into();
            hover.folder = Some((folder.to_owned(), copy, language));
            hover.shown = None;
        }
    }

    pub fn routed(&self, effect: DROPEFFECT, route: Route, language: Language) {
        let rejected = route == Route::Rejected;
        let (data, value) = {
            let mut current = self.0.borrow_mut();
            let Some(hover) = current.as_mut() else {
                return;
            };
            // Enter computes the batch summary once. Crossing the Reference
            // toolbar or leaving its canvas must restore it on either source.
            if route != Route::Standard {
                hover.folder = None;
            }
            if matches!(route, Route::Tab | Route::Standard)
                && hover.folder.is_none()
                && let Some(batch) = &hover.batch
            {
                hover.label = Rc::clone(batch);
            } else if route != Route::Standard {
                let label = if route == Route::Tab {
                    Text::OpenNewTab
                } else {
                    Text::CommandAddToReference
                }
                .in_language(language);
                if &*hover.label != label {
                    hover.label = label.into();
                }
            }
            let moving = hover.folder.as_ref().is_some_and(|(_, copy, _)| !copy);
            let label = (rejected || effect == DROPEFFECT_COPY)
                .then(|| (Rc::clone(&hover.label), moving, rejected));
            // The source and the Shell share this object. They can reset the
            // description between DragEnter and the first DragOver, especially
            // on re-entry. Repeat that first accepted label once, then coalesce.
            let repeat = hover.shown.is_some() && std::mem::take(&mut hover.refresh_once);
            if !repeat && hover.shown == label {
                return;
            }
            hover.shown.clone_from(&label);
            // The private Shell image represents one thumbnail. Count only
            // local actions here, leaving media summaries and other sources alone.
            let mut value = match (&label, hover.local_count) {
                (Some((text, _, false)), Some(count)) if hover.batch.as_ref() != Some(text) => {
                    payload(Some(&format!("{text} ({count})")))
                }
                _ => payload(label.as_ref().map(|(text, _, _)| &**text)),
            };
            if rejected {
                value.r#type = DROPIMAGE_NONE;
            } else if label.is_some()
                && let Some((folder, _, _)) = &hover.folder
            {
                value.szInsert = payload(Some(folder)).szMessage;
                if moving {
                    value.r#type = windows::Win32::UI::Shell::DROPIMAGE_MOVE;
                }
            }
            (hover.data.clone(), value)
        };
        // SetData can reenter this STA. No policy borrow survives the call.
        if write_description(&data, value) {
            refresh_drag_window(&data);
        }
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

pub(super) fn payload(label: Option<&str>) -> DROPDESCRIPTION {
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
pub(super) fn publish(data: &IDataObject, label: Option<&str>) {
    if write_description(data, payload(label)) {
        refresh_drag_window(data);
    }
}

pub(super) fn write_description(data: &IDataObject, value: DROPDESCRIPTION) -> bool {
    write_value(data, CFSTR_DROPDESCRIPTION, value)
}

pub(super) fn write_copy_effect(data: &IDataObject) -> bool {
    write_value(
        data,
        windows::Win32::UI::Shell::CFSTR_PREFERREDDROPEFFECT,
        DROPEFFECT_COPY.0,
    )
}

// Only called with fixed-size, pointer-free Shell payloads.
pub(super) fn write_value<T: Copy>(data: &IDataObject, name: PCWSTR, value: T) -> bool {
    // SAFETY: the registered format has a fixed-size payload.
    // Shell file objects require ownership of custom formats. Transfer the
    // medium on success and release it here only if publication fails.
    unsafe {
        let id = RegisterClipboardFormatW(name);
        if id == 0 {
            return false;
        }
        let Ok(memory) = GlobalAlloc(GHND, size_of::<T>()) else {
            return false;
        };
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        };
        let ptr = GlobalLock(memory).cast::<T>();
        if !ptr.is_null() {
            ptr.write_unaligned(value);
            let _ = GlobalUnlock(memory);
            let format = FORMATETC {
                cfFormat: id as u16,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: medium.tymed,
                ..Default::default()
            };
            if data.SetData(&format, &medium, true).is_ok() {
                return true;
            }
        }
        ReleaseStgMedium(&mut medium);
        false
    }
}

/// # Safety
/// Every bit pattern must be valid for T. The clipboard format must represent
/// the requested fixed-size prefix without any borrowed pointers.
pub(super) unsafe fn read_value<T: Copy>(data: &IDataObject, name: PCWSTR) -> Option<T> {
    // SAFETY: validate the medium and allocation before copying unaligned
    // bytes. The caller guarantees T is valid even for a foreign payload.
    unsafe {
        let id = RegisterClipboardFormatW(name);
        if id == 0 {
            return None;
        }
        let format = FORMATETC {
            cfFormat: id as u16,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let mut medium = data.GetData(&format).ok()?;
        let mut value = None;
        if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let memory = medium.u.hGlobal;
            if GlobalSize(memory) >= size_of::<T>() {
                let ptr = GlobalLock(memory).cast::<T>();
                if !ptr.is_null() {
                    value = Some(ptr.read_unaligned());
                    let _ = GlobalUnlock(memory);
                }
            }
        }
        ReleaseStgMedium(&mut medium);
        value
    }
}

pub(super) fn read_description(data: &IDataObject) -> Option<DROPDESCRIPTION> {
    // SAFETY: a signed integer and two fixed UTF-16 buffers have no invalid
    // bit patterns. Never forward unterminated strings to the Shell.
    let value: DROPDESCRIPTION = unsafe { read_value(data, CFSTR_DROPDESCRIPTION) }?;
    ({ value.szMessage }.contains(&0) && { value.szInsert }.contains(&0)).then_some(value)
}

fn drag_window(data: &IDataObject) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    use windows::core::w;
    // SAFETY: DragWindow contains a DWORD even for 64-bit sources. The source
    // controls the clipboard bytes, so only notify a Shell drag image.
    unsafe {
        let value = read_value::<u32>(data, w!("DragWindow"))?;
        if value == 0 {
            return None;
        }
        let hwnd = HWND(value as usize as *mut _);
        let mut class = [0; 32];
        let len = GetClassNameW(hwnd, &mut class) as usize;
        (class[..len] == *w!("SysDragImage").as_wide()).then_some(hwnd)
    }
}

// Publishing a description and refreshing the Shell image are separate
// operations, even when the drop effect stays COPY across different targets.
pub(super) fn refresh_drag_window(data: &IDataObject) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::WM_USER;
    const DDWM_UPDATEWINDOW: u32 = WM_USER + 3;
    drag_window(data).is_some_and(|hwnd| {
        // SAFETY: the message carries no pointers or borrowed state.
        unsafe { PostMessageW(Some(hwnd), DDWM_UPDATEWINDOW, WPARAM(0), LPARAM(0)).is_ok() }
    })
}

pub(super) fn show_rejection_badge(data: &IDataObject) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, WM_USER};
    // Shell's private drag cursor message uses its own indices, not DROPEFFECT.
    // Restrict it to the visual created in this process by the image STA.
    const DDWM_SETCURSOR: u32 = WM_USER + 2;
    const NO_DROP: WPARAM = WPARAM(1);
    drag_window(data).is_some_and(|hwnd| {
        let mut pid = 0;
        // SAFETY: both calls use the validated Shell window and scalar values.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            pid == std::process::id()
                && PostMessageW(Some(hwnd), DDWM_SETCURSOR, NO_DROP, LPARAM(0)).is_ok()
        }
    })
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

    #[test]
    fn external_descriptions_survive_local_leave_and_drop()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use windows::{
            Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_STYLE},
            core::w,
        };
        let _fixture = SHELL_IMAGE_FIXTURE.lock().expect("Shell image fixture");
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
                    assert_eq!(policy.helper.borrow().is_some(), !local);
                    let label = if local {
                        "Open in new tab"
                    } else {
                        "Open in towavue"
                    };
                    policy.description.refine(&path, label);
                    target.DragOver(keys, point, &mut effect)?;
                    assert_eq!(
                        { read_description(&data).ok_or(E_INVALIDARG)?.szMessage },
                        { payload(Some(label)).szMessage }
                    );
                    if drop_file {
                        target.Drop(&data, keys, point, &mut effect)?;
                    } else {
                        target.DragLeave()?;
                    }
                }
                assert!(policy.helper.borrow().is_none());
                assert_eq!(
                    { read_description(&data).ok_or(E_INVALIDARG)?.r#type },
                    DROPIMAGE_INVALID
                );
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
        let read = || read_description(&data).ok_or("missing Shell description");
        description.enter(&data, std::slice::from_ref(&path), "Open in towavue");
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("Open in towavue")).szMessage
        });
        description.refine(&path, "新規タブで開く");
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("新規タブで開く")).szMessage
        });
        description.routed(DROPEFFECT_COPY, Route::Canvas, Language::English);
        assert_eq!({ read()?.r#type }, DROPIMAGE_COPY);
        description.routed(DROPEFFECT_NONE, Route::Rejected, Language::English);
        assert_eq!({ read()?.r#type }, DROPIMAGE_NONE);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("Add to Reference")).szMessage
        });
        description.routed(DROPEFFECT_COPY, Route::Tab, Language::English);
        assert_eq!({ read()?.r#type }, DROPIMAGE_COPY);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("Open in new tab")).szMessage
        });
        description.routed(DROPEFFECT_NONE, Route::Standard, Language::English);
        assert_eq!({ read()?.r#type }, DROPIMAGE_INVALID);
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!({ read()?.r#type }, DROPIMAGE_COPY);
        description.leave();
        assert_eq!({ read()?.r#type }, DROPIMAGE_INVALID);
        description.enter(&data, std::slice::from_ref(&path), "Open in new tab");
        description.folder(&path, "Pictures", false, Language::English);
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!(
            { read()?.r#type },
            windows::Win32::UI::Shell::DROPIMAGE_MOVE
        );
        assert_eq!({ read()?.szInsert }, {
            payload(Some("Pictures")).szMessage
        });
        description.folder(&path, "Images", true, Language::English);
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!({ read()?.r#type }, DROPIMAGE_COPY);
        assert_eq!({ read()?.szInsert }, { payload(Some("Images")).szMessage });
        description.refine(&path, "Open in new tab");
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!({ read()?.szInsert }, [0; 260]);
        description.leave();
        // Reuse the same object after a different target has handled it.
        description.enter(&data, std::slice::from_ref(&path), "Open in new tab");
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!({ read()?.r#type }, DROPIMAGE_COPY);
        publish(&data, None);
        description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
        assert_eq!({ read()?.szMessage }, {
            payload(Some("Open in new tab")).szMessage
        });
        description.leave();
        assert_eq!({ read()?.r#type }, DROPIMAGE_INVALID);
        Ok(())
    }

    #[test]
    fn only_local_batch_actions_append_a_count()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        // SAFETY: the Shell object is released before this test STA exits.
        unsafe { OleInitialize(None) }?;
        let _apartment = Apartment;
        let path = std::env::current_exe()?;
        let data = file_data(&path)?;
        let paths = vec![path.clone(); 3];
        let description = Description::default();
        let read = || read_description(&data).ok_or("missing Shell description");
        for local in [false, true] {
            let enter = || description.enter(&data, &paths, "Image 3 (group)");
            if local {
                during_local_drag(enter);
            } else {
                enter();
            }
            for (copy, verb) in [(false, "Move"), (true, "Copy")] {
                description.folder(&path, "Pictures", copy, Language::English);
                description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
                let suffix = if local { " (3)" } else { "" };
                assert_eq!({ read()?.szMessage }, {
                    payload(Some(&format!("{verb} to %1{suffix}"))).szMessage
                });
                assert_eq!({ read()?.szInsert }, {
                    payload(Some("Pictures")).szMessage
                });
            }
            description.routed(DROPEFFECT_COPY, Route::Canvas, Language::English);
            let add = if local {
                "Add to Reference (3)"
            } else {
                "Add to Reference"
            };
            assert_eq!({ read()?.szMessage }, { payload(Some(add)).szMessage });
            for route in [Route::Tab, Route::Standard] {
                description.routed(DROPEFFECT_COPY, route, Language::English);
                assert_eq!({ read()?.szMessage }, {
                    payload(Some("Image 3 (group)")).szMessage
                });
                assert_eq!({ read()?.szInsert }, [0; 260]);
                description.routed(DROPEFFECT_COPY, Route::Canvas, Language::English);
            }
            description.refine(&path, "Open in new tab");
            description.routed(DROPEFFECT_COPY, Route::Standard, Language::English);
            assert_eq!({ read()?.szMessage }, {
                payload(Some("Image 3 (group)")).szMessage
            });
            description.leave();
        }
        Ok(())
    }

    #[test]
    fn malformed_target_strings_do_not_reach_the_private_drag_image() -> Result<()> {
        // SAFETY: only this STA uses the empty fixture object and its media.
        unsafe { OleInitialize(None)? };
        let _apartment = Apartment;
        let data: IDataObject =
            unsafe { windows::Win32::UI::Shell::SHCreateDataObject(None, None, None)? };
        assert!(read_description(&data).is_none());
        for message in [true, false] {
            let mut malformed = payload(Some("Copy to %1"));
            if message {
                malformed.szMessage = [65; 260];
            } else {
                malformed.szInsert = [65; 260];
            }
            write_description(&data, malformed);
            assert!(read_description(&data).is_none());
        }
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
