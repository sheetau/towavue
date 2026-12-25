use super::*;
use towavue_core::{FolderMediaItem, FolderSnapshotSource, ShellIdentity};

fn listing(root: &Path) -> FolderSnapshot {
    FolderSnapshot {
        folder_path: root.to_owned(),
        folder_identity: ShellIdentity::new(vec![]),
        items: ["current.png", "target.png"]
            .map(|name| FolderMediaItem {
                identity: ShellIdentity::new(vec![]),
                path: root.join(name),
                kind: MediaKind::Image,
            })
            .into(),
        source: FolderSnapshotSource::LiveExplorerView,
        sort_columns: vec![],
        generation: 1,
        captured_at: std::time::SystemTime::UNIX_EPOCH,
    }
}

#[test]
fn original_commands_require_current_targets_and_recheck_before_publication() {
    let Some(root) = crate::tests::isolated_test_root(
        "original_files::tests::original_commands_require_current_targets_and_recheck_before_publication",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let path = root.join("current.png");
    let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
    app.path = Some(path.clone());
    app.media_kind = Some(MediaKind::Image);
    app.displayed_tab = Some(tab);
    app.original_files.sequence = Some(42);
    assert_eq!(app.original_path(), Some(path.as_path()));
    assert!(!app.can_paste_files());
    let mut snapshot = listing(&root);
    app.folder_snapshot = Some(snapshot.clone());
    assert!(app.can_paste_files());
    app.shell_finished(Phase::Preview(41), Outcome::Cut);
    assert!(app.can_paste_files());
    app.shell_finished(Phase::Preview(42), Outcome::Cut);
    assert!(!app.can_paste_files());
    app.shell_finished(Phase::Preview(42), Outcome::Count(3));
    let labels = app.original_labels();
    assert!(labels.title(CommandId::PasteFiles, "Paste").contains("(3)"));
    assert_eq!(
        labels.hint(CommandId::PasteFiles, app.language()),
        Some(root.display().to_string())
    );
    let parent = root.parent().expect("test parent");
    assert!(app.paste_request(parent, 42).is_none());
    app.thumbnail_view_open = true;
    let pin = thumbnail_menu::Intent {
        owner: Some(thumbnail_menu::Owner {
            tab,
            instance: app.media_generation,
        }),
        scope: thumbnail_menu::Scope::Folder,
        path: parent.to_owned(),
        action: thumbnail_menu::Action::Folder(FolderAction::Pin(true)),
    };
    app.handle_thumbnail_menu(thumbnail_menu::Intent {
        owner: Some(thumbnail_menu::Owner {
            tab,
            instance: app.media_generation + 1,
        }),
        ..pin.clone()
    });
    assert!(!app.pinned_folders().contains(&pin.path));
    app.handle_thumbnail_menu(pin.clone());
    assert!(app.pinned_folders().contains(&pin.path));
    assert!(!app.current_folder_pinned());
    app.handle_thumbnail_menu(thumbnail_menu::Intent {
        action: thumbnail_menu::Action::Folder(FolderAction::Pin(false)),
        ..pin.clone()
    });
    assert!(!app.pinned_folders().contains(&pin.path));
    assert!(app.paste_request(&root.join("other"), 42).is_none());
    assert!(app.paste_request(parent, 41).is_none());
    let req = app.paste_request(parent, 42).expect("ancestor paste");
    assert_eq!(req.origin, root);
    assert_eq!(req.folder, parent);
    assert_eq!(
        labels.paste_hint(Some(parent)),
        parent.display().to_string()
    );
    app.original_files.pending = Some(req);
    assert!(app.paste_request(parent, 42).is_none());
    app.shell_finished(
        Phase::Publish,
        Outcome::Pasted(file_clipboard::Report {
            copied: vec![parent.join("target.png")],
            ..Default::default()
        }),
    );
    assert!(
        app.status_message
            .take()
            .expect("ancestor paste report")
            .0
            .contains(&parent.display().to_string())
    );
    assert_eq!(app.path, Some(path));
    assert!(app.pending_folder.is_none());
    snapshot.source = FolderSnapshotSource::DroppedImages;
    snapshot.items[1].path = root.join("other/target.png");
    app.folder_snapshot = Some(snapshot);
    assert!(!app.can_paste_files());
    assert!(!app.has_file_target());
    app.original_files.pending = Some(Request {
        tab,
        generation: app.media_generation,
        origin: root.clone(),
        folder: root,
        sequence: 42,
    });
    assert!(app.original_files.loading());
    app.handle_app_event(AppEvent::FilePastePrompt(true));
    assert!(app.original_files.busy());
    assert!(!app.original_files.loading());
    app.handle_app_event(AppEvent::FilePastePrompt(false));
    assert!(app.original_files.loading());
    app.shell_finished(
        Phase::Validate {
            sequence: 42,
            protected: vec![],
        },
        Outcome::Count(1),
    );
    assert!(!app.original_files.busy());
    assert!(app.status_message.is_none());
}

#[test]
fn background_menu_is_available_on_gaps_and_empty_results() {
    let Some(root) = crate::tests::isolated_test_root(
        "original_files::tests::background_menu_is_available_on_gaps_and_empty_results",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let path = root.join("current.png");
    let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
    app.path = Some(path.clone());
    app.media_kind = Some(MediaKind::Image);
    app.displayed_tab = Some(tab);
    app.thumbnail_view_open = true;
    app.folder_snapshot = Some(listing(&root));
    app.original_files.sequence = Some(42);
    app.original_files.preview = Some(Outcome::Count(3));
    for empty in [false, true] {
        let mut snapshot = listing(&root);
        if empty {
            snapshot.items.clear();
        }
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(chrome::style);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960., 576.));
        let body = rect.shrink2(egui::vec2(0., 40.));
        app.thumbnail_view.background = app.background_menu();
        let mut frame = |events| {
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |_| {
                    app.thumbnail_view.show_legacy_horizontal(
                        &context,
                        body,
                        Some(&snapshot),
                        Some(&path),
                        true,
                        &mut actions,
                    )
                },
            );
            (
                output.platform_output.accesskit_update.expect("tree"),
                actions,
            )
        };
        let press = |pos, button, pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let blank = egui::pos2(480., 80.);
        frame(press(blank, egui::PointerButton::Secondary, true));
        frame(vec![egui::Event::PointerMoved(blank + egui::vec2(50., 0.))]);
        frame(press(blank, egui::PointerButton::Secondary, false));
        assert!(
            !egui::Popup::is_any_open(&context),
            "returning to the press point after a sweep is not a click"
        );
        for point in [egui::pos2(480., 20.), egui::pos2(480., 80.)] {
            for down in [true, false] {
                assert!(
                    frame(press(point, egui::PointerButton::Secondary, down))
                        .1
                        .is_empty()
                );
            }
            assert_eq!(egui::Popup::is_any_open(&context), body.contains(point));
        }
        let (tree, _) = frame(vec![]);
        let labels: Vec<_> = tree
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label())
            .collect();
        let paste = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Paste files into folder (3)"))
            .unwrap_or_else(|| panic!("missing paste {labels:?}"));
        assert!(
            labels.contains(&"Media order")
                && labels.contains(&"Properties")
                && labels.contains(&"Pin folder")
                && labels.contains(&"Pinned folders")
                && labels.contains(&"Reveal in File Explorer"),
            "{labels:?}"
        );
        let bounds = paste.1.bounds().expect("paste row");
        let center = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        frame(press(center, egui::PointerButton::Primary, true));
        let (_, actions) = frame(press(center, egui::PointerButton::Primary, false));
        assert!(
            matches!(actions.as_slice(), [UiAction::ThumbnailViewBackground(_)]),
            "paste dispatch"
        );
    }
}

