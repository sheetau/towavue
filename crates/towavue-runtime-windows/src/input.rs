use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::{
    MSG, SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};
use winit::event_loop::EventLoopBuilder;
use winit::platform::windows::EventLoopBuilderExtWindows;

/// Suggested wheel lines/characters per detent; `u32::MAX` requests a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WheelScrollSettings {
    pub lines: u32,
    pub characters: u32,
}

pub fn wheel_scroll_settings() -> WheelScrollSettings {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_ACTION,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let read = |action: SYSTEM_PARAMETERS_INFO_ACTION| {
        let mut count = 3_u32;
        // SAFETY: these GET actions write one UINT to this live stack value and
        // retain no pointer. No settings or user profile are modified.
        if unsafe {
            SystemParametersInfoW(
                action,
                0,
                Some((&mut count as *mut u32).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_err()
        {
            return 3;
        }
        count
    };
    WheelScrollSettings {
        lines: read(SPI_GETWHEELSCROLLLINES),
        characters: read(SPI_GETWHEELSCROLLCHARS),
    }
}

fn buttons_swapped() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // SAFETY: this read-only system metric has no pointer arguments.
    unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 }
}

/// The live physical state can lead queued input. Use it to release a cursor
/// lock early, never to discard movement already in the queue.
pub fn primary_mouse_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    let key = if buttons_swapped() {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    // SAFETY: querying a mouse button only. The high bit is its current state.
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

/// winit's Windows raw button indices are physical, starting at zero.
pub fn primary_mouse_release(event: &winit::event::DeviceEvent) -> bool {
    matches!(event, winit::event::DeviceEvent::Button {
        button, state: winit::event::ElementState::Released
    } if *button == u32::from(buttons_swapped()))
}

/// Preserves queued button/wheel coordinates before winit emits position-less mouse events.
pub fn configure_mouse_input<T>(builder: &mut EventLoopBuilder<T>) {
    builder.with_msg_hook(|message| {
        // SAFETY: winit invokes this hook on the event-loop thread with a live, aligned MSG
        // before dispatch. Copy it now; neither the pointer nor a reference escapes the callback.
        let message = unsafe { *message.cast::<MSG>() };
        if message.hwnd.0.is_null() {
            return false;
        }
        if crate::file_drop_target::dispatch_drag(message.hwnd, message.message) {
            return true;
        }
        let (keys, coordinates) = if is_client_button(message.message) {
            (message.wParam, message.lParam)
        } else if matches!(message.message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
            let mut point = POINT {
                x: i32::from(message.lParam.0 as i16),
                y: i32::from((message.lParam.0 >> 16) as i16),
            };
            // SAFETY: the queued message's target belongs to this event-loop thread. The API
            // mutates only this stack point and retains no reference; a stale target may fail.
            if !unsafe { ScreenToClient(message.hwnd, &mut point) }.as_bool() {
                return false;
            }
            let coordinates = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
            (
                WPARAM(message.wParam.0 & 0xffff),
                LPARAM(coordinates as isize),
            )
        } else {
            return false;
        };
        // SAFETY: this is the queued message's target and its scalar client coordinates.
        // Synchronous dispatch stays on the owning UI thread; no borrowed data is sent.
        // WM_MOUSEMOVE is neither button nor wheel, so it cannot recurse through the hook.
        unsafe {
            SendMessageW(message.hwnd, WM_MOUSEMOVE, Some(keys), Some(coordinates));
        }
        false
    });
}

fn is_client_button(message: u32) -> bool {
    matches!(
        message,
        WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_XBUTTONDOWN
            | WM_XBUTTONUP
    )
}

/// Queue scalar input for an owned native test window without moving the real cursor.
#[cfg(feature = "render-verification")]
pub fn post_verification_cursor_move(window: &winit::window::Window, x: i16, y: i16) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

    let RawWindowHandle::Win32(handle) = window.window_handle().expect("test window").as_raw()
    else {
        panic!("Windows test window required");
    };
    let coordinates = u32::from(x as u16) | (u32::from(y as u16) << 16);
    // SAFETY: Window owns this live HWND. Only scalar fields enter its message queue;
    // no borrowed storage or native handle is retained by this helper.
    unsafe {
        PostMessageW(
            Some(HWND(handle.hwnd.get() as *mut _)),
            WM_MOUSEMOVE,
            WPARAM(0),
            LPARAM(coordinates as isize),
        )
    }
    .expect("queue owned cursor move");
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    use windows::Win32::UI::WindowsAndMessaging::{WM_NCLBUTTONDOWN, WM_PAINT};
    use winit::application::ApplicationHandler;
    use winit::dpi::PhysicalPosition;
    use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::{Window, WindowId};

    #[test]
    fn wheel_settings_match_read_only_system_queries() {
        use windows::Win32::UI::WindowsAndMessaging::{
            SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
            SystemParametersInfoW,
        };
        let actual = wheel_scroll_settings();
        for (action, expected) in [
            (SPI_GETWHEELSCROLLLINES, actual.lines),
            (SPI_GETWHEELSCROLLCHARS, actual.characters),
        ] {
            let mut value = 0_u32;
            // SAFETY: each read-only query writes one live UINT and retains no pointer.
            unsafe {
                SystemParametersInfoW(
                    action,
                    0,
                    Some((&mut value as *mut u32).cast()),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
            }
            .expect("read wheel preference");
            assert_eq!(value, expected);
        }
    }

    #[test]
    fn queued_mouse_positions_reach_winit_before_buttons_and_wheels_without_cursor_motion() {
        struct Trial {
            window: Option<Window>,
            deadline: Instant,
            position: Option<PhysicalPosition<f64>>,
            received: Vec<(MouseButton, ElementState, Option<PhysicalPosition<f64>>)>,
            wheels: Vec<(MouseScrollDelta, Option<PhysicalPosition<f64>>)>,
        }
        impl ApplicationHandler for Trial {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                let window = event_loop
                    .create_window(
                        Window::default_attributes()
                            .with_visible(false)
                            .with_decorations(false)
                            .with_position(PhysicalPosition::new(0, 0))
                            .with_inner_size(winit::dpi::PhysicalSize::new(500, 500)),
                    )
                    .expect("hidden mouse-input test window");
                let RawWindowHandle::Win32(handle) =
                    window.window_handle().expect("window handle").as_raw()
                else {
                    panic!("Windows window required");
                };
                let window_handle = HWND(handle.hwnd.get() as *mut _);
                self.window = Some(window);
                for (message, state, x, y) in [
                    (WM_LBUTTONDOWN, 1, 50_i16, 60_i16),
                    (WM_LBUTTONUP, 0, 150, 160),
                    (WM_RBUTTONDOWN, 2, 200, 220),
                    (WM_RBUTTONUP, 0, -20, -30),
                ] {
                    let coordinates = u32::from(x as u16) | (u32::from(y as u16) << 16);
                    // SAFETY: the test retains this owned window until run_app returns. Only scalar
                    // mouse-message fields are queued to its UI thread; the real cursor is not moved.
                    unsafe {
                        PostMessageW(
                            Some(window_handle),
                            message,
                            WPARAM(state),
                            LPARAM(coordinates as isize),
                        )
                        .expect("queue mouse input");
                    }
                }
                for (message, x, y, delta) in [
                    (WM_MOUSEWHEEL, 300, 320, 120_i16),
                    (
                        windows::Win32::UI::WindowsAndMessaging::WM_MOUSEHWHEEL,
                        -40,
                        -50,
                        -120_i16,
                    ),
                ] {
                    let mut point = windows::Win32::Foundation::POINT { x, y };
                    // SAFETY: the owned hidden window is live on this thread; point is writable
                    // stack storage and the API retains no reference. No OS cursor is changed.
                    assert!(unsafe { ClientToScreen(window_handle, &mut point) }.as_bool());
                    let coordinates = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
                    // SAFETY: queue scalar screen coordinates to the retained test window only.
                    unsafe {
                        PostMessageW(
                            Some(window_handle),
                            message,
                            WPARAM(usize::from(delta as u16) << 16),
                            LPARAM(coordinates as isize),
                        )
                        .expect("queue wheel input");
                    }
                }
                event_loop.set_control_flow(ControlFlow::WaitUntil(self.deadline));
            }

            fn new_events(&mut self, event_loop: &ActiveEventLoop, _: StartCause) {
                if Instant::now() >= self.deadline {
                    event_loop.exit();
                }
            }

            fn window_event(
                &mut self,
                event_loop: &ActiveEventLoop,
                _: WindowId,
                event: WindowEvent,
            ) {
                match event {
                    WindowEvent::CursorMoved { position, .. } => self.position = Some(position),
                    WindowEvent::MouseInput { button, state, .. } => {
                        self.received.push((button, state, self.position));
                    }
                    WindowEvent::MouseWheel { delta, .. } => {
                        self.wheels.push((delta, self.position));
                        if self.wheels.len() == 2 {
                            event_loop.exit();
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut builder = EventLoop::builder();
        builder.with_any_thread(true);
        configure_mouse_input(&mut builder);
        let event_loop = builder.build().expect("Windows test event loop");
        let mut trial = Trial {
            window: None,
            deadline: Instant::now() + Duration::from_secs(5),
            position: None,
            received: Vec::new(),
            wheels: Vec::new(),
        };
        event_loop
            .run_app(&mut trial)
            .expect("dispatch queued input");
        let point = |x, y| Some(PhysicalPosition::new(x, y));
        assert_eq!(
            trial.received,
            vec![
                (MouseButton::Left, ElementState::Pressed, point(50.0, 60.0)),
                (
                    MouseButton::Left,
                    ElementState::Released,
                    point(150.0, 160.0)
                ),
                (
                    MouseButton::Right,
                    ElementState::Pressed,
                    point(200.0, 220.0)
                ),
                (
                    MouseButton::Right,
                    ElementState::Released,
                    point(-20.0, -30.0)
                ),
            ]
        );
        assert_eq!(
            trial.wheels,
            vec![
                (MouseScrollDelta::LineDelta(0.0, 1.0), point(300.0, 320.0)),
                (MouseScrollDelta::LineDelta(1.0, 0.0), point(-40.0, -50.0)),
            ]
        );
    }

    #[test]
    fn client_button_classification_excludes_wheels_and_nonclient_messages() {
        for message in [
            WM_LBUTTONDOWN,
            WM_LBUTTONUP,
            WM_RBUTTONDOWN,
            WM_RBUTTONUP,
            WM_MBUTTONDOWN,
            WM_MBUTTONUP,
            WM_XBUTTONDOWN,
            WM_XBUTTONUP,
        ] {
            assert!(is_client_button(message));
        }
        for message in [WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_PAINT, 0] {
            assert!(!is_client_button(message));
        }
    }
}
