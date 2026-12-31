use super::*;
use towavue_core::{FolderMediaItem, FolderSnapshotSource, ShellIdentity};

#[test]
fn folder_window_open_rejects_stale_owners_and_reports_empty_media_without_launching() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_menu::tests::folder_window_open_rejects_stale_owners_and_reports_empty_media_without_launching",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    // The retained media path can outlive a source removed outside the app.
    let path = root.join("removed.png");
    let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
    app.path = Some(path);
    app.media_kind = Some(MediaKind::Image);
    app.thumbnail_view_open = true;
    let owner = Owner {
        tab,
        instance: app.media_generation,
    };
    let intent = Intent {
        owner: Some(owner),
        path: root.clone(),
        scope: Scope::Folder,
        action: Action::Window,
    };
    app.handle_thumbnail_menu(Intent {
        owner: Some(Owner {
            instance: owner.instance + 1,
            ..owner
        }),
        ..intent.clone()
    });
    assert!(app.pending_folder.is_none());
    app.handle_thumbnail_menu(Intent {
        action: Action::File(file_operations::Kind::Delete),
        ..intent.clone()
    });
    assert!(app.file_operations.pending.is_none());
    app.handle_thumbnail_menu(intent);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.pending_folder.is_some() {
        app.finish_folder_load();
        assert!(Instant::now() < deadline, "folder completion");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(app.pending_window_launches.is_empty());
    assert_eq!(app.tabs.active_id(), Some(tab));
    assert!(
        app.status_message
            .as_ref()
            .expect("empty notification")
            .0
            .starts_with("No supported media")
    );
}

fn snapshot(root: &Path, paths: &[PathBuf]) -> FolderSnapshot {
    FolderSnapshot {
        folder_identity: ShellIdentity::new(vec![]),
        folder_path: root.to_owned(),
        items: paths
            .iter()
            .map(|path| FolderMediaItem {
                identity: ShellIdentity::new(vec![]),
                path: path.clone(),
                kind: MediaKind::Image,
            })
            .collect(),
        sort_columns: vec![],
        source: FolderSnapshotSource::PersistedShellView,
        generation: 1,
        captured_at: std::time::SystemTime::UNIX_EPOCH,
    }
}

fn access(node: egui::accesskit::NodeId, action: egui::accesskit::Action) -> egui::Event {
    egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: node,
        data: None,
    })
}

#[test]
fn playlist_menu_routes_the_listed_file_without_switching_tracks() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_menu::tests::playlist_menu_routes_the_listed_file_without_switching_tracks",
    ) else {
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = Application::new(None, move |event| {
        if matches!(event, AppEvent::FileOperationSource(..)) {
            tx.send(event).expect("receiver");
        }
    })
    .expect("app");
    let current = root.join("current.wav");
    let target = root.join("target.wav");
    std::fs::write(&current, b"current owned audio source").expect("fixture");
    std::fs::write(&target, b"target owned audio source").expect("fixture");
    let tab = app.tabs.open_new(current.clone(), MediaKind::Audio);
    app.path = Some(current.clone());
    app.media_kind = Some(MediaKind::Audio);
    app.state = PlaybackState::Playing;
    let mut listing = snapshot(&root, &[current.clone(), target.clone()]);
    for item in &mut listing.items {
        item.kind = MediaKind::Audio;
    }
    app.folder_snapshot = Some(listing);
    let owner = Owner {
        tab,
        instance: app.media_generation,
    };
    let intent = Intent {
        owner: Some(owner),
        scope: Scope::Playlist,
        path: target.clone(),
        action: Action::Copy,
    };
    let context = fonts::test_context();
    app.ui_context = Some(context.clone());
    let copied = context.run_ui(Default::default(), |_| {
        app.handle_thumbnail_menu(intent.clone())
    });
    assert!(copied.platform_output.commands.iter().any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == &format!("\"{}\"", target.display()))));
    for action in [
        Action::Open,
        Action::Window,
        Action::Tab,
        Action::RemoveHistory,
    ] {
        app.handle_thumbnail_menu(Intent {
            action,
            ..intent.clone()
        });
        assert_eq!(app.tabs.active_id(), Some(tab));
        assert_eq!(app.tabs.tabs().len(), 1);
        assert_eq!(app.path.as_ref(), Some(&current));
    }
    for kind in [
        file_operations::Kind::Rename,
        file_operations::Kind::Move,
        file_operations::Kind::Delete,
    ] {
        app.handle_thumbnail_menu(Intent {
            action: Action::File(kind),
            ..intent.clone()
        });
        let pending = app
            .file_operations
            .pending
            .as_ref()
            .expect("shared native preparation");
        assert_eq!(pending.path, target);
        assert!(
            matches!(&pending.origin, file_operations::Origin::Document(path) if path == &current)
        );
        assert_eq!(pending.tab, tab);
        assert_eq!(pending.kind, kind);
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("preparation complete"),
            AppEvent::FileOperationSource(_, Ok(_))
        ));
        app.file_operations.pending = None;
        assert_eq!(app.state, PlaybackState::Playing);
        assert_eq!(app.tabs.active_id(), Some(tab));
        assert_eq!(app.path.as_ref(), Some(&current));
    }
    for invalid in 0..4 {
        let mut candidate = intent.clone();
        candidate.action = Action::File(file_operations::Kind::Delete);
        match invalid {
            0 => {
                candidate.owner = Some(Owner {
                    instance: owner.instance + 1,
                    ..owner
                })
            }
            1 => candidate.path = root.join("unlisted.wav"),
            2 => app.thumbnail_view_open = true,
            _ => {
                app.thumbnail_view_open = false;
                app.folder_snapshot = None;
            }
        }
        app.handle_thumbnail_menu(candidate);
        assert!(app.file_operations.pending.is_none());
    }
    assert!(
        current.is_file() && target.is_file(),
        "preparation alone never mutates files"
    );
}

