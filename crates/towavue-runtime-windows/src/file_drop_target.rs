//! Shell file dragging and drop effects for one STA-owned viewer window.
use std::{
    cell::{Cell, OnceCell, RefCell},
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::{
            COLORREF, E_HANDLE, E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, POINTL, SIZE, WPARAM,
        },
        Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW, ScreenToClient},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, DVASPECT_CONTENT, FORMATETC, IDataObject,
                TYMED_HGLOBAL,
            },
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget,
                IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Input::KeyboardAndMouse::{GetCapture, ReleaseCapture},
            Shell::{
                BHID_DataObject, CLSID_DragDropHelper, DSH_ALLOWDROPDESCRIPTIONTEXT,
                DefSubclassProc, DragAcceptFiles, DragQueryFileW, HDROP, IDragSourceHelper2,
                IDropTargetHelper, IShellItem, IShellItemImageFactory, RemoveWindowSubclass,
                SHCreateItemFromParsingName, SHDRAGIMAGE, SIIGBF_INCACHEONLY, SIIGBF_MEMORYONLY,
                SetWindowSubclass,
            },
            WindowsAndMessaging::{
                GWL_EXSTYLE, PostMessageW, STYLESTRUCT, WM_APP, WM_NCDESTROY, WM_STYLECHANGING,
                WS_EX_ACCEPTFILES,
            },
        },
    },
    core::{Interface, PCWSTR, Ref, Result, implement},
};
use winit::{event::WindowEvent, window::Window};

pub mod clipboard;
mod description;
mod image;
mod source;
use towavue_core::localization::{Language, Text};

// Initializing the Shell target helper concurrently with stock icon lookup
// can make SHGetStockIconInfo return E_OUTOFMEMORY on isolated test desktops.
// Serialize only these two native fixtures, including their STA teardown.
#[cfg(test)]
static SHELL_IMAGE_FIXTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    control: Cell<bool>,
    local_drop: Cell<Option<bool>>,
    video: Cell<bool>,
    language: Cell<Language>,
    group_images: Cell<bool>,
    reference_top: Cell<Option<i32>>,
    reference_supported: Cell<bool>,
    description: description::Description,
    hwnd: Option<HWND>,
    helper: RefCell<Option<IDropTargetHelper>>,
    window: std::sync::Weak<Window>,
}

pub struct FileDropTarget {
    window: Arc<Window>,
    policy: Rc<Policy>,
}

