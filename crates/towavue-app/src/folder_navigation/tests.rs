use super::folder_name;
use crate::*;

fn settle<N: Fn(AppEvent) + Send + Sync + 'static>(app: &mut Application<N>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.pending_folder.is_some() {
        app.finish_folder_load();
        assert!(Instant::now() < deadline, "folder navigation delivery");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn related_folder_navigation_wraps_and_preserves_dirty_and_stale_owners() {
    let Some(root) = tests::isolated_test_root(
        "folder_navigation::tests::related_folder_navigation_wraps_and_preserves_dirty_and_stale_owners",
    ) else {
        return;
    };
    let a = root.join("a").join("first.bmp");
    let b = root.join("b").join("second.bmp");
    for path in [&a, &b] {
        std::fs::create_dir(path.parent().expect("fixture parent")).expect("folder");
        tab_transfer::tests::bitmap(path);
    }
    std::fs::create_dir(root.join("empty")).expect("empty sibling");
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(fonts::test_context());
    let tab =
        tab_transfer::tests::install(&mut app, b.clone(), tab_transfer::tests::decoded(false));
    app.push_visual_edit(EditOperation::RotateClockwise);
    let edits = app.edits[&tab].clone();
    app.thumbnail_view_open = true;
    app.shortcuts.set(
        CommandId::NextFolder,
        "Ctrl+J A".parse().expect("folder chord"),
    );
    let context = app.ui_context.as_ref().expect("context").clone();
    let _ = context.run_ui(egui::RawInput::default(), |ui| {
        ui.button("ThumbnailView control").request_focus();
    });
    for key in ["Ctrl+J", "A"] {
        let stroke = key.parse().expect("shortcut");
        assert!(app.owns_focused_shortcut(&stroke));
        app.process_shortcut(stroke);
    }
    assert_eq!(app.path.as_ref(), Some(&b), "retain media during lookup");
    let pending = app.pending_folder.as_ref().expect("pending lookup").0;
    app.refresh_folder_snapshot_from_disk();
    assert_eq!(
        app.pending_folder.as_ref().expect("pending lookup").0,
        pending
    );
    settle(&mut app);
    assert!(
        matches!(&app.pending_guard, Some(GuardedAction::NavigateFromFolder(path, _, _)) if path == &a)
    );
    app.resolve_guard(GuardDecision::Cancel);
    assert!(app.thumbnail_view_open, "cancel retains ThumbnailView");
    assert_eq!(app.path.as_ref(), Some(&b));
    assert_eq!(app.edits[&tab], edits);

    app.dispatch(CommandId::NextFolder);
    app.media_generation = app.media_generation.wrapping_add(1);
    settle(&mut app);
    assert!(
        app.pending_guard.is_none(),
        "stale generation cannot prompt"
    );
    assert_eq!(app.path.as_ref(), Some(&b));
    assert_eq!(app.edits[&tab], edits);

    app.dispatch(CommandId::NextFolder);
    settle(&mut app);
    app.resolve_guard(GuardDecision::Discard);
    settle(&mut app);
    assert_eq!(app.path.as_ref(), Some(&a));
    assert_eq!(app.tabs.active_id(), Some(tab));
    assert!(
        app.thumbnail_view_open,
        "folder replacement retains ThumbnailView"
    );
    app.dispatch(CommandId::PreviousFolder);
    settle(&mut app);
    assert_eq!(app.path.as_ref(), Some(&b), "reverse traversal wraps too");
    assert!(app.thumbnail_view_open);
    app.dispatch(CommandId::ParentFolder);
    settle(&mut app);
    assert_eq!(app.path.as_ref(), Some(&b), "empty immediate parent stays");
    assert!(app.pending_guard.is_none());
    assert_eq!(
        app.status_message.as_ref().expect("empty-folder notice").0,
        towavue_core::localization::formatted::no_folder_media(app.language(), &folder_name(&root)),
    );

    app.dispatch(CommandId::NextFolder);
    app.activate_tab(app.tabs.gallery().expect("Gallery"));
    settle(&mut app);
    assert!(app.path.is_none(), "late lookup cannot replace another tab");
    assert!(app.pending_guard.is_none());
}