#[test]
fn thumbnail_context_menus_keep_exact_target_and_expose_only_their_scope_actions() {
    thumbnail_context_menus_keep_exact_target_in_language(crate::localization::Language::English);
}

#[test]
fn japanese_thumbnail_context_menus_keep_exact_target() {
    thumbnail_context_menus_keep_exact_target_in_language(crate::localization::Language::Japanese);
}

fn thumbnail_context_menus_keep_exact_target_in_language(language: crate::localization::Language) {
    let test = if language == crate::localization::Language::Japanese {
        "thumbnail_menu::tests::japanese_thumbnail_context_menus_keep_exact_target"
    } else {
        "thumbnail_menu::tests::thumbnail_context_menus_keep_exact_target_and_expose_only_their_scope_actions"
    };
    let Some(root) = crate::tests::isolated_test_root(test) else {
        return;
    };
    let paths = [root.join("current.png"), root.join("target.png")];
    let mut tabs = TabSet::default();
    let owner = Owner {
        tab: tabs.open_new(paths[0].clone(), MediaKind::Image),
        instance: 7,
    };
    for scope in [
        Scope::Gallery,
        Scope::GalleryFolder,
        Scope::ThumbnailView,
        Scope::Playlist,
    ] {
        let paths = if scope == Scope::Playlist {
            [root.join("current.wav"), root.join("target.wav")]
        } else {
            paths.clone()
        };
        let mut listing = snapshot(&root, &paths);
        if scope == Scope::Playlist {
            for item in &mut listing.items {
                item.kind = MediaKind::Audio;
            }
        }
        let context = fonts::test_context();
        if language == crate::localization::Language::Japanese {
            crate::localization::test_ui::configure_japanese(&context, 1.0);
        }
        context.enable_accesskit();
        context.global_style_mut(chrome::style);
        let mut strip = thumbnail_view::ThumbnailView::new(
            towavue_runtime_windows::PreviewCache::new(root.join(format!("{scope:?}")))
                .expect("cache"),
            || {},
        )
        .expect("strip");
        let mut playlist = playlist::Playlist::default();
        let mut frame = |events, active_owner| {
            strip.menu_owner = Some(active_owner);
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(660.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| match scope {
                    Scope::Folder | Scope::Pin { .. } | Scope::Status => {
                        unreachable!("breadcrumb-specific controls")
                    }
                    Scope::Gallery | Scope::GalleryFolder => {
                        strip.show_recent_with_policy(
                            ui,
                            &paths,
                            (1, scope),
                            true,
                            &mut actions,
                            thumbnail_view::PreparationPolicy::All,
                        );
                    }
                    Scope::Playlist => {
                        assert!(
                            playlist
                                .show_with_menu(
                                    ui,
                                    Some(&listing),
                                    (Some(&paths[0]), false),
                                    true,
                                    true,
                                    (Some(active_owner), &mut actions)
                                )
                                .is_none(),
                            "context menu must not activate a row"
                        );
                    }
                    Scope::ThumbnailView => strip.show_legacy_horizontal(
                        ui.ctx(),
                        ui.max_rect(),
                        Some(&listing),
                        Some(&paths[0]),
                        true,
                        &mut actions,
                    ),
                },
            );
            (
                actions,
                output.platform_output.accesskit_update.expect("tree"),
            )
        };
        for _ in 0..3 {
            frame(vec![], owner);
        }
        let mut choices = vec![
            (Text::ThumbnailOpen.in_language(language), Action::Open),
            (Text::OpenNewTab.in_language(language), Action::Tab),
            (Text::OpenNewWindow.in_language(language), Action::Window),
            (
                Text::CommandCopyFilePath.in_language(language),
                Action::Copy,
            ),
            (
                Text::CommandRevealFile.in_language(language),
                Action::Reveal,
            ),
        ];
        if scope == Scope::Playlist {
            choices.drain(..3);
        }
        if scope == Scope::Gallery {
            choices.extend([
                (
                    Text::CommandOpenFolder.in_language(language),
                    Action::Parent(crate::menu::OpenTarget::Replace),
                ),
                (
                    Text::OpenFolderTab.in_language(language),
                    Action::Parent(crate::menu::OpenTarget::Tab),
                ),
                (
                    Text::OpenFolderWindow.in_language(language),
                    Action::Parent(crate::menu::OpenTarget::Window),
                ),
            ]);
            choices.push((
                Text::RemoveRecentlyOpened.in_language(language),
                Action::RemoveHistory,
            ));
        }
        choices.extend([
            (
                Text::CommandRenameFile.in_language(language),
                Action::File(file_operations::Kind::Rename),
            ),
            (
                Text::CommandMoveFile.in_language(language),
                Action::File(file_operations::Kind::Move),
            ),
            (
                Text::CommandDeleteFile.in_language(language),
                Action::File(file_operations::Kind::Delete),
            ),
        ]);
        if matches!(
            scope,
            Scope::Gallery | Scope::GalleryFolder | Scope::ThumbnailView
        ) {
            choices.insert(
                3,
                (
                    Text::CommandCopyFile.in_language(language),
                    Action::Original,
                ),
            );
            choices.push((Text::Properties.in_language(language), Action::Properties));
        }
        for (index, (label, expected)) in choices.into_iter().enumerate() {
            let (_, tree) = frame(vec![], owner);
            let (target, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label()
                        == Some(if scope == Scope::Playlist {
                            "2. target.wav"
                        } else {
                            "target.png"
                        })
                })
                .expect("target thumbnail");
            let target = *target;
            if index == 0 {
                let b = node.bounds().expect("thumbnail bounds");
                let pos = egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32);
                for pressed in [true, false] {
                    assert!(
                        frame(
                            vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Secondary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE
                                }
                            ],
                            owner
                        )
                        .0
                        .is_empty()
                    );
                }
            } else {
                assert!(
                    frame(
                        vec![access(target, egui::accesskit::Action::ShowContextMenu)],
                        owner
                    )
                    .0
                    .is_empty()
                );
            }
            let (_, tree) = frame(vec![], owner);
            for label in [
                Text::CommandOpenFolder,
                Text::OpenFolderTab,
                Text::OpenFolderWindow,
            ] {
                assert_eq!(
                    tree.nodes
                        .iter()
                        .any(|(_, n)| n.label() == Some(label.in_language(language))),
                    scope == Scope::Gallery
                );
            }
            for label in [Text::CommandCopyFile, Text::Properties] {
                assert_eq!(
                    tree.nodes
                        .iter()
                        .any(|(_, node)| node.label() == Some(label.in_language(language))),
                    scope != Scope::Playlist
                );
            }
            assert_eq!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.label()
                        == Some(Text::RemoveRecentlyOpened.in_language(language))),
                scope == Scope::Gallery
            );
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some(Text::CommandDeleteFile.in_language(language)))
            );
            assert_eq!(
                tree.nodes.iter().any(
                    |(_, node)| node.label() == Some(Text::ThumbnailOpen.in_language(language))
                ),
                scope != Scope::Playlist
            );
            let action = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .expect("menu action")
                .0;
            let chosen = frame(vec![access(action, egui::accesskit::Action::Click)], owner).0;
            assert!(
                chosen
                    == [UiAction::ThumbnailMenu(Intent {
                        owner: Some(owner),
                        scope,
                        path: paths[1].clone(),
                        action: expected
                    })],
                "one exact target action: {scope:?} {label}"
            );
            assert!(!egui::Popup::is_any_open(&context));
        }
        let (_, tree) = frame(vec![], owner);
        let target = tree
            .nodes
            .iter()
            .find(|(_, n)| {
                n.label()
                    == Some(if scope == Scope::Playlist {
                        "2. target.wav"
                    } else {
                        "target.png"
                    })
            })
            .expect("target")
            .0;
        frame(vec![access(target, egui::accesskit::Action::Focus)], owner);
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(vec![key(egui::Key::F10, egui::Modifiers::SHIFT)], owner);
        assert!(egui::Popup::is_any_open(&context));
        let (_, initial_menu) = frame(vec![], owner);
        assert!(
            initial_menu
                .nodes
                .iter()
                .any(|(id, node)| *id == initial_menu.focus
                    && node.label()
                        == Some(if scope == Scope::Playlist {
                            Text::CommandCopyFilePath.in_language(language)
                        } else {
                            Text::ThumbnailOpen.in_language(language)
                        })),
            "keyboard menu initially selects Open"
        );
        frame(
            vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
            owner,
        );
        let (_, menu_tree) = frame(vec![], owner);
        assert!(
            menu_tree
                .nodes
                .iter()
                .any(|(id, node)| *id == menu_tree.focus
                    && node.label()
                        == Some(if scope == Scope::Playlist {
                            Text::CommandRevealFile.in_language(language)
                        } else {
                            Text::OpenNewTab.in_language(language)
                        })),
            "ArrowDown advances exactly one menu action"
        );
        frame(vec![key(egui::Key::Escape, egui::Modifiers::NONE)], owner);
        let (_, restored) = frame(vec![], owner);
        assert!(!egui::Popup::is_any_open(&context));
        assert_eq!(restored.focus, target, "Escape restores keyboard origin");
        frame(
            vec![access(target, egui::accesskit::Action::ShowContextMenu)],
            owner,
        );
        assert!(egui::Popup::is_any_open(&context));
        assert!(
            frame(
                vec![],
                Owner {
                    instance: 8,
                    ..owner
                }
            )
            .0
            .is_empty()
        );
        assert!(
            !egui::Popup::is_any_open(&context),
            "changed owner cancels its menu"
        );
    }
}

