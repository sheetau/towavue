use super::*;
use crate::SavedWindowPlacement;

impl NativeCaption {
    /// The custom caption has invisible resize edges on the sides and bottom.
    /// Use the same outer limits for zoom and startup so a saved edge stays put.
    pub fn outer_work_area(&self, area: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
        let (left, top, right, bottom) = area;
        let mut outer = RECT::default();
        let mut client = RECT::default();
        // SAFETY: the caption retains this UI-thread window during both queries.
        unsafe {
            if GetWindowRect(self.handle, &mut outer).is_err()
                || GetClientRect(self.handle, &mut client).is_err()
            {
                return area;
            }
        }
        let work = self.outer_work_bounds(
            RECT {
                left,
                top,
                right,
                bottom,
            },
            outer,
            client,
        );
        (work.left, work.top, work.right, work.bottom)
    }

    fn outer_work_bounds(&self, mut work: RECT, outer: RECT, client: RECT) -> RECT {
        use windows::Win32::Graphics::Dwm::{
            DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_VISIBLE_FRAME_BORDER_THICKNESS,
        };
        let side = (outer.right - outer.left - client.right).max(0) / 2;
        let bottom = (outer.bottom - outer.top - client.bottom).max(0);
        let mut thickness = 0_u32;
        let mut visible = RECT::default();
        // SAFETY: the retained HWND is live and each attribute has a matching
        // stack buffer. Prefer the DPI-specific thickness even on hidden restore.
        unsafe {
            if DwmGetWindowAttribute(
                self.handle,
                DWMWA_VISIBLE_FRAME_BORDER_THICKNESS,
                (&raw mut thickness).cast(),
                size_of::<u32>() as u32,
            )
            .is_ok()
            {
                let border = thickness as i32;
                work.left -= (side - border).max(0);
                work.right += (side - border).max(0);
                work.bottom += (bottom - border).max(0);
            } else if IsWindowVisible(self.handle).as_bool()
                && DwmGetWindowAttribute(
                    self.handle,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut visible).cast(),
                    size_of::<RECT>() as u32,
                )
                .is_ok()
                && visible.left < visible.right
                && visible.top < visible.bottom
            {
                // Older Windows versions only expose the visible rectangle.
                // Ignore stale geometry during a restore transition.
                let insets = (
                    visible.left - outer.left,
                    outer.right - visible.right,
                    outer.bottom - visible.bottom,
                );
                if (0..=side).contains(&insets.0)
                    && (0..=side).contains(&insets.1)
                    && (0..=bottom).contains(&insets.2)
                {
                    work.left -= insets.0;
                    work.right += insets.1;
                    work.bottom += insets.2;
                }
            }
        }
        work
    }

    /// Move and resize together, using the actual custom non-client frame.
    pub fn set_window_bounds(
        &self,
        position: winit::dpi::PhysicalPosition<i32>,
        size: winit::dpi::PhysicalSize<u32>,
    ) -> windows::core::Result<()> {
        // SAFETY: the caption retains the UI-thread window during this
        // synchronous call. No z-order or focus change is requested.
        unsafe {
            SetWindowPos(
                self.handle,
                None,
                position.x,
                position.y,
                size.width as i32,
                size.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }

    /// Snapshot only normal placement. Fullscreen retains its pre-entry snapshot;
    /// minimizing never becomes a next-launch visibility instruction.
    pub fn saved_placement(&self) -> Option<SavedWindowPlacement> {
        if self.state.fullscreen.get() {
            return self.windowed_placement.get();
        }
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: retained same-thread HWND; native output stays on this stack.
        unsafe {
            GetWindowPlacement(self.handle, &mut placement).ok()?;
            let rect = placement.rcNormalPosition;
            let saved = SavedWindowPlacement {
                bounds: [rect.left, rect.top, rect.right, rect.bottom],
                dpi: GetDpiForWindow(self.handle),
                maximized: IsZoomed(self.handle).as_bool()
                    || (IsIconic(self.handle).as_bool()
                        && placement.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0),
            };
            saved.valid().then_some(saved)
        }
    }

    /// Restore a not-yet-shown window before surface creation. The caller restores
    /// maximization only at its normal show boundary, since winit shows on maximize.
    pub fn restore_placement(
        &self,
        saved: SavedWindowPlacement,
        minimum: winit::dpi::LogicalSize<u32>,
    ) -> windows::core::Result<()> {
        // SAFETY: all native calls are synchronous on the retained window thread.
        // Persisted workspace coordinates go only to SetWindowPlacement. The
        // later clamp uses newly queried screen coordinates, never that record.
        unsafe {
            if !saved.valid()
                || IsWindowVisible(self.handle).as_bool()
                || self.state.fullscreen.get()
            {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_INVALIDARG,
                ));
            }
            let [left, top, right, bottom] = saved.bounds;
            let placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                showCmd: SW_HIDE.0 as u32,
                rcNormalPosition: RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                ..Default::default()
            };
            SetWindowPlacement(self.handle, &placement)?;
            // A hidden restore can move to another DPI before Windows recalculates
            // its client frame. Refresh it before measuring borders/minimum size;
            // otherwise a former 150% border can push a 100% window off the work area.
            self.refresh_frame()?;
            let dpi = GetDpiForWindow(self.handle);
            let mut outer = RECT::default();
            let mut client = RECT::default();
            GetWindowRect(self.handle, &mut outer)?;
            GetClientRect(self.handle, &mut client)?;
            let monitor = MonitorFromRect(&outer, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let work = self.outer_work_bounds(info.rcWork, outer, client);
            let scale = |extent: i32| {
                ((i64::from(extent) * i64::from(dpi) + i64::from(saved.dpi) / 2)
                    / i64::from(saved.dpi)) as i32
            };
            let minimum = minimum.to_physical::<u32>(f64::from(dpi) / 96.0);
            let width = scale(right - left)
                .max(minimum.width as i32 + outer.right - outer.left - client.right)
                .min(work.right - work.left);
            let height = scale(bottom - top)
                .max(minimum.height as i32 + outer.bottom - outer.top - client.bottom)
                .min(work.bottom - work.top);
            SetWindowPos(
                self.handle,
                None,
                outer.left.clamp(work.left, work.right - width),
                outer.top.clamp(work.top, work.bottom - height),
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
