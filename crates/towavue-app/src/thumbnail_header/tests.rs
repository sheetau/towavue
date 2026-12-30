use super::*;
use towavue_core::{FolderMediaItem, FolderSnapshotSource, ShellIdentity};

#[test]
fn chevron_menu_hover_uses_two_surfaces_without_an_outline() {
    fn rectangles(shape: &egui::Shape, output: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(rect) => output.push(rect.clone()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    rectangles(shape, output);
                }
            }
            _ => {}
        }
    }
    for density in [1.0, 1.25, 2.0] {
        let context = context(density);
        let mut browser = Browser {
            worker_failed: true,
            ..Default::default()
        };
        let folder = Path::new("C:/OwnedMenu/Current");
        browser.sync_folder(folder, &context);
        cached_listing(
            &mut browser,
            folder,
            vec![
                towavue_runtime_windows::BrowserFolder {
                    path: folder.join("Branch"),
                    has_children: Some(true),
                },
                towavue_runtime_windows::BrowserFolder {
                    path: folder.join("Leaf"),
                    has_children: Some(false),
                },
            ],
        );
        let size = egui::vec2(960.0, 576.0);
        let mut output = frame(&context, &mut browser, size, vec![]).0;
        for _ in 0..3 {
            output = frame(&context, &mut browser, size, vec![]).0;
        }
        click(
            &context,
            &mut browser,
            size,
            node(&output, "Subfolders: Current").center(),
        );
        for _ in 0..3 {
            output = frame(&context, &mut browser, size, vec![]).0;
        }
        let mut ordinary = None;
        for label in ["Leaf", "Branch", "Subfolders: Branch"] {
            let point = node(&output, label).center();
            for _ in 0..3 {
                output = frame(
                    &context,
                    &mut browser,
                    size,
                    vec![egui::Event::PointerMoved(point)],
                )
                .0;
            }
            let mut rects = Vec::new();
            for shape in &output.shapes {
                rectangles(&shape.shape, &mut rects);
            }
            let row = node(&output, label);
            let hover = rects
                .iter()
                .find(|rect| {
                    rect.rect.contains(point)
                        && rect.rect.height() <= row.height() + 0.1
                        && rect.fill == chrome::HOVER
                })
                .expect("hover background");
            let color = hover.fill;
            if let Some(expected) = ordinary {
                assert_eq!(color, expected, "{label} at {density}");
            } else {
                ordinary = Some(color);
            }
            if label != "Leaf" {
                let name = node(&output, "Branch");
                let arrow = node(&output, "Subfolders: Branch");
                let entire = name.union(arrow);
                assert!(
                    rects.iter().any(|rect| {
                        (rect.rect.min - entire.min).length() <= 0.5 / density
                            && (rect.rect.max - entire.max).length() <= 0.5 / density
                            && rect.stroke == egui::Stroke::NONE
                            && rect.fill == chrome::SURFACE
                    }),
                    "quiet full row {entire:?}: {rects:?}"
                );
                let other = if label == "Branch" { arrow } else { name };
                assert!(
                    !hover.rect.contains(other.center()),
                    "only the hovered half is filled"
                );
            }
        }
    }
}

#[test]
fn background_preparation_waits_for_pointer_idle_but_open_menus_bypass_it() {
    let context = context(1.0);
    let mut browser = Browser {
        worker_failed: true,
        ..Default::default()
    };
    let root = PathBuf::from("C:/owned-idle-fixture");
    let mut ready = false;
    let mut frame = |time, events, urgent| {
        let _ = context.run_ui(
            egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                ready = browser.background_ready(ui);
                browser.listing(ui, &root, ready || urgent);
            },
        );
        (ready, browser.prefetch.request().map(Path::to_owned))
    };
    let point = egui::pos2(100.0, 100.0);
    assert_eq!(
        frame(1.0, vec![egui::Event::PointerMoved(point)], false),
        (false, None)
    );
    assert_eq!(
        frame(1.1, vec![egui::Event::PointerMoved(point)], false),
        (false, None)
    );
    assert_eq!(frame(1.16, vec![], false), (true, Some(root.clone())));
    assert!(
        !frame(
            2.0,
            vec![egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            false
        )
        .0
    );
    assert!(
        !frame(3.0, vec![], false).0,
        "a stationary held drag also yields background work"
    );
    assert!(
        !frame(
            3.1,
            vec![egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            true
        )
        .0
    );
    browser.hide(Some(&context));
    let _ = context.run_ui(
        egui::RawInput {
            time: Some(4.0),
            events: vec![egui::Event::PointerMoved(point + egui::vec2(10.0, 0.0))],
            ..Default::default()
        },
        |ui| {
            assert!(!browser.background_ready(ui));
            browser.directory_menu(ui, &root, 0, &mut None);
        },
    );
    assert_eq!(
        browser.prefetch.request(),
        Some(root.as_path()),
        "explicit menu starts immediately"
    );
}

#[test]
fn a_confirmed_empty_branch_retires_its_arrow_and_closes_without_an_empty_message() {
    let context = context(1.0);
    let root = PathBuf::from("C:/owned-empty-menu-fixture");
    let leaf = root.join("leaf");
    let mut browser = Browser {
        worker_failed: true,
        ..Default::default()
    };
    browser.prefetch.prioritize(&leaf);
    assert!(browser.prefetch.complete(&FolderListing {
        path: leaf.clone(),
        folders: vec![],
        unavailable: false,
        truncated: false,
    }));
    browser.cache.push(Arc::new(FolderListing {
        path: root.clone(),
        folders: vec![towavue_runtime_windows::BrowserFolder {
            path: leaf.clone(),
            has_children: Some(true),
        }],
        unavailable: false,
        truncated: false,
    }));
    let mut output = egui::FullOutput::default();
    for _ in 0..3 {
        output = context.run_ui(egui::RawInput::default(), |ui| {
            browser.directory_menu(ui, &root, 0, &mut None);
        });
    }
    let tree = output.platform_output.accesskit_update.expect("tree");
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some("leaf"))
    );
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Subfolders: leaf"))
    );
    browser.cache.push(Arc::new(FolderListing {
        path: leaf.clone(),
        folders: vec![],
        unavailable: false,
        truncated: false,
    }));
    let mut open = true;
    let output = context.run_ui(egui::RawInput::default(), |ui| {
        let opener = ui.button("Open");
        egui::Popup::menu(&opener).open_bool(&mut open).show(|ui| {
            browser.directory_menu(ui, &leaf, 1, &mut None);
            assert!(ui.will_parent_close());
        });
    });
    assert!(!open, "the empty popup is actually closed");
    assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if text.galley.text() == "No subfolders")));
}

#[test]
fn menu_waits_for_every_child_presence_and_reveals_all_rows_together() {
    let context = context(1.0);
    let root = PathBuf::from("C:/owned-menu-fixture");
    let mut browser = Browser::default();
    browser.sync_folder(&root, &context);
    browser.worker_failed = true;
    for complete in [false, true] {
        browser.cache = vec![Arc::new(FolderListing {
            path: root.clone(),
            unavailable: false,
            truncated: false,
            folders: vec![
                towavue_runtime_windows::BrowserFolder {
                    path: root.join("branch"),
                    has_children: Some(true),
                },
                towavue_runtime_windows::BrowserFolder {
                    path: root.join("leaf"),
                    has_children: complete.then_some(false),
                },
            ],
        })];
        let mut output = egui::FullOutput::default();
        for _ in 0..4 {
            output = context.run_ui(egui::RawInput::default(), |ui| {
                let opener = ui.button("Open");
                egui::Popup::menu(&opener)
                    .open(true)
                    .show(|ui| browser.directory_menu(ui, &root, 0, &mut None));
            });
        }
        let tree = output.platform_output.accesskit_update.expect("tree");
        let has = |label: &str| {
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some(label) || node.value() == Some(label))
        };
        assert_eq!(has("branch"), complete);
        assert_eq!(has("leaf"), complete);
        assert_eq!(has("Subfolders: branch"), complete);
        assert!(!has("Subfolders: leaf"));
        assert_eq!(
            has(localization::text(
                &context,
                Text::ThumbnailViewLoadingFolders
            )),
            !complete
        );
    }
}

#[test]
#[ignore = "requires an authorized read-only directory in TOWAVUE_FOLDER_BROWSER_REFERENCE"]
fn reference_browser_parent_and_child_presence_latency() {
    let root =
        PathBuf::from(std::env::var_os("TOWAVUE_FOLDER_BROWSER_REFERENCE").expect("reference"));
    let context = context(1.0);
    let mut browser = Browser::default();
    browser.sync_folder(&root, &context);
    let started = std::time::Instant::now();
    let mut initial = None;
    loop {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "directory preparation"
        );
        frame(&context, &mut browser, egui::vec2(1000.0, 600.0), vec![]);
        if let Some(listing) = browser.cache.iter().find(|listing| listing.path == root) {
            assert!(!listing.unavailable && !listing.truncated);
            initial.get_or_insert(started.elapsed());
            if listing
                .folders
                .iter()
                .all(|folder| folder.has_children.is_some())
            {
                eprintln!(
                    "Folder menu: {} entries; parent {:?}; all child-presence flags {:?}",
                    listing.folders.len(),
                    initial.expect("parent"),
                    started.elapsed()
                );
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    browser.hide(Some(&context));
}

#[test]
fn directory_tree_prepares_before_submenus_open_and_leaf_rows_never_get_arrows() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_header::tests::directory_tree_prepares_before_submenus_open_and_leaf_rows_never_get_arrows",
    ) else {
        return;
    };
    let leaf = root.join("empty-leaf");
    let branch = root.join("branch");
    let deep = branch.join("deep-leaf");
    std::fs::create_dir_all(&leaf).expect("leaf");
    std::fs::create_dir_all(&deep).expect("branch");
    std::fs::write(leaf.join("file.jpg"), b"not decoded").expect("file-only leaf");
    let context = context(1.0);
    let mut browser = Browser::default();
    browser.sync_folder(&root, &context);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while browser.prefetch.children(&deep).is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "background folder preparation"
        );
        assert_ne!(browser.prefetch.children(&leaf), Some(true));
        assert!(
            browser.menu_open.is_none(),
            "preparation does not need a submenu"
        );
        frame(&context, &mut browser, egui::vec2(1000.0, 600.0), vec![]);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(browser.prefetch.children(&leaf), Some(false));
    assert_eq!(browser.prefetch.children(&branch), Some(true));
    assert_eq!(browser.prefetch.children(&deep), Some(false));
    assert!(
        !browser.cache.iter().any(|listing| listing.path == deep),
        "known leaves need no Shell listing"
    );
    let mut output = egui::FullOutput::default();
    for _ in 0..4 {
        output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                let button = ui.button("Folders");
                egui::Popup::menu(&button).open(true).show(|ui| {
                    browser.directory_menu(ui, &root, 0, &mut None);
                });
            },
        );
    }
    let tree = output
        .platform_output
        .accesskit_update
        .expect("folder menu");
    let prefix = Text::ThumbnailViewSubfolders.in_language(localization::Language::English);
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some(format!("{prefix}: branch").as_str()))
    );
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some(format!("{prefix}: empty-leaf").as_str()))
    );
    browser.hide(Some(&context));
    assert!(browser.cache.is_empty());
    assert!(browser.prefetch.request().is_none());
    assert!(
        browser
            .worker
            .as_ref()
            .and_then(FolderBrowser::result)
            .is_none()
    );
}