#[test]
fn thumbnail_menu_dispatch_preserves_gallery_and_rejects_stale_or_hidden_targets() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_menu::tests::thumbnail_menu_dispatch_preserves_gallery_and_rejects_stale_or_hidden_targets",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let path = root.join("target.png");
    std::fs::write(&path, b"owned menu dispatch fixture").expect("owned file");
    let gallery = app.tabs.gallery().expect("gallery");
    app.tabs.activate(gallery);
    app.gallery_paths = vec![path.clone()];
    let owner = Owner {
        tab: gallery,
        instance: app.media_generation,
    };
    let intent = Intent {
        owner: Some(owner),
        scope: Scope::Gallery,
        path: path.clone(),
        action: Action::Tab,
    };
    let context = fonts::test_context();
    app.ui_context = Some(context.clone());
    // With no native window, reaching the Shell worker reports a failure
    // without touching the system clipboard or opening a property sheet.
    for action in [Action::Original, Action::Properties] {
        app.status_message = None;
        app.gallery_search = "not-a-match".into();
        app.handle_thumbnail_menu(Intent {
            action,
            ..intent.clone()
        });
        assert!(app.status_message.is_none());
        app.gallery_search.clear();
        app.handle_thumbnail_menu(Intent {
            action,
            ..intent.clone()
        });
        assert!(app.status_message.take().is_some());
        assert_eq!(app.tabs.active_id(), Some(gallery));
        assert!(app.path.is_none());
    }
    let copied = context.run_ui(Default::default(), |_| {
        app.handle_thumbnail_menu(Intent {
            action: Action::Copy,
            ..intent.clone()
        });
    });
    assert!(
        copied
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command,
        egui::OutputCommand::CopyText(text) if text == &format!("\"{}\"", path.display())))
    );
    app.handle_thumbnail_menu(Intent {
        action: Action::Window,
        ..intent.clone()
    });
    assert_eq!(
        app.pending_window_launches.as_slice(),
        std::slice::from_ref(&path)
    );
    app.pending_window_launches.clear();
    app.handle_thumbnail_menu(intent.clone());
    assert_eq!(app.tabs.active_id(), Some(gallery));
    assert_eq!(
        app.tabs.tabs().len(),
        1,
        "one registered background media tab"
    );
    assert!(app.path.is_none() && !app.image_loading);
    let count = app.tabs.tabs().len();
    app.handle_thumbnail_menu(Intent {
        owner: Some(Owner {
            instance: owner.instance + 1,
            ..owner
        }),
        ..intent.clone()
    });
    app.gallery_search = "not-a-match".into();
    app.handle_thumbnail_menu(intent.clone());
    assert_eq!(app.tabs.tabs().len(), count);
    app.gallery_search.clear();
    app.handle_thumbnail_menu(Intent {
        action: Action::RemoveHistory,
        ..intent.clone()
    });
    assert!(!app.gallery_paths.contains(&path));
    assert_eq!(
        app.tabs.tabs().len(),
        count,
        "history removal does not close registered media"
    );
    assert!(path.is_file(), "removing history never deletes the file");
    app.gallery_paths.push(path.clone());
    let background = app.tabs.tabs()[0].id;
    app.handle_thumbnail_menu(Intent {
        action: Action::Open,
        ..intent
    });
    assert!(app.tabs.gallery().is_none());
    assert_eq!(app.path.as_ref(), Some(&path));
    assert_ne!(
        app.tabs.active_id(),
        Some(background),
        "Open creates a fresh Gallery replacement"
    );
    assert_eq!(app.tabs.tabs().len(), 2);
}

