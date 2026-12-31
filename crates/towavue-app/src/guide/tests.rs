use super::*;
use egui::accesskit::{Action, ActionRequest, Role, TreeId};

mod visual;

fn click(target_node: egui::accesskit::NodeId) -> egui::Event {
    egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node,
        data: None,
    })
}

#[test]
fn localized_guide_uses_live_bindings_and_only_start_rows_are_actions() {
    let mut bindings = shortcuts::defaults();
    let rows = tips(&bindings);
    assert_eq!(rows[0].1, "Ctrl+P / Ctrl+T");
    assert!(rows[3].1.ends_with("A / D"));
    assert_eq!(rows[4].1, "Ctrl+Left / Ctrl+Right");
    bindings.set(CommandId::ToggleCommandPalette, "F8".parse().expect("key"));
    bindings.remove(CommandId::TogglePause);
    bindings.remove(CommandId::OpenFolder);
    assert_eq!(rows[11], (Text::GuideExpandedMedia, "E".into(), false));
    bindings.set(CommandId::ToggleExpandedMedia, "F9".parse().expect("key"));
    assert_eq!(tips(&bindings)[11].1, "F9");
    bindings.remove(CommandId::ToggleExpandedMedia);
    assert!(tips(&bindings)[11].1.is_empty());
    assert_eq!(tips(&bindings)[12].0, Text::GuideVideoMouse);
    bindings.set(CommandId::ToggleExpandedMedia, "E".parse().expect("key"));
    for language in [
        Language::English,
        Language::Japanese,
        Language::Spanish,
        Language::Russian,
    ] {
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(chrome::style);
        let frame = |events, enabled| {
            let mut choice = None;
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(720., 1000.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    choice = show(ui, language, &bindings, enabled);
                },
            );
            (output, choice)
        };
        frame(vec![], true);
        let (output, _) = frame(vec![], true);
        let tree = output.platform_output.accesskit_update.expect("tree");
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::Button)
                .count(),
            START.len()
        );
        for text in ["F8", "E", Text::GuideExpandedMedia.in_language(language)] {
            assert!(
                output.shapes.iter().any(|s| {
                    matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == text)
                }),
                "missing guide text: {text}"
            );
        }
        for id in START {
            let label = towavue_core::localization::command_text(id).in_language(language);
            let target = crate::video_rotation::tests::node(&tree, label);
            assert_eq!(frame(vec![click(target)], true).1, Some(id));
        }
        assert!(tree.nodes.iter().all(|(_, n)| n.role() != Role::Dialog));
    }
}