#[test]
fn breadcrumb_menu_includes_folder_actions_and_retains_the_folder_target() {
    use crate::original_files::FolderAction;
    use crate::thumbnail_menu::Action as Menu;
    for (label, expected) in [
        (Text::OpenNewTab, Menu::Tab),
        (
            Text::CommandToggleFolderPin,
            Menu::Folder(FolderAction::Pin(true)),
        ),
        (Text::Properties, Menu::Folder(FolderAction::Properties)),
        (Text::CommandRevealFile, Menu::Folder(FolderAction::Explore)),
    ] {
        let context = context(1.0);
        let mut browser = Browser::default();
        let path = PathBuf::from("C:/Pictures/Folder");
        browser.sync_folder(&path.join("Child"), &context);
        browser.worker_failed = true;
        let mut tabs = towavue_core::TabSet::default();
        browser.owner = Some(crate::thumbnail_menu::Owner {
            tab: tabs.open_gallery(),
            instance: 7,
        });
        let size = egui::vec2(1000.0, 500.0);
        for _ in 0..3 {
            action_frame(&context, &mut browser, size, vec![]);
        }
        let output = action_frame(&context, &mut browser, size, vec![]).0;
        let position = node(&output, "Folder").center();
        for pressed in [true, false] {
            action_frame(
                &context,
                &mut browser,
                size,
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        for _ in 0..3 {
            action_frame(&context, &mut browser, size, vec![]);
        }
        let output = action_frame(&context, &mut browser, size, vec![]).0;
        for text in [
            Text::ThumbnailOpen,
            Text::OpenNewTab,
            Text::OpenNewWindow,
            Text::CommandPasteFiles,
            Text::CommandToggleFolderPin,
            Text::CopyFolderLocation,
            Text::CommandRevealFile,
            Text::Properties,
        ] {
            node(&output, text.in_language(localization::Language::English));
        }
        let tree = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("menu tree");
        for text in [
            Text::CommandRenameFile,
            Text::CommandMoveFile,
            Text::CommandDeleteFile,
        ] {
            assert!(
                !tree.nodes.iter().any(|(_, node)| node.label()
                    == Some(text.in_language(localization::Language::English)))
            );
        }
        let target = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label() == Some(label.in_language(localization::Language::English))
            })
            .expect("folder action")
            .0;
        let (_, action) = action_frame(
            &context,
            &mut browser,
            size,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: target,
                    data: None,
                },
            )],
        );
        assert!(
            matches!(action, Some(Action::Menu(crate::thumbnail_menu::Intent { path: target, action, scope: crate::thumbnail_menu::Scope::Folder, .. })) if target == path && action == expected)
        );
    }
}

#[test]
fn arriving_child_metadata_does_not_temporarily_elide_ancestors() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_header::tests::arriving_child_metadata_does_not_temporarily_elide_ancestors",
    ) else {
        return;
    };
    std::fs::create_dir_all(root.join("child")).expect("owned child folder");
    let context = context(1.0);
    let mut browser = Browser::default();
    browser.sync_folder(&root, &context);
    let mut size = egui::vec2(1160.0, 400.0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !browser.has_children(&root) {
        assert!(
            std::time::Instant::now() < deadline,
            "child metadata arrives"
        );
        frame(&context, &mut browser, size, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let font = egui::FontId::proportional(chrome::TEXT_MD);
    let width: f32 = context.fonts_mut(|fonts| {
        root.ancestors()
            .map(|path| {
                fonts
                    .layout_no_wrap(
                        crate::folder_navigation::folder_name(path),
                        font.clone(),
                        Color32::WHITE,
                    )
                    .size()
                    .x
                    + chrome::SEARCH_BUTTON_SIZE
            })
            .sum()
    });
    size.x = width
        + 2.0 * crate::browser_controls::INSET
        + 2.0 * chrome::SEARCH_BUTTON_SIZE
        + 18.0
        + 16.0
        + crate::browser_controls::SEARCH_MIN
        + 50.0;
    for _ in 0..3 {
        frame(&context, &mut browser, size, vec![]);
    }
    // Listing eviction must not discard already known child presence.
    browser.cache.clear();
    assert!(browser.has_children(&root));
    // Background preparation may have advanced to another folder. Request a
    // fresh root result without painting, then apply it on the next frame to
    // reproduce arrival before layout deterministically.
    browser.prefetch = prefetch::Prefetch::default();
    browser.current_has_children = false;
    browser.prefetch.prioritize(&root);
    let worker = browser.worker.as_mut().expect("folder worker");
    worker.request(None);
    worker.request(Some(root.clone()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !worker.result().is_some_and(|listing| listing.path == root) {
        assert!(std::time::Instant::now() < deadline, "fresh root metadata");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!browser.has_children(&root));
    let first = frame(&context, &mut browser, size, vec![]).0;
    assert!(browser.has_children(&root));
    let next = frame(&context, &mut browser, size, vec![]).0;
    for ancestor in root.ancestors() {
        let label = crate::folder_navigation::folder_name(ancestor);
        assert_eq!(
            node(&first, &label),
            node(&next, &label),
            "stable breadcrumb {label}"
        );
    }
}

#[test]
fn blocked_browser_keeps_control_colors_and_popups_cover_every_strip_surface() {
    for density in [1.0, 1.25, 2.0] {
        let context = context(density);
        let mut browser = Browser::default();
        browser.sync_folder(Path::new("C:/Pictures"), &context);
        browser.worker_failed = true;
        browser.navigation = [true, false];
        browser.counts.values = [12, 4, 4, 4];
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0));
        let mut baseline = None;
        for enabled in [true, false] {
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |_| {
                        browser.show(&context, screen, true, enabled, None);
                    },
                );
            }
            let disabled_arrow = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh)
                        if mesh.calc_bounds().contains(egui::pos2(41.0, 385.0)) =>
                    {
                        Some(mesh)
                    }
                    _ => None,
                })
                .expect("disabled forward arrow");
            assert!(
                disabled_arrow
                    .vertices
                    .iter()
                    .all(|vertex| vertex.color == chrome::DISABLED),
                "disabled history uses opaque #2A without a second opacity reduction"
            );
            let mut labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        Some((
                            text.galley.text().to_owned(),
                            text.pos,
                            text.fallback_color,
                            text.override_text_color,
                            text.opacity_factor,
                            text.galley
                                .job
                                .sections
                                .iter()
                                .map(|section| section.format.color)
                                .collect::<Vec<_>>(),
                        ))
                    } else {
                        None
                    }
                })
                .collect();
            labels.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.x.total_cmp(&b.1.x)));
            if let Some(baseline) = &baseline {
                assert_eq!(&labels, baseline, "blocking input keeps control colors");
            } else {
                baseline = Some(labels);
            }
        }
        for _ in 0..4 {
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    let opener = ui.button("Open");
                    // Draw the popup first: later ThumbnailView Areas must stay underneath.
                    let popup = egui::Popup::menu(&opener)
                        .style(chrome::menu_style)
                        .open(true)
                        .at_position(egui::pos2(100.0, 20.0))
                        .show(|ui| {
                            ui.set_min_size(egui::vec2(440.0, 360.0));
                            ui.label("Popup");
                        })
                        .expect("popup");
                    browser.show(&context, screen, true, true, None);

                    for point in [egui::pos2(200.0, 30.0), egui::pos2(500.0, 370.0)] {
                        if context.cumulative_frame_nr() > 9 {
                            assert_eq!(context.layer_id_at(point), Some(popup.response.layer_id));
                        }
                    }
                },
            );
        }
    }
}

