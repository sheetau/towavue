use crate::audio_export::tests::frame;
use crate::video_rotation::tests::node;
use crate::*;

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn action(target: egui::accesskit::NodeId, action: egui::accesskit::Action) -> egui::Event {
    egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: target,
        data: None,
    })
}

fn setup(root: &Path) -> Application<fn(AppEvent)> {
    let mut app = Application::new(None, (|_| {}) as fn(AppEvent)).expect("app");
    let context = fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    app.ui_context = Some(context);
    for name in ["first.png", "second.png", "third.png"] {
        app.tabs.open_new(root.join(name), MediaKind::Image);
    }
    app.tabs
        .close_gallery(app.tabs.gallery().expect("media-only fixture"));
    app.path = Some(root.join("third.png"));
    app.media_kind = Some(MediaKind::Image);
    app
}

fn tree(
    app: &mut Application<fn(AppEvent)>,
    events: Vec<egui::Event>,
) -> egui::accesskit::TreeUpdate {
    frame(app, egui::vec2(640.0, 480.0), events)
        .platform_output
        .accesskit_update
        .expect("tree")
}

fn settle(app: &mut Application<fn(AppEvent)>) -> egui::accesskit::TreeUpdate {
    tree(app, vec![]);
    tree(app, vec![]);
    tree(app, vec![])
}

#[test]
fn tab_context_keyboard_and_accessibility_open_the_focused_tab_and_escape_restores_origin() {
    let Some(root) = tests::isolated_test_root(
        "tab_menu::keyboard_tests::tab_context_keyboard_and_accessibility_open_the_focused_tab_and_escape_restores_origin",
    ) else {
        return;
    };
    for label in ["first.png", "Close tab: first.png"] {
        for mode in 0..3 {
            let mut app = setup(&root);
            let context = app.ui_context.clone().expect("context");
            let active = app.tabs.active().expect("active").id;
            let origin = node(&settle(&mut app), label);
            tree(
                &mut app,
                vec![action(origin, egui::accesskit::Action::Focus)],
            );
            settle(&mut app);
            let event = match mode {
                0 => key(egui::Key::F10, egui::Modifiers::SHIFT),
                1 => super::context_key_event(
                    &WinitKey::Named(NamedKey::ContextMenu),
                    ModifiersState::empty(),
                    true,
                    false,
                )
                .expect("native key mapping"),
                _ => action(origin, egui::accesskit::Action::ShowContextMenu),
            };
            tree(&mut app, vec![egui::Event::PointerGone, event]);
            let menu = settle(&mut app);
            assert!(egui::Popup::is_any_open(&context), "{label} mode {mode}");
            assert_eq!(app.tabs.active().expect("unchanged active").id, active);
            assert_eq!(app.tabs.tabs().len(), 3);
            assert!(app.pending_guard.is_none() && app.edits.is_empty());
            let left = menu
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.label()
                        .is_some_and(|l| l.starts_with("Close tabs to the left"))
                })
                .expect("left action");
            assert!(
                left.1.is_disabled(),
                "target is first tab, not active third"
            );
            assert_eq!(
                menu.focus,
                menu.nodes
                    .iter()
                    .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Close tab ")))
                    .expect("close action")
                    .0
            );
            tree(
                &mut app,
                vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
            );
            assert!(!egui::Popup::is_any_open(&context));
            assert_eq!(settle(&mut app).focus, origin);
        }
    }
}