#[test]
fn help_reuses_gallery_and_returns_to_the_same_projection() {
    use crate::audio_export::tests::frame;
    let Some(root) = crate::tests::isolated_test_root(
        "guide::tests::help_reuses_gallery_and_returns_to_the_same_projection",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    app.ui_context = Some(context);
    let size = vec2(720., 880.);
    let visible = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))
    };
    let first = frame(&mut app, size, vec![]);
    assert!(visible(&first, "Welcome to towavue"));
    assert!(visible(
        &first,
        Text::GalleryDrop.in_language(app.language())
    ));
    assert!(!app.modal_input_blocked());
    let check_search = |app: &mut Application<_>| {
        app.process_shortcut("Ctrl+F".parse().expect("search shortcut"));
        let output = frame(app, size, vec![]);
        assert!(visible(&output, "Welcome to towavue"));
        assert!(
            !app.ui_context
                .as_ref()
                .expect("UI context")
                .text_edit_focused()
        );
        let tree = output.platform_output.accesskit_update.expect("tree");
        assert!(tree.nodes.iter().all(|(_, node)| node.label() != Some(Text::MenuSearch.in_language(app.language()))));
    };
    check_search(&mut app);
    app.gallery_paths.push(root.join("test.png"));
    app.gallery_listing.invalidate();
    app.gallery_search = "no-match".into();
    assert!(!visible(
        &frame(&mut app, size, vec![]),
        "Welcome to towavue"
    ));
    let gallery = app.tabs.gallery();
    app.dispatch(CommandId::OpenReference);
    assert!(app.reference_active());
    let reference = app.tabs.active_id().expect("Reference");
    let count = app.tabs.len();
    app.dispatch_command(CommandId::Welcome, true);
    assert_eq!(app.tabs.active_id(), gallery);
    assert_eq!(app.tabs.len(), count);
    assert!(!app.modal_input_blocked());
    let help = frame(&mut app, size, vec![]);
    assert!(visible(&help, "Welcome to towavue"));
    check_search(&mut app);
    let back = crate::video_rotation::tests::node(
        &help.platform_output.accesskit_update.expect("tree"),
        Text::GuideReturn.in_language(app.language()),
    );
    frame(&mut app, size, vec![click(back)]);
    assert!(!visible(
        &frame(&mut app, size, vec![]),
        "Welcome to towavue"
    ));
    assert_eq!(app.gallery_search, "no-match");
    assert_eq!(app.tabs.active_id(), gallery);
    app.dispatch(CommandId::Welcome);
    assert!(app.gallery_guide);
    app.activate_tab(reference);
    assert!(app.reference_active());
    app.activate_tab(gallery.expect("Gallery"));
    assert!(app.gallery_guide);
    assert!(visible(
        &frame(&mut app, size, vec![]),
        "Welcome to towavue"
    ));
    app.dispatch(CommandId::OpenGallery);
    assert!(app.gallery_guide);

    let path = root.join("opened.png");
    std::fs::write(&path, []).expect("media placeholder");
    app.open_external(path, false);
    assert!(app.gallery_guide);
    let media = app.tabs.active_id().expect("media");
    app.dispatch(CommandId::OpenGallery);
    assert!(app.gallery_guide);
    app.activate_tab(media);
    app.activate_tab(gallery.expect("Gallery"));
    assert!(app.gallery_guide);
    app.close_tab_unchecked(gallery.expect("Gallery"));
    assert!(!app.gallery_guide);
    app.dispatch(CommandId::OpenGallery);
    assert!(!app.gallery_guide);
}

#[test]
fn short_view_scrolls_from_logo_to_final_tip() {
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    let bindings = shortcuts::defaults();
    for density in [1., 1.25, 2.] {
        context.set_pixels_per_point(density);
        let frame = |delta| {
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(60., 60.))];
            if delta != 0. {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    delta: vec2(0., delta),
                    modifiers: egui::Modifiers::NONE,
                });
            }
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320., 240.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show(ui, Language::English, &bindings, true);
                },
            )
        };
        let visible = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label && s.clip_rect.intersects(Rect::from_min_size(t.pos,t.galley.size()))))
        };
        frame(0.);
        let start = frame(2000.);
        assert!(visible(&start, "Welcome to towavue"));
        let tree = start.platform_output.accesskit_update.expect("tree");
        let bar = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::ScrollBar)
            .and_then(|(_, node)| node.bounds())
            .expect("guide scrollbar");
        assert!(
            (bar.x1 - 312.).abs() <= 1. && (bar.y0 - 8.).abs() <= 1.,
            "{bar:?}"
        );
        assert!((bar.y1 - 224.).abs() <= 1., "{bar:?}");
        let y = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Welcome to towavue" => {
                        assert!(
                            s.clip_rect.top() <= 0. && s.clip_rect.bottom() >= 240.,
                            "the inset track must not clip page content: {:?}",
                            s.clip_rect
                        );
                        Some(t.pos.y)
                    }
                    _ => None,
                })
                .expect("header")
        };
        let before = y(&frame(0.));
        let after = y(&frame(-16.));
        assert!((before - after - 16.).abs() < 1.);
        assert_eq!(after, y(&frame(0.)), "no inertia after the wheel event");
        let _ = context.run_ui(Default::default(), |_| {});
        assert_eq!(after, y(&frame(0.)), "preserve scroll across a tab switch");
        let end = frame(-2000.);
        assert!(!visible(&end, "Welcome to towavue"));
        assert!(visible(
            &end,
            Text::GuideVideo.in_language(Language::English)
        ));
    }
}
