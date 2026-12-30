//! Observe middle drags after layout, without placing an input widget over the media.
use super::*;
use egui::{Context, Event, PointerButton, Pos2, Rect, Vec2};

#[derive(Default)]
pub(super) struct WindowDrag {
    press: Option<(Pos2, Vec2)>,
    moving: bool,
    pending: Option<Vec2>,
}

pub(super) fn reserve_scrollbar(bar: &egui::Response) {
    if bar.enabled()
        && bar.ctx.input(|i| {
            i.pointer.button_pressed(PointerButton::Middle)
                && i.pointer
                    .press_origin()
                    .is_some_and(|p| bar.interact_rect.contains(p))
        })
    {
        let frame = bar.ctx.cumulative_frame_nr();
        bar.ctx
            .data_mut(|d| d.insert_temp(egui::Id::new("middle-scrollbar"), frame));
    }
}

impl WindowDrag {
    pub(super) fn take_move(&mut self) -> Option<Vec2> {
        self.pending.take()
    }

    fn update(&mut self, ctx: &Context, bounds: Rect, enabled: bool) {
        if ctx.current_pass_index() != 0 {
            return;
        }
        if !enabled || !ctx.input(|i| i.focused) || cursor::pointer_gestures_cancelled(ctx) {
            *self = Self::default();
            return;
        }
        let frame = ctx.cumulative_frame_nr();
        let reserved =
            ctx.data(|d| d.get_temp::<u64>(egui::Id::new("middle-scrollbar"))) == Some(frame);
        let threshold = ctx.options(|o| o.input_options.max_click_dist);
        ctx.input(|input| {
            let size = input.viewport_rect().size();
            for event in &input.events {
                match *event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Middle,
                        pressed: true,
                        ..
                    } => {
                        self.moving = false;
                        self.press = (bounds.contains(pos)
                            && size.min_elem() > 0.
                            && !reserved
                            && !input.pointer.primary_down()
                            && !input.pointer.secondary_down())
                        .then(|| (pos, pos.to_vec2() / size));
                    }
                    Event::PointerMoved(pos)
                    | Event::PointerButton {
                        pos,
                        button: PointerButton::Middle,
                        pressed: false,
                        ..
                    } => {
                        if let Some((origin, anchor)) = self.press {
                            // Match egui's click threshold to preserve middle-click actions.
                            self.moving |= origin.distance(pos) > threshold;
                            if self.moving {
                                // The client can change size as soon as a maximized
                                // window is restored. Keep the original fraction.
                                self.pending = Some(anchor);
                            }
                        }
                        if matches!(event, Event::PointerButton { .. }) {
                            self.press = None;
                            self.moving = false;
                        }
                    }
                    Event::PointerButton { pressed: true, .. }
                    | Event::WindowFocused(false)
                    | Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    } => *self = Self::default(),
                    _ => {}
                }
            }
            if !input.pointer.button_down(PointerButton::Middle) {
                self.press = None;
                self.moving = false;
            }
        });
        if self.moving {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn handle_window_drag(&mut self, ctx: &Context, mut media: Rect) {
        if self.overlay_toolbar {
            media.min.y += chrome::TITLE_HEIGHT;
        }
        if self.edge_controls() && (self.fullscreen_controls_visible || self.thumbnail_view_open) {
            media.max.y -= chrome::STATUS_HEIGHT;
        }
        let enabled = !self.fullscreen
            && !self.modal_input_blocked()
            && !self.palette_open
            && !egui::Popup::is_any_open(ctx)
            && !self.file_drop.pointer.is_local();
        self.window_drag.update(ctx, media, enabled);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_export::tests::frame;
    use egui::{Event::PointerMoved, pos2, vec2};

    #[test]
    fn middle_drag_respects_media_bounds_scrollbars_and_clicks() {
        let Some(root) = crate::tests::isolated_test_root(
            "window_drag::tests::middle_drag_respects_media_bounds_scrollbars_and_clicks",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let context = fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(chrome::style);
        app.ui_context = Some(context);
        let size = vec2(960., 576.);
        app.gallery_paths = (0..100)
            .map(|i| root.join(format!("card{i}.png")))
            .collect();
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Middle,
            pressed,
            modifiers: Default::default(),
        };
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let count = app.tabs.len();
        for (point, expected) in [
            (pos2(720., 12.), false),
            (pos2(720., 562.), false),
            (pos2(948., 221.), false),
            (pos2(12., 240.), true),
            (pos2(480., 240.), true),
        ] {
            frame(
                &mut app,
                size,
                vec![PointerMoved(point), button(point, true)],
            );
            frame(&mut app, size, vec![PointerMoved(point + vec2(1., 0.))]);
            assert_eq!(app.window_drag.take_move(), None);
            let end = point - vec2(32., 0.);
            frame(&mut app, size, vec![PointerMoved(end)]);
            assert_eq!(
                app.window_drag.take_move(),
                expected.then_some(point.to_vec2() / size),
                "{point:?}"
            );
            if expected {
                frame(&mut app, size * 0.7, vec![PointerMoved(end)]);
                assert_eq!(app.window_drag.take_move(), Some(point.to_vec2() / size));
            }
            frame(&mut app, size, vec![button(end, false)]);
            assert!(!app.window_drag.moving);
            app.window_drag.take_move();
            assert_eq!(app.tabs.len(), count);
        }
    }
}
