//! Only pair unclaimed clicks. A selection can disappear on the first press,
//! and egui can count a completed video speed hold as a third click.
use crate::*;

#[derive(Clone, Copy, Default)]
struct Clicks {
    pressed: Option<egui::Id>,
    previous: Option<(egui::Id, egui::Pos2, f64)>,
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn media_fullscreen_click(
        &self,
        response: &egui::Response,
        allow_release: bool,
        actions: &mut Vec<UiAction>,
    ) {
        let ctx = &response.ctx;
        // Commands are collected across layout retries. Only the input pass
        // may advance a pair or observe the pre-zoom selection.
        if ctx.current_pass_index() != 0 {
            return;
        }
        let primary = egui::PointerButton::Primary;
        let id = egui::Id::new("media-fullscreen-clicks");
        let (pressed, released, now, interrupted) = ctx.input(|input| {
            let interrupted = !input.focused
                || !input.modifiers.is_none()
                || input.events.iter().any(|event| match event {
                    egui::Event::PointerButton {
                        button, modifiers, ..
                    } => *button != primary || !modifiers.is_none(),
                    egui::Event::Key { pressed: true, .. }
                    | egui::Event::PointerGone
                    | egui::Event::WindowFocused(false)
                    | egui::Event::MouseWheel { .. } => true,
                    _ => false,
                });
            (
                input.pointer.button_pressed(primary),
                input.pointer.button_released(primary),
                input.time,
                interrupted,
            )
        });
        if !interrupted && !pressed && !released {
            return;
        }
        if interrupted
            || !self.view_input_allowed(ctx)
            || !response.enabled()
            || timeline_input::owns_pointer(ctx)
        {
            ctx.data_mut(|data| data.remove::<Clicks>(id));
            return;
        }
        let (press, release) = view_drag_button_positions(response, primary);
        let owner = response.id.with((
            self.tabs.active_id(),
            self.media_generation,
            self.edge_controls(),
        ));
        let clicked = allow_release
            && response.clicked_by(primary)
            && release.is_some_and(|p| {
                response.interact_rect.contains(p) && ctx.layer_id_at(p) == Some(response.layer_id)
            });
        let options = ctx.options(|options| options.input_options);
        let selection = self.visual_selection_enabled()
            && !self.reading_mode
            && self.image_view.selection.is_some();
        ctx.data_mut(|data| {
            let state = data.get_temp_mut_or_default::<Clicks>(id);
            if pressed {
                if press.is_none() || selection || self.view_drag.is_some() {
                    *state = Clicks::default();
                    return;
                }
                state.pressed = Some(owner);
            }
            if let Some(pos) = release {
                let previous = state.previous.take();
                if state.pressed.take() != Some(owner) || !clicked {
                    return;
                }
                if previous.is_some_and(|(surface, last, time)| {
                    surface == owner
                        && now - time < options.max_double_click_delay
                        && pos.distance(last) < options.max_click_dist
                }) {
                    actions.push(UiAction::Command(CommandId::ToggleFullscreen));
                } else {
                    state.previous = Some((owner, pos, now));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_requires_two_unclaimed_clicks_on_one_surface() {
        let Some(root) = crate::tests::isolated_test_root(
            "media_click::tests::fullscreen_requires_two_unclaimed_clicks_on_one_surface",
        ) else {
            return;
        };
        let context = fonts::test_context();
        let mut app = Application::new(None, |_| {}).expect("app");
        let path = root.join("selection.png");
        let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
        app.path = Some(path.clone());
        app.media_kind = Some(MediaKind::Image);
        app.displayed_tab = Some(tab);
        app.ui_context = Some(context.clone());
        app.image = Some(
            ImagePresentation::from_decoded(
                &context,
                &path,
                DecodedImage {
                    animation_plays: 0,
                    format: "test",
                    frames: vec![towavue_runtime_windows::DecodedImageFrame {
                        width: 600,
                        height: 400,
                        rgba: vec![255; 600 * 400 * 4],
                        delay: Duration::ZERO,
                    }],
                }
                .into(),
            )
            .expect("texture"),
        );
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));

        let point = viewport.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let click = || vec![button(true), button(false)];
        let frame = |app: &mut Application<_>, time, events| {
            let mut actions = Vec::new();
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(viewport),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| app.draw_ui(ui, &mut actions),
            );
            actions.contains(&UiAction::Command(CommandId::ToggleFullscreen))
        };
        for (start, reading) in [(0.0, false), (1.0, true)] {
            app.reading_mode = reading;
            assert!(!frame(
                &mut app,
                start,
                vec![egui::Event::PointerMoved(point)]
            ));
            assert!(!frame(&mut app, start + 0.05, vec![button(true)]));
            assert!(!frame(&mut app, start + 0.1, vec![button(false)]));
            assert!(frame(&mut app, start + 0.2, click()), "reading={reading}");
        }

        app.reading_mode = false;
        assert!(!frame(
            &mut app,
            2.0,
            vec![egui::Event::PointerMoved(point)]
        ));
        app.image_view.selection = Some(UnitRect {
            min: UnitPoint { x: 0.2, y: 0.2 },
            max: UnitPoint { x: 0.8, y: 0.8 },
        });
        assert!(!frame(&mut app, 2.1, click()));
        assert!(app.image_view.selection.is_none());
        assert!(
            !frame(&mut app, 2.2, click()),
            "selection zoom owns the first click"
        );

        assert!(!frame(&mut app, 3.0, click()));
        app.media_generation += 1;
        assert!(!frame(&mut app, 3.1, click()), "new media");

        assert!(!frame(&mut app, 4.0, click()));
        assert!(!frame(
            &mut app,
            4.05,
            vec![egui::Event::WindowFocused(false)]
        ));
        assert!(!frame(&mut app, 4.1, click()), "interrupted pair");
        assert!(!frame(&mut app, 4.6, click()), "too late");
        let mut distant = click();
        for event in &mut distant {
            if let egui::Event::PointerButton { pos, .. } = event {
                pos.x += 30.0;
            }
        }
        assert!(!frame(&mut app, 4.7, distant), "too far apart");

        assert!(!frame(&mut app, 5.0, vec![button(true)]));
        assert!(!frame(
            &mut app,
            5.05,
            vec![egui::Event::PointerMoved(point + egui::vec2(20.0, 20.0))]
        ));
        assert!(!frame(
            &mut app,
            5.1,
            vec![egui::Event::PointerMoved(point), button(false)]
        ));
        assert!(!frame(&mut app, 5.2, click()), "dragged away and back");
    }
}
