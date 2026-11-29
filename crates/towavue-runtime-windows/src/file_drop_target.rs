//! File hover and drop effects for one STA-owned viewer window.
use std::{
    cell::{Cell, OnceCell},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::{E_HANDLE, HWND, LPARAM, LRESULT, POINTL, WPARAM},
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget,
                IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Shell::{
                DefSubclassProc, DragAcceptFiles, DragQueryFileW, HDROP, RemoveWindowSubclass,
                SetWindowSubclass,
            },
            WindowsAndMessaging::{
                GWL_EXSTYLE, STYLESTRUCT, WM_NCDESTROY, WM_STYLECHANGING, WS_EX_ACCEPTFILES,
            },
        },
    },
    core::{Ref, Result, implement},
};
use winit::{event::WindowEvent, window::Window};

struct Apartment;
impl std::ops::Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the single initialization on this thread.
        unsafe { OleUninitialize() }
    }
}
thread_local! { static APARTMENT: OnceCell<Apartment> = const { OnceCell::new() }; }

#[derive(Default)]
struct Policy {
    blocked: Cell<bool>,
    video: Cell<bool>,
}

pub struct FileDropTarget {
    window: Arc<Window>,
    policy: Rc<Policy>,
}

impl FileDropTarget {
    pub fn register(
        window: &Arc<Window>,
        subtitle: fn(&Path) -> bool,
        notify: impl Fn(Vec<WindowEvent>) + 'static,
    ) -> Result<Self> {
        let hwnd = crate::tab_cursor::hwnd(window).ok_or(E_HANDLE)?;
        // Keep the event-loop STA alive while Shell workers retire after the last HWND.
        APARTMENT.with(|slot| -> Result<()> {
            if slot.get().is_none() {
                unsafe {
                    OleInitialize(None)?;
                }
                slot.set(Apartment)
                    .ok()
                    .expect("UI apartment initialized once");
            }
            Ok(())
        })?;
        let policy = Rc::new(Policy::default());
        let target: IDropTarget = Handler {
            policy: policy.clone(),
            subtitle,
            notify: Box::new(notify),
            has_files: Cell::new(false),
            only_subtitles: Cell::new(false),
        }
        .into();
        // SAFETY: OLE retains the interface until revocation. All callbacks and policy
        // changes run on this STA, and the owning HWND outlives the registration.
        unsafe {
            RegisterDragDrop(hwnd, &target)?;
            if let Err(error) = disable_legacy_drops(hwnd) {
                let _ = RevokeDragDrop(hwnd);
                return Err(error);
            }
        }
        Ok(Self {
            window: window.clone(),
            policy,
        })
    }
    pub fn set_policy(&self, blocked: bool, video: bool) {
        self.policy.blocked.set(blocked);
        self.policy.video.set(video);
    }
}
impl std::ops::Drop for FileDropTarget {
    fn drop(&mut self) {
        if let Some(hwnd) = crate::tab_cursor::hwnd(&self.window) {
            // SAFETY: Rc makes the registration thread-affine and the HWND is retained.
            unsafe {
                let _ = RevokeDragDrop(hwnd);
                let _ = RemoveWindowSubclass(hwnd, Some(file_style_proc), 1);
            }
        }
    }
}

// winit's frame styles include WS_EX_ACCEPTFILES even with its OLE handler
// disabled. That legacy route acknowledges COPY before our target can reject a
// drop. Frame/DPI/fullscreen changes can reapply the entire extended style.
fn disable_legacy_drops(hwnd: HWND) -> Result<()> {
    // SAFETY: installed and removed on the HWND's owning STA, without callback data.
    unsafe {
        SetWindowSubclass(hwnd, Some(file_style_proc), 1, 0).ok()?;
        DragAcceptFiles(hwnd, false);
    }
    Ok(())
}

unsafe extern "system" fn file_style_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: WM_STYLECHANGING supplies a writable STYLESTRUCT for this message only.
    unsafe {
        if message == WM_STYLECHANGING && wparam.0 as i32 == GWL_EXSTYLE.0 {
            let style = &mut *(lparam.0 as *mut STYLESTRUCT);
            style.styleNew &= !WS_EX_ACCEPTFILES.0;
        } else if message == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(file_style_proc), id);
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

// The handler and policy are local to the UI STA. Marshal external callers back to it.
#[implement(IDropTarget, Agile = false)]
struct Handler {
    policy: Rc<Policy>,
    subtitle: fn(&Path) -> bool,
    notify: Box<dyn Fn(Vec<WindowEvent>)>,
    has_files: Cell<bool>,
    only_subtitles: Cell<bool>,
}

impl Handler {
    fn classify(&self, paths: &[PathBuf]) {
        self.has_files.set(!paths.is_empty());
        self.only_subtitles
            .set(paths.iter().all(|p| (self.subtitle)(p) && !p.is_dir()));
    }

