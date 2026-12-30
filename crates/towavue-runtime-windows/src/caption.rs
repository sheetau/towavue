use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use towavue_core::localization::{Language, Text};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
#[cfg(test)]
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, FillRect, GetMonitorInfoW, GetStockObject, HBRUSH, HDC, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromRect, ScreenToClient, ValidateRect,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;
use winit::window::Window;

const SUBCLASS_ID: usize = 0x7476_6361;
const MOVE_SIZE_TIMER_ID: usize = 0x7476_6d73;
const MOVE_SIZE_FRAME_MS: u32 = 10;

mod buttons;
mod placement;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptionAction {
    Minimize,
    ToggleMaximize,
    Close,
}

/// App-painted native control, in physical client coordinates.
#[derive(Clone, Copy, Debug)]
pub struct CaptionButton {
    pub action: CaptionAction,
    pub label: &'static str,
    pub bounds: egui::Rect,
    pub enabled: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub maximized: bool,
}

// winit owns capture. Observe the original button-up before winit releases
// capture, which can synchronously reenter the subclass with WM_CAPTURECHANGED.
#[derive(Default)]
struct ClientMouse {
    primary: ClientPress,
    secondary: ClientPress,
    middle: ClientPress,
}

#[derive(Default)]
struct ClientPress {
    held: Cell<bool>,
    lost: Cell<bool>,
    release: Cell<Option<(i32, i32)>>,
}

impl ClientPress {
    fn begin(&self) {
        self.held.set(true);
        self.release.set(None);
    }

    fn finish(&self, lparam: LPARAM) {
        if self.held.replace(false) {
            self.release.set(Some((
                i32::from(lparam.0 as i16),
                i32::from((lparam.0 >> 16) as i16),
            )));
        }
    }

    fn cancel(&self) -> bool {
        if !self.held.replace(false) {
            return false;
        }
        self.lost.set(true);
        true
    }
}

impl ClientMouse {
    fn observe(&self, message: u32, lparam: LPARAM) -> bool {
        match message {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => self.primary.begin(),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => self.secondary.begin(),
            WM_LBUTTONUP => self.primary.finish(lparam),
            WM_RBUTTONUP => self.secondary.finish(lparam),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => self.middle.begin(),
            WM_MBUTTONUP => self.middle.finish(lparam),
            WM_CANCELMODE | WM_CAPTURECHANGED | WM_KILLFOCUS => {
                // Clear every button even when the first was held.
                return self.primary.cancel() | self.secondary.cancel() | self.middle.cancel();
            }
            _ => {}
        }
        false
    }
}

struct CaptionState {
    window: std::sync::Weak<Window>,
    controls: buttons::State,
    client_mouse: ClientMouse,
    fullscreen: Cell<bool>,
    sizing: Cell<bool>,
    move_size_timer: Cell<bool>,
    move_redraw_deadline: Cell<Option<std::time::Instant>>,
    move_redraw_requested: Cell<bool>,
    #[cfg(test)]
    move_size_redraws: Cell<usize>,
    changing_dpi: Cell<bool>,
    resize_frame: Cell<bool>,
    time_settings_changed: Cell<bool>,
    drag: Cell<Option<egui::Rect>>,
    top_resize_height: Cell<f32>,
    dpi: Cell<u32>,
    fullscreen_dpi_bounds: Cell<Option<RECT>>,
    #[cfg(test)]
    resize_trace: Cell<Option<Vec<(u32, u32)>>>,
}

/// A UI-thread-owned DWM frame whose client title row is drawn by the application.
pub struct NativeCaption {
    window: Arc<Window>,
    handle: HWND,
    state: Rc<CaptionState>,
    windowed_size: Cell<Option<winit::dpi::LogicalSize<f64>>>,
    transitions_suppressed: Cell<bool>,
    windowed_placement: Cell<Option<crate::SavedWindowPlacement>>,
}

impl NativeCaption {
    /// Signed client pixels for a button release, including outside the window.
    pub fn take_client_release(
        &self,
        button: winit::event::MouseButton,
    ) -> Option<(egui::PointerButton, (i32, i32))> {
        let mouse = &self.state.client_mouse;
        match button {
            winit::event::MouseButton::Left => {
                Some((egui::PointerButton::Primary, mouse.primary.release.take()?))
            }
            winit::event::MouseButton::Middle => {
                Some((egui::PointerButton::Middle, mouse.middle.release.take()?))
            }
            winit::event::MouseButton::Right => Some((
                egui::PointerButton::Secondary,
                mouse.secondary.release.take()?,
            )),
            _ => None,
        }
    }

    /// A client press lost capture before Windows delivered its button-up.
    pub fn take_cancelled_press(&self) -> bool {
        self.state.client_mouse.primary.lost.take()
    }

    pub fn take_cancelled_middle_press(&self) -> bool {
        self.state.client_mouse.middle.lost.take()
    }