#[test]
fn browser_tab_return_keeps_query_filter_and_editor_focus_without_projection_reset() {
    let context = context(1.0);
    let folder = Path::new("C:/Pictures");
    let source = snapshot(folder);
    let mut tabs = towavue_core::TabSet::default();
    let a = tabs.open_new(folder.join("a.jpg"), MediaKind::Image);
    let b = tabs.open_new(folder.join("b.jpg"), MediaKind::Image);
    let mut browser = Browser::default();
    browser.switch_tab(Some(a), Some(&context));
    browser.sync_folder(folder, &context);
    browser.worker_failed = true;
    let size = egui::vec2(960.0, 600.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..3 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    click(
        &context,
        &mut browser,
        size,
        node(&output, "Search").center(),
    );
    frame(
        &context,
        &mut browser,
        size,
        vec![egui::Event::Text("z".into())],
    );
    browser.filter = Some(MediaKind::Image);
    browser.project(Some(&source));
    assert!(browser.search_focused);
    browser.switch_tab(Some(b), Some(&context));
    browser.sync_folder(folder, &context);
    frame(&context, &mut browser, size, vec![]);
    assert!(browser.query.is_empty());
    assert_eq!(browser.filter, None);
    assert!(!browser.search_focused);
    browser.query = "sound".into();
    browser.filter = Some(MediaKind::Audio);
    browser.project(Some(&source));
    browser.switch_tab(Some(a), Some(&context));
    browser.sync_folder(folder, &context);
    assert_eq!(browser.query, "z");
    assert_eq!(browser.filter, Some(MediaKind::Image));
    let (projection, reset) = browser.project(Some(&source));
    assert!(!reset, "returning to a tab is not a filter edit");
    assert_eq!(projection.expect("projection").items.len(), 2);
    for _ in 0..3 {
        frame(&context, &mut browser, size, vec![]);
    }
    assert!(context.text_edit_focused());
    assert!(browser.search_focused);
    browser.switch_tab(Some(b), Some(&context));
    assert_eq!(browser.query, "sound");
    assert_eq!(browser.filter, Some(MediaKind::Audio));
    assert!(!browser.search_focused);
    browser.remove_tab(a, Some(&context));
    assert!(!browser.views.contains_key(&a));
}

#[test]
fn browser_middle_clicks_crumbs_and_cascade_rows_and_history_buttons_have_a_gap() {
    let context = context(1.0);
    let mut browser = Browser::default();
    let folder = Path::new("C:/Parent/Current");
    browser.sync_folder(folder, &context);
    browser.worker_failed = true;
    let child = folder.parent().expect("parent").join("Child");
    cached_listing(
        &mut browser,
        folder.parent().expect("parent"),
        vec![towavue_runtime_windows::BrowserFolder {
            path: child.clone(),
            has_children: Some(false),
        }],
    );
    cached_listing(&mut browser, folder, vec![]);
    browser.navigation = [true, false];
    let size = egui::vec2(960.0, 600.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..3 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let forward = node(&output, "Forward");
    let back = node(&output, "Back");
    let hovered = frame(
        &context,
        &mut browser,
        size,
        vec![egui::Event::PointerMoved(back.center())],
    )
    .0;
    assert_eq!(
        hovered.platform_output.cursor_icon,
        egui::CursorIcon::PointingHand
    );
    let disabled = frame(
        &context,
        &mut browser,
        size,
        vec![egui::Event::PointerMoved(forward.center())],
    )
    .0;
    assert_ne!(
        disabled.platform_output.cursor_icon,
        egui::CursorIcon::PointingHand
    );
    let first = node(&output, "C:");
    let toggle = node(&output, "Gallery view");
    assert!((toggle.left() - forward.right() - 2.0).abs() < 0.01);
    assert!((first.left() - toggle.right() - 35.0).abs() < 0.01);
    let activate = |browser: &mut Browser, pos, button| {
        let mut action = None;
        for pressed in [true, false] {
            action = action_frame(
                &context,
                browser,
                size,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .1
            .or(action);
        }
        action
    };
    assert!(
        !output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("breadcrumb tree")
            .nodes
            .iter()
            .any(|(_, node)| node.label().is_some_and(
                |text| text.ends_with(": Current") && text.to_lowercase().contains("pin")
            ))
    );
    browser.pins = Arc::new(vec![folder.to_path_buf()]);
    output = frame(&context, &mut browser, size, vec![]).0;
    let pin = node(&output, "Unpin folder: Current");
    assert_eq!(pin.size(), Vec2::splat(16.0));
    assert_eq!(node(&output, "Current").left() - pin.right(), 2.0);
    assert_eq!(
        activate(&mut browser, pin.center(), egui::PointerButton::Primary),
        Some(Action::Pinned(crate::menu::pins::Action::Unpin(
            folder.to_path_buf()
        )))
    );
    assert_eq!(
        activate(
            &mut browser,
            node(&output, "Parent").center(),
            egui::PointerButton::Middle
        ),
        Some(Action::Folder(
            folder.parent().expect("parent").to_owned(),
            true
        ))
    );
    assert_eq!(
        activate(
            &mut browser,
            node(&output, "Back").center(),
            egui::PointerButton::Primary
        ),
        Some(Action::History(false))
    );
    assert_eq!(
        activate(&mut browser, forward.center(), egui::PointerButton::Primary),
        None
    );
    click(
        &context,
        &mut browser,
        size,
        node(&output, "Subfolders: Parent").center(),
    );
    for _ in 0..3 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let row = node(&output, "Child");
    assert_eq!(
        activate(&mut browser, row.center(), egui::PointerButton::Middle),
        Some(Action::Folder(child, true))
    );
}

fn snapshot(folder: &Path) -> FolderSnapshot {
    FolderSnapshot {
        folder_identity: ShellIdentity::new(vec![42]),
        folder_path: folder.to_owned(),
        items: ["z10.jpg", "alpha.mp4", "z2.jpg", "sound.wav"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| FolderMediaItem {
                identity: ShellIdentity::new(vec![index as u8]),
                path: folder.join(name),
                kind: MediaKind::from_path(Path::new(name)).expect("kind"),
            })
            .collect(),
        sort_columns: Vec::new(),
        source: FolderSnapshotSource::PersistedShellView,
        generation: 7,
        captured_at: SystemTime::UNIX_EPOCH,
    }
}

fn context(density: f32) -> Context {
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    context.set_pixels_per_point(density);
    context.global_style_mut(|style| {
        chrome::style(style);
        style.animation_time = 0.0;
    });
    context
}

#[test]
fn filtering_keeps_fixed_media_order_and_respects_a_new_source_generation() {
    use towavue_core::{ListingOrder, OrderKey, SortDirection};
    let mut source = snapshot(Path::new("C:/Media"));
    let mut browser = Browser {
        query: "ext:jpg".into(),
        ..Default::default()
    };
    for direction in [SortDirection::Descending, SortDirection::Ascending] {
        source.source = FolderSnapshotSource::Fixed(ListingOrder {
            key: OrderKey::Name,
            direction,
        });
        let projected = browser.project(Some(&source)).0.expect("projection");
        assert_eq!(
            projected.items,
            [source.items[0].clone(), source.items[2].clone()]
        );
        assert_eq!(projected.source, source.source);
        source.items.swap(0, 2);
        source.generation += 1;
    }
}

#[test]
fn file_expressions_filter_without_changing_shell_order_identity_or_source() {
    let source = snapshot(Path::new("C:/Media"));
    let mut browser = Browser::default();
    for (query, indices) in [
        ("image:|audio:", vec![0, 2, 3]),
        ("ext:jpg !z10", vec![2]),
        ("!<image: z10>", vec![1, 2, 3]),
        ("folder:C:/Media z?.jpg", vec![2]),
        ("folder:C:/Media2", vec![]),
        ("\"z2.jpg\"", vec![2]),
        ("dg:unknown", vec![]),
        ("!dg:unknown", vec![]),
        ("<image:", vec![]),
    ] {
        browser.query = query.into();
        let projected = browser.project(Some(&source)).0.expect("projection");
        let expected: Vec<_> = indices
            .into_iter()
            .map(|i| source.items[i].clone())
            .collect();
        assert_eq!(projected.items, expected, "{query}");
        assert_eq!(projected.generation, source.generation);
        assert_eq!(projected.folder_identity, source.folder_identity);
    }
    assert_eq!(source.items.len(), 4);
    assert!(browser.worker.is_none());
}

#[test]
fn search_keeps_notices_beside_the_editor() {
    let context = context(1.);
    let mut browser = Browser {
        query: "query".into(),
        notice: Some("Folder pending".into()),
        ..Default::default()
    };
    browser.sync_folder(Path::new("C:/Pictures"), &context);
    browser.query = "query".into();
    let size = egui::vec2(960., 576.);
    for _ in 0..3 {
        frame(&context, &mut browser, size, vec![]);
    }
    let output = frame(&context, &mut browser, size, vec![]).0;
    let input = context
        .read_response(browser.search_id.expect("search ID"))
        .expect("editor");
    assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Folder pending" && t.pos.x>input.rect.right() && t.pos.y>size.y-30.)));
}

#[test]
fn browser_filters_use_bottom_insets_and_one_row_at_every_height() {
    for density in [1.0, 1.25, 2.0] {
        for compact in [false, true] {
            let context = context(density);
            let mut browser = Browser::default();
            browser.sync_folder(Path::new("C:/Pictures"), &context);
            browser.counts.values = [124, 100, 23, 1];
            let size = egui::vec2(480.0, if compact { 240.0 } else { 600.0 });
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                output = frame(&context, &mut browser, size, vec![]).0;
            }
            let all = node(&output, "All");
            let image = node(&output, "Image");
            let audio = node(&output, "Audio");
            assert!((audio.bottom() - (size.y - 3.0)).abs() <= 1.0 / density);
            assert!((all.top() - audio.top()).abs() < 0.01);
            assert!(all.right() < image.left() && all.top() > 190.0);
            let right = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if ["All 124", "Image 100", "Video 23", "Audio 1"]
                            .contains(&text.galley.text()) =>
                    {
                        Some(text.pos.x + text.galley.size().x)
                    }
                    _ => None,
                })
                .fold(0.0, f32::max);
            assert!((right - (size.x - 10.0)).abs() <= 1.0 / density);
        }
    }
}

#[test]
fn browser_chevrons_center_the_visible_glyph_inside_the_unchanged_hitbox() {
    for density in [1.0, 1.25, 2.0] {
        let context = context(density);
        let mut browser = Browser::default();
        let folder = Path::new("C:/Parent/Current");
        browser.sync_folder(folder, &context);
        browser.worker_failed = true;
        cached_listing(&mut browser, folder, vec![]);
        let size = egui::vec2(960.0, 600.0);
        for _ in 0..3 {
            frame(&context, &mut browser, size, vec![]);
        }
        for open in [false, true] {
            let mut output = frame(&context, &mut browser, size, vec![]).0;
            let hitbox = node(&output, "Subfolders: Parent");
            if open {
                click(&context, &mut browser, size, hitbox.center());
                output = frame(&context, &mut browser, size, vec![]).0;
            }
            let icon = context
                .data(|data| {
                    data.get_temp::<(u32, egui::TextureHandle)>(egui::Id::new((
                        "fluent-icon",
                        if open {
                            crate::fluent::Kind::ChevronUp
                        } else {
                            crate::fluent::Kind::ChevronRight
                        },
                    )))
                })
                .expect("chevron texture")
                .1;
            let bounds = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh)
                        if mesh.texture_id == icon.id()
                            && hitbox.contains(mesh.calc_bounds().center()) =>
                    {
                        Some(mesh.calc_bounds())
                    }
                    _ => None,
                })
                .expect("Fluent chevron");
            assert!(bounds.center().distance(hitbox.center()) <= 0.75 / density);
            assert!((hitbox.height() - 24.0).abs() < 0.01);
        }
    }
}

#[test]
fn separator_uses_the_pixel_above_the_status_row() {
    for density in [1.0, 1.25, 2.0] {
        let context = context(1.0);
        context.data_mut(|data| data.insert_temp("browser-native-dpi".into(), density));
        let mut browser = Browser::default();
        let size = egui::vec2(960.0, 221.0);
        frame(&context, &mut browser, size, vec![]);
        let (output, _) = frame(&context, &mut browser, size, vec![]);
        let top = ((size.y - chrome::STATUS_HEIGHT) * density).round() - 1.0;
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == chrome::BORDER && (stroke.width * density - 1.0).abs() < 0.01
                    && (points[0].y * density - top - 0.5).abs() < 0.02
                    && points[1].x - points[0].x > 950.0
                    && shape.clip_rect.top() * density <= top + 0.01
            )),
            "separator at density {density}"
        );
    }
}

fn frame(
    context: &Context,
    browser: &mut Browser,
    size: Vec2,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<PathBuf>) {
    let (output, action) = action_frame(context, browser, size, events);
    (
        output,
        action.and_then(|action| match action {
            Action::Folder(path, _) => Some(path),
            Action::OpenGallery
            | Action::ToggleGallery
            | Action::History(_)
            | Action::Menu(_)
            | Action::FocusCurrent
            | Action::Pinned(_) => None,
        }),
    )
}