#[test]
fn related_folder_discovery_reuses_open_folder_and_handles_a_destination_becoming_empty() {
    let Some(root) = tests::isolated_test_root(
        "folder_navigation::tests::related_folder_discovery_reuses_open_folder_and_handles_a_destination_becoming_empty",
    ) else {
        return;
    };
    let source = root.join("a").join("source.bmp");
    let target = root.join("b").join("target.bmp");
    for path in [&source, &target] {
        std::fs::create_dir(path.parent().expect("fixture parent")).expect("folder");
        tab_transfer::tests::bitmap(path);
    }
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(fonts::test_context());
    let tab = tab_transfer::tests::install(
        &mut app,
        source.clone(),
        tab_transfer::tests::decoded(false),
    );
    app.push_visual_edit(EditOperation::RotateClockwise);
    let edits = app.edits[&tab].clone();
    app.dispatch(CommandId::NextFolder);
    let deadline = Instant::now() + Duration::from_secs(30);
    let result = loop {
        if let Some(result) = app.folder_order.take_navigation() {
            break result;
        }
        assert!(Instant::now() < deadline, "path-only delivery");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(result.target.as_deref().ok(), target.parent());
    assert!(
        app.folder_order.take_completed().is_none(),
        "no duplicate media listing"
    );
    std::fs::remove_file(&target).expect("remove owned media after discovery");
    app.finish_folder_navigation(result);
    assert!(
        matches!(app.pending_folder, Some((_, FolderIntent::OpenReplacing(Some(owner), _, _))) if owner == tab)
    );
    settle(&mut app);
    assert_eq!(app.path.as_ref(), Some(&source));
    assert_eq!(app.edits[&tab], edits);
    assert!(app.pending_guard.is_none());
    assert_eq!(
        app.status_message
            .as_ref()
            .expect("ordinary empty-folder notice")
            .0,
        towavue_core::localization::formatted::no_folder_media(app.language(), "b"),
    );
}

#[test]
fn folder_notices_use_names_and_distinguish_missing_children_from_empty_children() {
    let Some(root) = tests::isolated_test_root(
        "folder_navigation::tests::folder_notices_use_names_and_distinguish_missing_children_from_empty_children",
    ) else {
        return;
    };
    let folder = root.join("album");
    std::fs::create_dir(&folder).expect("fixture");
    let file = folder.join("first.bmp");
    tab_transfer::tests::bitmap(&file);
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(fonts::test_context());
    tab_transfer::tests::install(&mut app, file.clone(), tab_transfer::tests::decoded(false));
    for language in [
        localization::Language::English,
        localization::Language::Japanese,
    ] {
        // Verify both localized templates through the same failure mapping.
        app.language_settings.display = language;
        localization::set_language(app.ui_context.as_ref().expect("context"), language);
        app.dispatch(CommandId::FirstChildFolder);
        settle(&mut app);
        assert_eq!(app.path.as_ref(), Some(&file));
        assert_eq!(
            app.status_message.as_ref().expect("boundary notice").0,
            towavue_core::localization::formatted::no_child_folder(language, "album")
        );
    }
    let empty = folder.join("empty");
    std::fs::create_dir(&empty).expect("fixture");
    app.dispatch(CommandId::FirstChildFolder);
    settle(&mut app);
    assert_eq!(
        app.status_message.as_ref().expect("empty children").0,
        towavue_core::localization::formatted::no_child_folder_media(app.language(), "album")
    );
    app.open_folder_path(empty);
    settle(&mut app);
    assert_eq!(app.path.as_ref(), Some(&file));
    assert_eq!(
        app.status_message.as_ref().expect("empty folder").0,
        towavue_core::localization::formatted::no_folder_media(app.language(), "empty")
    );
}

#[test]
fn palette_folder_open_keeps_the_browser_across_new_and_existing_tabs() {
    let Some(root) = tests::isolated_test_root(
        "folder_navigation::tests::palette_folder_open_keeps_the_browser_across_new_and_existing_tabs",
    ) else {
        return;
    };
    let a = root.join("a");
    let b = root.join("b");
    for folder in [&a, &b] {
        std::fs::create_dir(folder).expect("fixture");
    }
    tab_transfer::tests::bitmap(&a.join("first.bmp"));
    // Only audio folders reuse an existing tab. One silent PCM sample is enough.
    std::fs::write(
        b.join("first.wav"),
        b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0",
    ).expect("audio fixture");
    let mut app = Application::new(None, |_| {}).expect("app");
    let open = |folder: &Path| {
        menu::RecentAction::Open(
            folder.to_owned(),
            towavue_runtime_windows::RecentKind::Folder,
            menu::OpenTarget::Tab,
        )
    };
    app.handle_recent_action(open(&a));
    settle(&mut app);
    assert!(!app.thumbnail_view_open);
    let first = app.tabs.active_id().expect("first tab");
    app.show_browser(true);
    app.handle_recent_action(open(&b));
    settle(&mut app);
    assert_ne!(app.tabs.active_id(), Some(first));
    assert!(app.thumbnail_view_open && !app.gallery_view_active());

    app.close_thumbnail_view();
    app.activate_tab(first);
    settle(&mut app);
    assert!(app.gallery_view_active(), "sender keeps Gallery");
    app.show_browser(false);
    app.handle_recent_action(open(&b));
    settle(&mut app);
    assert_eq!(app.tabs.tabs().len(), 2);
    assert!(app.thumbnail_view_open && !app.gallery_view_active());

    app.show_browser(true);
    app.handle_recent_action(open(&b));
    settle(&mut app);
    assert!(app.thumbnail_view_open && !app.gallery_view_active());
    app.handle_recent_action(menu::RecentAction::Open(
        a.clone(),
        towavue_runtime_windows::RecentKind::Folder,
        menu::OpenTarget::Replace,
    ));
    settle(&mut app);
    assert_eq!(
        app.path.as_deref().and_then(Path::parent),
        Some(a.as_path())
    );
    assert_eq!(app.tabs.tabs().len(), 2);
    assert!(app.thumbnail_view_open && !app.gallery_view_active());

    let c = root.join("c");
    std::fs::create_dir(&c).expect("fixture");
    tab_transfer::tests::bitmap(&c.join("first.bmp"));
    app.handle_recent_action(open(&c));
    app.close_thumbnail_view();
    settle(&mut app);
    assert!(!app.thumbnail_view_open, "closing during lookup wins");
}

#[test]
fn folder_open_and_navigation_start_at_shell_first_after_visiting_a_later_item() {
    let Some(root) = tests::isolated_test_root(
        "folder_navigation::tests::folder_open_and_navigation_start_at_shell_first_after_visiting_a_later_item",
    ) else {
        return;
    };
    let a = root.join("a");
    let b = root.join("b");
    for folder in [&a, &b] {
        std::fs::create_dir(folder).expect("fixture");
        for name in ["page10.bmp", "page2.bmp", "page1.bmp"] {
            tab_transfer::tests::bitmap(&folder.join(name));
        }
    }
    let mut app = Application::new(None, |_| {}).expect("app");
    app.open_folder_path(a.clone());
    settle(&mut app);
    let first = app.folder_snapshot.as_ref().expect("order").items[0]
        .path
        .clone();
    assert_eq!(app.path.as_ref(), Some(&first));
    let later = app.folder_snapshot.as_ref().expect("order").items[2]
        .path
        .clone();
    app.navigate_to_unchecked(later.clone());
    settle(&mut app);
    assert_eq!(app.path.as_ref(), Some(&later));
    app.show_browser(true);
    assert!(app.gallery_view_active());
    app.dispatch(CommandId::NextFolder);
    settle(&mut app);
    assert!(app.thumbnail_view_open && !app.gallery_view_active());
    assert_eq!(
        app.path.as_ref(),
        Some(&app.folder_snapshot.as_ref().expect("order").items[0].path)
    );
    assert_eq!(
        app.path.as_deref().and_then(Path::parent),
        Some(b.as_path())
    );
    app.dispatch(CommandId::PreviousFolder);
    settle(&mut app);
    assert_eq!(
        app.path.as_ref(),
        Some(&first),
        "no folder-position restoration"
    );
    app.navigate_to_unchecked(later);
    settle(&mut app);
    app.open_folder_path(a);
    settle(&mut app);
    assert_eq!(
        app.path.as_ref(),
        Some(&first),
        "Open folder also starts at the Shell head"
    );
}

#[test]
fn name_fallback_notice_survives_folder_replacement_guard() {
    let Some(root) = tests::isolated_test_root(
        "folder_navigation::tests::name_fallback_notice_survives_folder_replacement_guard",
    ) else {
        return;
    };
    let a = root.join("a");
    let b = root.join("b");
    for folder in [&a, &b] {
        std::fs::create_dir(folder).expect("fixture");
        tab_transfer::tests::bitmap(&folder.join("image.bmp"));
    }
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(fonts::test_context());
    tab_transfer::tests::install(
        &mut app,
        a.join("image.bmp"),
        tab_transfer::tests::decoded(false),
    );
    app.push_visual_edit(EditOperation::RotateClockwise);
    // Deliver an already resolved directory fallback; the destination's media
    // enumeration succeeds natively, so only the guarded intent retains notice.
    app.pending_folder = Some((
        77,
        FolderIntent::Related(app.tabs.active_id(), app.media_generation),
    ));
    app.finish_folder_navigation(towavue_runtime_windows::FolderNavigationResult {
        generation: 77,
        target: Ok(b.clone()),
        searched_folder: root,
        used_name_fallback: true,
    });
    settle(&mut app);
    assert!(matches!(
        app.pending_guard,
        Some(GuardedAction::NavigateFromFolder(_, _, true))
    ));
    app.resolve_guard(GuardDecision::Discard);
    settle(&mut app);
    assert_eq!(app.path.as_deref(), Some(b.join("image.bmp").as_path()));
    assert_eq!(
        app.status_message.as_ref().expect("fallback notice").0,
        localization::Text::FolderOrderFallback.in_language(app.language())
    );
    let mut snapshot = app.folder_snapshot.clone().expect("folder order");
    snapshot.source = FolderSnapshotSource::NaturalNameFallback;
    app.status_message = None;
    app.apply_folder_snapshot(snapshot);
    assert_eq!(
        app.status_message
            .as_ref()
            .expect("ordinary open/refresh fallback notice")
            .0,
        localization::Text::FolderOrderFallback.in_language(app.language())
    );
}

#[test]
fn folder_notice_names_handle_drive_and_share_roots() {
    for (path, expected) in [
        (r"C:\private\album\", "album"),
        (r"C:\", "C:"),
        (r"\\server\share\", "share"),
        (r"\\?\UNC\server\share\", "share"),
        (r"\\?\C:\", "C:"),
    ] {
        assert_eq!(folder_name(Path::new(path)), expected);
    }
}

#[test]
fn related_folder_shortcuts_require_file_backed_media() {
    for (command, key) in [
        (CommandId::PreviousFolder, "Ctrl+Alt+Left"),
        (CommandId::NextFolder, "Ctrl+Alt+Right"),
        (CommandId::ParentFolder, "Ctrl+Alt+Up"),
        (CommandId::FirstChildFolder, "Ctrl+Alt+Down"),
    ] {
        let defaults = shortcuts::defaults();
        assert_eq!(
            defaults
                .get(command)
                .expect("default folder shortcut")
                .to_string(),
            key
        );
        let definition = command_definitions()
            .iter()
            .find(|d| d.id == command)
            .expect("registered folder command");
        for kind in [MediaKind::Image, MediaKind::Video, MediaKind::Audio] {
            let context = CommandContext {
                media_kind: Some(kind),
                ..Default::default()
            };
            assert!(definition.is_enabled(context));
            assert!(!definition.is_enabled(CommandContext {
                source_untitled: true,
                ..context
            }));
        }
        assert!(!definition.is_enabled(CommandContext::default()));
    }
}

#[test]
fn opening_folder_replaces_old_notices_and_new_notices_replace_loading() {
    let Some(root) = tests::isolated_test_root(
        "folder_navigation::tests::opening_folder_replaces_old_notices_and_new_notices_replace_loading",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(fonts::test_context());
    app.set_status("Earlier notice".into());
    app.set_status("Latest notice".into());
    assert_eq!(app.status_notice().as_deref(), Some("Latest notice"));
    app.open_folder_path(root.clone());
    let opening = localization::Text::OpeningFolder.with_ellipsis(app.language());
    assert_eq!(app.status_notice().as_deref(), Some(opening.as_str()));
    app.set_status("Newer notice".into());
    assert_eq!(app.status_notice().as_deref(), Some("Newer notice"));
    settle(&mut app);
    assert_eq!(
        app.status_notice(),
        Some(towavue_core::localization::formatted::no_folder_media(
            app.language(),
            &folder_name(&root)
        ))
    );

    let path = root.join("first.bmp");
    tab_transfer::tests::bitmap(&path);
    tab_transfer::tests::install(&mut app, path, tab_transfer::tests::decoded(false));
    app.set_status("Old notice before navigation".into());
    app.navigate_folder(towavue_core::FolderNavigation::FirstChild);
    assert_eq!(app.status_notice().as_deref(), Some(opening.as_str()));
    settle(&mut app);
    assert_ne!(app.status_notice().as_deref(), Some(opening.as_str()));
}