impl FileDropTarget {
    pub fn register(
        window: &Arc<Window>,
        subtitle: fn(&Path) -> bool,
        notify: impl Fn(Vec<WindowEvent>, Option<(i32, i32)>) + 'static,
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
        let policy = Rc::new(Policy {
            hwnd: Some(hwnd),
            window: Arc::downgrade(window),
            ..Default::default()
        });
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
    /// Physical client y below the toolbar. None outside the Reference tab.
    pub fn set_reference_top(&self, top: Option<i32>) {
        self.policy.reference_top.set(top);
    }

    /// Queue a copy-only drag on the window STA. Starting OLE inside winit's
    /// redraw callback would keep its application handler borrowed throughout
    /// the nested message loop, buffering our own drop feedback until release.
    pub fn drag_file(
        &self,
        path: &Path,
        finished: impl FnOnce(Option<String>) + 'static,
    ) -> Result<bool> {
        self.drag_files(vec![path.to_owned()], finished)
    }

    pub fn drag_files(
        &self,
        paths: Vec<PathBuf>,
        finished: impl FnOnce(Option<String>) + 'static,
    ) -> Result<bool> {
        if paths.is_empty() {
            return Ok(false);
        }
        if self.policy.blocked.get() || !crate::input::primary_mouse_down() {
            return Ok(false);
        }
        let hwnd = self.policy.hwnd.ok_or(E_HANDLE)?;
        let pending = Pending {
            owner: Rc::downgrade(&self.policy),
            paths,
            finished: Box::new(finished),
        };
        PENDING.with(|slot| {
            if slot.borrow().is_some() {
                return Ok(false);
            }
            // SAFETY: the message is only a wakeup. No pointers or paths cross
            // the queue and the hook validates the owning HWND before taking it.
            unsafe {
                PostMessageW(Some(hwnd), START_DRAG, WPARAM(0), LPARAM(0))?;
            }
            *slot.borrow_mut() = Some(pending);
            Ok(true)
        })
    }

    /// All viewer windows share this STA. Only our own Shell drag pumps
    /// callbacks inside this scope, including drops on another viewer window.
    pub fn local_drag_active() -> bool {
        LOCAL_DRAG.get()
    }

    pub fn describe_single_file(&self, path: &Path, label: &'static str) {
        self.policy.description.refine(path, label);
    }

    pub fn drag_control(&self) -> bool {
        self.policy.control.get()
    }

    /// Snapshot OLE modifiers at release, even if winit delivers the event later.
    pub fn take_local_drop(&self) -> Option<bool> {
        self.policy.local_drop.take()
    }

    pub fn describe_folder(&self, path: &Path, folder: &str, copy: bool) {
        self.policy
            .description
            .folder(path, folder, copy, self.policy.language.get());
    }

    pub fn set_policy(&self, blocked: bool, video: bool, language: Language, group_images: bool) {
        self.policy.group_images.set(group_images);
        self.policy.language.set(language);
        self.policy.blocked.set(blocked);
        self.policy.video.set(video);
    }
}
const START_DRAG: u32 = WM_APP + 0x354;

struct Pending {
    owner: Weak<Policy>,
    paths: Vec<PathBuf>,
    finished: Box<dyn FnOnce(Option<String>)>,
}

thread_local! {
    static LOCAL_DRAG: Cell<bool> = const { Cell::new(false) };
    static PENDING: std::cell::RefCell<Option<Pending>> = const { std::cell::RefCell::new(None) };
}

fn during_local_drag<T>(drag: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            LOCAL_DRAG.set(self.0);
        }
    }
    let _restore = Restore(LOCAL_DRAG.replace(true));
    drag()
}

fn take_pending(hwnd: HWND) -> Option<Pending> {
    PENDING.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()?
            .owner
            .upgrade()
            .is_some_and(|owner| owner.hwnd != Some(hwnd))
        {
            return None;
        }
        slot.take()
    })
}

pub(crate) fn dispatch_drag(hwnd: HWND, message: u32) -> bool {
    if message != START_DRAG {
        return false;
    }
    let Some(pending) = take_pending(hwnd) else {
        return false;
    };
    if let Some(owner) = pending.owner.upgrade() {
        let error = run_drag(&owner, hwnd, &pending.paths)
            .err()
            .map(|e| e.to_string());
        (pending.finished)(error);
    }
    true
}

fn run_drag(owner: &Policy, hwnd: HWND, paths: &[PathBuf]) -> Result<()> {
    if owner.blocked.get() || !crate::input::primary_mouse_down() {
        return Ok(());
    }
    let Some(window) = owner.window.upgrade() else {
        return Ok(());
    };
    let path = paths.first().ok_or(E_INVALIDARG)?;
    let data = selection_data(paths)?;
    // SAFETY: the window, data and apartment stay alive until OLE returns.
    // No thread-local borrow or winit callback is held while OLE pumps messages.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
        if !owner.blocked.get() && crate::input::primary_mouse_down() {
            during_local_drag(|| source::drag(path, &data))?;
        }
    }
    drop(window);
    Ok(())
}

fn file_item(path: &Path) -> Result<IShellItem> {
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if !path.is_absolute() || wide.contains(&0) || !path.is_file() {
        return Err(E_INVALIDARG.into());
    }
    wide.push(0);
    // SAFETY: the terminated path lives through parsing on the calling STA.
    unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
}

fn selection_data(paths: &[PathBuf]) -> Result<IDataObject> {
    match paths {
        [path] => file_data(path),
        _ => crate::shell::file_selection(paths),
    }
}