fn action_frame(
    context: &Context,
    browser: &mut Browser,
    size: Vec2,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<Action>) {
    let mut target = None;
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    if let Some(density) = context.data(|data| data.get_temp::<f32>("browser-native-dpi".into())) {
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(density);
    }
    let output = context.run_ui(input, |ui| {
        target = browser
            .show(
                ui.ctx(),
                ui.ctx().content_rect(),
                true,
                true,
                Some(&Default::default()),
            )
            .or(target.take());
    });
    (output, target)
}

fn node(output: &egui::FullOutput, label: &str) -> Rect {
    let (_, node) = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree")
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label) || node.value() == Some(label))
        .unwrap_or_else(|| {
            panic!(
                "node {label}; available: {:?}",
                output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree")
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| node.label())
                    .collect::<Vec<_>>()
            )
        });
    let bounds = node.bounds().expect("bounds");
    Rect::from_min_max(
        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
    )
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}
fn click(
    context: &Context,
    browser: &mut Browser,
    size: Vec2,
    pos: egui::Pos2,
) -> (egui::FullOutput, Option<PathBuf>) {
    frame(
        context,
        browser,
        size,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    frame(
        context,
        browser,
        size,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    )
}

#[test]
fn browser_projection_preserves_shell_identity_order_and_caches_between_paints() {
    let folder = Path::new("C:/pictures/alpha");
    let source = snapshot(folder);
    let mut browser = Browser::default();
    browser.sync_folder(folder, &context(1.0));
    browser.query = "z".into();
    browser.filter = Some(MediaKind::Image);
    let (projected, changed) = browser.project(Some(&source));
    assert!(changed);
    let projected = projected.expect("projection");
    assert_eq!(
        projected.items,
        [source.items[0].clone(), source.items[2].clone()]
    );
    assert_eq!(projected.folder_identity, source.folder_identity);
    assert_eq!(
        projected.generation, source.generation,
        "drag ownership stays tied to the Shell snapshot"
    );
    assert!(Arc::ptr_eq(
        &projected,
        &browser.project(Some(&source)).0.expect("cached")
    ));
    browser.query = "alpha".into();
    assert_eq!(
        browser
            .project(Some(&source))
            .0
            .expect("filename-only search")
            .items,
        [source.items[1].clone()]
    );
    assert_eq!(source.items.len(), 4);
    let next = snapshot(Path::new("C:/other"));
    browser.sync_folder(&next.folder_path, &context(1.0));
    assert_eq!(browser.query, "alpha");
    assert!(browser.snapshot().is_none());
    browser.project(None);
    assert_eq!(
        browser.project(Some(&next)).0.expect("new folder").items,
        [next.items[1].clone()]
    );
    assert_eq!(
        browser.filter, None,
        "an unavailable hidden filter is retired"
    );
    assert!(
        browser.worker.is_none(),
        "projection never creates a directory worker"
    );
}

fn cached_listing(
    browser: &mut Browser,
    path: &Path,
    folders: Vec<towavue_runtime_windows::BrowserFolder>,
) {
    browser.cache.push(Arc::new(FolderListing {
        path: path.to_owned(),
        folders,
        truncated: false,
        unavailable: false,
    }));
}

#[test]
fn current_chevron_survives_palette_and_tab_changes_until_a_fresh_listing() {
    let context = context(1.0);
    let folder = Path::new("C:/Pictures");
    let mut tabs = towavue_core::TabSet::default();
    let a = tabs.open_new(folder.join("a.jpg"), MediaKind::Image);
    let b = tabs.open_new(folder.join("b.jpg"), MediaKind::Image);
    let mut browser = Browser::default();
    browser.switch_tab(Some(a), Some(&context));
    browser.sync_folder(folder, &context);
    cached_listing(
        &mut browser,
        folder,
        vec![towavue_runtime_windows::BrowserFolder {
            path: folder.join("Branch"),
            has_children: None,
        }],
    );
    for _ in 0..3 {
        browser.hide(Some(&context));
        assert!(browser.cache.is_empty());
        assert!(browser.has_children(folder));
    }
    browser.switch_tab(Some(b), Some(&context));
    browser.sync_folder(folder, &context);
    assert!(!browser.has_children(folder));
    browser.switch_tab(Some(a), Some(&context));
    assert!(browser.has_children(folder));
    browser.sync_folder(Path::new("C:/Other"), &context);
    assert!(!browser.has_children(&browser.folder));
    browser.sync_folder(folder, &context);
    browser.current_has_children = true;
    cached_listing(&mut browser, folder, vec![]);
    browser.hide(Some(&context));
    assert!(!browser.has_children(folder));
}

#[test]
fn taller_breadcrumb_submenu_stays_above_root_bottom() {
    for density in [1.0, 1.25, 2.0] {
        let context = context(density);
        let mut browser = Browser::default();
        let folder = Path::new("C:/Parent/Current");
        browser.sync_folder(folder, &context);
        let branch = folder.join("Branch");
        cached_listing(
            &mut browser,
            folder,
            vec![towavue_runtime_windows::BrowserFolder {
                path: branch.clone(),
                has_children: Some(true),
            }],
        );
        cached_listing(
            &mut browser,
            &branch,
            (0..4)
                .map(|i| towavue_runtime_windows::BrowserFolder {
                    path: branch.join(format!("Child{i}")),
                    has_children: Some(false),
                })
                .collect(),
        );
        let size = egui::vec2(640.0, 260.0);
        let settle = |browser: &mut Browser| {
            for _ in 0..3 {
                frame(&context, browser, size, vec![]);
            }
            frame(&context, browser, size, vec![]).0
        };
        let opener = node(&settle(&mut browser), "Subfolders: Current");
        click(&context, &mut browser, size, opener.center());
        let arrow = node(&settle(&mut browser), "Subfolders: Branch");
        click(&context, &mut browser, size, arrow.center());
        let child = node(&settle(&mut browser), "Child3");
        assert!(
            (child.bottom() - arrow.bottom()).abs() <= 1.0 / density,
            "{density}: {child:?} vs {arrow:?}"
        );
    }
}

#[test]
fn browser_long_child_name_truncates_without_raising_or_separating_the_cascade() {
    let context = context(1.0);
    let mut browser = Browser::default();
    let folder = Path::new("C:/Parent/Current");
    browser.sync_folder(folder, &context);
    let branch = folder.join("branch with a long name");
    let long = branch.join("A very long child name ".repeat(50));
    cached_listing(
        &mut browser,
        folder,
        vec![towavue_runtime_windows::BrowserFolder {
            path: branch.clone(),
            has_children: Some(true),
        }],
    );
    cached_listing(
        &mut browser,
        &branch,
        vec![towavue_runtime_windows::BrowserFolder {
            path: long.clone(),
            has_children: Some(false),
        }],
    );
    let size = egui::vec2(320.0, 220.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let opener = node(&output, "Subfolders: Current");
    click(&context, &mut browser, size, opener.center());
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let arrow = node(&output, "Subfolders: branch with a long name");
    click(&context, &mut browser, size, arrow.center());
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let child = node(&output, &crate::folder_navigation::folder_name(&long));
    assert!(child.bottom() <= opener.top(), "status popup opens upward");
    assert!(
        (child.top() - arrow.top()).abs() < 1.0,
        "one-row child stays row-aligned"
    );
    assert!(child.width() < size.x);
    let text = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text.starts_with("A very long child") => {
                Some(text)
            }
            _ => None,
        })
        .expect("long child text");
    assert!(text.galley.elided);
    let parent = node(&output, "branch with a long name").union(arrow);
    let margin = egui::Frame::menu(&context.global_style())
        .total_margin()
        .sum()
        .x;
    assert!(
        child.right() < arrow.left(),
        "fixture opens left: {child:?} {arrow:?}"
    );
    if child.left() >= parent.right() {
        assert!((child.left() - parent.right() - (margin - 1.0)).abs() < 1.0);
    } else {
        assert!(
            (child.right() + margin * 0.5 - arrow.left() - 1.0).abs() < 1.0,
            "left child meets the chevron: {arrow:?} {child:?}"
        );
        let point = egui::pos2(child.right() - 2.0, arrow.center().y);
        for _ in 0..4 {
            output = frame(
                &context,
                &mut browser,
                size,
                vec![egui::Event::PointerMoved(point)],
            )
            .0;
            assert_eq!(
                node(&output, &crate::folder_navigation::folder_name(&long)),
                child
            );
        }
        assert_eq!(click(&context, &mut browser, size, point).1, Some(long));
    }
}