#[test]
fn folder_and_gallery_backgrounds_share_draggable_pins() {
    use egui::{Event, PointerButton, pos2};
    let Some(root) = crate::tests::isolated_test_root(
        "original_files::tests::folder_and_gallery_backgrounds_share_draggable_pins",
    ) else {
        return;
    };
    for gallery in [false, true] {
        let mut app = Application::new(None, |_| {}).expect("app");
        let path = root.join("current.png");
        let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
        app.path = Some(path);
        app.media_kind = Some(MediaKind::Image);
        app.displayed_tab = Some(tab);
        app.thumbnail_view_open = true;
        app.folder_snapshot = Some(listing(&root));
        app.thumbnail_header.set_gallery(gallery);
        let first = root.join("First");
        let second = root.join("Second");
        app.set_folder_pin(first.clone(), true);
        app.set_folder_pin(second.clone(), true);
        let ctx = crate::fonts::test_context();
        ctx.enable_accesskit();
        ctx.global_style_mut(chrome::style);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut frame = |events| {
            let menu = app.background_menu().expect("background");
            let mut actions = Vec::new();
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960., 576.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response =
                        ui.interact(ui.max_rect(), ui.id().with("body"), egui::Sense::hover());
                    menu.show(ui, &response, &[], &mut actions);
                },
            );
            for action in actions {
                app.handle_ui_action(action);
            }
            out.platform_output
                .accesskit_update
                .expect("tree")
                .nodes
                .into_iter()
                .filter_map(|(_, node)| {
                    let r = node.bounds()?;
                    Some((
                        node.label()?.to_owned(),
                        pos2((r.x0 + r.x1) as f32 / 2., (r.y0 + r.y1) as f32 / 2.),
                    ))
                })
                .collect::<std::collections::HashMap<_, _>>()
        };
        let button = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let point = pos2(150., 140.);
        frame(vec![]);
        for down in [true, false] {
            frame(vec![
                Event::PointerMoved(point),
                button(point, PointerButton::Secondary, down),
            ]);
        }
        frame(vec![]);
        let root_menu = frame(vec![]);
        if gallery {
            assert!(
                !root_menu.contains_key("Pinned folders") && !root_menu.contains_key("Media order")
            );
        } else {
            let parent = root_menu["Pinned folders"];
            assert!(root_menu["Pin folder"].y < parent.y);
            frame(vec![Event::PointerMoved(parent)]);
            frame(vec![button(parent, PointerButton::Primary, true)]);
            frame(vec![button(parent, PointerButton::Primary, false)]);
            frame(vec![]);
        }
        let pins = frame(vec![]);
        let start = pins["First"];
        let end = pins["Second"];
        frame(vec![
            Event::PointerMoved(start),
            button(start, PointerButton::Primary, true),
        ]);
        frame(vec![Event::PointerMoved(end)]);
        frame(vec![]);
        frame(vec![button(end, PointerButton::Primary, false)]);
        let after = frame(vec![]);
        assert!(after["Second"].y < after["First"].y);
        assert_eq!(*app.pinned_folders(), vec![second, first]);
    }
}