    /// Keep the same fraction of the client under the pointer across restore or DPI changes.
    /// Winit retains middle-button capture. A native caption drag expects the left button.
    pub fn move_with_pointer(&self, anchor: egui::Vec2) {
        let mut cursor = POINT::default();
        // SAFETY: synchronous screen position query into a local output. Read it
        // afresh because client mouse events may predate the last window move.
        if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
            self.move_to_pointer(anchor, cursor);
        }
    }

    fn move_to_pointer(&self, anchor: egui::Vec2, cursor: POINT) {
        if self.state.fullscreen.get() || !anchor.is_finite() {
            return;
        }
        if self.window.is_maximized() {
            self.window.set_maximized(false);
        }
        let (Ok(outer), Ok(inner)) = (self.window.outer_position(), self.window.inner_position())
        else {
            return;
        };
        let size = self.window.inner_size();
        let target = winit::dpi::PhysicalPosition::new(
            cursor.x - (anchor.x * size.width as f32).round() as i32 + (outer.x - inner.x),
            cursor.y - (anchor.y * size.height as f32).round() as i32 + (outer.y - inner.y),
        );
        if target != outer {
            self.window.set_outer_position(target);
        }
    }

    pub fn take_cancelled_secondary_press(&self) -> bool {
        self.state.client_mouse.secondary.lost.take()
    }

    /// Mirror the next visual update while Windows owns the modal move/size loop.
    /// None keeps a static client idle; explicit input/resize redraws remain independent.
    pub fn set_move_redraw_deadline(&self, deadline: Option<std::time::Instant>) {
        self.state.move_redraw_deadline.set(deadline);
        self.state.move_redraw_requested.set(false);
    }

    /// A native move notification can wake due visuals when input starves
    /// low-priority WM_TIMER/WM_PAINT. The app must queue its coalesced redraw,
    /// not paint synchronously here. A timer request stays pending until a frame
    /// publishes its next deadline, so an undelivered WM_PAINT cannot lose the wake.
    pub fn move_redraw_due(&self) -> bool {
        self.state.sizing.get()
            && !self.state.fullscreen.get()
            && !self.state.changing_dpi.get()
            && (self.state.move_redraw_requested.get()
                || self
                    .state
                    .move_redraw_deadline
                    .get()
                    .is_some_and(|due| due <= std::time::Instant::now()))
    }

    /// Consume coalesced system time/settings notifications on the window thread.
    /// The native callback only marks state and schedules paint, never queries files.
    pub fn take_time_settings_changed(&self) -> bool {
        self.state.time_settings_changed.replace(false)
    }

    /// Deliver a time-change notification only to this owned window for tests.
    /// This neither changes OS settings nor broadcasts to other applications.
    #[cfg(any(test, feature = "render-verification"))]
    pub fn verification_time_settings_changed(&self) {
        // SAFETY: retained same-thread HWND and scalar message parameters.
        unsafe { SendMessageW(self.handle, WM_TIMECHANGE, None, None) };
    }

    /// Permit one synchronous frame in the native move/size loop. The owned
    /// guard prevents recursive drawing across reentrant native callbacks.
    /// Fullscreen and DPI placement changes still coalesce until a normal redraw.
    pub fn begin_resize_frame(&self) -> Option<impl Drop + use<>> {
        if !self.state.sizing.get()
            || self.state.fullscreen.get()
            || self.state.changing_dpi.get()
            || self.state.resize_frame.replace(true)
        {
            return None;
        }
        // Own only thread-local state: dropping the guard never touches an HWND,
        // even if a nested callback removes the caption before this frame ends.
        struct ResizeFrame(Rc<CaptionState>);
        impl Drop for ResizeFrame {
            fn drop(&mut self) {
                self.0.resize_frame.set(false);
            }
        }
        Some(ResizeFrame(self.state.clone()))
    }

    /// Drive only the owned window's native lifecycle callback for verification;
    /// this does not perform an OS pointer gesture or enter its modal resize loop.
    #[cfg(any(test, feature = "render-verification"))]
    pub fn verification_size_move(&self, active: bool) {
        // SAFETY: retained same-thread HWND, scalar message, no borrowed pointers.
        unsafe {
            SendMessageW(
                self.handle,
                if active {
                    WM_ENTERSIZEMOVE
                } else {
                    WM_EXITSIZEMOVE
                },
                None,
                None,
            );
        }
    }

    /// Suppress this window's DWM animations for a synchronous fullscreen change,
    /// restoring the previous suppression state when the guard is dropped.
    pub fn suppress_transitions(&self) -> Option<impl Drop + '_> {
        struct RestoreTransitions<'a> {
            caption: &'a NativeCaption,
            previous: bool,
        }
        impl Drop for RestoreTransitions<'_> {
            fn drop(&mut self) {
                // SAFETY: the borrow retains the same-thread HWND owner; DWM copies
                // the scalar synchronously, including during unwind.
                unsafe {
                    let previous = i32::from(self.previous);
                    let _ = DwmSetWindowAttribute(
                        self.caption.handle,
                        DWMWA_TRANSITIONS_FORCEDISABLED,
                        (&previous as *const i32).cast(),
                        size_of::<i32>() as u32,
                    );
                }
                self.caption.transitions_suppressed.set(self.previous);
            }
        }
        // SAFETY: NativeCaption is thread-bound and retains its window. Winit's
        // same-thread fullscreen/maximize calls execute inline, within this guard.
        unsafe {
            let disabled = 1_i32;
            DwmSetWindowAttribute(
                self.handle,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&disabled as *const i32).cast(),
                size_of::<i32>() as u32,
            )
            .ok()?;
            Some(RestoreTransitions {
                caption: self,
                // This is a set-only DWM attribute. The caption is its sole writer;
                // preserve nested suppression without querying an unsupported value.
                previous: self.transitions_suppressed.replace(true),
            })
        }
    }

    pub fn new(window: Arc<Window>) -> Result<Self, Box<dyn std::error::Error>> {
        let initial_size = window.inner_size();
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            return Err(crate::NativeUiError::Message(
                towavue_core::localization::Text::NativeCaptionWindowsRequired,
            )
            .into());
        };
        let handle = HWND(handle.hwnd.get() as *mut _);
        // SAFETY: the retained winit window owns this handle. Neither API retains data.
        if unsafe { GetWindowThreadProcessId(handle, None) != GetCurrentThreadId() } {
            return Err(crate::NativeUiError::Message(
                towavue_core::localization::Text::NativeCaptionWindowThread,
            )
            .into());
        }
        let state = Rc::new(CaptionState {
            window: Arc::downgrade(&window),
            controls: buttons::State::default(),
            client_mouse: ClientMouse::default(),
            fullscreen: Cell::new(false),
            sizing: Cell::new(false),
            move_size_timer: Cell::new(false),
            move_redraw_deadline: Cell::new(None),
            move_redraw_requested: Cell::new(false),
            #[cfg(test)]
            move_size_redraws: Cell::new(0),
            changing_dpi: Cell::new(false),
            resize_frame: Cell::new(false),
            time_settings_changed: Cell::new(false),
            drag: Cell::new(None),
            top_resize_height: Cell::new(1.0),
            // SAFETY: live, same-thread window checked above; scalar query only.
            dpi: Cell::new(unsafe { GetDpiForWindow(handle) }),
            fullscreen_dpi_bounds: Cell::new(None),
            #[cfg(test)]
            resize_trace: Cell::new(None),
        });
        let callback_state = Rc::into_raw(state.clone());
        // SAFETY: the subclass owns one Rc reference, released on removal/destruction.
        // Rc and the !Send owner keep every access and removal on the window thread.
        if !unsafe {
            SetWindowSubclass(
                handle,
                Some(caption_proc),
                SUBCLASS_ID,
                callback_state as usize,
            )
        }
        .as_bool()
        {
            // SAFETY: failed registration did not take ownership of the raw Rc.
            unsafe {
                drop(Rc::from_raw(callback_state));
            }
            return Err(crate::NativeUiError::Message(
                towavue_core::localization::Text::NativeCaptionInstallFailed,
            )
            .into());
        }
        let caption = Self {
            window,
            handle,
            state,
            windowed_size: Cell::new(None),
            transitions_suppressed: Cell::new(false),
            windowed_placement: Cell::new(None),
        };
        // SAFETY: DWM copies this scalar attribute synchronously. Older systems may
        // reject dark mode; their native frame remains functional with its OS colors.
        unsafe {
            let dark = 1_i32;
            let _ = DwmSetWindowAttribute(
                handle,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark as *const i32).cast(),
                size_of::<i32>() as u32,
            );
            // Keep the frame background aligned with the black client.
            // egui paints the controls; older Windows can reject this attribute.
            let background = 0_u32;
            let _ = DwmSetWindowAttribute(
                handle,
                DWMWA_CAPTION_COLOR,
                (&background as *const u32).cast(),
                size_of::<u32>() as u32,
            );
        }
        caption.refresh_frame()?;
        caption.resize_client(initial_size)?;
        Ok(caption)
    }

    fn resize_client(&self, size: winit::dpi::PhysicalSize<u32>) -> windows::core::Result<()> {
        // Hidden cross-monitor moves may retain the previous DPI's client frame.
        self.refresh_frame()?;
        // SAFETY: retained same-thread window; stack outputs are not retained.
        // Preserve client dimensions without activation, movement or style estimates.
        unsafe {
            let mut outer = RECT::default();
            let mut client = RECT::default();
            GetWindowRect(self.handle, &mut outer)?;
            GetClientRect(self.handle, &mut client)?;
            SetWindowPos(
                self.handle,
                None,
                0,
                0,
                outer.right - outer.left + size.width as i32 - client.right,
                outer.bottom - outer.top + size.height as i32 - client.bottom,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }

    /// Physical client coordinates; no native handle or callback escapes the runtime.
    pub fn set_drag_region(&self, region: Option<egui::Rect>) {
        self.state.drag.set(region);
    }

    /// Bottom of the empty top gutter, in physical client coordinates. Only
    /// normal-window hit testing uses it; native controls keep priority.
    pub fn set_top_resize_height(&self, height: f32) {
        self.state.top_resize_height.set(if height.is_finite() {
            height.max(1.0)
        } else {
            1.0
        });
    }

    /// Change the custom frame and the window's borderless fullscreen state together.
    pub fn set_fullscreen(&self, fullscreen: bool) {
        if fullscreen == self.state.fullscreen.get() {
            return;
        }
        self.state.controls.clear(self.handle, &self.state);
        #[cfg(test)]
        let started = std::time::Instant::now();
        if fullscreen {
            self.windowed_placement.set(self.saved_placement());
            self.windowed_size.set(Some(
                self.window
                    .inner_size()
                    .to_logical(self.window.scale_factor()),
            ));
        }
        self.state.fullscreen.set(fullscreen);
        self.state.drag.set(None);
        // SAFETY: same-thread, retained window; DWM copies the stack margins.
        unsafe { extend_frame(self.handle, fullscreen) };
        #[cfg(test)]
        let margins_changed = started.elapsed();
        self.window.set_fullscreen(
            fullscreen
                .then(|| winit::window::Fullscreen::Borderless(self.window.current_monitor())),
        );
        #[cfg(test)]
        let placement_changed = started.elapsed();
        if !fullscreen && let Some(size) = self.windowed_size.take() {
            // SetWindowPlacement can cross DPI while restoring an already scaled
            // rectangle. Restore the saved logical client size once, after that call.
            let _ = self.resize_client(size.to_physical(self.window.scale_factor()));
        }
        #[cfg(test)]
        if std::env::var_os("TOWAVUE_CAPTION_VISIBLE_GEOMETRY").is_some() {
            eprintln!(
                "FULLSCREEN native stages: enabled={fullscreen} margins_ms={:.3} placement_ms={:.3} restore_client_ms={:.3}",
                margins_changed.as_secs_f64() * 1000.0,
                (placement_changed - margins_changed).as_secs_f64() * 1000.0,
                (started.elapsed() - placement_changed).as_secs_f64() * 1000.0
            );
        }
    }

    /// Reserved native caption area in physical client coordinates.
    pub fn controls_bounds(&self) -> egui::Rect {
        let bounds = caption_bounds(self.handle, &self.state);
        egui::Rect::from_min_max(
            egui::pos2(bounds.left as f32, bounds.top as f32),
            egui::pos2(bounds.right as f32, bounds.bottom as f32),
        )
    }

    /// A hidden windowed toolbar must not leave native buttons or a drag target
    /// over media. Keep resize hit testing and window placement unchanged.
    pub fn set_toolbar_visible(&self, visible: bool) {
        let was_hidden = self.state.controls.hidden.replace(!visible);
        if !visible && !was_hidden {
            self.state.drag.set(None);
            self.state.controls.clear(self.handle, &self.state);
        }
    }

    /// Publish the actual toolbar bounds; native hit testing and egui share them.
    pub fn set_controls_bounds(&self, bounds: egui::Rect) {
        self.state.controls.set_bounds(self.handle, bounds);
    }

    pub fn accessible_buttons(&self, language: Language) -> Vec<CaptionButton> {
        buttons::snapshot(self.handle, &self.state, language)
    }

    pub fn invoke(&self, action: CaptionAction) -> windows::core::Result<()> {
        buttons::invoke(self.handle, action)
    }

    /// Maximized windows extend above the monitor; keep UI below that invisible strip.
    pub fn top_inset(&self) -> f32 {
        // SAFETY: synchronous scalar queries on the retained UI-thread window.
        unsafe {
            if self.state.fullscreen.get() || !IsZoomed(self.handle).as_bool() {
                return 0.0;
            }
            let dpi = GetDpiForWindow(self.handle);
            (GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)) as f32
        }
    }

    fn refresh_frame(&self) -> windows::core::Result<()> {
        // SAFETY: no movement/activation; synchronous non-client recalculation uses
        // the already installed subclass and its stable, UI-thread-owned state.
        unsafe {
            extend_frame(self.handle, self.state.fullscreen.get());
            SetWindowPos(
                self.handle,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }
}

fn caption_bounds(handle: HWND, state: &CaptionState) -> RECT {
    let bounds = state.controls.bounds(handle);
    RECT {
        left: bounds.left().round() as i32,
        top: bounds.top().round() as i32,
        right: bounds.right().round() as i32,
        bottom: bounds.bottom().round() as i32,
    }
}

impl Drop for NativeCaption {
    fn drop(&mut self) {
        stop_move_size_timer(self.handle, &self.state);
        // SAFETY: !Send keeps teardown on the window thread; the retained Arc keeps
        // the HWND alive. Remove before dropping callback state; never destroy winit's HWND.
        if unsafe { RemoveWindowSubclass(self.handle, Some(caption_proc), SUBCLASS_ID) }.as_bool() {
            // SAFETY: successful removal releases the subclass's one strong reference.
            unsafe {
                drop(Rc::from_raw(Rc::as_ptr(&self.state)));
            }
        }
    }
}

fn stop_move_size_timer(handle: HWND, state: &CaptionState) {
    state.sizing.set(false);
    state.move_redraw_requested.set(false);
    if state.move_size_timer.replace(false) {
        // SAFETY: caption ownership restricts this call to the HWND's thread.
        // This ID belongs only to the caption; no callback pointer is installed.
        let _ = unsafe { KillTimer(Some(handle), MOVE_SIZE_TIMER_ID) };
    }
}

unsafe fn extend_frame(handle: HWND, fullscreen: bool) {
    // SAFETY: caller owns this UI-thread window; DWM retains no margins pointer.
    unsafe {
        let margins = MARGINS {
            cyTopHeight: if fullscreen {
                0
            } else {
                (32 * GetDpiForWindow(handle) / 96) as i32
            },
            ..Default::default()
        };
        let _ = DwmExtendFrameIntoClientArea(handle, &margins);
    }
}

// A restored window can retain the larger monitor's non-client margins even
// after its DPI has changed. Only shrink an oversized, symmetric frame. Never
// grow a native margin or disturb a special (e.g. snapped) asymmetric layout.
fn limit_restored_frame(outer: RECT, client: &mut RECT, border: i32) {
    let inset = client.left - outer.left;
    if border > 0
        && inset > border
        && outer.right - client.right == inset
        && outer.bottom - client.bottom == inset
        && client.right > client.left
        && client.bottom > client.top
    {
        client.left = outer.left + border;
        client.right = outer.right - border;
        client.bottom = outer.bottom - border;
    }
}

unsafe extern "system" fn caption_proc(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: registration owns one Rc on this thread. Retain another for the
    // whole callback: activation/capture/default processing can reenter winit
    // and remove the subclass. Only Cells span those calls; never mutable borrows.
    let callback_state = unsafe {
        Rc::increment_strong_count(data as *const CaptionState);
        Rc::from_raw(data as *const CaptionState)
    };
    let state = &*callback_state;
    if message == WM_CAPTURECHANGED && lparam.0 == handle.0 as isize {
        // A second button can make winit call SetCapture again with its window
        // state locked. We still own capture. Cancelling either gesture here
        // could request a redraw and deadlock on that same lock.
        // SAFETY: forward the original notification along the live subclass chain.
        return unsafe { DefSubclassProc(handle, message, wparam, lparam) };
    }
    if state.client_mouse.observe(message, lparam)
        && let Some(window) = state.window.upgrade()
    {
        window.request_redraw();
    }
    if let Some(result) = buttons::message(handle, state, message, wparam, lparam) {
        return result;
    }
    #[cfg(test)]
    if message == WM_SIZE
        && let Some(mut trace) = state.resize_trace.take()
    {
        trace.push((lparam.0 as u16 as u32, (lparam.0 >> 16) as u16 as u32));
        state.resize_trace.set(Some(trace));
    }
    // SAFETY: Windows supplies the documented message parameters for this live HWND.
    // Stack pointers are used only synchronously and are not retained by any callee.
    unsafe {
        if message == WM_NCDESTROY {
            stop_move_size_timer(handle, state);
            if RemoveWindowSubclass(handle, Some(caption_proc), SUBCLASS_ID).as_bool() {
                drop(Rc::from_raw(data as *const CaptionState));
            }
        } else if matches!(message, WM_TIMECHANGE | WM_SETTINGCHANGE) {
            state.time_settings_changed.set(true);
            // Settings messages need not identify a specific parameter and may
            // have a null lParam. Refresh conservatively without reading it.
            // Use winit's redraw bookkeeping, including notifications delivered
            // during painting. A weak reference avoids tying HWND lifetime to its
            // subclass registration. No state borrow survives a native callback.
            if let Some(window) = state.window.upgrade() {
                window.request_redraw();
            }
        } else if matches!(message, WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE | WM_CANCELMODE) {
            if message == WM_ENTERSIZEMOVE {
                state.sizing.set(true);
                if !state.move_size_timer.get() {
                    // DefWindowProc's move/size loop dispatches window messages,
                    // but not winit's normal AboutToWait playback deadlines.
                    // Request ordinary redraws only; never call application or
                    // graphics code reentrantly from this subclass timer.
                    state.move_size_timer.set(
                        SetTimer(Some(handle), MOVE_SIZE_TIMER_ID, MOVE_SIZE_FRAME_MS, None) != 0,
                    );
                }
            } else {
                stop_move_size_timer(handle, state);
            }
        } else if message == WM_TIMER && wparam.0 == MOVE_SIZE_TIMER_ID {
            // KillTimer does not remove already queued WM_TIMER messages. Ignore
            // stale messages after exit/cancellation instead of restarting paint.
            if state.sizing.get()
                && state.move_size_timer.get()
                && !state.fullscreen.get()
                && !state.changing_dpi.get()
                && state
                    .move_redraw_deadline
                    .get()
                    .is_some_and(|due| due <= std::time::Instant::now())
                && let Some(window) = state.window.upgrade()
            {
                state.move_redraw_deadline.set(None);
                state.move_redraw_requested.set(true);
                #[cfg(test)]
                state
                    .move_size_redraws
                    .set(state.move_size_redraws.get() + 1);
                window.request_redraw();
            }
            return LRESULT(0);
        } else if message == WM_WINDOWPOSCHANGING
            && state.fullscreen.get()
            && let Some(bounds) = state.fullscreen_dpi_bounds.get()
        {
            // winit may reuse the old fullscreen client size during WM_DPICHANGED.
            // Constrain that synchronous proposal before its monitor tracking runs.
            let position = &mut *(lparam.0 as *mut WINDOWPOS);
            position.x = bounds.left;
            position.y = bounds.top;
            position.cx = bounds.right - bounds.left;
            position.cy = bounds.bottom - bounds.top;
            position.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
            return DefSubclassProc(handle, message, wparam, lparam);
        } else if message == WM_DPICHANGED {
            // winit can dispatch application callbacks reentrantly. Keep the state
            // alive even if a callback removes the subclass before we restore it.
            Rc::increment_strong_count(data as *const CaptionState);
            let state = Rc::from_raw(data as *const CaptionState);
            let changing_dpi = state.changing_dpi.replace(true);
            let dpi = u32::from(wparam.0 as u16);
            let previous_dpi = state.dpi.replace(dpi);
            let fullscreen = state.fullscreen.get();
            let previous_bounds = state.fullscreen_dpi_bounds.get();
            if fullscreen {
                let suggested = &*(lparam.0 as *const RECT);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(
                    MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST),
                    &mut info,
                )
                .as_bool()
                {
                    state.fullscreen_dpi_bounds.set(Some(info.rcMonitor));
                }
            }
            let mut client = RECT::default();
            let size = (!fullscreen
                && !IsZoomed(handle).as_bool()
                && dpi != previous_dpi
                && GetClientRect(handle, &mut client).is_ok())
            .then(|| {
                winit::dpi::PhysicalSize::new(client.right as u32, client.bottom as u32)
                    .to_logical::<f64>(f64::from(previous_dpi) / 96.0)
                    .to_physical::<u32>(f64::from(dpi) / 96.0)
            });
            // Keep winit's DPI state/events and suggested position. Its style-based
            // resize adds standard-frame margins despite our WM_NCCALCSIZE override.
            let result = DefSubclassProc(handle, message, wparam, lparam);
            state.fullscreen_dpi_bounds.set(previous_bounds);
            if let Some(size) = size {
                let mut outer = RECT::default();
                if GetWindowRect(handle, &mut outer).is_ok()
                    && GetClientRect(handle, &mut client).is_ok()
                {
                    let _ = SetWindowPos(
                        handle,
                        None,
                        0,
                        0,
                        outer.right - outer.left + size.width as i32 - client.right,
                        outer.bottom - outer.top + size.height as i32 - client.bottom,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            extend_frame(handle, fullscreen);
            state.changing_dpi.set(changing_dpi);
            return result;
        } else if message == WM_ERASEBKGND {
            let mut client = RECT::default();
            if GetClientRect(handle, &mut client).is_ok() {
                FillRect(
                    HDC(wparam.0 as *mut _),
                    &client,
                    HBRUSH(GetStockObject(BLACK_BRUSH).0),
                );
            }
            return LRESULT(1);
        } else if !state.fullscreen.get() {
            if message == WM_NCCALCSIZE && wparam.0 != 0 {
                let outer = (*(lparam.0 as *const NCCALCSIZE_PARAMS)).rgrc[0];
                // Retain the native left/right/bottom frame calculation, including
                // invisible resize borders. Extending those into the client makes
                // the close button's invisible outer margin visible as a gap.
                // The original message pointer is borrowed only for this call.
                DefSubclassProc(handle, message, wparam, lparam);
                // Keep the hidden maximized strip in the existing UI safe-area contract.
                // Custom controls use the full visible toolbar below it.
                let client = &mut (*(lparam.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                client.top = outer.top;
                if !IsZoomed(handle).as_bool() && !IsIconic(handle).as_bool() {
                    let dpi = GetDpiForWindow(handle);
                    if dpi != 0 {
                        let border = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                        limit_restored_frame(outer, client, border);
                    }
                }
                return LRESULT(0);
            }
            if matches!(message, WM_ACTIVATE | WM_DWMCOMPOSITIONCHANGED) {
                extend_frame(handle, false);
            }
            if message == WM_NCHITTEST {
                let mut control_point = POINT {
                    x: i32::from(lparam.0 as i16),
                    y: i32::from((lparam.0 >> 16) as i16),
                };
                if ScreenToClient(handle, &mut control_point).as_bool()
                    && let Some(action) = buttons::hit(handle, state, control_point)
                {
                    return LRESULT(buttons::hit_code(action) as isize);
                }
                let hit = DefSubclassProc(handle, message, wparam, lparam);
                if !matches!(
                    hit.0 as u32,
                    HTCLIENT | HTCAPTION | HTMINBUTTON | HTMAXBUTTON | HTCLOSE
                ) {
                    return hit;
                }
                let mut point = POINT {
                    x: i32::from(lparam.0 as i16),
                    y: i32::from((lparam.0 >> 16) as i16),
                };
                if ScreenToClient(handle, &mut point).as_bool() {
                    if !IsZoomed(handle).as_bool() {
                        let dpi = GetDpiForWindow(handle);
                        let border = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                        let mut client = RECT::default();
                        if GetClientRect(handle, &mut client).is_ok()
                            && let Some(edge) =
                                top_resize_hit(point, client, border, state.top_resize_height.get())
                        {
                            return LRESULT(edge as isize);
                        }
                    }
                    if state.drag.get().is_some_and(|rect| {
                        rect.contains(egui::pos2(point.x as f32, point.y as f32))
                    }) {
                        return LRESULT(HTCAPTION as isize);
                    }
                }
                return LRESULT(HTCLIENT as isize);
            }
        }
        DefSubclassProc(handle, message, wparam, lparam)
    }
}

pub(crate) struct CaptionSurface {
    pub(crate) handle: HWND,
    _parent: Arc<Window>,
}

impl CaptionSurface {
    pub(crate) fn new(caption: &NativeCaption) -> windows::core::Result<Self> {
        Self::create(caption, true, false)
    }

    pub(crate) fn new_composition(
        caption: &NativeCaption,
        visible: bool,
    ) -> windows::core::Result<Self> {
        Self::create(caption, visible, true)
    }

    fn create(
        caption: &NativeCaption,
        visible: bool,
        composition: bool,
    ) -> windows::core::Result<Self> {
        // SAFETY: standard window class; no borrowed creation data. The child is
        // owned below and remains on the parent's thread for its entire lifetime.
        let handle = unsafe {
            CreateWindowExW(
                if composition {
                    WS_EX_NOREDIRECTIONBITMAP
                } else {
                    WINDOW_EX_STYLE::default()
                },
                w!("STATIC"),
                w!(""),
                WS_CHILD
                    | if visible {
                        WS_VISIBLE
                    } else {
                        WINDOW_STYLE::default()
                    },
                0,
                0,
                1,
                1,
                Some(caption.handle),
                None,
                None,
                None,
            )?
        };
        let surface = Self {
            handle,
            _parent: caption.window.clone(),
        };
        // SAFETY: callback retains no data and is removed by native child destruction.
        if !unsafe { SetWindowSubclass(handle, Some(surface_proc), SUBCLASS_ID, 0) }.as_bool() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(surface)
    }

    pub(crate) fn resize(&self, width: u32, height: u32) -> windows::core::Result<()> {
        // SAFETY: the retained child belongs to this UI thread.
        unsafe {
            SetWindowPos(
                self.handle,
                None,
                0,
                0,
                width as i32,
                height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }
}

fn top_resize_hit(point: POINT, rect: RECT, border: i32, height: f32) -> Option<u32> {
    // Only the top frame was extended into the client. The native procedure
    // already owns the other three edges; do not steal their inner UI pixels.
    // Stop before the first tab pixel. The UI supplies its actual gutter bottom.
    if point.y < rect.top || point.y as f32 >= rect.top as f32 + height {
        return None;
    }
    let left = point.x < rect.left + border;
    let right = point.x >= rect.right - border;
    match (left, right) {
        (true, _) => Some(HTTOPLEFT),
        (_, true) => Some(HTTOPRIGHT),
        _ => Some(HTTOP),
    }
}

impl Drop for CaptionSurface {
    fn drop(&mut self) {
        // SAFETY: the retained HWND is thread-bound; parent outlives its child. The renderer
        // detaches composition and drops its swap chain before this surface; no handle escapes.
        unsafe {
            let _ = DestroyWindow(self.handle);
        }
    }
}

unsafe extern "system" fn surface_proc(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if message == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    if message == WM_ERASEBKGND {
        return LRESULT(1);
    }
    if message == WM_PAINT {
        // SAFETY: the swap chain owns every child pixel; suppress STATIC's GDI
        // background paint without scheduling another application frame.
        unsafe {
            let _ = ValidateRect(Some(handle), None);
        }
        return LRESULT(0);
    }
    // SAFETY: forward the original native message; no pointers retained.
    unsafe { DefSubclassProc(handle, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{RDW_NOINTERNALPAINT, RDW_VALIDATE, RedrawWindow};
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::platform::windows::EventLoopBuilderExtWindows;

    #[test]
    fn restored_frame_only_caps_stale_symmetric_insets() {
        let outer = RECT {
            left: 232,
            top: 110,
            right: 1544,
            bottom: 937,
        };
        let inset = |n| RECT {
            left: outer.left + n,
            top: outer.top,
            right: outer.right - n,
            bottom: outer.bottom - n,
        };
        let mut stale = inset(11);
        limit_restored_frame(outer, &mut stale, 8);
        assert_eq!(stale, inset(8));
        for (mut client, border) in [
            (inset(8), 8),
            (inset(11), 11),
            (inset(8), 11),
            (inset(11), 0),
            (
                RECT {
                    left: 240,
                    ..inset(11)
                },
                8,
            ),
        ] {
            let original = client;
            limit_restored_frame(outer, &mut client, border);
            assert_eq!(client, original);
        }
    }

    #[test]
    fn native_resize_edges_scale_and_preserve_interior_input() {
        for scale in [1, 2, 3] {
            let rect = RECT {
                left: 0,
                top: 0,
                right: 960 * scale,
                bottom: 576 * scale,
            };
            for (x, y, hit) in [(1, 0, HTTOPLEFT), (959, 0, HTTOPRIGHT), (300, 0, HTTOP)] {
                assert_eq!(
                    top_resize_hit(
                        POINT {
                            x: x * scale,
                            y: y * scale
                        },
                        rect,
                        8 * scale,
                        1.0
                    ),
                    Some(hit)
                );
            }
            for (x, y) in [
                (300, -1),
                (1, 1),
                (959, 1),
                (300, 1),
                (20, 16),
                (100, 16),
                (300, 16),
                (500, 300),
                (1, 575),
                (959, 575),
                (1, 200),
                (959, 200),
                (300, 575),
            ] {
                assert_eq!(
                    top_resize_hit(
                        POINT {
                            x: x * scale,
                            y: y * scale
                        },
                        rect,
                        8 * scale,
                        1.0
                    ),
                    None
                );
            }
            assert_eq!(
                top_resize_hit(
                    POINT {
                        x: 300 * scale,
                        y: 1
                    },
                    rect,
                    8 * scale,
                    1.0
                ),
                None,
                "the second physical row remains interactive at every density"
            );
            for height in [4.0_f32, 4.75, 7.0] {
                for y in -1..=height.ceil() as i32 {
                    for (x, edge) in [
                        (1, HTTOPLEFT),
                        (959 * scale, HTTOPRIGHT),
                        (300 * scale, HTTOP),
                    ] {
                        assert_eq!(
                            top_resize_hit(POINT { x, y }, rect, 8 * scale, height),
                            (y >= 0 && (y as f32) < height).then_some(edge),
                            "expanded gutter height={height}, x={x}, y={y}"
                        );
                    }
                }
            }
        }
    }

    fn verify_top_gutter_hits(caption: &NativeCaption) {
        let hit = |x: i32, y: i32| {
            // SAFETY: the test owns this same-thread HWND. Only a scalar hit
            // query is delivered; no drag, click or native size loop is started.
            unsafe {
                let mut point = POINT { x, y };
                assert!(ClientToScreen(caption.handle, &mut point).as_bool());
                let packed = (point.x as u32 & 0xffff) | ((point.y as u32 & 0xffff) << 16);
                SendMessageW(
                    caption.handle,
                    WM_NCHITTEST,
                    None,
                    Some(LPARAM(packed as isize)),
                )
                .0
            }
        };
        let buttons = caption.accessible_buttons(Language::English);
        let bounds = caption.controls_bounds();
        let original_hits: Vec<_> = buttons
            .iter()
            .map(|button| {
                let center = button.bounds.center();
                hit(center.x as i32, center.y as i32)
            })
            .collect();
        assert_eq!(hit(100, 0), HTTOP as isize);
        assert_eq!(hit(100, 1), HTCLIENT as isize);
        for density in [1.0, 1.25, 2.0, 3.0] {
            let bottom = 1.0_f32 + 3.0 * density;
            caption.set_top_resize_height(bottom);
            for y in 0..bottom.ceil() as i32 {
                assert_eq!(
                    hit(100, y),
                    HTTOP as isize,
                    "gutter density={density}, y={y}"
                );
            }
            for y in [bottom.ceil() as i32, 16, 32, 100] {
                assert_eq!(
                    hit(100, y),
                    HTCLIENT as isize,
                    "tab/client density={density}, y={y}"
                );
            }
            let current = caption.accessible_buttons(Language::English);
            assert_eq!(caption.controls_bounds(), bounds);
            for ((before, after), expected) in buttons.iter().zip(current).zip(&original_hits) {
                assert_eq!(after.bounds, before.bounds);
                assert_eq!(after.action, before.action);
                assert_eq!(after.enabled, before.enabled);
                let center = after.bounds.center();
                assert_eq!(hit(center.x as i32, center.y as i32), *expected);
            }
        }
        caption.set_top_resize_height(1.0);
        assert_eq!(hit(100, 1), HTCLIENT as isize);
    }

    fn verify_move_size_timer(caption: &NativeCaption) {
        use std::time::{Duration, Instant};

        let dispatch_tick = || {
            // SAFETY: this same-thread hidden window owns both the subclass and
            // timer ID. Only scalar parameters are sent; no desktop input occurs.
            unsafe {
                SendMessageW(
                    caption.handle,
                    WM_TIMER,
                    Some(WPARAM(MOVE_SIZE_TIMER_ID)),
                    None,
                );
            }
        };
        let requests = || caption.state.move_size_redraws.get();
        assert!(!caption.state.move_size_timer.get());
        dispatch_tick();
        assert_eq!(
            requests(),
            0,
            "inactive timer messages cannot wake rendering"
        );
        for end in [WM_EXITSIZEMOVE, WM_CANCELMODE] {
            caption.verification_size_move(true);
            assert!(caption.state.move_size_timer.get(), "real timer creation");
            let before = requests();
            caption.set_move_redraw_deadline(None);
            assert!(!caption.move_redraw_due());
            dispatch_tick();
            assert_eq!(requests(), before, "static dragging must not repaint");
            caption.set_move_redraw_deadline(Some(Instant::now() + Duration::from_secs(60)));
            dispatch_tick();
            assert_eq!(requests(), before, "future UI deadlines must wait");
            assert!(!caption.move_redraw_due());
            caption.set_move_redraw_deadline(Some(Instant::now()));
            let start = Instant::now();
            while requests() < before + 3 && start.elapsed() < Duration::from_secs(1) {
                // Pump real HWND timer messages without running winit's outer
                // AboutToWait callback, as in the native move/size loop. This
                // verifies wake requests, not visible painting or physical input.
                let mut message = MSG::default();
                unsafe {
                    if PeekMessageW(
                        &mut message,
                        Some(caption.handle),
                        WM_TIMER,
                        WM_TIMER,
                        PM_REMOVE,
                    )
                    .as_bool()
                    {
                        assert_eq!(message.wParam.0, MOVE_SIZE_TIMER_ID);
                        DispatchMessageW(&message);
                        let sent = requests();
                        assert!(caption.move_redraw_due(), "unpainted timer wake stays due");
                        dispatch_tick();
                        assert_eq!(requests(), sent, "one scheduled frame cannot flood paints");
                        caption.set_move_redraw_deadline(Some(Instant::now()));
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(
                requests() >= before + 3,
                "timer wakes while dimensions are unchanged"
            );
            for fullscreen in [true, false] {
                caption.state.fullscreen.set(fullscreen);
                caption.state.changing_dpi.set(!fullscreen);
                let before = requests();
                dispatch_tick();
                assert_eq!(requests(), before, "suppress fullscreen/DPI transitions");
            }
            caption.state.changing_dpi.set(false);
            let before = requests();
            dispatch_tick();
            assert_eq!(requests(), before + 1, "wake resumes after suppression");
            // SAFETY: owned HWND and a pointer-free lifecycle notification.
            unsafe { SendMessageW(caption.handle, end, None, None) };
            assert!(!caption.state.move_size_timer.get());
            assert!(!caption.move_redraw_due(), "ended move cannot wake frames");
            let before = requests();
            dispatch_tick();
            assert_eq!(
                requests(),
                before,
                "discard a queued tick after cancellation/exit"
            );
        }
    }

    fn verify_client_capture(caption: &NativeCaption) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture};
        use winit::event::MouseButton;

        // A reentrant lock would also block the event loop's own deadline.
        // Bound this synchronous probe in the isolated test child.
        let (finished, wait) = std::sync::mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                wait.recv_timeout(std::time::Duration::from_secs(5))
            {
                eprintln!("Timed out during mouse capture in the caption test child");
                std::process::exit(1);
            }
        });
        let handle = caption.handle;
        let send = |message, buttons, point| {
            // SAFETY: synchronous client messages to our own hidden window only.
            unsafe { SendMessageW(handle, message, Some(WPARAM(buttons)), Some(LPARAM(point))) };
        };
        send(WM_MBUTTONDOWN, 16, 0);
        send(WM_MBUTTONUP, 0, 0x0002_fffe);
        assert_eq!(
            caption.take_client_release(MouseButton::Middle),
            Some((egui::PointerButton::Middle, (-2, 2)))
        );
        assert!(!caption.take_cancelled_middle_press());
        send(WM_MBUTTONDOWN, 16, 0);
        send(WM_CANCELMODE, 0, 0);
        assert!(caption.take_cancelled_middle_press());
        send(WM_MBUTTONUP, 0, 0);
        send(WM_LBUTTONDOWN, 1, 0);
        send(WM_RBUTTONDOWN, 3, 0);
        // Also cover systems that omit the redundant SetCapture notification.
        send(WM_CAPTURECHANGED, 0, handle.0 as isize);
        send(WM_RBUTTONUP, 1, 0x0010_0008);
        // SAFETY: query only this thread's capture.
        assert_eq!(unsafe { GetCapture() }, handle);
        send(WM_LBUTTONUP, 0, 0x0020_0018);
        assert!(!caption.take_cancelled_press());
        assert!(!caption.take_cancelled_secondary_press());
        assert_eq!(
            caption.take_client_release(MouseButton::Right),
            Some((egui::PointerButton::Secondary, (8, 16)))
        );
        assert_eq!(
            caption.take_client_release(MouseButton::Left),
            Some((egui::PointerButton::Primary, (24, 32)))
        );

        send(WM_LBUTTONDOWN, 1, 0);
        // SAFETY: simulate genuine capture loss on this thread's test window.
        unsafe {
            assert_eq!(GetCapture(), handle);
            ReleaseCapture().expect("release test capture");
        }
        assert!(caption.take_cancelled_press());
        send(WM_LBUTTONUP, 0, 0);
        assert_eq!(caption.take_client_release(MouseButton::Left), None);
        finished.send(()).expect("notify capture watchdog");
        watchdog.join().expect("join capture watchdog");
    }

    #[test]
    fn native_caption_owns_subclass_and_preserves_winit_close_delivery() {
        use std::os::windows::process::CommandExt;

        // winit permits only one event loop per process, including across test threads.
        if std::env::var_os("TOWAVUE_CAPTION_TEST_CHILD").is_none() {
            let output = std::process::Command::new(
                std::env::current_exe().expect("test executable"),
            )
            .args([
                "--exact",
                "caption::tests::native_caption_owns_subclass_and_preserves_winit_close_delivery",
                "--nocapture",
            ])
            .creation_flags(0x0800_0000)
            .env("TOWAVUE_CAPTION_TEST_CHILD", "1")
            .output()
            .expect("isolated caption test");
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            return;
        }
        #[derive(Default)]
        struct Trial {
            window: Option<Arc<Window>>,
            caption: Option<NativeCaption>,
            close_received: bool,
            deadline: Option<std::time::Instant>,
        }
        impl ApplicationHandler for Trial {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                self.deadline = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
                let window = Arc::new(
                    event_loop
                        .create_window(
                            Window::default_attributes()
                                .with_visible(false)
                                .with_inner_size(winit::dpi::PhysicalSize::new(960, 576)),
                        )
                        .expect("hidden caption test window"),
                );
                let caption = NativeCaption::new(window.clone()).expect("native frame");
                let handle = caption.handle;
                let before = window.inner_position().expect("client");
                let size = window.inner_size();
                let delta = POINT { x: 24, y: 12 };
                caption.move_to_pointer(
                    egui::vec2(0.5, 0.5),
                    POINT {
                        x: before.x + (size.width / 2) as i32 + delta.x,
                        y: before.y + (size.height / 2) as i32 + delta.y,
                    },
                );
                let after = window.inner_position().expect("moved client");
                assert_eq!((after.x - before.x, after.y - before.y), (delta.x, delta.y));
                assert_eq!(size, window.inner_size());
                verify_client_capture(&caption);
                verify_move_size_timer(&caption);
                verify_top_gutter_hits(&caption);
                assert!(!caption.take_time_settings_changed());
                let visible_time_trial =
                    std::env::var_os("TOWAVUE_TIME_SETTINGS_VISIBLE").is_some();
                // SAFETY: optionally show only the owned test window without activation.
                if visible_time_trial {
                    let _ = unsafe { ShowWindow(handle, SW_SHOWNOACTIVATE) };
                }
                for message in [WM_TIMECHANGE, WM_SETTINGCHANGE] {
                    // SAFETY: owned HWND; clear paint then deliver only a
                    // synthetic notification, without changing any system setting.
                    unsafe {
                        let _ = RedrawWindow(
                            Some(handle),
                            None,
                            None,
                            RDW_VALIDATE | RDW_NOINTERNALPAINT,
                        );
                        let mut paint = MSG::default();
                        assert!(
                            !PeekMessageW(
                                &mut paint,
                                Some(handle),
                                WM_PAINT,
                                WM_PAINT,
                                PM_NOREMOVE
                            )
                            .as_bool(),
                            "no pre-existing paint"
                        );
                        for _ in 0..3 {
                            SendMessageW(handle, message, None, None);
                        }
                        if visible_time_trial {
                            assert!(
                                PeekMessageW(
                                    &mut paint,
                                    Some(handle),
                                    WM_PAINT,
                                    WM_PAINT,
                                    PM_NOREMOVE
                                )
                                .as_bool(),
                                "wake idle paint even without an invalid pixel region"
                            );
                        }
                    }
                    assert!(caption.take_time_settings_changed());
                    assert!(
                        !caption.take_time_settings_changed(),
                        "coalesced notification"
                    );
                }
                if visible_time_trial {
                    // SAFETY: restore the original hidden test state before geometry checks.
                    let _ = unsafe { ShowWindow(handle, SW_HIDE) };
                }
                assert!(caption.begin_resize_frame().is_none());
                for end_message in [WM_EXITSIZEMOVE, WM_CANCELMODE] {
                    caption.verification_size_move(true);
                    let frame = caption.begin_resize_frame().expect("interactive frame");
                    assert!(caption.begin_resize_frame().is_none(), "no recursive draw");
                    drop(frame);
                    assert!(
                        caption.begin_resize_frame().is_some(),
                        "guard releases draw"
                    );
                    caption.state.fullscreen.set(true);
                    assert!(
                        caption.begin_resize_frame().is_none(),
                        "coalesce fullscreen"
                    );
                    caption.state.fullscreen.set(false);
                    caption.state.changing_dpi.set(true);
                    assert!(
                        caption.begin_resize_frame().is_none(),
                        "coalesce DPI changes"
                    );
                    caption.state.changing_dpi.set(false);
                    assert!(
                        caption.begin_resize_frame().is_some(),
                        "suppression releases draw"
                    );
                    // SAFETY: this test owns the same-thread hidden window; these
                    // lifecycle messages contain no pointers or global input.
                    unsafe { SendMessageW(handle, end_message, None, None) };
                    assert!(caption.begin_resize_frame().is_none(), "native loop ended");
                }
                let transitions_disabled = || i32::from(caption.transitions_suppressed.get());
                let previous = transitions_disabled();
                {
                    let _outer = caption
                        .suppress_transitions()
                        .expect("suppress transitions");
                    assert_eq!(transitions_disabled(), 1);
                    {
                        let _inner = caption.suppress_transitions().expect("nested suppression");
                        assert_eq!(transitions_disabled(), 1);
                    }
                    assert_eq!(
                        transitions_disabled(),
                        1,
                        "preserve an existing suppression"
                    );
                }
                assert_eq!(transitions_disabled(), previous);
                let dpi = unsafe { GetDpiForWindow(handle) } as f32 / 96.0;
                let bounds = caption.controls_bounds();
                assert!((bounds.width() - 108.0 * dpi).abs() < 1.0);
                assert!((bounds.height() - (32.0 * dpi - 1.0)).abs() < 1.0);
                let surface = CaptionSurface::new(&caption).expect("input-transparent child");
                surface.resize(960, 576).expect("full client surface");
                // There is no DWM button cutout, including the last toolbar pixel.
                let mut child = RECT::default();
                unsafe { GetClientRect(surface.handle, &mut child) }.expect("child client");
                assert_eq!((child.right, child.bottom), (960, 576));
                buttons::tests::verify_native_controls(&caption);
                caption.set_drag_region(Some(egui::Rect::from_min_max(
                    egui::pos2(250.0, 8.0),
                    egui::pos2(700.0, 32.0),
                )));
                // SAFETY: retained hidden test window on this thread; scalar messages,
                // stack outputs and no user input, global hook or foreign window access.
                unsafe {
                    let mut client = RECT::default();
                    GetClientRect(handle, &mut client).expect("client");
                    assert_eq!((client.right, client.bottom), (960, 576));
                    assert_eq!(
                        SendMessageW(surface.handle, WM_NCHITTEST, None, None).0,
                        HTTRANSPARENT as isize
                    );
                    assert_eq!(SendMessageW(surface.handle, WM_ERASEBKGND, None, None).0, 1);
                    assert_eq!(SendMessageW(surface.handle, WM_PAINT, None, None).0, 0);
                    let mut origin = POINT::default();
                    assert!(ClientToScreen(handle, &mut origin).as_bool());
                    for (x, y, expected) in [
                        (300, 0, HTTOP),
                        (300, 1, HTCLIENT),
                        (300, 7, HTCLIENT),
                        (300, 16, HTCAPTION),
                        (100, 16, HTCLIENT),
                        (-1, 100, HTLEFT),
                        (960, 100, HTRIGHT),
                        (300, 576, HTBOTTOM),
                        (1, 100, HTCLIENT),
                        (959, 100, HTCLIENT),
                        (300, 575, HTCLIENT),
                    ] {
                        let packed = u32::from((origin.x + x) as u16)
                            | (u32::from((origin.y + y) as u16) << 16);
                        let point = LPARAM(packed as isize);
                        assert_eq!(
                            SendMessageW(handle, WM_NCHITTEST, None, Some(point)).0,
                            expected as isize
                        );
                    }
                    let monitors: Vec<_> = window.available_monitors().collect();
                    assert!(!monitors.is_empty());
                    if !monitors
                        .iter()
                        .any(|monitor| monitor.scale_factor() != window.scale_factor())
                    {
                        eprintln!(
                            "SKIP fullscreen mixed-DPI movement: no differently scaled monitor"
                        );
                    }
                    caption.state.fullscreen.set(true);
                    let bounds = RECT {
                        left: -400,
                        top: 10,
                        right: 400,
                        bottom: 610,
                    };
                    caption.state.fullscreen_dpi_bounds.set(Some(bounds));
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                    let mut proposal = WINDOWPOS {
                        x: 5,
                        y: 7,
                        cx: 123,
                        cy: 234,
                        flags,
                        ..Default::default()
                    };
                    SendMessageW(
                        handle,
                        WM_WINDOWPOSCHANGING,
                        None,
                        Some(LPARAM((&mut proposal as *mut WINDOWPOS) as isize)),
                    );
                    assert_eq!(
                        (proposal.x, proposal.y, proposal.cx, proposal.cy),
                        (-400, 10, 800, 600)
                    );
                    assert_eq!(proposal.flags, SWP_NOZORDER | SWP_NOACTIVATE);
                    caption.state.fullscreen_dpi_bounds.set(None);
                    proposal = WINDOWPOS {
                        x: 5,
                        y: 7,
                        cx: 123,
                        cy: 234,
                        flags,
                        ..Default::default()
                    };
                    SendMessageW(
                        handle,
                        WM_WINDOWPOSCHANGING,
                        None,
                        Some(LPARAM((&mut proposal as *mut WINDOWPOS) as isize)),
                    );
                    assert_eq!(
                        (proposal.x, proposal.y, proposal.cx, proposal.cy),
                        (5, 7, 123, 234)
                    );
                    assert_eq!(proposal.flags, flags);
                    caption.state.fullscreen.set(false);
                    let entry_monitor = monitors
                        .iter()
                        .max_by(|left, right| left.scale_factor().total_cmp(&right.scale_factor()))
                        .expect("entry monitor");
                    window.set_outer_position(entry_monitor.position());
                    let windowed_size =
                        window.inner_size().to_logical::<f64>(window.scale_factor());
                    caption.set_fullscreen(true);
                    for monitor in monitors.iter().cycle().take(monitors.len() * 2) {
                        let position = monitor.position();
                        let size = monitor.size();
                        // Exercise native moves across real monitors without user input.
                        // The visible OS-shortcut trial separately covers old client sizing.
                        SetWindowPos(
                            handle,
                            None,
                            position.x,
                            position.y,
                            size.width as i32,
                            size.height as i32,
                            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                        )
                        .expect("native fullscreen monitor move");
                        assert_eq!(
                            window.outer_position().expect("position"),
                            monitor.position()
                        );
                        assert_eq!(
                            window.inner_size(),
                            monitor.size(),
                            "fullscreen monitor bounds"
                        );
                        let native_dpi = GetDpiForWindow(handle);
                        assert_eq!(f64::from(native_dpi) / 96.0, monitor.scale_factor());
                        if !IsWindowVisible(handle).as_bool()
                            && window.scale_factor() != monitor.scale_factor()
                        {
                            // Hidden cross-monitor moves can change the native DPI without
                            // delivering WM_DPICHANGED. Exercise the real subclass/winit
                            // notification path explicitly; visible trials still require
                            // automatic OS delivery and must not use this fallback.
                            eprintln!(
                                "CONTROLLED hidden fullscreen DPI notification: {native_dpi}"
                            );
                            let mut suggested = RECT {
                                left: position.x,
                                top: position.y,
                                right: position.x + size.width as i32,
                                bottom: position.y + size.height as i32,
                            };
                            SendMessageW(
                                handle,
                                WM_DPICHANGED,
                                Some(WPARAM((native_dpi | (native_dpi << 16)) as usize)),
                                Some(LPARAM((&mut suggested as *mut RECT) as isize)),
                            );
                        }
                        assert_eq!(
                            window.outer_position().expect("DPI position"),
                            monitor.position()
                        );
                        assert_eq!(window.inner_size(), monitor.size(), "DPI fullscreen bounds");
                        assert_eq!(window.scale_factor(), monitor.scale_factor());
                        assert!(caption.state.fullscreen_dpi_bounds.get().is_none());
                        eprintln!(
                            "PASS fullscreen monitor: position={:?} size={:?} scale={}",
                            monitor.position(),
                            monitor.size(),
                            monitor.scale_factor()
                        );
                    }
                    caption.set_fullscreen(false);
                    assert_eq!(
                        window.inner_size(),
                        windowed_size.to_physical::<u32>(window.scale_factor()),
                        "fullscreen exit restores logical client size"
                    );
                    assert!(window.fullscreen().is_none());
                    assert!(caption.windowed_size.get().is_none());
                    if std::env::var_os("TOWAVUE_CAPTION_VISIBLE_GEOMETRY").is_some() {
                        for monitor in &monitors {
                            let _ = ShowWindow(handle, SW_SHOWNORMAL);
                            let position = monitor.position();
                            window.set_outer_position(winit::dpi::PhysicalPosition::new(
                                position.x + 20,
                                position.y + 20,
                            ));
                            caption
                                .resize_client(
                                    winit::dpi::LogicalSize::new(960.0, 576.0)
                                        .to_physical(window.scale_factor()),
                                )
                                .expect("visible trial size");
                            for maximized in [false, true, false] {
                                let _ = ShowWindow(
                                    handle,
                                    if maximized {
                                        SW_SHOWMAXIMIZED
                                    } else {
                                        SW_SHOWNORMAL
                                    },
                                );
                                let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                                let mut visible = RECT::default();
                                DwmGetWindowAttribute(
                                    handle,
                                    windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS,
                                    (&mut visible as *mut RECT).cast(),
                                    size_of::<RECT>() as u32,
                                )
                                .expect("visible frame");
                                let mut origin = POINT::default();
                                assert!(ClientToScreen(handle, &mut origin).as_bool());
                                eprintln!(
                                    "  visible frame in client: ({}, {})..({}, {})",
                                    visible.left - origin.x,
                                    visible.top - origin.y,
                                    visible.right - origin.x,
                                    visible.bottom - origin.y
                                );
                                let buttons = caption.accessible_buttons(Language::English);
                                assert_eq!(buttons.len(), 3);
                                let japanese = caption.accessible_buttons(Language::Japanese);
                                assert_eq!(japanese.len(), buttons.len());
                                for ((english, japanese), expected) in
                                    buttons.iter().zip(&japanese).zip([
                                        "ウィンドウを最小化",
                                        if maximized {
                                            "ウィンドウを元のサイズに戻す"
                                        } else {
                                            "ウィンドウを最大化"
                                        },
                                        "ウィンドウを閉じる",
                                    ])
                                {
                                    assert_eq!(japanese.label, expected);
                                    assert_eq!(japanese.action, english.action);
                                    assert_eq!(japanese.bounds, english.bounds);
                                    assert_eq!(japanese.enabled, english.enabled);
                                }
                                let reserved = caption.controls_bounds();
                                assert_eq!(reserved.left(), buttons[0].bounds.left());
                                let size = window.inner_size();
                                surface
                                    .resize(size.width, size.height)
                                    .expect("updated full client surface");
                                let mut child = RECT::default();
                                GetClientRect(surface.handle, &mut child)
                                    .expect("full client surface");
                                assert_eq!(
                                    (child.right, child.bottom),
                                    (size.width as i32, size.height as i32)
                                );
                                eprintln!(
                                    "CAPTION geometry: maximized={maximized} density={} inset={} reserved={:?}",
                                    window.scale_factor(),
                                    caption.top_inset(),
                                    caption.controls_bounds()
                                );
                                let scale = window.scale_factor() as f32;
                                let top = caption.top_inset();
                                let drag = egui::Rect::from_min_max(
                                    egui::pos2(250.0 * scale, top),
                                    egui::pos2(700.0 * scale, top + 32.0 * scale),
                                );
                                caption.set_drag_region(Some(drag));
                                // Query only our owned HWND; no pointer input is injected.
                                let hit = |x: i32, y: i32| {
                                    let packed = u32::from((origin.x + x) as u16)
                                        | (u32::from((origin.y + y) as u16) << 16);
                                    SendMessageW(
                                        handle,
                                        WM_NCHITTEST,
                                        None,
                                        Some(LPARAM(packed as isize)),
                                    )
                                    .0
                                };
                                if maximized {
                                    let mut old_row = drag;
                                    old_row.min.y += 1.0 + 3.0 * scale;
                                    caption.set_drag_region(Some(old_row));
                                    assert_eq!(
                                        hit((300.0 * scale) as i32, top as i32),
                                        HTCLIENT as isize,
                                        "the previous tab-row-only region left the visible top undraggable"
                                    );
                                    caption.set_drag_region(Some(drag));
                                }
                                for y in top as i32..=top as i32 + (3.0 * scale) as i32 {
                                    assert_eq!(
                                        hit((300.0 * scale) as i32, y),
                                        if !maximized && y == 0 {
                                            HTTOP
                                        } else {
                                            HTCAPTION
                                        } as isize,
                                        "top-edge hit: maximized={maximized}, scale={scale}, y={y}"
                                    );
                                    if maximized || y > 0 {
                                        assert_eq!(
                                            hit((100.0 * scale) as i32, y),
                                            HTCLIENT as isize,
                                            "the top strip must not steal adjacent tab/control input"
                                        );
                                    }
                                }
                                if maximized {
                                    caption.set_drag_region(None);
                                    assert_eq!(
                                        hit((300.0 * scale) as i32, top as i32),
                                        HTCLIENT as isize,
                                        "disabled caption dragging must remain disabled at the top"
                                    );
                                    caption.set_drag_region(Some(drag));
                                }
                                for button in buttons {
                                    eprintln!("  {:?}: {:?}", button.action, button.bounds);
                                    assert!(
                                        caption.controls_bounds().contains_rect(
                                            button.bounds.intersect(egui::Rect::from_min_size(
                                                egui::Pos2::ZERO,
                                                egui::vec2(size.width as f32, size.height as f32)
                                            ))
                                        ),
                                        "the full client surface includes every custom control"
                                    );
                                    let center = button.bounds.center();
                                    assert!(center.x < child.right as f32);
                                    assert!(button.bounds.bottom() <= child.bottom as f32);
                                    let packed = u32::from((origin.x + center.x as i32) as u16)
                                        | (u32::from((origin.y + center.y as i32) as u16) << 16);
                                    let expected = match button.action {
                                        CaptionAction::Minimize => HTMINBUTTON,
                                        CaptionAction::ToggleMaximize => HTMAXBUTTON,
                                        CaptionAction::Close => HTCLOSE,
                                    };
                                    assert_eq!(
                                        SendMessageW(
                                            handle,
                                            WM_NCHITTEST,
                                            None,
                                            Some(LPARAM(packed as isize))
                                        )
                                        .0,
                                        expected as isize
                                    );
                                }
                                let windowed_size = window.inner_size();
                                let windowed_position = window.outer_position().expect("position");
                                // Capture every synchronous client size, not just the
                                // final bounds: explicit restore exposed a small window.
                                if maximized {
                                    caption.state.resize_trace.set(Some(Vec::new()));
                                    window.set_maximized(false);
                                    let old_path =
                                        caption.state.resize_trace.take().expect("restore trace");
                                    assert!(
                                        old_path.iter().any(|&(width, height)| {
                                            width < windowed_size.width * 9 / 10
                                                || height < windowed_size.height * 9 / 10
                                        }),
                                        "the old restore path must exercise the size oracle: {old_path:?}"
                                    );
                                    window.set_maximized(true);
                                }
                                caption.state.resize_trace.set(Some(Vec::new()));
                                {
                                    let started = std::time::Instant::now();
                                    let transition = caption
                                        .suppress_transitions()
                                        .expect("fullscreen entry suppression");
                                    let suppressed = started.elapsed();
                                    caption.set_fullscreen(true);
                                    let changed = started.elapsed();
                                    assert_eq!(transitions_disabled(), 1);
                                    assert_eq!(window.inner_size(), monitor.size());
                                    assert_eq!(
                                        window.outer_position().expect("position"),
                                        monitor.position()
                                    );
                                    drop(transition);
                                    eprintln!(
                                        "FULLSCREEN native entry: maximized={maximized} scale={scale} suppress_ms={:.3} change_ms={:.3} total_ms={:.3}",
                                        suppressed.as_secs_f64() * 1000.0,
                                        (changed - suppressed).as_secs_f64() * 1000.0,
                                        started.elapsed().as_secs_f64() * 1000.0
                                    );
                                }
                                assert_eq!(transitions_disabled(), previous);
                                {
                                    let started = std::time::Instant::now();
                                    let transition = caption
                                        .suppress_transitions()
                                        .expect("fullscreen exit suppression");
                                    let suppressed = started.elapsed();
                                    caption.set_fullscreen(false);
                                    let changed = started.elapsed();
                                    assert_eq!(transitions_disabled(), 1);
                                    drop(transition);
                                    eprintln!(
                                        "FULLSCREEN native exit: maximized={maximized} scale={scale} suppress_ms={:.3} change_ms={:.3} total_ms={:.3}",
                                        suppressed.as_secs_f64() * 1000.0,
                                        (changed - suppressed).as_secs_f64() * 1000.0,
                                        started.elapsed().as_secs_f64() * 1000.0
                                    );
                                }
                                assert_eq!(transitions_disabled(), previous);
                                let sizes =
                                    caption.state.resize_trace.take().expect("fullscreen trace");
                                assert!(
                                    !sizes.is_empty(),
                                    "fullscreen must generate size messages"
                                );
                                if maximized {
                                    assert!(
                                        sizes.iter().all(|&(width, height)| {
                                            width >= windowed_size.width * 9 / 10
                                                && height >= windowed_size.height * 9 / 10
                                        }),
                                        "fullscreen must not expose restored bounds: {sizes:?}"
                                    );
                                }
                                assert_eq!(window.is_maximized(), maximized);
                                assert_eq!(window.inner_size(), windowed_size);
                                assert_eq!(
                                    window.outer_position().expect("position"),
                                    windowed_position
                                );
                                eprintln!(
                                    "PASS fullscreen transition: maximized={maximized} scale={scale} sizes={sizes:?}"
                                );
                            }
                            for show in [SW_HIDE, SW_SHOWMINNOACTIVE] {
                                let _ = ShowWindow(handle, show);
                                assert!(
                                    !IsWindowVisible(handle).as_bool()
                                        || IsIconic(handle).as_bool()
                                );
                                let mut client = RECT::default();
                                GetClientRect(handle, &mut client).expect("hidden client");
                                let dpi = GetDpiForWindow(handle) as i32;
                                let bounds = caption.controls_bounds();
                                // A minimized client can be narrower than the controls.
                                let width =
                                    (108.0 * dpi as f32 / 96.0).min(client.right.max(0) as f32);
                                assert!(
                                    (bounds.width() - width).abs() < 1.0,
                                    "hidden/minimized bounds {bounds:?}, client {client:?}, dpi {dpi}"
                                );
                                assert!((bounds.right() - client.right as f32).abs() < 1.0);
                                let _ = ShowWindow(handle, SW_SHOWNORMAL);
                            }
                        }
                        let _ = ShowWindow(handle, SW_HIDE);
                    }
                    let state = caption.state.clone();
                    assert_eq!(Rc::strong_count(&state), 3);
                    drop(surface);
                    assert_eq!(Rc::strong_count(&state), 3);
                    caption.verification_size_move(true);
                    assert!(state.move_size_timer.get());
                    drop(caption);
                    assert!(!state.move_size_timer.get(), "teardown retires the timer");
                    assert!(!state.sizing.get());
                    assert_eq!(Rc::strong_count(&state), 1);
                }
                // Reinstall for the real close-delivery check, with the same live HWND.
                self.caption = Some(NativeCaption::new(window.clone()).expect("reinstall frame"));
                self.window = Some(window);
                self.caption
                    .as_ref()
                    .expect("caption")
                    .invoke(CaptionAction::Close)
                    .expect("queue the same system close used by accessibility");
                event_loop.set_control_flow(ControlFlow::Poll);
            }
            fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
                if self
                    .deadline
                    .is_some_and(|deadline| std::time::Instant::now() >= deadline)
                {
                    event_loop.exit();
                }
            }
            fn window_event(
                &mut self,
                event_loop: &ActiveEventLoop,
                _: winit::window::WindowId,
                event: WindowEvent,
            ) {
                if matches!(event, WindowEvent::CloseRequested) {
                    self.close_received = true;
                    event_loop.exit();
                }
            }
        }
        let mut builder = EventLoop::builder();
        builder.with_any_thread(true);
        let event_loop = builder.build().expect("test event loop");
        let mut trial = Trial::default();
        event_loop
            .run_app(&mut trial)
            .expect("native event delivery");
        assert!(trial.close_received);
    }
}

#[cfg(test)]
#[test]
fn client_release_precedes_capture_change_and_preserves_signed_coordinates() {
    let mouse = ClientMouse::default();
    for lost in [WM_CAPTURECHANGED, WM_CANCELMODE, WM_KILLFOCUS] {
        mouse.observe(WM_LBUTTONDOWN, LPARAM(0));
        assert!(mouse.observe(lost, LPARAM(0)));
        assert!(mouse.primary.lost.take());
        assert!(!mouse.observe(WM_CAPTURECHANGED, LPARAM(0)));
        mouse.observe(WM_LBUTTONDOWN, LPARAM(0));
        mouse.observe(WM_LBUTTONUP, LPARAM(0xffec_fff6_u32 as isize));
        assert!(!mouse.observe(WM_CAPTURECHANGED, LPARAM(0)));
        assert_eq!(mouse.primary.release.take(), Some((-10, -20)));
        mouse.observe(WM_RBUTTONDOWN, LPARAM(0));
        mouse.observe(WM_RBUTTONUP, LPARAM(0xffec_fff6_u32 as isize));
        assert!(!mouse.observe(lost, LPARAM(0)));
        assert_eq!(mouse.secondary.release.take(), Some((-10, -20)));
        mouse.observe(WM_LBUTTONDOWN, LPARAM(0));
        mouse.observe(WM_RBUTTONDOWN, LPARAM(0));
        assert!(mouse.observe(lost, LPARAM(0)));
        assert!(mouse.primary.lost.take() && mouse.secondary.lost.take());
    }
}

#[cfg(test)]
#[path = "caption_geometry_tests.rs"]
mod geometry_tests;