#[test]
#[ignore = "hidden D3D11/WASAPI navigation control; generated silent media only"]
fn browser_native_navigation_stays_paused_until_explicit_play() {
    use crate::*;
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let Some(root) = tests::isolated_test_root(
        "thumbnail_header::tests::browser_native_navigation_stays_paused_until_explicit_play",
    ) else {
        return;
    };
    let ffmpeg =
        PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("FFmpeg")).join("bin/ffmpeg.exe");
    for (name, source, codec) in [
        ("silent.wav", "anullsrc=r=48000:cl=stereo", "pcm_s16le"),
        ("silent.mp4", "color=red:s=64x64:r=30", "mpeg4"),
    ] {
        assert!(
            tests::hidden_command(&ffmpeg)
                .args([
                    "-v", "error", "-f", "lavfi", "-i", source, "-t", "2", "-c", codec
                ])
                .arg(root.join(name))
                .status()
                .expect("fixture")
                .success()
        );
    }
    struct Trial {
        root: PathBuf,
        complete: bool,
    }
    impl winit::application::ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
            let (send, receive) = std::sync::mpsc::channel();
            let mut app = Application::new(None, move |event| {
                let _ = send.send(event);
            })
            .expect("app");
            let window = Arc::new(
                event_loop
                    .create_window(winit::window::Window::default_attributes().with_visible(false))
                    .expect("hidden window"),
            );
            app.renderer = Some(FrameRenderer::new(window.as_ref()).expect("D3D11"));
            app.window = Some(window);
            app.ui_context = Some(fonts::test_context());
            tab_transfer::tests::install(
                &mut app,
                self.root.join("origin.bmp"),
                tab_transfer::tests::decoded(false),
            );
            for name in ["silent.wav", "silent.mp4"] {
                app.thumbnail_view_open = true;
                app.navigate_to_unchecked(self.root.join(name));
                let deadline = Instant::now() + Duration::from_secs(10);
                while app.session.is_none() {
                    while let Ok(event) = receive.try_recv() {
                        app.handle_app_event(event);
                    }
                    app.finish_folder_load();
                    assert!(
                        Instant::now() < deadline,
                        "session: {:?}",
                        app.playback_error
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert!(app.thumbnail_view_open);
                assert_eq!(app.state, PlaybackState::Paused);
                let position = app.current_position();
                let until = Instant::now() + Duration::from_millis(200);
                while Instant::now() < until {
                    while let Ok(event) = receive.try_recv() {
                        app.handle_app_event(event);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert_eq!(app.state, PlaybackState::Paused);
                assert_eq!(app.current_position(), position, "paused clock: {name}");
                app.close_thumbnail_view();
                app.toggle_pause();
                assert_eq!(app.state, PlaybackState::Playing, "explicit play: {name}");
            }
            self.complete = true;
            event_loop.exit();
        }
        fn window_event(
            &mut self,
            _: &winit::event_loop::ActiveEventLoop,
            _: winit::window::WindowId,
            _: winit::event::WindowEvent,
        ) {
        }
    }
    let mut trial = Trial {
        root,
        complete: false,
    };
    winit::event_loop::EventLoop::builder()
        .with_any_thread(true)
        .build()
        .expect("event loop")
        .run_app(&mut trial)
        .expect("trial");
    assert!(trial.complete);
}

#[test]
fn browser_menus_expand_after_loading_align_labels_and_retain_address_input() {
    let context = context(1.0);
    let mut browser = Browser::default();
    let folder = Path::new("C:/Ancestor/Parent/Current");
    browser.sync_folder(folder, &context);
    browser.worker_failed = true;
    browser.counts.values = [3, 1, 1, 1];
    cached_listing(&mut browser, folder, vec![]);
    let size = egui::vec2(960.0, 600.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    assert!(
        !output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree")
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Subfolders: Current")),
        "leaf breadcrumb has no arrow"
    );
    let opener = node(&output, "Subfolders: Parent");
    let current = node(&output, "Current");
    let blank = egui::pos2(size.x - 260.0, current.center().y);
    click(&context, &mut browser, size, opener.center());
    for _ in 0..3 {
        frame(&context, &mut browser, size, vec![]);
    }
    cached_listing(
        &mut browser,
        folder.parent().expect("parent"),
        (0..30)
            .map(|index| towavue_runtime_windows::BrowserFolder {
                path: folder
                    .parent()
                    .expect("parent")
                    .join(format!("folder{index:02}")),
                has_children: Some(index == 0),
            })
            .collect(),
    );
    for _ in 0..5 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let first = node(&output, "folder00");
    let last = node(&output, "folder20");
    assert!(
        last.bottom() - first.top() > 500.0,
        "loading height must not constrain the menu"
    );
    assert!(
        last.width() < 160.0,
        "short names produce a compact menu: {last:?}"
    );
    let text_x = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos.x),
                _ => None,
            })
            .expect("menu text")
    };
    assert!(
        (text_x("folder00") - text_x("folder01")).abs() < 0.1,
        "branch and leaf text align left"
    );
    output = frame(
        &context,
        &mut browser,
        size,
        vec![egui::Event::PointerMoved(current.center())],
    )
    .0;
    let current_node = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree")
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Current"))
        .expect("current");
    assert!(
        !current_node.1.is_disabled(),
        "open menu retains breadcrumb hover and clicks"
    );
    for label in ["All", "Image", "Video", "Audio"] {
        let tree = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree");
        let (_, control) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .expect("filter");
        assert!(
            !control.is_disabled(),
            "open folder menu keeps {label} enabled"
        );
        let text = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with(&format!("{label} ")) => {
                    Some(text)
                }
                _ => None,
            })
            .expect("filter text");
        assert_eq!(
            if text.galley.job.sections[0].format.color == egui::Color32::PLACEHOLDER {
                text.fallback_color
            } else {
                text.galley.job.sections[0].format.color
            },
            if label == "All" {
                chrome::FOREGROUND
            } else {
                chrome::FAINT
            }
        );
    }
    assert_eq!(
        click(&context, &mut browser, size, current.center())
            .1
            .as_deref(),
        Some(folder)
    );
    assert!(
        !egui::Popup::is_any_open(&context),
        "outside breadcrumb click dismisses the menu"
    );
    for _ in 0..3 {
        frame(&context, &mut browser, size, vec![]);
    }
    click(&context, &mut browser, size, opener.center());
    frame(&context, &mut browser, size, vec![]);
    assert!(
        egui::Popup::is_any_open(&context),
        "menu reopened before outside click"
    );
    assert!(click(&context, &mut browser, size, blank).1.is_none());
    for _ in 0..3 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(204))), "text header has no dimming band");
}

#[test]
fn browser_elided_ancestors_are_ordered_menu_targets_and_gutters_change_continuously() {
    let context = context(1.0);
    let mut browser = Browser::default();
    let folder = Path::new("C:/very-long-ancestor/another-long-parent/near-parent/Current");
    browser.sync_folder(folder, &context);
    cached_listing(&mut browser, folder, vec![]);
    let size = egui::vec2(480.0, 600.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    click(&context, &mut browser, size, node(&output, "…").center());
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let root = node(&output, "C:");
    let ancestor = node(&output, "very-long-ancestor");
    assert!(
        ancestor.top() >= 18.0 && root.top() >= ancestor.bottom(),
        "each parent appears below its child, with the root last"
    );
    assert_eq!(
        click(&context, &mut browser, size, ancestor.center()).1,
        Some(PathBuf::from("C:/very-long-ancestor"))
    );
    assert!(!egui::Popup::is_any_open(&context));
    let mut previous: Option<Rect> = None;
    for width in 280..1000 {
        output = frame(
            &context,
            &mut browser,
            egui::vec2(width as f32, 600.0),
            vec![],
        )
        .0;
        let address = node(&output, "Search");
        if let Some(previous) = previous {
            assert!((address.left() - previous.left()).abs() <= 1.01);
            assert!((address.width() - previous.width()).abs() <= 1.01);
        }
        previous = Some(address);
    }
}

#[test]
fn browser_header_has_only_search_input_and_preserves_breadcrumbs_on_blank_click() {
    for density in [1.0, 1.25, 2.0] {
        for width in [240.0, 480.0, 960.0] {
            let context = context(density);
            let mut browser = Browser::default();
            browser.sync_folder(Path::new("C:/Pictures"), &context);
            let size = egui::vec2(width, 400.0);
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                output = frame(&context, &mut browser, size, vec![]).0;
            }
            let search = node(&output, "Search");
            assert!(search.width() <= 250.0);
            assert_eq!(search.width(), 24.0);
            let inputs = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .filter(|(_, node)| node.role() == egui::accesskit::Role::TextInput)
                .count();
            assert_eq!(inputs, 0, "the editor is hidden until Search is activated");
            assert!(node(&output, "Pictures").left() > search.right());
            let blank = egui::pos2(search.left() - 1.0, search.center().y);
            assert!(click(&context, &mut browser, size, blank).1.is_none());
            assert!(
                frame(
                    &context,
                    &mut browser,
                    size,
                    vec![
                        egui::Event::Text("C:/new-place".into()),
                        key(egui::Key::Enter)
                    ]
                )
                .1
                .is_none()
            );
            assert_eq!(browser.folder, Path::new("C:/Pictures"));
            click(&context, &mut browser, size, search.center());
            for _ in 0..3 {
                frame(&context, &mut browser, size, vec![]);
            }
            frame(
                &context,
                &mut browser,
                size,
                vec![egui::Event::Text("mountain".into())],
            );
            assert_eq!(browser.query, "mountain");
            click(&context, &mut browser, size, search.center());
            let output = frame(&context, &mut browser, size, vec![]).0;
            assert!(browser.query.is_empty());
            assert!(node(&output, "Pictures").left() > search.right());
            click(&context, &mut browser, size, search.center());
            frame(&context, &mut browser, size, vec![key(egui::Key::Escape)]);
            assert!(browser.query.is_empty());
        }
    }
}

#[test]
fn empty_search_collapses_on_toggle_hide_and_folder_change() {
    let context = context(1.);
    let mut browser = Browser::default();
    browser.sync_folder(Path::new("C:/Pictures"), &context);
    browser.worker_failed = true;
    let size = egui::vec2(960., 400.);
    for _ in 0..3 {
        frame(&context, &mut browser, size, vec![]);
    }
    let search = node(&frame(&context, &mut browser, size, vec![]).0, "Search").center();
    for action in 0..3 {
        click(&context, &mut browser, size, search);
        frame(&context, &mut browser, size, vec![]);
        assert!(context.text_edit_focused());
        match action {
            0 => {
                click(&context, &mut browser, size, search);
            }
            1 => browser.hide(Some(&context)),
            _ => browser.sync_folder(Path::new("C:/Other"), &context),
        }
        let output = frame(&context, &mut browser, size, vec![]).0;
        assert!(!context.text_edit_focused());
        node(&output, if action == 2 { "Other" } else { "Pictures" });
    }
    click(&context, &mut browser, size, search);
    frame(
        &context,
        &mut browser,
        size,
        vec![egui::Event::Text("photo".into())],
    );
    browser.hide(Some(&context));
    frame(&context, &mut browser, size, vec![]);
    assert_eq!(browser.query, "photo");
    browser.sync_folder(Path::new("C:/Pictures"), &context);
    let output = frame(&context, &mut browser, size, vec![]).0;
    assert_eq!(browser.query, "photo");
    node(&output, "Cancel");
}