#[test]
fn tab_context_rejects_modified_repeated_and_covered_requests() {
    let Some(root) = tests::isolated_test_root(
        "tab_menu::keyboard_tests::tab_context_rejects_modified_repeated_and_covered_requests",
    ) else {
        return;
    };
    for modifiers in [
        ModifiersState::SHIFT,
        ModifiersState::CONTROL,
        ModifiersState::ALT,
        ModifiersState::SUPER,
    ] {
        assert!(
            super::context_key_event(
                &WinitKey::Named(NamedKey::ContextMenu),
                modifiers,
                true,
                false
            )
            .is_none()
        );
    }
    assert!(matches!(
        super::context_key_event(
            &WinitKey::Named(NamedKey::ContextMenu),
            ModifiersState::empty(),
            false,
            false
        ),
        Some(egui::Event::Key { pressed: false, .. })
    ));
    assert!(
        super::context_key_event(
            &WinitKey::Named(NamedKey::ContextMenu),
            ModifiersState::empty(),
            true,
            true
        )
        .is_none()
    );
    assert!(
        super::context_key_event(
            &WinitKey::Named(NamedKey::F10),
            ModifiersState::empty(),
            true,
            false
        )
        .is_none()
    );
    for mode in (0..10).filter(|&mode| mode != 3) {
        let mut app = setup(&root);
        let context = app.ui_context.clone().expect("context");
        let origin = node(&settle(&mut app), "first.png");
        tree(
            &mut app,
            vec![action(origin, egui::accesskit::Action::Focus)],
        );
        settle(&mut app);
        let mut event = key(egui::Key::F10, egui::Modifiers::SHIFT);
        match mode {
            0 => {
                tree(&mut app, vec![key(egui::Key::F10, egui::Modifiers::SHIFT)]);
                settle(&mut app);
                tree(
                    &mut app,
                    vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
                );
                settle(&mut app);
                if let egui::Event::Key { repeat, .. } = &mut event {
                    *repeat = true;
                }
            }
            1 => event = key(egui::Key::F10, egui::Modifiers::NONE),
            2 => app.palette_open = true,
            4 => app.filmstrip_open = true,
            5 => app.fullscreen = true,
            6 => app.pending_guard = Some(GuardedAction::Exit),
            7 => context.set_dragged_id("foreign-drag".into()),
            9 => egui::Popup::open_id(&context, "foreign-menu".into()),
            _ => {}
        }
        let mut events = vec![event];
        if mode == 8 {
            events.insert(0, egui::Event::WindowFocused(false));
        }
        tree(&mut app, events);
        if mode == 9 {
            assert!(egui::Popup::is_id_open(&context, "foreign-menu".into()));
        } else if mode == 4 {
            assert!(
                egui::Popup::is_any_open(&context),
                "filmstrip permits tab menus"
            );
            tree(
                &mut app,
                vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
            );
            settle(&mut app);
            assert!(!egui::Popup::is_any_open(&context));
            assert!(app.filmstrip_open);
        } else {
            assert!(!egui::Popup::is_any_open(&context), "mode {mode}");
        }
        if mode >= 2 && mode != 7 && mode != 8 {
            if mode == 9 {
                egui::Popup::open_id(&context, "foreign-menu".into());
            }
            tree(
                &mut app,
                vec![action(origin, egui::accesskit::Action::ShowContextMenu)],
            );
            if mode == 9 {
                assert!(egui::Popup::is_id_open(&context, "foreign-menu".into()));
            } else if mode == 4 {
                assert!(
                    egui::Popup::is_any_open(&context),
                    "accessible tab menu over filmstrip"
                );
                assert!(app.filmstrip_open);
            } else {
                assert!(!egui::Popup::is_any_open(&context));
            }
        }
        assert_eq!(app.tabs.tabs().len(), 3);
    }
}

