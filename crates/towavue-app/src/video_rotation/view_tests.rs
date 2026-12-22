use super::*;

fn full<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &Application<N>,
    viewport: egui::Rect,
) -> egui::Rect {
    let (width, height, sar) = app
        .session
        .as_ref()
        .expect("session")
        .video_geometry()
        .expect("frame");
    let transform = app.visual_transform((width, height));
    crate::video_view::rect(
        viewport,
        (transform.size.0 as u32, transform.size.1 as u32),
        transform.pixel_aspect(sar),
        app.ui_context.as_ref().expect("context").pixels_per_point(),
        app.image_view,
    )
}

fn wheel(pos: egui::Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::MouseWheel {
            phase: egui::TouchPhase::Move,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 30.0),
            modifiers: egui::Modifiers::CTRL,
        },
    ]
}

fn secondary(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn immediate_wheel<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &mut Application<N>,
    viewport: egui::Rect,
) {
    let saved = app.image_view;
    let context = app.ui_context.clone().expect("context");
    for focused in [false, true] {
        app.image_view = saved;
        for _ in 0..2 {
            frame_input_focused(app, egui::Modifiers::NONE, vec![], focused);
        }
        let mut expected = full(app, viewport);
        let mut events = Vec::new();
        for (point, delta) in [
            (viewport.center() + egui::vec2(30.0, 20.0), 60.0_f32),
            (viewport.center() - egui::vec2(25.0, 15.0), -60.0),
        ] {
            let factor = (delta / 200.0).exp();
            expected = egui::Rect::from_center_size(
                point + (expected.center() - point) * factor,
                expected.size() * factor,
            );
            let limit = (expected.size() - viewport.size()).max(egui::Vec2::ZERO) * 0.5;
            expected = egui::Rect::from_center_size(
                viewport.center() + (expected.center() - viewport.center()).clamp(-limit, limit),
                expected.size(),
            );
            events.extend([
                egui::Event::PointerMoved(point),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, delta),
                    modifiers: egui::Modifiers::CTRL,
                    phase: egui::TouchPhase::Move,
                },
            ]);
        }
        // Frame-final Ctrl is released; each wheel must retain its own modifier and anchor.
        frame_input_focused(app, egui::Modifiers::NONE, events, focused);
        let actual = full(app, viewport);
        assert!(
            (actual.min - expected.min).length() < 0.01
                && (actual.max - expected.max).length() < 0.01,
            "immediate event-positioned video zoom, focused={focused}: {actual:?} / {expected:?}"
        );
        let view = app.image_view;
        for _ in 0..3 {
            frame_input_focused(app, egui::Modifiers::CTRL, vec![], focused);
            assert_eq!(app.image_view, view, "no delayed video zoom tail");
        }
        assert!(context.memory(egui::Memory::focused).is_none());
        let mut lost = vec![egui::Event::WindowFocused(false)];
        lost.extend(wheel(viewport.center()));
        frame_input_focused(app, egui::Modifiers::CTRL, lost, false);
        assert_eq!(app.image_view, view, "focus-loss frame cancels zoom");
        frame_input_focused(app, egui::Modifiers::CTRL, wheel(viewport.center()), false);
        assert_ne!(
            app.image_view.zoom, view.zoom,
            "later inactive wheel resumes"
        );
        let view = app.image_view;
        app.timeline_open = false;
        frame_input_focused(app, egui::Modifiers::CTRL, wheel(viewport.center()), false);
        assert_ne!(app.image_view.zoom, view.zoom, "viewing mode permits zoom");
        app.timeline_open = true;
    }
    app.image_view = saved;
    frame_input_focused(app, egui::Modifiers::NONE, vec![], true);
}