#[test]
fn browser_lazy_cascade_reaches_descendants_without_opening_empty_parent() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_header::tests::browser_lazy_cascade_reaches_descendants_without_opening_empty_parent",
    ) else {
        return;
    };
    std::fs::create_dir_all(root.join("empty/deep")).expect("nested folders");
    let context = context(1.0);
    let mut browser = Browser::default();
    browser.sync_folder(&root, &context);
    let size = egui::vec2(1160.0, 600.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !browser.cache.iter().any(|listing| listing.path == root) {
        assert!(
            std::time::Instant::now() < deadline,
            "initial arrow metadata"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let root_arrow = node(
        &output,
        &format!(
            "Subfolders: {}",
            crate::folder_navigation::folder_name(&root)
        ),
    );
    assert!(
        click(&context, &mut browser, size, root_arrow.center())
            .1
            .is_none()
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        output = frame(&context, &mut browser, size, vec![]).0;
        if browser.prefetch.children(&root.join("empty")) == Some(true) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "child arrow metadata");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let arrow = node(&output, "Subfolders: empty");
    assert!(
        click(&context, &mut browser, size, arrow.center())
            .1
            .is_none(),
        "arrow explores without replacing media"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        output = frame(&context, &mut browser, size, vec![]).0;
        if browser
            .cache
            .iter()
            .any(|listing| listing.path == root.join("empty"))
        {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "nested listing");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for _ in 0..4 {
        output = frame(&context, &mut browser, size, vec![]).0;
    }
    let deep = node(&output, "deep");
    assert_eq!(
        click(&context, &mut browser, size, deep.center()).1,
        Some(root.join("empty/deep"))
    );
    browser.hide(Some(&context));
    assert!(browser.cache.is_empty());
    assert!(
        browser
            .worker
            .as_ref()
            .expect("lazy worker")
            .result()
            .is_none()
    );
}

#[test]
fn browser_navigation_retains_tab_thumbnail_view_dirty_guards_and_rejects_stale_actions() {
    use crate::*;
    let Some(root) = tests::isolated_test_root(
        "thumbnail_header::tests::browser_navigation_retains_tab_thumbnail_view_dirty_guards_and_rejects_stale_actions",
    ) else {
        return;
    };
    let a = root.join("a/first.bmp");
    let b = root.join("b/second.bmp");
    for path in [&a, &b] {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        tab_transfer::tests::bitmap(path);
    }
    std::fs::create_dir(root.join("empty")).expect("empty");
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(context(1.0));
    let tab =
        tab_transfer::tests::install(&mut app, a.clone(), tab_transfer::tests::decoded(false));
    app.thumbnail_view_open = true;
    let settle = |app: &mut Application<_>| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.pending_folder.is_some() {
            app.finish_folder_load();
            assert!(Instant::now() < deadline, "folder delivery");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let pending_before = app
        .pending_folder
        .as_ref()
        .map(|(generation, _)| *generation);
    app.handle_ui_action(UiAction::ThumbnailViewFolder(
        Some(tab),
        app.media_generation.wrapping_sub(1),
        root.join("b"),
        false,
    ));
    assert_eq!(
        app.pending_folder
            .as_ref()
            .map(|(generation, _)| *generation),
        pending_before
    );
    app.handle_ui_action(UiAction::ThumbnailViewFolder(
        Some(tab),
        app.media_generation,
        root.join("empty"),
        false,
    ));
    settle(&mut app);
    assert_eq!(app.path.as_ref(), Some(&a));
    assert!(app.thumbnail_view_open);
    app.push_visual_edit(EditOperation::RotateClockwise);
    app.handle_ui_action(UiAction::ThumbnailViewFolder(
        Some(tab),
        app.media_generation,
        root.join("b"),
        false,
    ));
    settle(&mut app);
    assert!(matches!(
        app.pending_guard,
        Some(GuardedAction::NavigateFromFolder(..))
    ));
    app.resolve_guard(GuardDecision::Cancel);
    assert_eq!(app.path.as_ref(), Some(&a));
    app.handle_ui_action(UiAction::ThumbnailViewFolder(
        Some(tab),
        app.media_generation,
        root.join("b"),
        false,
    ));
    settle(&mut app);
    app.resolve_guard(GuardDecision::Discard);
    assert_eq!(app.path.as_ref(), Some(&b));
    assert_eq!(app.tabs.active_id(), Some(tab));
    assert!(app.thumbnail_view_open);
}

#[test]
#[ignore = "requires hidden hardware D3D11; optional ThumbnailView browser readbacks"]
fn browser_header_reaches_gpu_at_supported_densities() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let Some(_root) = crate::tests::isolated_test_root(
        "thumbnail_header::tests::browser_header_reaches_gpu_at_supported_densities",
    ) else {
        return;
    };
    struct Trial {
        complete: bool,
    }
    impl winit::application::ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
            let window = event_loop
                .create_window(winit::window::Window::default_attributes().with_visible(false))
                .expect("hidden window");
            let mut renderer = towavue_runtime_windows::FrameRenderer::new(&window).expect("D3D11");
            for density in [1.0, 1.25, 2.0] {
                for width in [320.0, 480.0, 960.0] {
                    // Native DPI must not be modeled as UI zoom: raster rounding
                    // happens before the renderer applies that separate zoom.
                    let context = context(1.0);
                    context.data_mut(|data| data.insert_temp("browser-native-dpi".into(), density));
                    let size = egui::vec2(width, 220.0);
                    let pixels_w = (size.x * density) as u32;
                    let pixels_h = (size.y * density) as u32;
                    renderer
                        .resize_surface(pixels_w, pixels_h)
                        .expect("surface");
                    let mut browser = Browser::default();
                    browser
                        .sync_folder(Path::new("C:/Users/Viewer/Pictures/Travel 2026"), &context);
                    browser.cache.push(Arc::new(FolderListing {
                        path: browser.folder.clone(),
                        folders: vec![towavue_runtime_windows::BrowserFolder {
                            path: browser.folder.join("Mountains"),
                            has_children: Some(false),
                        }],
                        truncated: false,
                        unavailable: false,
                    }));
                    browser.counts.values = [120, 80, 30, 10];
                    for mode in 0..9 {
                        let previous = frame(&context, &mut browser, size, vec![]).0;
                        let close = previous
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .expect("tree")
                            .nodes
                            .iter()
                            .find(|(_, node)| node.label() == Some("Cancel"))
                            .and_then(|(_, node)| node.bounds())
                            .map(|b| {
                                egui::pos2(
                                    ((b.x0 + b.x1) * 0.5) as f32,
                                    ((b.y0 + b.y1) * 0.5) as f32,
                                )
                            });
                        renderer
                            .render_ui(&context, previous)
                            .expect("search close textures");
                        if let Some(pos) = close {
                            let closed = click(&context, &mut browser, size, pos).0;
                            renderer.render_ui(&context, closed).expect("closed search");
                        }

                        browser.navigation = [true, mode > 0];
                        if mode == 5 {
                            browser.cache.clear();
                            let folder = browser.folder.clone();
                            cached_listing(
                                &mut browser,
                                &folder,
                                (0..30)
                                    .map(|index| towavue_runtime_windows::BrowserFolder {
                                        path: folder.join(format!("Folder {index:02}")),
                                        has_children: Some(index == 0),
                                    })
                                    .collect(),
                            );
                        } else if mode == 6 {
                            browser.sync_folder(Path::new("C:/very-long-ancestor-with-an-extra-long-name/another-long-parent-with-an-extra-long-name/third-long-ancestor-for-overflow-at-wide-window/near-parent/Current"), &context);
                            let folder = browser.folder.clone();
                            cached_listing(&mut browser, &folder, vec![]);
                        } else if mode == 7 {
                            browser.sync_folder(
                                Path::new("C:/Users/Viewer/Pictures/Travel 2026"),
                                &context,
                            );
                            let folder = browser.folder.clone();
                            cached_listing(&mut browser, &folder, vec![]);
                        }
                        browser.query = if mode == 2 {
                            "mountain".into()
                        } else {
                            String::new()
                        };
                        browser.filter = (mode == 2).then_some(MediaKind::Image);
                        browser.notice = (mode == 8).then(|| "Copied file path".into());
                        let initial =
                            frame(&context, &mut browser, size, vec![egui::Event::PointerGone]).0;
                        let hover = match mode {
                            3 => Some(node(&initial, "Travel 2026").center()),
                            4 => Some(node(&initial, "Subfolders: Travel 2026").center()),
                            _ => None,
                        };
                        renderer
                            .clear([0.18, 0.25, 0.32, 1.0])
                            .expect("initial background");
                        renderer
                            .render_ui(&context, initial)
                            .expect("initial UI textures");
                        if mode == 1 {
                            let output = frame(&context, &mut browser, size, vec![]).0;
                            let search = node(&output, "Search");
                            renderer
                                .render_ui(&context, output)
                                .expect("search textures");
                            let output = click(&context, &mut browser, size, search.center()).0;
                            renderer
                                .render_ui(&context, output)
                                .expect("focused search");
                        }
                        if mode == 5 || mode == 6 {
                            let (output, _) = frame(&context, &mut browser, size, vec![]);
                            let label = match mode {
                                5 => "Subfolders: Travel 2026",
                                6 => "…",
                                _ => localization::text(&context, Text::GalleryFilter),
                            };
                            // AccessKit bounds and injected events both use
                            // logical points; only the render target uses pixels.
                            let pos = node(&output, label).center();
                            renderer
                                .render_ui(&context, output)
                                .expect("menu anchor textures");
                            // The filter opens on press, while breadcrumbs open
                            // on release. Upload atlas deltas from both frames.
                            for pressed in [true, false] {
                                let (output, _) = frame(
                                    &context,
                                    &mut browser,
                                    size,
                                    vec![
                                        egui::Event::PointerMoved(pos),
                                        egui::Event::PointerButton {
                                            pos,
                                            button: egui::PointerButton::Primary,
                                            pressed,
                                            modifiers: egui::Modifiers::NONE,
                                        },
                                    ],
                                );
                                renderer.render_ui(&context, output).expect("menu textures");
                            }
                        }
                        for pass in 0..5 {
                            let output = frame(
                                &context,
                                &mut browser,
                                size,
                                hover
                                    .map(|pos| vec![egui::Event::PointerMoved(pos)])
                                    .unwrap_or_default(),
                            )
                            .0;
                            assert_eq!(output.pixels_per_point, density);
                            assert_eq!(context.zoom_factor(), 1.0);
                            if mode == 1 || mode == 2 {
                                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                                    egui::Shape::Rect(shape) if shape.fill==chrome::FOREGROUND && shape.rect.width()>=90.0 && shape.rect.height()<=1.01)),
                                    "status search is borderless");
                            }
                            renderer.clear([0.18, 0.25, 0.32, 1.0]).expect("background");
                            renderer.render_ui(&context, output).expect("UI");
                            if pass == 4 {
                                if mode == 5 || mode == 6 {
                                    assert!(
                                        egui::Popup::is_any_open(&context),
                                        "menu {mode} at density {density}/{width}"
                                    );
                                }
                                let pixels =
                                    renderer.verification_surface_rgba().expect("readback");
                                assert_eq!(pixels.len(), (pixels_w * pixels_h * 4) as usize);
                                if let Some(directory) =
                                    std::env::var_os("TOWAVUE_REFERENCE_RENDER_DIR")
                                {
                                    std::fs::write(
                                        PathBuf::from(directory).join(format!(
                                            "browser-{mode}-{pixels_w}x{pixels_h}.rgba"
                                        )),
                                        pixels,
                                    )
                                    .expect("readback file");
                                }
                            }
                            renderer.present_surface().expect("Present");
                        }
                    }
                }
            }
            self.complete = true;
            event_loop.exit();
        }
        fn window_event(
            &mut self,
            _: &winit::event_loop::ActiveEventLoop,
            _: winit::window::WindowId,
            _: winit::event::WindowEvent,
        ) {
        }
    }
    let mut trial = Trial { complete: false };
    let mut builder = winit::event_loop::EventLoop::builder();
    builder.with_any_thread(true);
    builder
        .build()
        .expect("event loop")
        .run_app(&mut trial)
        .expect("trial");
    assert!(trial.complete);
}