#[test]
fn gallery_menu_checks_the_visible_source_again_before_mutation() {
    use file_operations::Kind;
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_menu::tests::gallery_menu_checks_the_visible_source_again_before_mutation",
    ) else {
        return;
    };
    let path = root.join("target.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = Application::new(None, move |event| {
        if matches!(event, AppEvent::FileOperationSource(..)) {
            tx.send(event).expect("receiver");
        }
    })
    .expect("app");
    let gallery = app.tabs.gallery().expect("gallery");
    app.tabs.activate(gallery);
    app.ui_context = Some(fonts::test_context());
    app.gallery_paths = vec![path.clone()];
    app.handle_thumbnail_menu(Intent {
        owner: Some(Owner {
            tab: gallery,
            instance: app.media_generation,
        }),
        scope: Scope::Gallery,
        path: path.clone(),
        action: Action::File(Kind::Delete),
    });
    assert!(app.file_operations.pending.is_none(), "still loading");
    app.state = PlaybackState::Paused;
    for view in [false, true] {
        if view {
            let current = root.join("other.bmp");
            crate::tab_transfer::tests::bitmap(&current);
            crate::tab_transfer::tests::install(
                &mut app,
                current,
                crate::tab_transfer::tests::decoded(false),
            );
            app.thumbnail_view_open = true;
            app.thumbnail_header.set_gallery(true);
            let snapshot = app.gallery_view_snapshot();
            app.thumbnail_header.project(Some(&snapshot));
        }
        let owner = Owner {
            tab: app.tabs.active_id().expect("tab"),
            instance: app.media_generation,
        };
        for kind in [Kind::Rename, Kind::Move, Kind::Delete] {
            let intent = Intent {
                owner: Some(owner),
                scope: Scope::Gallery,
                path: path.clone(),
                action: Action::File(kind),
            };
            app.gallery_missing_files.push(path.clone());
            app.handle_thumbnail_menu(intent.clone());
            assert!(app.file_operations.pending.is_none());
            app.gallery_missing_files.clear();
            app.handle_thumbnail_menu(intent);
            assert!(app.file_relocation_is_current());
            let event = rx.recv_timeout(Duration::from_secs(5)).expect("inspection");
            assert!(matches!(&event, AppEvent::FileOperationSource(_, Ok(_))));
            if view {
                app.gallery_missing_files.push(path.clone());
            } else {
                app.gallery_search = "no-match".into();
            }
            app.handle_app_event(event);
            assert!(!app.file_operations.busy() && app.file_operations.ready.is_none());
            app.gallery_search.clear();
            app.gallery_missing_files.clear();
        }
    }
    app.handle_thumbnail_menu(Intent {
        owner: Some(Owner {
            tab: app.tabs.active_id().expect("tab"),
            instance: app.media_generation,
        }),
        scope: Scope::Gallery,
        path: path.clone(),
        action: Action::File(Kind::Delete),
    });
    app.handle_app_event(
        rx.recv_timeout(Duration::from_secs(5))
            .expect("delete inspection"),
    );
    assert!(
        matches!(app.file_operations.ready.as_ref(),Some((source,towavue_runtime_windows::FileOperationAction::Recycle)) if source.path()==path)
    );
    app.thumbnail_header.set_gallery(false);
    assert!(!app.file_relocation_is_current());
    app.file_operations.clear_request();
    assert!(path.exists());
}
