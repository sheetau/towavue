//! UI-thread drag cursor override shared by the source and the picked destination.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{marker::PhantomData, rc::Rc, sync::Arc};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                GetCursor, HCURSOR, IDC_ARROW, IDC_NO, LoadCursorW, SetCursor, WM_NCDESTROY,
                WM_SETCURSOR,
            },
        },
    },
    core::{PCWSTR, w},
};
use winit::window::Window;

pub(crate) fn hwnd(window: &Window) -> Option<HWND> {
    let RawWindowHandle::Win32(raw) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(HWND(raw.hwnd.get() as *mut _))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DropCursor {
    Move,
    NewWindow,
    Forbidden,
}

impl DropCursor {
    fn load(self) -> Option<HCURSOR> {
        // SAFETY: LoadCursor returns shared system/module resources; never destroy
        // them. OLE's numbered resources are private, so retain an arrow fallback.
        unsafe {
            let id = match self {
                Self::Move => 2usize,
                Self::NewWindow => 3,
                Self::Forbidden => return LoadCursorW(None, IDC_NO).ok(),
            };
            GetModuleHandleW(w!("ole32.dll"))
                .ok()
                .and_then(|ole| LoadCursorW(Some(ole.into()), PCWSTR(id as *const u16)).ok())
                .or_else(|| LoadCursorW(None, IDC_ARROW).ok())
        }
    }
}

pub struct TabDragCursor {
    style: DropCursor,
    owners: [Option<Arc<Window>>; 2],
    handle: HCURSOR,
    previous: HCURSOR,
    _thread: PhantomData<Rc<()>>,
}

impl TabDragCursor {
    pub fn show(
        slot: &mut Option<Self>,
        source: &Arc<Window>,
        target: Option<&Arc<Window>>,
        style: DropCursor,
    ) {
        let owners = [
            Some(source),
            target.filter(|other| !Arc::ptr_eq(other, source)),
        ];
        if let Some(active) = slot
            && active.style == style
            && active
                .owners
                .iter()
                .zip(owners)
                .all(|(a, b)| a.as_ref().map(|w| w.id()) == b.map(|w| w.id()))
        {
            // Captured motion may not generate WM_SETCURSOR at the boundary.
            unsafe {
                if GetCursor() != active.handle {
                    SetCursor(Some(active.handle));
                }
            }
            return;
        }
        *slot = None;
        let Some(handle) = style.load() else { return };
        // SAFETY: only the UI thread installs this subclass, callbacks hold a shared
        // cursor handle, never a Rust pointer. Retain each winit owner until removal.
        unsafe {
            for window in owners.into_iter().flatten().filter_map(|w| hwnd(w)) {
                let _ = SetWindowSubclass(window, Some(cursor_proc), 1, handle.0 as usize);
            }
            let previous = SetCursor(Some(handle));
            *slot = Some(Self {
                style,
                owners: owners.map(|w| w.cloned()),
                handle,
                previous,
                _thread: PhantomData,
            });
        }
    }
}

impl Drop for TabDragCursor {
    fn drop(&mut self) {
        // SAFETY: !Send/!Sync keeps teardown on the installing thread, while
        // owners are still live. Preserve any cursor since installed by another UI.
        unsafe {
            for window in self.owners.iter().flatten().filter_map(|w| hwnd(w)) {
                let _ = RemoveWindowSubclass(window, Some(cursor_proc), 1);
            }
            if GetCursor() == self.handle {
                SetCursor(Some(self.previous));
            }
        }
    }
}

unsafe extern "system" fn cursor_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: data is a borrowed system cursor installed above; other messages
    // including destruction continue through the original subclass chain.
    unsafe {
        if msg == WM_SETCURSOR {
            SetCursor(Some(HCURSOR(data as *mut _)));
            return LRESULT(1);
        }
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(cursor_proc), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