#[test]
fn browser_search_retains_media_focus_and_filtered_tab_traversal_uses_paths() {
    use crate::*;
    let Some(root) = tests::isolated_test_root(
        "thumbnail_header::tests::browser_search_retains_media_focus_and_filtered_tab_traversal_uses_paths",
    ) else {
        return;
    };
    let a = root.join("z10.bmp");
    let b = root.join("z2.bmp");
    tab_transfer::tests::bitmap(&a);
    tab_transfer::tests::bitmap(&b);
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = context(1.0);
    app.ui_context = Some(context.clone());
    let tab =
        tab_transfer::tests::install(&mut app, a.clone(), tab_transfer::tests::decoded(false));
    app.thumbnail_view_open = true;
    let mut source = snapshot(&root);
    source.items[0].path = a.clone();
    source.items[2].path = b.clone();
    app.folder_snapshot = Some(source.clone());
    let size = egui::vec2(960.0, 400.0);
    let draw = |app: &mut Application<_>, events| {
        let mut actions = Vec::new();
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| app.draw_thumbnail_view(ui.ctx(), ui.ctx().content_rect(), None, &mut actions),
        );
        assert!(actions.is_empty());
        output
    };
    let mut output = egui::FullOutput::default();
    for _ in 0..4 {
        output = draw(&mut app, vec![]);
    }
    let card = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree")
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label() == Some("z10.bmp")
                && node
                    .bounds()
                    .is_some_and(|b| b.y1 < f64::from(size.y - crate::chrome::STATUS_HEIGHT))
        })
        .expect("media card, excluding the status filename")
        .1
        .bounds()
        .expect("bounds");
    assert!(
        ((card.y0 + card.y1) * 0.5 - 152.0).abs() < 1.0,
        "grid keeps its top padding and cell center: {card:?}"
    );
    let dim = output
        .shapes
        .iter()
        .position(|shape| {
            matches!(&shape.shape,
        egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(204))
        })
        .expect("backdrop");
    let search_paint = output
        .shapes
        .iter()
        .position(|shape| {
            matches!(&shape.shape,
        egui::Shape::Mesh(mesh) if mesh.calc_bounds().intersects(node(&output, "Search")))
        })
        .expect("header text");
    assert!(
        search_paint > dim,
        "the full media backdrop must stay behind the header"
    );
    for (label, expected) in [("Video", Some(MediaKind::Video)), ("All", None)] {
        let position = node(&output, label).center();
        draw(&mut app, vec![egui::Event::PointerMoved(position)]);
        let hovered = draw(&mut app, vec![]);
        assert_eq!(
            hovered.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
        for pressed in [true, false] {
            draw(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        output = draw(&mut app, vec![]);
        assert_eq!(
            app.thumbnail_header.filter, expected,
            "footer must receive clicks above the strip"
        );
    }
    let search = node(&output, "Search");
    let pos = search.center();
    for pressed in [true, false] {
        draw(
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    draw(&mut app, vec![egui::Event::Text("z2".into())]);
    assert_eq!(app.thumbnail_header.query, "z2");
    assert!(
        context.text_edit_focused(),
        "filtering must not steal editor focus"
    );
    assert_eq!(app.path.as_ref(), Some(&a));
    assert_eq!(
        app.thumbnail_header
            .snapshot()
            .expect("projection")
            .items
            .iter()
            .map(|item| &item.path)
            .collect::<Vec<_>>(),
        vec![&b]
    );
    draw(&mut app, vec![key(egui::Key::Escape)]);
    assert!(app.thumbnail_header.query.is_empty());
    assert!(app.thumbnail_view_open);
    app.thumbnail_header.query = "z".into();
    app.thumbnail_header.filter = Some(MediaKind::Image);
    draw(&mut app, vec![]);
    context.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    assert!(app.navigate_thumbnail_view_tab(&"Tab".parse().expect("key")));
    assert_eq!(app.path.as_ref(), Some(&b));
    assert_eq!(app.tabs.active_id(), Some(tab));
    assert!(app.thumbnail_view_open);
    app.folder_snapshot = Some(source.clone());
    app.thumbnail_header.query = "z2".into();
    draw(&mut app, vec![]);
    let generation = app.media_generation;
    assert!(app.navigate_thumbnail_view_tab(&"Tab".parse().expect("key")));
    assert_eq!(
        app.media_generation, generation,
        "a single filtered item must not reload"
    );
    app.thumbnail_header.query = "no-match".into();
    app.folder_snapshot = Some(source);
    draw(&mut app, vec![]);
    assert!(
        app.thumbnail_header
            .snapshot()
            .expect("empty projection")
            .items
            .is_empty()
    );
    assert!(app.navigate_thumbnail_view_tab(&"Tab".parse().expect("key")));
    assert_eq!(app.path.as_ref(), Some(&b));
}
#[test]
fn folder_status_menus_size_to_their_current_message() {
    for density in [1.0, 1.25, 2.0] {
        let context = context(density);
        for label in ["Loading folders...", "No subfolders", "Folder unavailable"] {
            let mut measured = (0.0, 0.0);
            for _ in 0..4 {
                let _ = context.run_ui(egui::RawInput::default(), |ui| {
                    let opener = ui.button("Open");
                    let popup = egui::Popup::menu(&opener)
                        .style(chrome::menu_style)
                        .open(true)
                        .show(|ui| {
                            menu_message(ui, label);
                            measured.1 = egui::WidgetText::from(label)
                                .into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Extend),
                                    f32::INFINITY,
                                    egui::TextStyle::Button,
                                )
                                .size()
                                .x;
                        })
                        .expect("test fixture");
                    measured.0 = popup.response.rect.width();
                });
            }
            assert!(
                (measured.0
                    - measured.1
                    - (2.0 * f32::from(chrome::ITEM_PADDING + chrome::MENU_PADDING)))
                .abs()
                    <= 2.0 / density,
                "message width plus row padding and frame: {measured:?}"
            );
        }
    }
}

#[test]
fn pin_context_menu_opens_the_exact_folder_or_removes_only_its_pin() {
    use crate::menu::pins::Action as Pin;
    let folder = PathBuf::from("C:/Other/Selected");
    for (label, button, expected) in [
        (
            "Selected",
            egui::PointerButton::Primary,
            Pin::Open(folder.clone(), false),
        ),
        (
            "Selected",
            egui::PointerButton::Middle,
            Pin::Open(folder.clone(), true),
        ),
        (
            "Unpin folder: Selected",
            egui::PointerButton::Primary,
            Pin::Unpin(folder.clone()),
        ),
    ] {
        let context = context(1.0);
        let mut browser = Browser::default();
        browser.sync_folder(Path::new("C:/Pictures"), &context);
        browser.worker_failed = true;
        browser.pins = Arc::new(vec![
            folder.clone(),
            PathBuf::from("C:/Other/A much wider name"),
            browser.folder.clone(),
        ]);
        let size = egui::vec2(960., 400.);
        let mut render = |events| action_frame(&context, &mut browser, size, events);
        for _ in 0..3 {
            render(vec![]);
        }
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
        let point = node(&render(vec![]).0, "Unpin folder: Pictures").center();
        for down in [true, false] {
            assert!(
                render(press(point, egui::PointerButton::Secondary, down))
                    .1
                    .is_none()
            );
        }
        for _ in 0..2 {
            render(vec![]);
        }
        let output = render(vec![]).0;
        let row = node(&output, "Selected");
        let pin = node(&output, "Unpin folder: Selected");
        assert!(pin.left() >= row.right() - 0.5);
        let left = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.x),
                    _ => None,
                })
                .expect("folder name")
        };
        assert!((left("Selected") - left("A much wider name")).abs() <= 1.);
        for hover in [row.center(), pin.center()] {
            render(vec![egui::Event::PointerMoved(hover)]);
            let hovered = render(vec![]).0;
            assert!(
                hovered.shapes.iter().any(|s| matches!(&s.shape,
                    egui::Shape::Rect(r) if r.fill == chrome::HOVER
                        && r.rect.contains(row.left_center() + egui::vec2(1., 0.))
                        && r.rect.contains(pin.right_center() - egui::vec2(1., 0.))
                )),
                "full row hover at {hover:?}"
            );
        }
        let point = node(&output, label).center();
        render(press(point, button, true));
        assert_eq!(
            render(press(point, button, false)).1,
            Some(Action::Pinned(expected))
        );
    }
}

#[test]
fn thumbnail_view_filename_uses_space_left_by_short_breadcrumbs() {
    for density in [1.0, 1.25, 2.0] {
        let context = context(density);
        let mut browser = Browser::default();
        browser.sync_folder(Path::new("C:/Pictures"), &context);
        browser.worker_failed = true;
        browser.counts.values = [124, 100, 23, 1];
        let name = format!("{}.png", "W".repeat(54));
        browser.current_path = Some(browser.folder.join(&name));
        for (width, elided) in [(1280., false), (640., true)] {
            let size = egui::vec2(width, 400.);
            let mut output = egui::FullOutput::default();
            for _ in 0..3 {
                output = frame(&context, &mut browser, size, vec![]).0;
            }
            let slot = node(&output, &name);
            let filters = node(&output, "All");
            assert!(node(&output, "Pictures").right() < slot.left());
            assert!(slot.right() < filters.left());
            let text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == name => Some(text),
                    _ => None,
                })
                .expect("displayed filename");
            assert_eq!(text.galley.elided, elided, "{density}x at {width}");
            if elided {
                assert!(filters.left() - slot.right() < 24.0);
            }
        }
    }
}

#[test]
fn thumbnail_view_filename_has_full_path_help_only_while_visible() {
    let context = context(1.25);
    context.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let mut browser = Browser::default();
    browser.sync_folder(Path::new("C:/Pictures"), &context);
    browser.worker_failed = true;
    let path = "C:/Pictures/photo.png";
    browser.current_path = Some(path.into());
    let size = egui::vec2(960., 400.);
    for (notice, label) in [(None, "photo.png"), (Some("Copied path"), "Copied path")] {
        browser.notice = notice.map(str::to_owned);
        for _ in 0..3 {
            frame(&context, &mut browser, size, vec![]);
        }
        let output = frame(&context, &mut browser, size, vec![]).0;
        let point = node(&output, label).center();
        frame(
            &context,
            &mut browser,
            size,
            vec![egui::Event::PointerMoved(point)],
        );
        for _ in 0..4 {
            frame(&context, &mut browser, size, vec![]);
        }
        let output = frame(&context, &mut browser, size, vec![]).0;
        let shown = output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == path));
        assert_eq!(shown, notice.is_none(), "{label}");
    }
}

