//! Fullscreen and expanded windowed media share overlay bars. Only fullscreen
//! changes native window placement.
use super::*;

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn edge_controls(&self) -> bool {
        (self.fullscreen || self.expanded_media)
            && !self.thumbnail_view_open
            && (self.reference_active()
                || matches!(self.media_kind, Some(MediaKind::Image | MediaKind::Video)))
    }

    pub(super) fn overlay_status(&self) -> bool {
        self.edge_controls() && !self.timeline_is_visible() && !self.animation_timeline_visible()
    }

    pub(super) fn toolbar_visible(&self) -> bool {
        !self.edge_controls() || self.overlay_toolbar
    }

    pub(super) fn set_expanded_media(&mut self, enabled: bool) {
        if self.expanded_media == enabled {
            return;
        }
        self.expanded_media = enabled;
        self.reset_edge_controls();
        self.request_redraw();
    }

    pub(super) fn reset_edge_controls(&mut self) {
        self.overlay_toolbar = false;
        // Apply the selected behavior even if the client size does not change.
        self.cancel_view_drag();
        self.prepare_view_resize();
        if !self.visual_selection_enabled()
            && let Some(context) = &self.ui_context
        {
            selection::release_focus(context);
        }
        self.fullscreen_controls_visible = false;
        self.fullscreen_seek_until = None;
        self.viewing_cursor.activity();
    }

    pub(super) fn update_toolbar(&mut self, ctx: &egui::Context) {
        let was_visible = self.overlay_toolbar || self.toolbar_continuous;
        self.overlay_toolbar = self.edge_controls()
            && !self.modal_input_blocked()
            && !self.palette_open
            && self.view_drag.is_none()
            && self.near_toolbar(ctx, was_visible);
        // Keep a fixed toolbar opaque across a tab switch until the pointer leaves.
        self.toolbar_continuous =
            !self.edge_controls() || (self.overlay_toolbar && self.toolbar_continuous);
        if let Some(caption) = &self.native_caption {
            caption.set_toolbar_visible(self.toolbar_visible() && !self.fullscreen);
        }
    }

    fn near_toolbar(&self, ctx: &egui::Context, was_visible: bool) -> bool {
        let screen = ctx.content_rect();
        let band = screen.with_max_y(screen.top() + FULLSCREEN_CONTROL_BAND);
        let (focused, held, pointer, outside_press) = ctx.input(|i| {
            let outside = i.events.iter().any(|event| match event {
                egui::Event::PointerButton {
                    pos, pressed: true, ..
                } => !band.contains(*pos),
                _ => false,
            });
            (
                i.focused,
                i.pointer.any_down() || i.pointer.any_released(),
                i.pointer.hover_pos(),
                outside,
            )
        });
        if !focused {
            return false;
        }
        if was_visible && media_preview::tab_keeps_toolbar(ctx) {
            return true;
        }
        if egui::Popup::is_any_open(ctx) {
            return was_visible;
        }
        if held {
            return was_visible && !outside_press;
        }
        // Windows sends CursorLeft on crossing from the client to caption buttons.
        // Use the physical pointer there so the target survives until the click.
        let point = pointer.or_else(|| {
            if !was_visible || self.fullscreen {
                return None;
            }
            let (x, y) = cursor_position_in_window(self.window.as_ref()?)?;
            Some(egui::pos2(x as f32, y as f32) / ctx.pixels_per_point())
        });
        point.is_some_and(|p| band.contains(p))
    }

    pub(super) fn draw_overlay_toolbar(
        &mut self,
        ctx: &egui::Context,
        actions: &mut Vec<UiAction>,
    ) {
        let screen = ctx.content_rect();
        let density = ctx.pixels_per_point();
        let layout = chrome::title_layout(
            ctx.input(|i| i.safe_area_insets().0.top) * density,
            screen.top(),
            density,
        );
        let size = egui::vec2(screen.width(), layout.height);
        egui::Area::new("overlay-toolbar".into())
            .order(egui::Order::Middle)
            .fade_in(!self.toolbar_continuous)
            .fixed_pos(screen.min)
            .default_size(size)
            .movable(false)
            .constrain(false)
            .show(ctx, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                if ui.is_sizing_pass() && self.toolbar_continuous {
                    ctx.request_discard("size toolbar before switching to overlay");
                }
                towavue_runtime_windows::fade_bar(
                    ui,
                    egui::Rect::from_min_size(screen.min, size),
                    None,
                    |ui| self.draw_top_bar(ui, actions),
                );
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_export::tests::frame;
    use egui::{Event::PointerMoved, pos2, vec2};

    #[test]
    fn expanded_media_and_fullscreen_overlay_both_edges_without_resizing() {
        let Some(root) = crate::tests::isolated_test_root(
            "edge_controls::tests::expanded_media_and_fullscreen_overlay_both_edges_without_resizing",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let context = fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(chrome::style);
        app.ui_context = Some(context.clone());
        let size = vec2(960., 576.);
        tab_transfer::tests::install(
            &mut app,
            root.join("preview.png"),
            tab_transfer::tests::decoded(false),
        );
        let key = || "E".parse().expect("binding");
        for fullscreen in [false, true] {
            if fullscreen {
                app.dispatch(CommandId::ToggleFullscreen);
            } else {
                app.process_shortcut(key());
            }
            assert!(app.edge_controls());
            assert_eq!(app.fullscreen, fullscreen);
            for (y, top, bottom) in [
                (300., false, false),
                (47., true, false),
                (49., false, false),
                (530., false, true),
                (300., false, false),
            ] {
                for _ in 0..3 {
                    frame(&mut app, size, vec![PointerMoved(pos2(600., y))]);
                }
                assert_eq!(app.overlay_toolbar, top);
                assert_eq!(app.fullscreen_controls_visible, bottom);
                let output = frame(&mut app, size, vec![]);
                let tree = output
                    .platform_output
                    .accesskit_update
                    .expect("accessibility tree");
                let label = localization::Text::CommandGoToFile.in_language(app.language());
                assert_eq!(
                    tree.nodes.iter().any(|(_, n)| n.label() == Some(label)),
                    top
                );
                let (_, bounds) = context
                    .data(|d| d.get_temp::<(u64, egui::Rect)>(egui::Id::new("modal-media-bounds")))
                    .expect("media bounds");
                assert_eq!(bounds.size(), size, "dialog layout stays fixed");
                let top = if fullscreen { 0. } else { 1. };
                assert_eq!(app.image_viewport, size - vec2(0., top));
            }
            app.thumbnail_view_open = true;
            frame(&mut app, size, vec![PointerMoved(pos2(90., 16.))]);
            assert!(app.toolbar_visible() && !app.overlay_status());
            app.thumbnail_view_open = false;
            let output = frame(&mut app, size, vec![]);
            assert!(app.overlay_toolbar && app.toolbar_continuous);
            assert!(
                !output
                    .shapes
                    .iter()
                    .any(|s| matches!(s.shape, egui::Shape::Callback(_)))
            );
            let label = localization::Text::CommandGoToFile.in_language(app.language());
            assert!(
                output
                    .platform_output
                    .accesskit_update
                    .expect("toolbar accessibility tree")
                    .nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some(label))
            );
            assert_eq!(app.dismiss_overlay_or_fullscreen(), fullscreen);
            assert!(app.expanded_media && app.edge_controls() && !app.fullscreen);
        }
        app.tabs.open_new(root.join("clip.mp4"), MediaKind::Video);
        app.media_kind = Some(MediaKind::Video);
        app.timeline_open = true;
        assert!(app.timeline_is_visible() && app.edge_controls() && !app.overlay_status());
        app.dispatch(CommandId::ToggleTimeline);
        assert!(app.expanded_media && !app.timeline_is_visible() && app.overlay_status());
        app.process_shortcut(key());
        assert!(!app.expanded_media && !app.edge_controls());
        app.open_reference();
        app.process_shortcut(key());
        for fullscreen in [false, true] {
            if fullscreen {
                app.dispatch(CommandId::ToggleFullscreen);
            }
            for (y, top, bottom) in [
                (300., false, false),
                (16., true, false),
                (560., false, true),
                (300., false, false),
            ] {
                frame(&mut app, size, vec![PointerMoved(pos2(600., y))]);
                assert!(app.edge_controls() && app.overlay_status());
                assert_eq!(
                    (app.toolbar_visible(), app.fullscreen_controls_visible),
                    (top, bottom)
                );
            }
        }
    }
}