fn file_data(path: &Path) -> Result<IDataObject> {
    // SAFETY: the item supplies native file formats (including CF_HDROP).
    // Its image is kept out of this object for the entire transfer.
    unsafe { file_item(path)?.BindToHandler(None, &BHID_DataObject) }
}

fn attach_drag_image(item: &IShellItem, data: &IDataObject) -> Result<()> {
    // SAFETY: no synchronous thumbnail extraction on the UI thread. The helper
    // takes ownership only on success. Otherwise release our bitmap and allow
    // the Shell to supply its default feedback.
    unsafe {
        let helper: IDragSourceHelper2 =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
        // Opt in before supplying a bitmap. The default suppresses the Shell's
        // destination-specific description whenever our cached image is used.
        helper.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32)?;
        let size = SIZE { cx: 96, cy: 96 };
        let bitmap = item
            .cast::<IShellItemImageFactory>()
            .and_then(|factory| {
                factory
                    .GetImage(size, SIIGBF_INCACHEONLY)
                    .or_else(|_| factory.GetImage(size, SIIGBF_MEMORYONLY))
            })
            .or_else(|_| source::stock_document_bitmap())?;
        let mut info = BITMAP::default();
        let result = if GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        ) == 0
        {
            Err(E_HANDLE.into())
        } else {
            helper.InitializeFromBitmap(
                &SHDRAGIMAGE {
                    sizeDragImage: SIZE {
                        cx: info.bmWidth,
                        cy: info.bmHeight,
                    },
                    ptOffset: POINT {
                        x: info.bmWidth / 2,
                        y: info.bmHeight / 2,
                    },
                    hbmpDragImage: bitmap,
                    crColorKey: COLORREF(u32::MAX),
                },
                data,
            )
        };
        if result.is_err() {
            let _ = DeleteObject(bitmap.into());
        }
        result
    }
}