#[test]
fn thumbnail_view_notice_replaces_filename_without_owning_a_path_menu() {
    let context = context(1.25);
    let mut browser = Browser::default();
    browser.sync_folder(Path::new("C:/Pictures"), &context);
    browser.worker_failed = true;
    browser.current_path = Some("C:/Pictures/photo.png".into());
    browser.notice = Some("Copied path".into());
    let size = egui::vec2(960.0, 400.0);
    for _ in 0..3 {
        frame(&context, &mut browser, size, vec![]);
    }
    let output = frame(&context, &mut browser, size, vec![]).0;
    let notice = node(&output, "Copied path");
    assert!(
        click(&context, &mut browser, size, notice.center())
            .1
            .is_none()
    );
    assert!(!egui::Popup::is_any_open(&context));
    assert!(!output.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="/" || t.galley.text()=="photo.png")));
    browser.notice = None;
    let output = frame(&context, &mut browser, size, vec![]).0;
    let point = node(&output, "photo.png").center();
    action_frame(
        &context,
        &mut browser,
        size,
        vec![egui::Event::PointerMoved(point)],
    );
    for button in [egui::PointerButton::Primary, egui::PointerButton::Secondary] {
        action_frame(
            &context,
            &mut browser,
            size,
            vec![egui::Event::PointerButton {
                pos: point,
                button,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let (_, action) = action_frame(
            &context,
            &mut browser,
            size,
            vec![egui::Event::PointerButton {
                pos: point,
                button,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        if button == egui::PointerButton::Primary {
            assert!(matches!(action, Some(Action::FocusCurrent)));
            assert!(!egui::Popup::is_any_open(&context));
        } else {
            assert!(action.is_none());
            assert!(egui::Popup::is_any_open(&context));
        }
    }
}

#[test]
fn gallery_switch_keeps_breadcrumbs_filters_and_the_authoritative_folder() {
    use crate::{Application, UiAction, tab_transfer, thumbnail_menu::Scope};
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_header::tests::gallery_switch_keeps_breadcrumbs_filters_and_the_authoritative_folder",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let ctx = context(1.);
    app.ui_context = Some(ctx.clone());
    let a = root.join("z10.bmp");
    let b = root.join("elsewhere/z2.bmp");
    std::fs::create_dir(root.join("elsewhere")).expect("second folder");
    for path in [&a, &b] {
        tab_transfer::tests::bitmap(path);
    }
    let tab =
        tab_transfer::tests::install(&mut app, a.clone(), tab_transfer::tests::decoded(false));
    let mut source = snapshot(&root);
    source.items[0].path = a.clone();
    for index in 0..64 {
        let mut item = source.items[2].clone();
        item.path = root.join(format!("z-extra-{index}.jpg"));
        item.identity = ShellIdentity::new(vec![index + 4]);
        source.items.push(item);
    }
    app.folder_snapshot = Some(source.clone());
    app.gallery_folder.path = Some(root.join("pinned"));
    app.recent_dates.insert(a.clone(), (2026, 12, 23));
    app.recent_dates.insert(b.clone(), (2026, 12, 24));
    app.gallery_paths = vec![b.clone(), a.clone(), root.join("movie.mp4")];
    app.gallery_listing.invalidate();
    app.thumbnail_view_open = true;
    let draw = |app: &mut Application<_>, events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960., 480.),
                )),
                events,
                ..Default::default()
            },
            |ui| app.draw_thumbnail_view(ui.ctx(), ui.ctx().content_rect(), None, &mut vec![]),
        )
    };
    draw(&mut app, vec![]);
    let output = draw(&mut app, vec![]);
    let toggle = node(&output, "Gallery view (G)");
    app.thumbnail_view.surrender_card_focus(Some(&ctx));
    let mut view = app.thumbnail_view.take_view();
    view.set_position(source.items[2].path.clone(), 43.);
    app.thumbnail_view.restore_view(view);
    assert!(toggle.right() <= node(&output, "Search").left());
    let pos = toggle.center();
    for pressed in [true, false] {
        draw(
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(app.gallery_view_active());
    let output = draw(&mut app, vec![]);
    node(&output, "Folder view (F)");
    assert_eq!(app.thumbnail_header.folder, root);
    assert_eq!(app.thumbnail_header.current_path.as_ref(), Some(&a));
    assert_eq!(app.thumbnail_view.browse_scope, Scope::Gallery);
    assert!(app.thumbnail_header.source_has_current);
    let timeline = app.thumbnail_view.timeline.as_ref().expect("recent dates");
    assert_eq!(
        timeline.dates,
        [Some((2026, 12, 24)), Some((2026, 12, 23)), None]
    );
    assert_eq!(timeline.months, [(Some((2026, 12)), 0), (None, 2)]);
    app.gallery_missing_files.push(a.clone());
    app.gallery_listing.invalidate();
    let absent = draw(&mut app, vec![]);
    assert!(!app.thumbnail_header.source_has_current);
    let name = node(&absent, "z10.bmp").center();
    let browser = &mut app.thumbnail_header;
    for pressed in [true, false] {
        let (_, action) = action_frame(
            &ctx,
            browser,
            egui::vec2(960., 480.),
            vec![
                egui::Event::PointerMoved(name),
                egui::Event::PointerButton {
                    pos: name,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(action.is_none());
    }
    app.gallery_missing_files.clear();
    app.gallery_listing.invalidate();
    draw(&mut app, vec![]);
    assert!(app.thumbnail_header.source_has_current);
    assert!(
        app.thumbnail_view
            .background
            .as_ref()
            .is_some_and(|menu| menu.labels().is_none())
    );
    assert!(app.thumbnail_view_target(&b).is_some());
    app.start_thumbnail_view_transfer(&b);
    assert!(app.owns_transfer(&b).is_some());
    app.finish_file_drag();
    let open_parent = |app: &mut Application<_>, path: &Path| {
        app.handle_thumbnail_menu(crate::thumbnail_menu::Intent {
            owner: app.thumbnail_header.owner,
            scope: Scope::Gallery,
            action: crate::thumbnail_menu::Action::Parent(crate::menu::OpenTarget::Replace),
            path: path.to_owned(),
        });
    };
    open_parent(&mut app, &a);
    assert!(app.thumbnail_view_open && !app.gallery_view_active());
    app.dispatch(towavue_core::CommandId::ToggleGalleryView);
    assert!(app.gallery_view_active());
    app.thumbnail_header.query = "z".into();
    app.thumbnail_header.filter = Some(MediaKind::Image);
    draw(&mut app, vec![]);
    let projected = app.thumbnail_header.snapshot().expect("Gallery listing");
    assert_eq!(projected.items.len(), 2);
    assert_eq!(projected.items[0].path, b);
    assert_eq!(
        app.folder_snapshot.as_ref().expect("source folder").items,
        source.items
    );
    app.switch_thumbnail_source();
    assert_eq!(
        app.thumbnail_view.selected_path(),
        Some(source.items[2].path.as_path())
    );
    let view = app.thumbnail_view.take_view();
    assert_eq!(view.offset(), 43.);
    app.thumbnail_view.restore_view(view);
    draw(&mut app, vec![]);
    assert_eq!(app.thumbnail_header.query, "z");
    assert_eq!(
        app.thumbnail_view.selected_path(),
        Some(source.items[2].path.as_path())
    );
    let view = app.thumbnail_view.take_view();
    assert_eq!(view.offset(), 43.);
    app.thumbnail_view.restore_view(view);
    assert_eq!(app.thumbnail_header.filter, Some(MediaKind::Image));
    assert!(app.thumbnail_view_target(&b).is_none());
    app.switch_thumbnail_source();
    draw(&mut app, vec![]);
    app.handle_ui_action(UiAction::OpenThumbnailViewMedia(a, false));
    assert!(!app.thumbnail_view_open && !app.thumbnail_header.gallery);
    assert_eq!(app.tabs.active_id(), Some(tab));
    app.open_reference();
    app.dispatch(towavue_core::CommandId::ToggleFolderView);
    assert!(app.gallery_view_active());
    draw(&mut app, vec![]);
    assert!(app.thumbnail_view.selected_path().is_some());
    app.switch_thumbnail_source();
    assert!(app.gallery_view_active(), "no folder to switch to");
    assert!(app.thumbnail_header.folder.as_os_str().is_empty());
    open_parent(&mut app, &b);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while app.pending_folder.is_some() {
        assert!(std::time::Instant::now() < end);
        app.finish_folder_load();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(app.reference_folder(), b.parent());
    assert!(app.thumbnail_view_open && !app.gallery_view_active());
    draw(&mut app, vec![]);
    assert!(app.thumbnail_view.background.is_some());
    assert_eq!(app.thumbnail_view.browse_scope, Scope::ThumbnailView);
    app.handle_thumbnail_menu(crate::thumbnail_menu::Intent {
        owner: app.thumbnail_header.owner,
        scope: Scope::ThumbnailView,
        action: crate::thumbnail_menu::Action::File(crate::file_operations::Kind::Rename),
        path: b.clone(),
    });
    assert!(app.file_relocation_is_current());
    assert_eq!(
        app.file_operations.pending.as_ref().expect("rename").path,
        b
    );
    app.file_operations.clear_request();
    app.close_thumbnail_view();
    app.dispatch(towavue_core::CommandId::ToggleFolderView);
    assert!(!app.gallery_view_active());
    app.dispatch(towavue_core::CommandId::ToggleGalleryView);
    assert!(app.gallery_view_active());
    app.dispatch(towavue_core::CommandId::ToggleGalleryView);
    assert!(!app.thumbnail_view_open);
    app.dispatch(towavue_core::CommandId::ToggleGalleryView);
    assert!(app.gallery_view_active());
    let board = app.tabs.reference().expect("Reference");
    draw(&mut app, vec![]);
    let mut view = app.thumbnail_view.take_view();
    view.set_position(b.clone(), 72.);
    app.thumbnail_view.restore_view(view);
    app.activate_tab(tab);
    app.activate_tab(board);
    assert!(app.thumbnail_view_open && app.gallery_view_active());
    assert_eq!(app.thumbnail_view.selected_path(), Some(b.as_path()));
    let view = app.thumbnail_view.take_view();
    assert_eq!(view.offset(), 72.);
    app.thumbnail_view.restore_view(view);
    app.close_thumbnail_view();
    app.open_reference_browser();
    assert_eq!(app.thumbnail_view.selected_path(), Some(b.as_path()));
    assert_eq!(app.thumbnail_view.take_view().offset(), 72.);

    let size = egui::vec2(960., 480.);
    let browser = &mut app.thumbnail_header;
    let pos = node(
        &action_frame(&ctx, browser, size, vec![]).0,
        "Folder view (F)",
    )
    .center();
    action_frame(&ctx, browser, size, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        let (_, action) = action_frame(
            &ctx,
            browser,
            size,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Middle,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        if !pressed {
            assert!(matches!(action, Some(Action::OpenGallery)));
        }
    }
}