pub(super) fn exercise<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &mut Application<N>,
    software: bool,
) {
    let history = app.edits.clone();
    let saved_view = app.image_view;
    let generation = app.generation;
    let position = app.current_position();
    let context = app.ui_context.clone().expect("context");
    let density = context.pixels_per_point();
    let native_density = [density];
    for scale in if software {
        &[1.0, 1.25, 2.0][..]
    } else {
        &native_density[..]
    } {
        context.set_pixels_per_point(*scale);
        app.dispatch(CommandId::FitToWindow);
        frame(app, vec![]);
        frame(app, vec![]);
        let fit = app.video_rect.expect("Fit frame");
        let viewport = egui::Rect::from_center_size(fit.center(), app.image_viewport);
        immediate_wheel(app, viewport);
        let pointer = fit.center() + fit.size() * 0.12;
        frame_input(
            app,
            egui::Modifiers::CTRL,
            vec![egui::Event::PointerMoved(pointer)],
        );
        frame_input(app, egui::Modifiers::CTRL, wheel(pointer));
        assert!(matches!(app.image_view.zoom, ZoomMode::Custom(_)));
        let zoomed = full(app, viewport);
        assert!(zoomed.width() > fit.width());
        let ratio = zoomed.width() / fit.width();
        let anchored = pointer + (fit.center() - pointer) * ratio;
        let limit = (zoomed.size() - viewport.size()).max(egui::Vec2::ZERO) * 0.5;
        let expected_center =
            viewport.center() + (anchored - viewport.center()).clamp(-limit, limit);
        assert!(
            (zoomed.center() - expected_center).length() < 0.0001,
            "cursor anchor yields to centered/bounded axes"
        );
        assert!(viewport.contains_rect(app.video_rect.expect("clipped zoom")));
        assert_eq!(
            app.edits, history,
            "Ctrl wheel does not adjust volume or edit pixels"
        );
        let view = app.image_view;
        let start = viewport.center();
        let end = start + egui::vec2(25.0, 15.0);
        frame(app, vec![egui::Event::PointerMoved(start)]);
        frame(app, vec![secondary(start, true)]);
        frame(
            app,
            vec![egui::Event::PointerMoved(end), secondary(end, false)],
        );
        assert_eq!(
            app.image_view.pan,
            egui::vec2(view.pan.0 + 25.0, view.pan.1 + 15.0)
                .clamp(-limit, limit)
                .into()
        );
        assert_eq!(app.image_view.selection, saved_view.selection);
        let panned = app.image_view;
        frame(
            app,
            vec![egui::Event::PointerMoved(start), secondary(start, true)],
        );
        frame(app, vec![egui::Event::PointerMoved(end)]);
        app.cancel_view_drag();
        frame(app, vec![secondary(end, false)]);
        assert_eq!(app.image_view, panned, "cancel restores the original pan");
        for command in [
            CommandId::ActualSize,
            CommandId::ZoomIn,
            CommandId::ZoomOut,
            CommandId::CoverWindow,
            CommandId::FitToWindow,
        ] {
            app.dispatch(command);
            frame(app, vec![]);
            assert!(app.video_rect.is_some());
            assert_eq!(app.edits, history);
            assert_eq!(app.image_view.selection, saved_view.selection);
        }
        app.dispatch(CommandId::ZoomIn);
        frame(app, vec![]);
        let before = app.image_view;
        for overlay in (0..3).filter(|&overlay| overlay != 1) {
            match overlay {
                0 => app.palette_open = true,
                _ => app.thumbnail_view_open = true,
            }
            frame_input(app, egui::Modifiers::CTRL, wheel(start));
            if overlay == 0 {
                assert_ne!(
                    app.image_view, before,
                    "uncovered video accepts palette-exterior wheel input"
                );
                app.image_view = before;
            } else {
                assert_eq!(app.image_view, before, "overlay {overlay}");
            }
            app.palette_open = false;

            app.thumbnail_view_open = false;
            frame(app, vec![]);
        }
        app.dispatch(CommandId::FreeRotateVideo);
        frame_input(app, egui::Modifiers::CTRL, wheel(start));
        assert_eq!(app.image_view, before, "modal blocks background zoom");
        let token = app.video_rotation_dialog.as_ref().expect("dialog").token;
        app.handle_ui_action(UiAction::FinishVideoRotation(token, None));
        frame(app, vec![]);
        frame(app, vec![]);
        assert_eq!(
            app.image_view, before,
            "angle preview returns to zoomed view"
        );
        if software && *scale == 1.0 {
            let source = app.path.clone().expect("source");
            let baseline = source.with_file_name("rotated.mp4");
            let target = source.with_file_name("zoomed-view.mp4");
            let tab = app.tabs.active().expect("tab").id;
            towavue_runtime_windows::export_media(&towavue_runtime_windows::ExportRequest {
                source,
                target: target.clone(),
                kind: MediaKind::Video,
                operations: app.edits[&tab].operations().to_vec(),
                hardware_encode: false,
                video_track: None,
            })
            .expect("export while zoomed");
            let frames = |path: &std::path::Path| {
                let mut frames = Vec::new();
                towavue_runtime_windows::decode_file(path, |output| {
                    if let towavue_runtime_windows::DecodeOutput::Video(frame) = output {
                        frames.push((frame.width, frame.height, frame.rgba));
                    }
                    true
                })
                .expect("reopen export");
                frames
            };
            let expected = frames(&baseline);
            assert_eq!(expected.len(), 5);
            assert_eq!(
                frames(&target),
                expected,
                "display zoom does not crop saved pixels"
            );
        }
        app.dispatch(CommandId::ToggleTimeline);
        frame(app, vec![]);
        let closed = app.image_view;
        app.dispatch(CommandId::ActualSize);
        frame_input(app, egui::Modifiers::CTRL, wheel(start));
        assert_ne!(
            app.image_view.zoom, closed.zoom,
            "viewing zoom remains usable"
        );
        app.dispatch(CommandId::FitToWindow);
        frame(app, vec![]);
        assert_eq!(
            app.image_view.zoom,
            ZoomMode::Fit,
            "Fit recovers zoom after closing the timeline"
        );
        assert_eq!(app.image_view.pan, (0.0, 0.0));
        let closed = app.image_view;
        app.fullscreen = true;
        frame(app, vec![]);
        assert_eq!(
            app.image_view, closed,
            "fullscreen retains the physical zoom and pan"
        );
        assert_eq!(app.image_viewport, egui::vec2(640.0, 480.0));
        app.fullscreen = false;
        app.dispatch(CommandId::ToggleTimeline);
        frame(app, vec![]);
        app.image_view.pan = (10_000.0, 10_000.0);
        frame(app, vec![]);
        assert!(
            app.video_rect.is_some(),
            "stale offscreen pan is brought back into bounds"
        );
        frame(
            app,
            vec![egui::Event::PointerMoved(start), secondary(start, true)],
        );
        assert!(
            app.view_drag.is_none(),
            "Fit does not allow an unneeded pan"
        );
        app.cancel_view_drag();
        frame(app, vec![secondary(start, false)]);
        app.dispatch(CommandId::FitToWindow);
        frame(app, vec![]);
        assert!(app.video_rect.is_some());
    }
    context.set_pixels_per_point(density);
    app.image_view = saved_view;
    frame(app, vec![]);
    frame(app, vec![]);
    assert_eq!(app.edits, history);
    assert_eq!(app.generation, generation);
    if software {
        assert_eq!(app.current_position(), position);
    }
    if !software {
        assert_eq!(
            app.session
                .as_ref()
                .expect("hardware")
                .metrics()
                .cpu_transfer_count,
            0
        );
    }
    eprintln!(
        "PASS video view: cursor zoom, clipped UV, pan/cancel, commands, overlay/modal/timeline ownership, offscreen recovery and unchanged edits/generation"
    );
}
