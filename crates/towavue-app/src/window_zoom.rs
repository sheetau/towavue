use super::*;
use winit::dpi::{PhysicalPosition, PhysicalSize};

pub(super) const MINIMUM: LogicalSize<u32> = LogicalSize::new(420, 260);

// Work in physical client pixels. The timeline's 30% cap depends on the
// requested height, so its current height cannot simply be added to the image.
fn media_height(client: u32, density: f32, timeline: Option<f32>, expanded: bool) -> u32 {
    // Window zoom always leaves fullscreen and restores a maximized window.
    let top_frame = if expanded {
        chrome::RESTORED_TOP_FRAME_PX
    } else {
        0
    };
    if expanded && timeline.is_none() {
        return client.saturating_sub(top_frame);
    }
    let title = if expanded { 0. } else { chrome::TITLE_HEIGHT };
    let body = client as f32 / density - title - chrome::STATUS_HEIGHT;
    let panel = timeline.map_or(0.0, |height| {
        height.max(64.0).min((body * 0.3).floor().max(0.0))
    });
    (((body - panel) * density).round() as u32).saturating_sub(1 + top_frame)
}

fn fit(
    extent: egui::Vec2,
    requested: f32,
    limit: PhysicalSize<u32>,
    density: f32,
    timeline: Option<f32>,
    expanded: bool,
) -> Option<(PhysicalSize<u32>, f32)> {
    let available = egui::vec2(
        limit.width as f32,
        media_height(limit.height, density, timeline, expanded) as f32,
    );
    if !extent.is_finite() || extent.min_elem() <= 0.0 || !requested.is_finite() || requested <= 0.0
    {
        return None;
    }
    // Preserve requested pixel ratios for small sources, especially Actual.
    let minimum = MINIMUM.to_physical::<u32>(density.into());
    let scale = requested.min((available / extent).min_elem());
    if scale <= 0.0 {
        return None;
    }
    let size = extent * scale;
    let width = (size.x.ceil() as u32).max(minimum.width).min(limit.width);
    let wanted = (size.y.ceil() as u32).min(available.y as u32);
    let mut height = minimum.height.min(limit.height);
    let mut upper = limit.height;
    while height < upper {
        let mid = height + (upper - height) / 2;
        if media_height(mid, density, timeline, expanded) < wanted {
            height = mid + 1;
        } else {
            upper = mid;
        }
    }
    Some((PhysicalSize::new(width, height), scale))
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn zoom_window(&mut self, requested: Option<f32>) {
        // Capture Fit/Cover before leaving fullscreen or restoring a maximized window.
        let Some((extent, current, _)) = self.view_geometry() else {
            return;
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        let Ok(origin) = window.outer_position() else {
            return;
        };
        let old = window.outer_size();
        let center = (
            origin.x + (old.width / 2) as i32,
            origin.y + (old.height / 2) as i32,
        );
        let Some(work) = towavue_runtime_windows::monitor_work_area(center) else {
            return;
        };
        self.set_fullscreen(false);
        let animation = self.animation_timeline_visible();
        let timeline =
            (animation || self.timeline_is_visible()).then(|| self.timeline_height(animation));
        let Some(caption) = &self.native_caption else {
            return;
        };
        let transitions = caption.suppress_transitions();
        if window.is_maximized() {
            window.set_maximized(false);
        }
        let work = caption.outer_work_area(work);
        let outer = window.outer_size();
        let inner = window.inner_size();
        let frame_x = outer.width.saturating_sub(inner.width);
        let frame_y = outer.height.saturating_sub(inner.height);
        let limit = PhysicalSize::new(
            work.2.abs_diff(work.0).saturating_sub(frame_x),
            work.3.abs_diff(work.1).saturating_sub(frame_y),
        );
        let Some((client, scale)) = fit(
            extent,
            requested.unwrap_or(current),
            limit,
            window.scale_factor() as f32,
            timeline,
            self.edge_controls(),
        ) else {
            return;
        };
        let size = PhysicalSize::new(client.width + frame_x, client.height + frame_y);
        let pos = PhysicalPosition::new(
            center.0 - (size.width / 2) as i32,
            center.1 - (size.height / 2) as i32,
        );
        let pos = window_open::clamp_window_position(pos, size, work);
        if let Err(error) = caption.set_window_bounds(pos, size) {
            towavue_runtime_windows::diagnostic!("Could not resize window to media: {error}");
            return;
        }
        drop(transitions);
        self.cancel_view_drag();
        self.pending_view_resize = None;
        self.view_resize_anchor = None;
        self.window_zoom_size = Some(window.inner_size());
        self.image_view.zoom = if scale == 1.0 {
            ZoomMode::Actual
        } else {
            ZoomMode::Custom(scale)
        };
        self.image_view.pan = (0.0, 0.0);
        self.qualify_current_history();
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_zoom_preserves_physical_scale_and_reserves_controls() {
        assert_eq!(media_height(700, 1., None, true), 699);
        assert_eq!(media_height(700, 1., Some(96.), true), 572);
        let limit = PhysicalSize::new(1904, 1032);
        let hd = egui::vec2(1920.0, 1080.0);
        for density in [1.0, 1.25, 1.5, 2.0] {
            for panel in [None, Some(96.0), Some(450.0)] {
                for requested in [0.25, 0.5, 1.0, 2.0, 0.625] {
                    for extent in [hd, egui::vec2(hd.y, hd.x), egui::vec2(964.5, 711.0)] {
                        let (size, scale) = fit(extent, requested, limit, density, panel, false)
                            .expect("positive viewport");
                        assert!(size.width <= limit.width && size.height <= limit.height);
                        let height = media_height(size.height, density, panel, false);
                        let minimum = MINIMUM.to_physical::<u32>(density.into());
                        assert!(scale <= requested);
                        if size.width > minimum.width {
                            assert!(size.width as f32 - extent.x * scale <= 1.0);
                        }
                        if size.height > minimum.height {
                            assert!(height as f32 - extent.y * scale <= 1.0);
                        }
                        assert!(extent.x * scale <= size.width as f32 + 0.001);
                        assert!(extent.y * scale <= height as f32 + 0.001);
                        if scale < requested {
                            assert!(
                                size.width == limit.width
                                    || height == media_height(limit.height, density, panel, false)
                            );
                        }
                    }
                }
            }
        }
        for density in [1.0, 1.25, 1.5, 2.0] {
            assert_eq!(
                fit(hd, 0.5, limit, density, None, true),
                Some((PhysicalSize::new(960, 541), 0.5))
            );
        }
        assert_eq!(
            fit(hd, 0.5, limit, 1.0, None, false),
            Some((PhysicalSize::new(960, 603), 0.5))
        );
        assert_eq!(
            fit(hd, 0.25, limit, 2.0, None, false),
            Some((PhysicalSize::new(840, 520), 0.25))
        );
        assert_eq!(
            fit(egui::vec2(1280.0, 720.0), 0.25, limit, 1.0, None, false),
            Some((PhysicalSize::new(420, 260), 0.25))
        );
    }
}