impl std::ops::Drop for FileDropTarget {
    fn drop(&mut self) {
        if let Some(hwnd) = crate::tab_cursor::hwnd(&self.window) {
            let _ = take_pending(hwnd);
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

type Notify = dyn Fn(Vec<WindowEvent>, Option<(i32, i32)>);

// The handler and policy are local to the UI STA. Marshal external callers back to it.
#[implement(IDropTarget, Agile = false)]
struct Handler {
    policy: Rc<Policy>,
    subtitle: fn(&Path) -> bool,
    notify: Box<Notify>,
    has_files: Cell<bool>,
    only_subtitles: Cell<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Route {
    Standard,
    Tab,
    Canvas,
    Rejected,
}

impl Handler {
    fn classify(&self, paths: &[PathBuf]) {
        self.has_files.set(!paths.is_empty());
        self.policy
            .reference_supported
            .set(paths.iter().any(|path| {
                towavue_core::MediaKind::from_path(path) == Some(towavue_core::MediaKind::Image)
                    || (!FileDropTarget::local_drag_active()
                        && self.policy.reference_top.get().is_some()
                        && path.is_dir())
            }));
        self.only_subtitles
            .set(paths.iter().all(|p| (self.subtitle)(p) && !p.is_dir()));
    }

    fn client(&self, at: &POINTL) -> Option<(i32, i32)> {
        // SAFETY: the window outlives the registration and position is local.
        let mut position = point(at);
        self.policy.hwnd.and_then(|hwnd| unsafe {
            ScreenToClient(hwnd, &mut position)
                .as_bool()
                .then_some((position.x, position.y))
        })
    }

    fn route(&self, client: Option<(i32, i32)>) -> Route {
        let Some(top) = self
            .policy
            .reference_top
            .get()
            .filter(|_| !self.policy.blocked.get())
        else {
            return Route::Standard;
        };
        if client.is_some_and(|(_, y)| y < top) {
            Route::Tab
        } else if self.policy.reference_supported.get() {
            Route::Canvas
        } else {
            Route::Rejected
        }
    }

    fn describe(&self, route: Route, effect: DROPEFFECT) {
        let label = match route {
            Route::Standard => return self.policy.description.update(effect),
            Route::Tab => Text::OpenNewTab,
            Route::Canvas | Route::Rejected => Text::CommandAddToReference,
        };
        self.policy.description.routed(
            effect,
            Some(label.in_language(self.policy.language.get())),
            route == Route::Rejected,
        );
    }

    fn effect(&self, allowed: DROPEFFECT, route: Route) -> DROPEFFECT {
        if route != Route::Rejected
            && self.has_files.get()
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
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.policy.control.set(keys.0 & 8 != 0);
        self.policy.local_drop.set(None);
        let paths = files(&data);
        self.classify(&paths);
        let route = self.route(self.client(at));
        // SAFETY: OLE supplies a live in/out effect for the duration of each callback.
        unsafe {
            *effect = self.effect(*effect, route);
        }
        if !paths.is_empty()
            && let Some(data) = data.as_ref()
        {
            let language = self.policy.language.get();
            let label = if self.only_subtitles.get() {
                Text::DropSubtitle.in_language(language).to_owned()
            } else if paths.len() > 1 {
                description::batch_label(&paths, language, self.policy.group_images.get())
            } else {
                let kind = towavue_core::MediaKind::from_path(&paths[0]);
                if FileDropTarget::local_drag_active()
                    && matches!(
                        kind,
                        Some(towavue_core::MediaKind::Image | towavue_core::MediaKind::Video)
                    )
                {
                    Text::OpenNewTab
                } else {
                    Text::DropOpen
                }
                .in_language(language)
                .to_owned()
            };
            self.policy.description.enter(data, &paths, label);
        }
        // Local drags already have a source-owned image for the entire loop.
        // Only incoming drags need a target helper for this visit.
        // Keep COM calls and final releases outside RefCell borrows on this STA.
        if !FileDropTarget::local_drag_active()
            && let (Some(hwnd), Some(data)) = (self.policy.hwnd, data.as_ref())
        {
            // SAFETY: the registered window and the data object are live on this STA.
            let helper: Option<IDropTargetHelper> =
                unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
            drop(self.policy.helper.replace(helper.clone()));
            if let Some(helper) = helper {
                unsafe {
                    let _ = helper.DragEnter(hwnd, data, &point(at), *effect);
                }
            }
        }
        // Publish after the helper has attached the drag image for this entry.
        self.describe(route, unsafe { *effect });
        if !paths.is_empty() {
            (self.notify)(
                paths.into_iter().map(WindowEvent::HoveredFile).collect(),
                None,
            );
        }
        Ok(())
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.policy.control.set(keys.0 & 8 != 0);
        let route = self.route(self.client(at));
        unsafe {
            *effect = self.effect(*effect, route);
            self.describe(route, *effect);
            let helper = self.policy.helper.borrow().clone();
            if let Some(helper) = helper {
                let _ = helper.DragOver(&point(at), *effect);
            }
        }
        // OLE pumps window messages but not winit's about_to_wait timer.
        // Let WM_PAINT coalesce motion and refresh the existing insertion UI.
        if self.has_files.get()
            && let Some(window) = self.policy.window.upgrade()
        {
            window.request_redraw();
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(helper) = self.policy.helper.take() {
            unsafe {
                let _ = helper.DragLeave();
            }
        }
        self.policy.description.leave();
        if self.has_files.replace(false) {
            (self.notify)(vec![WindowEvent::HoveredFileCancelled], None);
        }
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let paths = files(&data);
        self.classify(&paths);
        // Freeze the release point before posting to winit. The nested
        // drag loop can delay delivery even within the same window.
        let client = self.client(at);
        let result = unsafe { self.effect(*effect, self.route(client)) };
        self.policy
            .local_drop
            .set((LOCAL_DRAG.get() && result != DROPEFFECT_NONE).then_some(keys.0 & 8 != 0));
        unsafe {
            *effect = result;
        }
        if let (Some(helper), Some(data)) = (self.policy.helper.take(), data.as_ref()) {
            unsafe {
                let _ = helper.Drop(data, &point(at), result);
            }
        }
        self.policy.description.leave();
        self.has_files.set(false);
        (self.notify)(
            if result == DROPEFFECT_NONE {
                vec![WindowEvent::HoveredFileCancelled]
            } else {
                paths.into_iter().map(WindowEvent::DroppedFile).collect()
            },
            client,
        );
        Ok(())
    }
}

fn point(at: &POINTL) -> POINT {
    POINT { x: at.x, y: at.y }
}

fn files(data: &Ref<IDataObject>) -> Vec<PathBuf> {
    data.as_ref().map(file_paths).unwrap_or_default()
}

fn file_paths(data: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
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
                if copied == 0 || copied != length {
                    paths.clear();
                    break;
                }
                paths.push(OsString::from_wide(&buffer[..copied]).into());
            }
        }
        ReleaseStgMedium(&mut medium);
        paths
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_drag_scope_covers_only_the_shell_loop_and_resets_on_failure() {
        assert!(!FileDropTarget::local_drag_active());
        let result = during_local_drag(|| {
            assert!(FileDropTarget::local_drag_active());
            assert!(
                !std::thread::spawn(FileDropTarget::local_drag_active)
                    .join()
                    .expect("drag state on a separate thread")
            );
            Err::<(), _>(E_HANDLE)
        });
        assert_eq!(result, Err(E_HANDLE));
        assert!(!FileDropTarget::local_drag_active());
    }

    #[test]
    fn queued_drag_is_window_bound_one_shot_and_rechecks_blocking_before_ole() {
        let hwnd = HWND(std::ptr::dangling_mut());
        let owner = Rc::new(Policy {
            hwnd: Some(hwnd),
            ..Default::default()
        });
        let completed = Rc::new(Cell::new(false));
        let done = completed.clone();
        PENDING.with(|slot| {
            *slot.borrow_mut() = Some(Pending {
                owner: Rc::downgrade(&owner),
                paths: vec![PathBuf::from("must not be opened")],
                finished: Box::new(move |err| {
                    assert!(err.is_none());
                    assert!(!done.replace(true));
                    assert!(take_pending(hwnd).is_none());
                }),
            });
        });
        assert!(!dispatch_drag(HWND::default(), START_DRAG));
        assert!(!dispatch_drag(hwnd, WM_STYLECHANGING));
        assert!(!completed.get());
        owner.blocked.set(true);
        assert!(dispatch_drag(hwnd, START_DRAG));
        assert!(completed.get());
        assert!(!dispatch_drag(hwnd, START_DRAG));
    }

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
        assert!(file_data(Path::new("relative.png")).is_err());
        assert!(file_data(path.parent().expect("directory")).is_err());
        let data = file_data(&path)?;
        let policy = Rc::new(Policy::default());
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        let handler = Handler {
            policy: policy.clone(),
            subtitle: |path| path.extension().is_some_and(|ext| ext == "exe"),
            notify: Box::new(move |batch, _| sink.borrow_mut().extend(batch)),
            has_files: Cell::new(false),
            only_subtitles: Cell::new(false),
        };
        // One OLE effect covers the full batch. Keep ordinary files and folders
        // on the app's per-path dispatch even when a subtitle accompanies them.
        handler.classify(&[path.clone(), path.with_extension("png")]);
        assert_eq!(
            handler.effect(DROPEFFECT_COPY, Route::Standard),
            DROPEFFECT_COPY
        );
        policy.reference_top.set(Some(48));
        assert!(handler.route(Some((0, 48))) == Route::Canvas);
        handler.classify(&[path.with_extension("mp4")]);
        let body = handler.route(Some((0, 48)));
        let toolbar = handler.route(Some((0, 47)));
        assert!(body == Route::Rejected && toolbar == Route::Tab);
        assert_eq!(handler.effect(DROPEFFECT_COPY, body), DROPEFFECT_NONE);
        assert_eq!(handler.effect(DROPEFFECT_COPY, toolbar), DROPEFFECT_COPY);
        policy.reference_top.set(None);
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