    fn effect(&self, allowed: DROPEFFECT) -> DROPEFFECT {
        if self.has_files.get()
            && !self.policy.blocked.get()
            && (!self.only_subtitles.get() || self.policy.video.get())
        {
            allowed & DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Handler_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let paths = files(data);
        self.classify(&paths);
        // SAFETY: OLE supplies a live in/out effect for the duration of each callback.
        unsafe {
            *effect = self.effect(*effect);
        }
        if !paths.is_empty() {
            (self.notify)(paths.into_iter().map(WindowEvent::HoveredFile).collect());
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *effect = self.effect(*effect);
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if self.has_files.replace(false) {
            (self.notify)(vec![WindowEvent::HoveredFileCancelled]);
        }
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let paths = files(data);
        self.classify(&paths);
        let result = unsafe { self.effect(*effect) };
        unsafe {
            *effect = result;
        }
        self.has_files.set(false);
        (self.notify)(if result == DROPEFFECT_NONE {
            vec![WindowEvent::HoveredFileCancelled]
        } else {
            paths.into_iter().map(WindowEvent::DroppedFile).collect()
        });
        Ok(())
    }
}

fn files(data: Ref<IDataObject>) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    let Some(data) = data.as_ref() else {
        return Vec::new();
    };
    // SAFETY: GetData transfers one medium. Read the requested HDROP without
    // retaining its pointers, then release it through its supplied owner.
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let drop = HDROP(medium.u.hGlobal.0);
            for index in 0..DragQueryFileW(drop, u32::MAX, None) {
                let length = DragQueryFileW(drop, index, None) as usize;
                let mut buffer = vec![0; length + 1];
                let copied = DragQueryFileW(drop, index, Some(&mut buffer)) as usize;
                if copied != 0 {
                    paths.push(OsString::from_wide(&buffer[..copied]).into());
                }
            }
        }
        ReleaseStgMedium(&mut medium);
        paths
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, os::windows::ffi::OsStrExt};
    use windows::{
        Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName},
        core::PCWSTR,
    };

    #[test]
    fn frame_style_changes_cannot_restore_legacy_file_acceptance() -> Result<()> {
        use windows::{
            Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, GetWindowLongW, SetWindowLongW, WINDOW_STYLE,
                WS_EX_TOOLWINDOW,
            },
            core::w,
        };
        // SAFETY: a hidden fixture HWND, created and destroyed on this test thread.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_ACCEPTFILES,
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
            )?;
            disable_legacy_drops(hwnd)?;
            let styles = || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            assert_eq!(styles() & WS_EX_ACCEPTFILES.0, 0);
            SetWindowLongW(
                hwnd,
                GWL_EXSTYLE,
                (styles() | WS_EX_ACCEPTFILES.0 | WS_EX_TOOLWINDOW.0) as i32,
            );
            assert_eq!(styles() & WS_EX_ACCEPTFILES.0, 0);
            assert_ne!(styles() & WS_EX_TOOLWINDOW.0, 0);
            DestroyWindow(hwnd)?;
        }
        Ok(())
    }

    #[test]
    fn shell_file_hover_reports_policy_changes_and_clears_rejected_drops()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        unsafe {
            OleInitialize(None).expect("test STA");
        }
        let _apartment = Apartment;
        let path = std::env::current_exe()?;
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: this existing file supplies a real CF_HDROP on the test STA.
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)? };
        let data: IDataObject = unsafe { item.BindToHandler(None, &BHID_DataObject)? };
        let policy = Rc::new(Policy::default());
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        let handler = Handler {
            policy: policy.clone(),
            subtitle: |path| path.extension().is_some_and(|ext| ext == "exe"),
            notify: Box::new(move |batch| sink.borrow_mut().extend(batch)),
            has_files: Cell::new(false),
            only_subtitles: Cell::new(false),
        };
        // One OLE effect covers the full batch. Keep ordinary files and folders
        // on the app's per-path dispatch even when a subtitle accompanies them.
        handler.classify(&[path.clone(), path.with_extension("png")]);
        assert_eq!(handler.effect(DROPEFFECT_COPY), DROPEFFECT_COPY);
        let target: IDropTarget = handler.into();
        let point = POINTL::default();
        let keys = MODIFIERKEYS_FLAGS::default();
        let mut effect = DROPEFFECT_COPY;
        // SAFETY: OLE interface, in/out effect and data object stay on this STA.
        unsafe {
            target.DragEnter(&data, keys, point, &mut effect)?;
            assert!(
                matches!(events.borrow().as_slice(), [WindowEvent::HoveredFile(p)] if p.file_name()==path.file_name())
            );
            assert_eq!(effect, DROPEFFECT_NONE);
            policy.video.set(true);
            effect = DROPEFFECT_COPY;
            target.DragOver(keys, point, &mut effect)?;
            assert_eq!(effect, DROPEFFECT_COPY);
            policy.blocked.set(true);
            target.Drop(&data, keys, point, &mut effect)?;
            assert_eq!(effect, DROPEFFECT_NONE);
            assert!(matches!(
                events.borrow().last(),
                Some(WindowEvent::HoveredFileCancelled)
            ));
            policy.blocked.set(false);
            effect = DROPEFFECT_COPY;
            target.DragEnter(&data, keys, point, &mut effect)?;
            target.Drop(&data, keys, point, &mut effect)?;
            assert_eq!(effect, DROPEFFECT_COPY);
            assert!(
                matches!(events.borrow().last(),Some(WindowEvent::DroppedFile(p)) if p.file_name()==path.file_name())
            );
        }
        Ok(())
    }
}
