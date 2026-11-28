use std::{marker::PhantomData, rc::Rc};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT, SIZE},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP,
            HDC, HGDIOBJ, SelectObject,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowRect, HWND_TOPMOST, SW_HIDE, SWP_NOACTIVATE,
            SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP,
        },
    },
    core::w,
};

/// A UI-thread-owned, input-transparent drag decoration. It never owns capture,
/// focus, a message loop, or a graphics device. A captured item keeps its owner alive.
/// Layered + transparent also excludes it from native point picking.
pub struct DragGhost {
    window: HWND,
    _owner: std::sync::Arc<winit::window::Window>,
    position: Option<(i32, i32, bool)>,
    _thread: PhantomData<Rc<()>>,
}

impl DragGhost {
    fn create(
        owner: &std::sync::Arc<winit::window::Window>,
        hwnd: HWND,
    ) -> windows::core::Result<Self> {
        // SAFETY: the predefined static class needs no callback-owned state. The
        // resulting window belongs exclusively to this UI thread and stays hidden.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
                w!("STATIC"),
                w!(""),
                WS_POPUP | windows::Win32::UI::WindowsAndMessaging::WS_DISABLED,
                0,
                0,
                1,
                1,
                Some(hwnd),
                None,
                None,
                None,
            )?
        };
        Ok(Self {
            window,
            _owner: owner.clone(),
            position: None,
            _thread: PhantomData,
        })
    }

    /// Capture the displayed client pixels once, including their current thumbnail or tab artwork.
    /// The layer retains its copy; pointer motion only repositions the window.
    pub fn capture(
        window: &std::sync::Arc<winit::window::Window>,
        bounds: [i32; 4],
        radius: f32,
    ) -> Option<Self> {
        use windows::Win32::{
            Graphics::Gdi::{BitBlt, GdiFlush, SRCCOPY},
            Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        };
        let owner = crate::tab_cursor::hwnd(window)?;
        let [left, top, right, bottom] = bounds;
        // The input is a clipped physical client rectangle. Bound allocation for malformed geometry.
        if left < 0
            || top < 0
            || right <= left
            || bottom <= top
            || i64::from(right) * i64::from(bottom) > 64 * 1024 * 1024
        {
            return None;
        }
        let (width, height) = (right - left, bottom - top);
        let client = Surface::new(right, bottom).ok()?;
        let tab = Surface::new(width, height).ok()?;
        // SAFETY: both DCs and their selected DIBs outlive the synchronous client
        // print and crop. Flush GDI before CPU access to the unshared tab DIB.
        unsafe {
            if !PrintWindow(owner, client.dc, PRINT_WINDOW_FLAGS(3)).as_bool() {
                return None;
            }
            BitBlt(
                tab.dc,
                0,
                0,
                width,
                height,
                Some(client.dc),
                left,
                top,
                SRCCOPY,
            )
            .ok()?;
            let _ = GdiFlush();
            let bytes =
                std::slice::from_raw_parts_mut(tab.bits, width as usize * height as usize * 4);
            mask_tab(bytes, width as usize, height as usize, radius);
        }
        let layer = Self::create(window, owner).ok()?;
        layer.upload(&tab, width, height).ok()?;
        Some(layer)
    }

    fn upload(
        &self,
        surface: &Surface,
        width: i32,
        height: i32,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut rect = RECT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: window and selected DIB are alive on their creating UI thread;
        // all pointers refer to stack data and no borrowed storage escapes.
        unsafe {
            GetWindowRect(self.window, &mut rect)?;
            UpdateLayeredWindow(
                self.window,
                None,
                Some(&POINT {
                    x: rect.left,
                    y: rect.top,
                }),
                Some(&SIZE {
                    cx: width,
                    cy: height,
                }),
                Some(surface.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
        }
        Ok(())
    }

    /// Native geometry for owned-window verification; no HWND or pixels escape.
    #[cfg(any(test, feature = "render-verification"))]
    pub fn verification_bounds(&self) -> windows::core::Result<(i32, i32, i32, i32)> {
        let mut rect = RECT::default();
        // SAFETY: read this wrapper's live UI-thread window into owned stack data.
        unsafe {
            GetWindowRect(self.window, &mut rect)?;
        }
        Ok((
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        ))
    }

    pub fn hide(&mut self) {
        if let Some((x, y, true)) = self.position {
            // SAFETY: the ghost is owned by this UI thread and never activates.
            unsafe {
                let _ = ShowWindow(self.window, SW_HIDE);
            }
            self.position = Some((x, y, false));
        }
    }

    pub fn move_to(&mut self, position: (i32, i32), visible: bool) -> windows::core::Result<()> {
        if self.position == Some((position.0, position.1, visible)) {
            return Ok(());
        }
        // SAFETY: uniquely owned UI-thread window; never activate or alter focus.
        unsafe {
            if !visible {
                let _ = ShowWindow(self.window, SW_HIDE);
            }
            SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                position.0,
                position.1,
                0,
                0,
                SWP_NOACTIVATE
                    | SWP_NOSIZE
                    | if visible {
                        SWP_SHOWWINDOW
                    } else {
                        Default::default()
                    },
            )?;
        }
        self.position = Some((position.0, position.1, visible));
        Ok(())
    }
}

impl Drop for DragGhost {
    fn drop(&mut self) {
        // SAFETY: !Send/!Sync ensures disposal on the window's creating thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

// UpdateLayeredWindow expects premultiplied BGRA. Clip the captured strip
// background from the rounded corners and apply the drag opacity only once.
fn mask_tab(bytes: &mut [u8], width: usize, height: usize, radius: f32) {
    let radius = radius.min(width.min(height) as f32 / 2.);
    for (y, row) in bytes.chunks_exact_mut(width * 4).enumerate() {
        let dy = (radius - y.min(height - 1 - y) as f32 - 0.5).max(0.);
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let dx = (radius - x.min(width - 1 - x) as f32 - 0.5).max(0.);
            let coverage = (radius + 0.5 - dx.hypot(dy)).clamp(0., 1.);
            // Match the reference tab ghost's 75% opacity before compositing.
            let alpha = (191. * coverage).round() as u16;
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
            pixel[3] = alpha as u8;
        }
    }
}

struct Surface {
    bits: *mut u8,
    bitmap: HBITMAP,
    dc: HDC,
    previous: HGDIOBJ,
}
impl Surface {
    fn new(width: i32, height: i32) -> Result<Self, windows::core::Error> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: bounded DIB dimensions and stack-owned description. The returned
        // objects remain on this thread; Surface restores selection before disposal.
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(None);
            if dc.0.is_null() {
                let error = windows::core::Error::from_thread();
                let _ = DeleteObject(bitmap.into());
                return Err(error);
            }
            let previous = SelectObject(dc, bitmap.into());
            if previous.0.is_null() {
                let error = windows::core::Error::from_thread();
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(dc);
                return Err(error);
            }
            Ok(Self {
                bitmap,
                dc,
                previous,
                bits: bits.cast(),
            })
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: all three handles are uniquely owned on this thread. Deselect
        // the DIB before deleting it, after UpdateLayeredWindow has copied it.
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