#[test]
fn tab_context_enter_runs_the_target_close_once_through_the_dirty_guard() {
    let Some(root) = tests::isolated_test_root(
        "tab_menu::keyboard_tests::tab_context_enter_runs_the_target_close_once_through_the_dirty_guard",
    ) else {
        return;
    };
    let mut app = setup(&root);
    let target = app.tabs.tabs()[0].id;
    app.edits
        .entry(target)
        .or_default()
        .push(EditOperation::RotateClockwise, MediaKind::Image);
    let origin = node(&settle(&mut app), "first.png");
    tree(
        &mut app,
        vec![action(origin, egui::accesskit::Action::ShowContextMenu)],
    );
    settle(&mut app);
    tree(&mut app, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    assert_eq!(app.tabs.tabs().len(), 3);
    assert_eq!(app.tabs.active().expect("guard target").id, target);
    assert!(app.pending_guard.is_some());
    assert_eq!(app.edits[&target].operations().len(), 1);
    app.resolve_guard(GuardDecision::Cancel);
    assert_eq!(settle(&mut app).focus, origin);
    assert!(app.pending_guard.is_none());
    assert!(app.closed_tabs.is_empty());
    tree(
        &mut app,
        vec![action(origin, egui::accesskit::Action::ShowContextMenu)],
    );
    settle(&mut app);
    tree(&mut app, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    assert!(app.pending_guard.is_some());
    app.resolve_guard(GuardDecision::Discard);
    let returned = settle(&mut app);
    assert_eq!(app.tabs.tabs().len(), 2);
    assert_eq!(
        returned.focus,
        node(
            &returned,
            &display_name(
                app.tabs
                    .active()
                    .expect("survivor")
                    .target
                    .current_path()
                    .expect("file-backed tab")
            )
        )
    );
}

#[test]
fn tab_context_right_click_keeps_pointer_anchor_and_keyboard_navigation_tracks_reordered_identity()
{
    let Some(root) = tests::isolated_test_root(
        "tab_menu::keyboard_tests::tab_context_right_click_keeps_pointer_anchor_and_keyboard_navigation_tracks_reordered_identity",
    ) else {
        return;
    };
    let mut app = setup(&root);
    let active = app.tabs.active().expect("active").id;
    let initial = settle(&mut app);
    let origin = node(&initial, "first.png");
    assert!(
        initial
            .nodes
            .iter()
            .find(|(id, _)| *id == origin)
            .expect("tab")
            .1
            .supports_action(egui::accesskit::Action::ShowContextMenu)
    );
    let bounds = initial
        .nodes
        .iter()
        .find(|(id, _)| *id == origin)
        .expect("tab")
        .1
        .bounds()
        .expect("bounds");
    let position = egui::pos2(
        (bounds.x0 + bounds.x1) as f32 * 0.5,
        (bounds.y0 + bounds.y1) as f32 * 0.5,
    );
    let pointer = |pressed| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    tree(
        &mut app,
        vec![egui::Event::PointerMoved(position), pointer(true)],
    );
    tree(&mut app, vec![pointer(false)]);
    let menu = settle(&mut app);
    assert_eq!(app.tabs.active().expect("unchanged active").id, active);
    let bounds = menu
        .nodes
        .iter()
        .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Close tab ")))
        .expect("close")
        .1
        .bounds()
        .expect("bounds");
    assert!(
        (bounds.x0 as f32 - position.x).abs() < 20.0,
        "anchor={position:?}, close={bounds:?}"
    );
    assert!(
        (bounds.y0 as f32 - position.y).abs() < 20.0,
        "anchor={position:?}, close={bounds:?}"
    );
    tree(
        &mut app,
        vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
    );
    assert_ne!(
        settle(&mut app).focus,
        origin,
        "pointer-opened menu does not focus its tab on Escape"
    );
    tree(
        &mut app,
        vec![action(origin, egui::accesskit::Action::Focus)],
    );
    let target = app.tabs.tabs()[0].id;
    app.tabs.reorder(target, 3);
    settle(&mut app);
    tree(
        &mut app,
        vec![
            egui::Event::PointerGone,
            key(egui::Key::F10, egui::Modifiers::SHIFT),
        ],
    );
    let menu = settle(&mut app);
    assert!(
        menu.nodes
            .iter()
            .find(|(_, n)| n
                .label()
                .is_some_and(|l| l.starts_with("Close tabs to the right")))
            .expect("right")
            .1
            .is_disabled()
    );
    for expected in [
        "Close other tabs",
        "Close all tabs",
        "Close tabs to the left",
        "Duplicate tab",
        "Add to Reference",
        "Copy file path",
    ] {
        let menu = tree(
            &mut app,
            vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        );
        let selected = menu
            .nodes
            .iter()
            .find(|(id, _)| *id == menu.focus)
            .expect("focused command");
        assert!(
            selected.1.label().is_some_and(|l| l.starts_with(expected)),
            "expected {expected}: {:?}",
            selected.1.label()
        );
    }
    tree(
        &mut app,
        vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
    );
    assert_eq!(settle(&mut app).focus, origin);
    assert_eq!(app.tabs.active().expect("active").id, active);
    assert!(app.pending_guard.is_none() && app.closed_tabs.is_empty());
}

#[test]
fn tab_context_close_restores_a_surviving_tab_or_welcome_and_compact_menus_stay_visible() {
    let Some(root) = tests::isolated_test_root(
        "tab_menu::keyboard_tests::tab_context_close_restores_a_surviving_tab_or_welcome_and_compact_menus_stay_visible",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        for width in [240.0, 480.0, 960.0] {
            let mut app = setup(&root);
            let context = app.ui_context.clone().expect("context");
            context.set_pixels_per_point(density);
            let size = egui::vec2(width, 360.0);
            for _ in 0..3 {
                frame(&mut app, size, vec![]);
            }
            let output = frame(&mut app, size, vec![]);
            let initial = output.platform_output.accesskit_update.expect("tree");
            let origin = node(&initial, "third.png");
            frame(
                &mut app,
                size,
                vec![action(origin, egui::accesskit::Action::ShowContextMenu)],
            );
            for _ in 0..3 {
                frame(&mut app, size, vec![]);
            }
            let output = frame(&mut app, size, vec![]);
            let menu = output.platform_output.accesskit_update.expect("menu");
            let close = menu
                .nodes
                .iter()
                .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Close tab ")))
                .expect("close command");
            let top = |label: &str| {
                menu.nodes
                    .iter()
                    .find(|(_, node)| node.label().is_some_and(|text| text.starts_with(label)))
                    .expect("tab command")
                    .1
                    .bounds()
                    .expect("bounds")
                    .y0
            };
            assert!(top("Close other tabs") < top("Close all tabs"));
            assert!(top("Close all tabs") < top("Close tabs to the left"));
            let bounds = close.1.bounds().expect("bounds");
            assert!(
                bounds.x0 >= 0.0
                    && bounds.x1 <= (width * density) as f64 + 1.0
                    && bounds.y0 >= 0.0
                    && bounds.y1 <= 360.0 * density as f64,
                "{bounds:?} at {width}/{density}"
            );
            frame(
                &mut app,
                size,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
            );
            assert_eq!(app.tabs.tabs().len(), 2);
            for _ in 0..3 {
                frame(&mut app, size, vec![]);
            }
            let menu = frame(&mut app, size, vec![])
                .platform_output
                .accesskit_update
                .expect("tree");
            let active = app.tabs.active().expect("surviving tab");
            assert_eq!(
                menu.focus,
                node(
                    &menu,
                    &display_name(active.target.current_path().expect("file-backed tab"))
                )
            );
        }
    }
    let mut app = setup(&root);
    let origin = node(&settle(&mut app), "third.png");
    tree(
        &mut app,
        vec![action(origin, egui::accesskit::Action::ShowContextMenu)],
    );
    let menu = settle(&mut app);
    let all = menu
        .nodes
        .iter()
        .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Close all tabs")))
        .expect("close all")
        .0;
    tree(&mut app, vec![action(all, egui::accesskit::Action::Click)]);
    let welcome = settle(&mut app);
    assert!(app.tabs.tabs().is_empty());
    assert_eq!(welcome.focus, node(&welcome, "Gallery tab"));
}

pub(crate) fn hardware_round_trip<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &mut Application<N>,
) {
    use crate::video_rotation::tests::frame;
    let history = app.edits.clone();
    let state = app.state;
    let generation = app.media_generation;
    let tab = app.tabs.active().expect("tab");
    let active = tab.id;
    let name = display_name(tab.target.current_path().expect("file-backed tab"));
    for label in [name.clone(), format!("Close tab: {name}")] {
        for mode in 0..3 {
            let origin = node(&frame(app, vec![]), &label);
            frame(app, vec![action(origin, egui::accesskit::Action::Focus)]);
            frame(app, vec![]);
            let event = match mode {
                0 => key(egui::Key::F10, egui::Modifiers::SHIFT),
                1 => super::context_key_event(
                    &WinitKey::Named(NamedKey::ContextMenu),
                    ModifiersState::empty(),
                    true,
                    false,
                )
                .expect("native mapping"),
                _ => action(origin, egui::accesskit::Action::ShowContextMenu),
            };
            frame(app, vec![egui::Event::PointerGone, event]);
            frame(
                app,
                vec![
                    super::context_key_event(
                        &WinitKey::Named(NamedKey::ContextMenu),
                        ModifiersState::empty(),
                        false,
                        false,
                    )
                    .expect("release"),
                ],
            );
            frame(app, vec![]);
            let menu = frame(app, vec![]);
            assert!(
                menu.nodes
                    .iter()
                    .any(|(_, n)| n.label().is_some_and(|l| l.starts_with("Close tab ")))
            );
            frame(app, vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
            let tree = frame(app, vec![]);
            assert_eq!(tree.focus, origin);
            assert!(!egui::Popup::is_any_open(
                app.ui_context.as_ref().expect("context")
            ));
        }
    }
    assert_eq!(app.tabs.active().expect("tab").id, active);
    assert_eq!(app.edits, history);
    assert_eq!(app.state, state);
    assert_eq!(app.media_generation, generation);
    assert_eq!(
        app.session
            .as_ref()
            .expect("session")
            .metrics()
            .cpu_transfer_count,
        0
    );
    eprintln!(
        "PASS hardware tab context: keyboard/Menu key/UIA from tab and close, Escape focus, unchanged history/transport and CPU transfers 0"
    );
}

#[test]
fn tab_context_mute_targets_unopened_media_and_disables_unrelated_tabs() {
    let Some(root) = tests::isolated_test_root(
        "tab_menu::keyboard_tests::tab_context_mute_targets_unopened_media_and_disables_unrelated_tabs",
    ) else {
        return;
    };
    let mut app = setup(&root);
    let active = app.tabs.active_id().expect("active image");
    let audio = app.tabs.open_new(root.join("audio.wav"), MediaKind::Audio);
    app.seed_playback_volume(audio);
    let video = app.tabs.open_new(root.join("video.mp4"), MediaKind::Video);
    app.seed_playback_volume(video);
    let gallery = app.tabs.open_gallery();
    app.tabs.activate(active);
    let history = app.edits.clone();
    let generation = app.media_generation;
    for (id, label, eligible) in [
        (audio, "audio.wav", true),
        (video, "video.mp4", true),
        (active, "third.png", false),
        (gallery, "Gallery tab", false),
    ] {
        let origin = node(&settle(&mut app), label);
        tree(
            &mut app,
            vec![action(origin, egui::accesskit::Action::ShowContextMenu)],
        );
        let menu = settle(&mut app);
        let (target, button) = menu
            .nodes
            .iter()
            .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Mute tab")))
            .expect("mute entry always present");
        assert_eq!(button.is_disabled(), !eligible);
        tree(
            &mut app,
            vec![action(*target, egui::accesskit::Action::Click)],
        );
        assert_eq!(app.tab_mute_state(id), eligible.then_some(true));
        egui::Popup::close_all(app.ui_context.as_ref().expect("context"));
        if eligible {
            tree(
                &mut app,
                vec![action(origin, egui::accesskit::Action::ShowContextMenu)],
            );
            let menu = settle(&mut app);
            let (target, button) = menu
                .nodes
                .iter()
                .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Unmute tab")))
                .expect("muted state changes the action");
            assert!(!button.is_disabled());
            tree(
                &mut app,
                vec![action(*target, egui::accesskit::Action::Click)],
            );
            assert_eq!(app.tab_mute_state(id), Some(false));
        }
        assert_eq!(app.tabs.active_id(), Some(active));
        assert_eq!(app.media_generation, generation);
        assert_eq!(app.edits, history);
        assert!(
            app.session.is_none() && app.retained_playback.is_empty(),
            "context action neither loads nor starts background playback"
        );
        assert!(app.pending_guard.is_none());
    }
    app.tabs.close(audio);
    app.dispatch_tab_command(audio, CommandId::ToggleMute);
    assert_eq!(app.tab_mute_state(audio), None, "stale target is harmless");
}

#[test]
fn pointer_tab_command_and_window_reactivation_do_not_restore_tab_focus() {
    let Some(root) = tests::isolated_test_root(
        "tab_menu::keyboard_tests::pointer_tab_command_and_window_reactivation_do_not_restore_tab_focus",
    ) else {
        return;
    };
    for command in [CommandId::CopyFilePath, CommandId::RevealFile] {
        let mut app = setup(&root);
        let context = app.ui_context.clone().expect("context");
        let target = app.tabs.tabs()[0].id;
        let initial = settle(&mut app);
        let origin = node(&initial, "first.png");
        let center = |node: &egui::accesskit::Node| {
            let bounds = node.bounds().expect("bounds");
            egui::pos2(
                (bounds.x0 + bounds.x1) as f32 * 0.5,
                (bounds.y0 + bounds.y1) as f32 * 0.5,
            )
        };
        let pos = center(
            &initial
                .nodes
                .iter()
                .find(|(id, _)| *id == origin)
                .expect("tab")
                .1,
        );
        let pointer = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        tree(
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(pos, egui::PointerButton::Secondary, true),
            ],
        );
        tree(
            &mut app,
            vec![pointer(pos, egui::PointerButton::Secondary, false)],
        );
        let menu = settle(&mut app);
        let title = command_definitions()
            .iter()
            .find(|entry| entry.id == command)
            .expect("command")
            .title;
        let pos = center(
            &menu
                .nodes
                .iter()
                .find(|(_, node)| node.label().is_some_and(|label| label.starts_with(title)))
                .expect("menu action")
                .1,
        );
        tree(
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(pos, egui::PointerButton::Primary, true),
            ],
        );
        // Collect the exact action without opening Explorer or writing the native clipboard.
        let mut actions = Vec::new();
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 480.0),
                )),
                events: vec![pointer(pos, egui::PointerButton::Primary, false)],
                ..Default::default()
            },
            |ui| app.draw_ui(ui, &mut actions),
        );
        assert!(actions == [UiAction::TabCommand(target, command, None)]);
        if command == CommandId::CopyFilePath {
            // This only queues egui output; no native clipboard consumer runs here.
            app.handle_ui_action(actions.remove(0));
        }
        assert!(!egui::Popup::is_any_open(&context));
        tree(
            &mut app,
            vec![egui::Event::WindowFocused(false), egui::Event::PointerGone],
        );
        tree(&mut app, vec![egui::Event::WindowFocused(true)]);
        let returned = settle(&mut app);
        assert_ne!(returned.focus, origin);
        assert_eq!(
            app.tabs
                .active()
                .expect("active")
                .target
                .current_path()
                .expect("file-backed tab"),
            root.join("third.png")
        );
        assert!(
            context
                .data(|data| data.get_temp::<(TabId, egui::Id)>("tab-menu-return-focus".into()))
                .is_none()
        );
    }
}
