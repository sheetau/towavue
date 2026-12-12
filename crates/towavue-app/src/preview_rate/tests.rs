use super::*;

#[test]
fn preview_rate_commands_preserve_clean_state_history_redo_and_per_tab_values() {
    let Some(root) = crate::tests::isolated_test_root(
        "preview_rate::tests::preview_rate_commands_preserve_clean_state_history_redo_and_per_tab_values",
    ) else {
        return;
    };
    for kind in [MediaKind::Audio, MediaKind::Video] {
        let mut app = Application::new(None, |_| {}).expect("app");
        let first = app.tabs.open_new(root.join("first.mp4"), kind);
        app.media_kind = Some(kind);
        app.state = PlaybackState::Paused;
        app.media_duration = Some(Duration::from_secs(10));
        app.dispatch(CommandId::RateUp);
        assert_eq!(app.preview_rate(), 1.25);
        assert!(app.edits.is_empty());
        assert!(
            !app.status_notice()
                .expect("speed notice")
                .contains("export")
        );
        for _ in 0..30 {
            app.dispatch(CommandId::RateUp);
        }
        assert_eq!(app.preview_rate(), 4.0);
        for _ in 0..30 {
            app.dispatch(CommandId::RateDown);
        }
        assert_eq!(app.preview_rate(), 0.25);
        app.dispatch(CommandId::ResetRate);
        assert_eq!(app.preview_rate(), 1.0);
        let range =
            towavue_core::TimeRange::new(MediaTime::ZERO, media_time(Duration::from_secs(10)))
                .expect("range");
        app.push_edit(EditOperation::Timeline(
            towavue_core::TimelineEdit::ScaleVolume(range, 0.5),
        ));
        app.undo_edit(false);
        let history = app.edits[&first].clone();
        app.dispatch(CommandId::RateUp);
        assert_eq!(
            app.edits[&first], history,
            "speed preserves the redo branch"
        );
        app.undo_edit(true);
        assert_eq!(app.preview_rate(), 1.25);
        assert_eq!(app.edits[&first].state().rate, 1.0);
        let second = app.tabs.open_new(root.join("second.mp4"), kind);
        assert_eq!(app.preview_rate(), 1.0);
        app.set_preview_rate(3.0);
        app.tabs.activate(first);
        assert_eq!(app.preview_rate(), 1.25);
        app.tabs.activate(second);
        assert_eq!(app.preview_rate(), 3.0);
        app.remove_tab(second, false);
        assert!(!app.preview_rates.contains_key(&second));
        assert_eq!(app.preview_rates.get(&first), Some(&1.25));
    }
}

#[test]
fn rate_button_cycles_all_steps_and_wheel_respects_direction_limits_and_owner() {
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = crate::fonts::test_context();
    let pos = egui::pos2(40.0, 16.0);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let wheel = |y, modifiers| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, y),
        modifiers,
        phase: egui::TouchPhase::Move,
    };
    for kind in [MediaKind::Video, MediaKind::Audio] {
        let id = app.tabs.open_new("test.mp4".into(), kind);
        app.media_kind = Some(kind);
        app.state = PlaybackState::Paused;
        let mut frame = |events| {
            let mut actions = Vec::new();
            let _ = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.add_sized([80.0, 32.0], egui::Button::new("Rate"));
                    app.status_rate_input(&response, &mut actions);
                },
            );
            for action in actions {
                app.handle_ui_action(action);
            }
            app.preview_rate()
        };
        frame(vec![egui::Event::PointerMoved(pos)]);
        for tick in (5..=16).chain(1..=4) {
            frame(vec![button(true)]);
            assert_eq!(frame(vec![button(false)]), tick as f32 * STEP);
        }
        let plain = egui::Modifiers::NONE;
        assert_eq!(frame(vec![wheel(1.0, egui::Modifiers::CTRL)]), 1.0);
        assert_eq!(frame(vec![wheel(0.5, plain)]), 1.0);
        assert_eq!(frame(vec![wheel(0.5, plain)]), 1.25);
        assert_eq!(frame(vec![wheel(80.0, plain), wheel(-1.0, plain)]), 3.75);
        assert_eq!(frame(vec![wheel(-80.0, plain), wheel(1.0, plain)]), 0.5);
        assert_eq!(
            frame(vec![egui::Event::PointerGone, wheel(1.0, plain)]),
            0.5
        );
        assert!(!app.palette_open && app.edits.is_empty());
        app.handle_ui_action(UiAction::PreviewRate(id, app.media_generation + 1, 2.0));
        assert_eq!(app.preview_rate(), 0.5);
    }
}
