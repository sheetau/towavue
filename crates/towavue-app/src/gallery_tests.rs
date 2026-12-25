use crate::*;

#[test]
fn gallery_date_expression_filters_tiles_counts_and_background_open_guard_together() {
    use crate::audio_export::tests::frame;
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_date_expression_filters_tiles_counts_and_background_open_guard_together",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    app.ui_context = Some(context);
    let paths = ["today.png", "earlier.mp4", "unknown.wav"].map(|name| root.join(name));
    app.gallery_paths = paths.to_vec();
    app.recent_dates.insert(paths[0].clone(), (2026, 10, 23));
    app.recent_dates.insert(paths[1].clone(), (2026, 9, 1));
    app.gallery_search = "dg:2026/10/23 image:|video:".into();
    for _ in 0..3 {
        frame(&mut app, egui::vec2(800.0, 500.0), vec![]);
    }
    let output = frame(&mut app, egui::vec2(800.0, 500.0), vec![]);
    let tree = output.platform_output.accesskit_update.expect("tree");
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some("today.png"))
    );
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("earlier.mp4"))
    );
    assert!(app.gallery_matches(&paths[0]));
    assert!(!app.gallery_matches(&paths[1]));
    assert!(!app.gallery_matches(&paths[2]));
    let before = app.tabs.tabs().len();
    app.handle_ui_action(UiAction::OpenGalleryBackground(paths[1].clone()));
    assert_eq!(
        app.tabs.tabs().len(),
        before,
        "filtered stale action rejected"
    );
    app.gallery_search = "dg:unknown audio:".into();
    assert!(app.gallery_matches(&paths[2]));
    assert!(!app.gallery_matches(&paths[0]));
}

#[test]
fn gallery_tiles_are_centered_with_open_spacing_and_status_tracks_the_visible_day() {
    use crate::audio_export::tests::frame;
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_tiles_are_centered_with_open_spacing_and_status_tracks_the_visible_day",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        for (size, columns) in [
            (egui::vec2(660.0, 400.0), 2),
            (egui::vec2(1100.0, 400.0), 5),
            (egui::vec2(1920.0, 1080.0), 9),
            (egui::vec2(3840.0, 900.0), 20),
        ] {
            let mut app = Application::new(None, |_| {}).expect("app");
            let context = fonts::test_context();
            context.enable_accesskit();
            context.set_pixels_per_point(density);
            context.global_style_mut(chrome::style);
            context.global_style_mut(|style| {
                style.animation_time = 0.0;
                style.interaction.tooltip_delay = 60.0;
            });
            app.ui_context = Some(context);
            for index in 0..120 {
                let path = root.join("album").join(format!("tile-{index:03}.png"));
                app.recent_dates
                    .insert(path.clone(), (2026, 9, 24 - (index / 10) as u16));
                app.gallery_paths.push(path);
            }
            let cards = |output: &egui::FullOutput| {
                output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree")
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        node.label()
                            .filter(|name| name.starts_with("tile-"))
                            .zip(node.bounds())
                    })
                    .map(|(name, bounds)| (name.to_owned(), bounds))
                    .collect::<Vec<_>>()
            };
            for _ in 0..3 {
                frame(&mut app, size, vec![]);
            }
            let output = frame(&mut app, size, vec![]);
            let bounds = cards(&output);
            let first = bounds
                .iter()
                .find(|(name, _)| name == "tile-000.png")
                .expect("first card")
                .1;
            let top = first.y0;
            let mut row: Vec<_> = bounds
                .iter()
                .filter(|(_, rect)| (rect.y0 - top).abs() < 0.01)
                .collect();
            row.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0));
            let tolerance = 1.0 / f64::from(density);
            let inset = (136.0 - 120.0 / std::f64::consts::SQRT_2) * 0.5;
            assert!(
                (first.x0 - (f64::from(size.x) - row.last().expect("row").1.x1)).abs() <= tolerance,
                "grid centers against the window, ignoring the rail: {row:?}"
            );
            assert!(
                (first.x0 - f64::from(thumbnail_view::gallery_side_inset(size.x)) - inset).abs()
                    <= tolerance
            );
            assert!(first.x0 >= 80.0 - tolerance);
            assert_eq!(
                row.len(),
                columns,
                "wider thumbnail gaps retain the independent side margin"
            );
            for pair in row.windows(2) {
                assert!(
                    (pair[1].1.x0
                        - pair[0].1.x1
                        - (f64::from(thumbnail_view::GALLERY_GAP) + 2.0 * inset))
                        .abs()
                        <= tolerance,
                    "generous horizontal gap"
                );
            }
            for (_, rect) in &bounds {
                assert!(
                    ((rect.y1 - rect.y0) - (rect.x1 - rect.x0)).abs() <= tolerance,
                    "square cells center thumbnails without filename rows"
                );
            }
            let next = bounds
                .iter()
                .filter(|(_, rect)| rect.y0 > first.y1)
                .min_by(|a, b| a.1.y0.total_cmp(&b.1.y0))
                .expect("second row")
                .1;
            assert!(
                (next.y0 - first.y1 - (f64::from(thumbnail_view::GALLERY_GAP) + 2.0 * inset)).abs()
                    <= tolerance,
                "matching vertical gap"
            );
            if columns == 20 {
                assert!(
                    bounds
                        .iter()
                        .filter(|(_, rect)| rect.y1 > top
                            && rect.y0 < f64::from(size.y - chrome::STATUS_HEIGHT))
                        .count()
                        > towavue_runtime_windows::VISIBLE_PREVIEW_LIMIT
                );
            }
            assert!(
                !output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text().starts_with("tile-"))),
                "filenames remain accessible without painted captions"
            );
            let expected_dates = |bounds: &[(String, egui::accesskit::Rect)]| {
                let mut indices: Vec<usize> = bounds
                    .iter()
                    .filter(|(_, rect)| {
                        rect.y1 > f64::from(chrome::TITLE_HEIGHT) + 0.1
                            && rect.y0 < f64::from(size.y - chrome::STATUS_HEIGHT)
                    })
                    .map(|(name, _)| {
                        name.strip_prefix("tile-")
                            .expect("prefix")
                            .trim_end_matches(".png")
                            .parse()
                            .expect("index")
                    })
                    .collect();
                indices.sort_unstable();
                let first = 24 - indices.first().expect("first") / 10;
                let last = 24 - indices.last().expect("last") / 10;
                if first == last {
                    format!("September {first}, 2026")
                } else {
                    format!("September {first}, 2026 - September {last}, 2026")
                }
            };
            let expected = expected_dates(&bounds);
            assert_eq!(
                app.gallery_listing
                    .status_date(localization::Language::English),
                Some(expected.clone())
            );
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == expected)));
            let pointer = egui::pos2(
                ((first.x0 + first.x1) * 0.5) as f32,
                ((first.y0 + first.y1) * 0.5) as f32,
            );
            frame(&mut app, size, vec![egui::Event::PointerMoved(pointer)]);
            let hovered = frame(&mut app, size, vec![]);
            assert_eq!(
                app.gallery_listing.status_name(true).as_deref(),
                Some(r"album\tile-000.png")
            );
            assert_eq!(
                app.gallery_listing.status_name(false).as_deref(),
                Some("tile-000.png")
            );
            assert!(hovered.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == format!(r"{expected} · album\tile-000.png"))));
            frame(&mut app, size, vec![egui::Event::PointerGone]);
            frame(&mut app, size, vec![]);
            let departed = frame(&mut app, size, vec![]);
            assert_eq!(app.gallery_listing.status_name(true), None);
            assert!(departed.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == expected)));
            frame(
                &mut app,
                size,
                vec![
                    egui::Event::PointerMoved(egui::pos2(size.x * 0.5, size.y * 0.5)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -480.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                    },
                ],
            );
            for _ in 0..12 {
                frame(&mut app, size, vec![]);
            }
            let output = frame(&mut app, size, vec![]);
            let current = cards(&output)
                .into_iter()
                .filter(|(_, rect)| rect.y1 > top + 0.1)
                .min_by(|a, b| a.1.y0.total_cmp(&b.1.y0).then(a.1.x0.total_cmp(&b.1.x0)))
                .expect("visible card");
            let index: usize = current
                .0
                .strip_prefix("tile-")
                .expect("prefix")
                .trim_end_matches(".png")
                .parse()
                .expect("index");
            assert!(index > 0, "wheel scroll changes the top visible visit");
            assert_eq!(
                app.gallery_listing
                    .status_date(localization::Language::English),
                Some(expected_dates(&cards(&output)))
            );
            let expected = expected_dates(&cards(&output));
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text().starts_with(&expected))));
            app.gallery_search = "tile-119".into();
            app.recent_dates.remove(&app.gallery_paths[119]);
            app.gallery_listing.invalidate();
            for _ in 0..3 {
                frame(&mut app, size, vec![]);
            }
            assert_eq!(
                app.gallery_listing
                    .status_date(localization::Language::English)
                    .as_deref(),
                Some("Date unknown")
            );
            app.gallery_search = "no matching tile".into();
            frame(&mut app, size, vec![]);
            assert!(
                app.gallery_listing
                    .status_date(localization::Language::English)
                    .is_none()
            );
        }
    }
}

#[test]
fn large_gallery_keeps_widgets_bounded_and_searches_the_oldest_history() {
    use crate::audio_export::tests::frame;
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::large_gallery_keeps_widgets_bounded_and_searches_the_oldest_history",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    app.ui_context = Some(context);
    for index in 0..10_000 {
        let path = root.join(format!("archive-{index:05}.png"));
        app.recent_dates.insert(
            path.clone(),
            (
                2026 - (index / 1200) as u16,
                12 - ((index / 100) % 12) as u16,
                1,
            ),
        );
        app.gallery_paths.push(path);
    }
    let size = egui::vec2(660.0, 500.0);
    for _ in 0..3 {
        frame(&mut app, size, vec![]);
    }
    let start = Instant::now();
    for _ in 0..10 {
        let output = frame(&mut app, size, vec![]);
        let tree = output.platform_output.accesskit_update.expect("tree");
        let cards = tree
            .nodes
            .iter()
            .filter(|(_, node)| {
                node.role() == egui::accesskit::Role::Button
                    && node
                        .label()
                        .is_some_and(|label| label.starts_with("archive-"))
            })
            .count();
        assert!(
            (1..=32).contains(&cards),
            "visible and adjacent cards only: {cards}"
        );
    }
    eprintln!(
        "GALLERY_ARCHIVE entries=10000 idle_frame_mean_ms={:.3}; synthetic egui/AccessKit, no GPU or physical input measurement",
        start.elapsed().as_secs_f64() * 100.0
    );
    app.gallery_search = "archive-09999".into();
    for _ in 0..3 {
        frame(&mut app, size, vec![]);
    }
    let output = frame(&mut app, size, vec![]);
    let tree = output.platform_output.accesskit_update.expect("tree");
    let cards: Vec<_> = tree
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.role() == egui::accesskit::Role::Button)
                .then(|| node.label())
                .flatten()
                .filter(|label| label.starts_with("archive-"))
        })
        .collect();
    assert_eq!(cards, ["archive-09999.png"]);
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some("September 2018")),
        "oldest filtered month remains navigable"
    );
    app.clear_confirmed_history();
    assert!(!app.gallery_paths.is_empty() && !app.recent_dates.is_empty());
}

#[test]
fn gallery_activation_refreshes_missing_cards_but_preserves_history_and_loaded_tabs() {
    use crate::audio_export::tests::frame;
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_activation_refreshes_missing_cards_but_preserves_history_and_loaded_tabs",
    ) else {
        return;
    };
    let source = root.join("source.bmp");
    let restored = root.join("restored.bmp");
    tab_transfer::tests::bitmap(&source);
    let history = root.join("recent.txt");
    let seed = towavue_runtime_windows::RecentFiles::new(history.clone(), || {}).expect("seed");
    seed.record(source.clone());
    seed.record(restored.clone());
    drop(seed);
    let original = std::fs::read(&history).expect("history bytes");
    let mut app = Application::new(None, |_| {}).expect("app");
    app.recent_files =
        Some(towavue_runtime_windows::RecentFiles::new(history.clone(), || {}).expect("worker"));
    let context = fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    app.ui_context = Some(context);
    let wait = |app: &mut Application<_>, missing: &Path| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.gallery_missing_files.iter().any(|path| path == missing) {
            app.handle_app_event(AppEvent::RecentFilesReady);
            assert!(Instant::now() < deadline, "Gallery presence delivery");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    wait(&mut app, &restored);
    let visible_cards = |app: &mut Application<_>| {
        let size = egui::vec2(480.0, 400.0);
        for _ in 0..3 {
            frame(app, size, vec![]);
        }
        let output = frame(app, size, vec![]);
        let tree = output.platform_output.accesskit_update.expect("tree");
        let bottom = tree
            .nodes
            .iter()
            .find(|(_, node)| matches!(node.label(), Some("Search" | "Search Gallery")))
            .expect("search")
            .1
            .bounds()
            .expect("bounds")
            .y1;
        tree.nodes
            .iter()
            .filter(|(_, node)| {
                node.bounds().is_some_and(|bounds| {
                    bounds.y0 >= chrome::TITLE_HEIGHT as f64 && bounds.y1 < bottom
                })
            })
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let cards = visible_cards(&mut app);
    assert!(cards.iter().any(|label| label == "source.bmp"));
    assert!(!cards.iter().any(|label| label == "restored.bmp"));
    let count = app.tabs.len();
    app.handle_ui_action(UiAction::OpenGalleryBackground(restored.clone()));
    assert_eq!(
        app.tabs.len(),
        count,
        "stale missing card cannot open a background tab"
    );

    // Install retained pixels without recording another explicit open: the byte
    // comparison below isolates presence refresh from normal history updates.
    let recent = app.recent_files.take();
    tab_transfer::tests::install(
        &mut app,
        source.clone(),
        tab_transfer::tests::decoded(false),
    );
    app.recent_files = recent;
    let media = app.tabs.active_id().expect("media tab");
    let gallery = app.tabs.gallery().expect("Gallery");
    std::fs::remove_file(&source).expect("remove owned bitmap");
    tab_transfer::tests::bitmap(&restored);
    app.activate_tab(gallery);
    wait(&mut app, &source);
    assert_eq!(app.gallery_missing_files, std::slice::from_ref(&source));
    let cards = visible_cards(&mut app);
    assert!(!cards.iter().any(|label| label == "source.bmp"));
    assert!(cards.iter().any(|label| label == "restored.bmp"));
    assert!(app.gallery_paths.contains(&source) && app.gallery_paths.contains(&restored));
    assert_eq!(std::fs::read(&history).expect("history retained"), original);
    app.handle_recent_action(menu::RecentAction::Open(
        source.clone(),
        towavue_runtime_windows::RecentKind::File,
        menu::OpenTarget::Tab,
    ));
    assert_eq!(app.tabs.active_id(), Some(media));
    assert!(
        app.image.is_some(),
        "loaded pixels survive missing-source filtering"
    );

    // Reissuing Open Gallery while already active performs a fresh check too.
    app.dispatch(CommandId::OpenGallery);
    std::fs::remove_file(&restored).expect("remove owned path");
    app.dispatch(CommandId::OpenGallery);
    wait(&mut app, &restored);
    assert!(
        visible_cards(&mut app)
            .iter()
            .all(|label| label != "restored.bmp")
    );
    // Explorer can move a file while the same Gallery tab stays selected.
    tab_transfer::tests::bitmap(&source);
    app.gallery_focus_changed(false);
    app.gallery_focus_changed(true);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.gallery_has_path(&source) {
        app.handle_app_event(AppEvent::RecentFilesReady);
        assert!(Instant::now() < deadline, "restored source on focus");
        std::thread::sleep(Duration::from_millis(2));
    }
    std::fs::remove_file(&source).expect("remove fixture");
    app.handle_ui_action(UiAction::OpenMedia(source.clone(), true));
    wait(&mut app, &source);
    assert!(app.gallery_active());
    assert!(
        !visible_cards(&mut app)
            .iter()
            .any(|label| label == "source.bmp")
    );
    assert_eq!(std::fs::read(&history).expect("history retained"), original);
    let missing = app.gallery_missing_files.clone();
    app.clear_confirmed_history();
    assert_eq!(app.gallery_missing_files, missing);
}

#[test]
fn gallery_type_filter_combines_search_disables_absent_kinds_and_preserves_tab_state() {
    use crate::audio_export::tests::frame;
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_type_filter_combines_search_disables_absent_kinds_and_preserves_tab_state",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let mut app = Application::new(None, |_| {}).expect("app");
        let context = fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(chrome::style);
        context.set_pixels_per_point(density);
        app.ui_context = Some(context.clone());
        let image = root.join("image.png");
        let video = root.join("video.mp4");
        app.gallery_paths = vec![image.clone(), video.clone()];
        app.recent_dates.insert(image.clone(), (2026, 9, 1));
        app.recent_dates.insert(video.clone(), (2026, 7, 1));
        let size = egui::vec2(480.0, 400.0);
        let click = |output: &egui::FullOutput, label| {
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: video_rotation::tests::node(
                    output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("tree"),
                    label,
                ),
                data: None,
            })
        };
        let has = |output: &egui::FullOutput, label| {
            let tree = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree");
            let header_bottom = tree
                .nodes
                .iter()
                .find(|(_, node)| matches!(node.label(), Some("Search" | "Search Gallery")))
                .expect("search field")
                .1
                .bounds()
                .expect("header bounds")
                .y1;
            // A retained media tab can have the same filename as a filtered-out
            // card. Month buttons now span the media height beside the header.
            tree.nodes.iter().any(|(_, node)| {
                node.label() == Some(label)
                    && (MediaKind::from_path(Path::new(label)).is_none()
                        || node.bounds().is_some_and(|bounds| {
                            bounds.y0 >= chrome::TITLE_HEIGHT as f64 && bounds.y1 < header_bottom
                        }))
            })
        };
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        frame(&mut app, size, vec![]);
        assert!(app.gallery_filter.is_none());
        let menu = frame(&mut app, size, vec![]);
        for label in ["All", "Image", "Video"] {
            assert!(has(&menu, label));
        }
        assert!(!has(&menu, "Audio"), "absent kinds are hidden");
        let menu = frame(&mut app, size, vec![]);
        frame(&mut app, size, vec![click(&menu, "Video")]);
        let output = frame(&mut app, size, vec![]);
        assert_eq!(app.gallery_filter, Some(MediaKind::Video));
        assert!(has(&output, "video.mp4") && has(&output, "July 2026"));
        assert!(!has(&output, "image.png") && !has(&output, "September 2026"));
        app.handle_ui_action(UiAction::OpenGalleryBackground(image.clone()));
        assert!(
            app.tabs.tabs().is_empty(),
            "filtered-out card cannot open a background tab"
        );
        app.gallery_search = "image".into();
        let output = frame(&mut app, size, vec![]);
        assert!(!has(&output, "video.mp4") && has(&output, "image.png"));
        assert!(!has(&output, "All"), "one kind needs no All option");
        let output = frame(&mut app, size, vec![]);
        assert!(has(&output, "image.png") && !has(&output, "video.mp4"));
        app.gallery_filter = Some(MediaKind::Image);
        let gallery = app.tabs.gallery().expect("Gallery");
        let retained = tab_transfer::tests::install(
            &mut app,
            image.clone(),
            tab_transfer::tests::decoded(false),
        );
        app.activate_tab(gallery);
        assert_eq!(app.gallery_filter, Some(MediaKind::Image));
        assert_eq!(app.gallery_search, "image");
        app.dispatch(CommandId::CloseTab);
        assert_eq!(app.tabs.active_id(), Some(retained));
        app.dispatch(CommandId::OpenGallery);
        assert!(app.gallery_filter.is_none() && app.gallery_search.is_empty());
        app.gallery_filter = Some(MediaKind::Video);
        app.gallery_paths = vec![image];
        app.gallery_listing.invalidate();
        frame(&mut app, size, vec![]);
        assert_eq!(
            app.gallery_filter, None,
            "a hidden absent kind must not leave an inaccessible active filter"
        );
        app.gallery_paths.push(root.join("audio.wav"));
        app.gallery_listing.invalidate();
        for (label, kind, name) in [
            ("Image", MediaKind::Image, "image.png"),
            ("Audio", MediaKind::Audio, "audio.wav"),
        ] {
            frame(&mut app, size, vec![]);
            let menu = frame(&mut app, size, vec![]);
            frame(&mut app, size, vec![click(&menu, label)]);
            let output = frame(&mut app, size, vec![]);
            assert_eq!(app.gallery_filter, Some(kind));
            assert!(has(&output, name));
            assert!(!has(
                &output,
                if kind == MediaKind::Image {
                    "audio.wav"
                } else {
                    "image.png"
                }
            ));
        }
    }
}

#[test]
fn gallery_middle_click_adds_unloaded_background_tabs_and_rejects_stale_actions() {
    use crate::audio_export::tests::frame;
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_middle_click_adds_unloaded_background_tabs_and_rejects_stale_actions",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let mut app = Application::new(None, |_| {}).expect("app");
        let context = fonts::test_context();
        context.enable_accesskit();
        context.set_pixels_per_point(density);
        context.global_style_mut(chrome::style);
        app.ui_context = Some(context.clone());
        let gallery = app.tabs.gallery().expect("Gallery");
        let image = tab_transfer::tests::install(
            &mut app,
            root.join("retained.png"),
            tab_transfer::tests::decoded(false),
        );
        app.push_visual_edit(EditOperation::RotateClockwise);
        let edits = app.edits[&image].clone();
        app.activate_tab(gallery);
        app.gallery_search = "item".into();
        let paths = ["item.png", "item.mp4", "item.wav"].map(|name| root.join(name));
        app.gallery_paths = paths.to_vec();
        let size = egui::vec2(960.0, 576.0);
        let generation = app.media_generation;
        let image_generation = app.image_generation;
        for path in &paths {
            for _ in 0..3 {
                frame(&mut app, size, vec![]);
            }
            let output = frame(&mut app, size, vec![]);
            let tree = output.platform_output.accesskit_update.expect("tree");
            let bounds = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some(display_name(path).as_str())
                        && node.role() == egui::accesskit::Role::Button
                })
                .expect("card")
                .1
                .bounds()
                .expect("bounds");
            let pos = egui::pos2((bounds.x0 + 20.0) as f32, (bounds.y0 + 20.0) as f32);
            let count = app.tabs.len();
            for pressed in [true, false] {
                frame(
                    &mut app,
                    size,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Middle,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(app.tabs.len(), count + 1, "one new tab at {density}x");
            assert_eq!(app.tabs.active_id(), Some(gallery));
            assert_eq!(app.gallery_search, "item");
            assert!(app.path.is_none() && app.image.is_none() && app.session.is_none());
            assert_eq!(app.media_generation, generation);
            assert_eq!(app.image_generation, image_generation);
            assert_eq!(app.edits[&image], edits);
            assert!(app.retained_images.contains_key(&image));
            let added = app.tabs.tabs().last().expect("background tab").id;
            assert!(!app.edits[&added].is_dirty());
            if MediaKind::from_path(path) != Some(MediaKind::Image) {
                assert!(app.playback_volumes.contains_key(&added));
                app.tabs.activate(added);
                assert_eq!(app.playback_volume(), 0.5);
                app.tabs.activate(gallery);
            }
        }
        let count = app.tabs.len();
        app.handle_ui_action(UiAction::OpenGalleryBackground(paths[0].clone()));
        assert_eq!(
            app.tabs.len(),
            count + 1,
            "middle-click always creates a new tab"
        );
        let count = app.tabs.len();
        for blocked in (0..5).filter(|&blocked| blocked != 1) {
            app.palette_open = blocked == 0;
            if blocked == 2 {
                egui::Popup::open_id(&context, egui::Id::new("gallery-test-menu"));
            }
            if blocked == 3 {
                app.gallery_search = "not-matching".into();
            }
            if blocked == 4 {
                app.activate_tab(image);
            }
            app.handle_ui_action(UiAction::OpenGalleryBackground(paths[0].clone()));
            assert_eq!(app.tabs.len(), count, "stale action blocked: {blocked}");
            app.palette_open = false;

            egui::Popup::close_all(&context);
            app.gallery_search = "item".into();
        }
        app.activate_tab(gallery);
        app.gallery_paths.clear();
        app.gallery_listing.invalidate();
        app.handle_ui_action(UiAction::OpenGalleryBackground(paths[0].clone()));
        assert_eq!(
            app.tabs.len(),
            count,
            "removed history card cannot open a tab"
        );
    }
}

#[test]
fn gallery_month_rail_tracks_filtered_cards_and_navigates_without_opening_media() {
    use crate::audio_export::tests::frame;
    use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_month_rail_tracks_filtered_cards_and_navigates_without_opening_media",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let mut app = Application::new(None, |_| {}).expect("app");
        let context = fonts::test_context();
        context.enable_accesskit();
        context.set_pixels_per_point(density);
        context.global_style_mut(chrome::style);
        context.global_style_mut(|style| style.animation_time = 0.0);
        app.ui_context = Some(context.clone());
        for index in 0..40 {
            let (name, date) = match index / 10 {
                0 => ("september", Some((2026, 9))),
                1 => ("july", Some((2026, 7))),
                2 => ("december", Some((2024, 12))),
                _ => ("legacy", None),
            };
            let path = root.join(format!("{name}-{index:02}.png"));
            if let Some(date) = date {
                app.recent_dates.insert(path.clone(), (date.0, date.1, 1));
            }
            app.gallery_paths.push(path);
        }
        let size = egui::vec2(480.0, 300.0);
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let output = frame(&mut app, size, vec![]);
        let tree = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree");
        let node = |label| crate::video_rotation::tests::node(tree, label);
        for label in [
            "September 2026",
            "July 2026",
            "December 2024",
            "Date unknown",
        ] {
            node(label);
        }
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("August 2026"))
        );
        let search_button = node("Search");
        let december = node("December 2024");
        let september = node("September 2026");
        let july = node("July 2026");
        let card_top = |output: &egui::FullOutput, name: &str| {
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(name))
                .expect("card")
                .1
                .bounds()
                .expect("bounds")
                .y0
        };
        let media_top = f64::from(chrome::TITLE_HEIGHT);
        let activate = |target| {
            egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: target,
                data: None,
            })
        };
        frame(&mut app, size, vec![activate(december)]);
        for _ in 0..70 {
            frame(&mut app, size, vec![]);
        }
        let output = frame(&mut app, size, vec![]);
        assert!(app.path.is_none(), "rail navigation does not open a card");
        let selected_top = card_top(&output, "december-20.png");
        // ScrollArea snaps to physical pixels, then egui's logical layout grid.
        let tolerance = 1.0 / f64::from(density) + f64::from(egui::emath::GUI_ROUNDING);
        assert!(
            (selected_top - media_top - (136.0 - 120.0 / std::f64::consts::SQRT_2) * 0.5).abs()
                <= tolerance,
            "selected month aligns its first row at {density}x: {selected_top} vs {media_top}"
        );
        assert!(
            app.gallery_listing
                .status_date(localization::Language::English)
                .expect("visible date")
                .starts_with("December 1, 2024")
        );
        app.pending_guard = Some(GuardedAction::Exit);
        frame(&mut app, size, vec![activate(september)]);
        app.pending_guard = None;
        let output = frame(&mut app, size, vec![]);
        assert_eq!(
            card_top(&output, "december-20.png"),
            selected_top,
            "modal confirmation blocks Gallery month navigation"
        );
        frame(
            &mut app,
            size,
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Focus,
                target_tree: TreeId::ROOT,
                target_node: july,
                data: None,
            })],
        );
        frame(
            &mut app,
            size,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        for _ in 0..70 {
            frame(&mut app, size, vec![]);
        }
        let output = frame(&mut app, size, vec![]);
        assert!(
            (card_top(&output, "july-10.png")
                - media_top
                - (136.0 - 120.0 / std::f64::consts::SQRT_2) * 0.5)
                .abs()
                <= tolerance,
            "keyboard activation uses the same month target"
        );
        assert!(
            app.gallery_listing
                .status_date(localization::Language::English)
                .expect("visible date")
                .starts_with("July 1, 2026")
        );
        frame(&mut app, size, vec![activate(search_button)]);
        let output = frame(&mut app, size, vec![]);
        let search = video_rotation::tests::node(
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("search tree"),
            "Search Gallery",
        );
        let set = |value: &str| {
            egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::SetValue,
                target_tree: TreeId::ROOT,
                target_node: search,
                data: Some(ActionData::Value(value.into())),
            })
        };
        let output = frame(&mut app, size, vec![set("july"), activate(december)]);
        let filtered = output
            .platform_output
            .accesskit_update
            .expect("filtered tree");
        assert!(
            filtered
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("July 2026"))
        );
        for absent in ["September 2026", "December 2024", "Date unknown"] {
            assert!(
                !filtered
                    .nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some(absent))
            );
        }
        assert!(
            app.path.is_none(),
            "stale month activation cannot open media"
        );
        let output = frame(&mut app, size, vec![set("not-present")]);
        assert!(
            !output
                .platform_output
                .accesskit_update
                .expect("empty tree")
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("July 2026"))
        );
        // Reflow can put several populated months in the same row; every month
        // remains separately addressable, without duplicate IDs or invented dates.
        app.gallery_paths = [0, 10, 20, 30]
            .map(|index| app.gallery_paths[index].clone())
            .into();
        app.gallery_listing.invalidate();
        frame(&mut app, size, vec![set("")]);
        for width in [240.0, 960.0] {
            let output = frame(&mut app, egui::vec2(width, 576.0), vec![]);
            let tree = output
                .platform_output
                .accesskit_update
                .expect("reflow tree");
            for label in [
                "September 2026",
                "July 2026",
                "December 2024",
                "Date unknown",
            ] {
                assert_eq!(
                    tree.nodes
                        .iter()
                        .filter(|(_, n)| n.label() == Some(label))
                        .count(),
                    1
                );
            }
        }
    }
}

#[test]
fn gallery_retains_dirty_image_state_and_preserves_close_guards() {
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_retains_dirty_image_state_and_preserves_close_guards",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(fonts::test_context());
    let gallery = app.tabs.gallery().expect("default Gallery");
    app.gallery_search = "retained search".into();
    let image = tab_transfer::tests::install(
        &mut app,
        root.join("image.png"),
        tab_transfer::tests::decoded(false),
    );
    app.push_visual_edit(EditOperation::RotateClockwise);
    app.image_view.zoom = ZoomMode::Custom(3.0);
    app.image_view.pan = (20.0, 10.0);
    app.thumbnail_view_open = true;
    let pixels = Arc::clone(&app.image.as_ref().expect("image").decoded);
    let texture = app.image.as_ref().expect("image").texture.id();
    let view = app.image_view;
    let edits = app.edits[&image].clone();
    app.process_shortcut("Ctrl+E".parse().expect("Gallery shortcut"));
    assert_eq!(app.tabs.active_id(), Some(gallery));
    assert_eq!(app.gallery_search, "retained search");
    assert!(app.path.is_none() && app.image.is_none() && !app.thumbnail_view_open);
    assert_eq!(app.edits[&image], edits);
    assert!(app.retained_images.contains_key(&image));
    assert_eq!(app.tabs.len(), 2);
    let generation = app.media_generation;
    app.dispatch(CommandId::OpenGallery);
    assert_eq!(app.tabs.len(), 2, "reuse Gallery");
    assert_eq!(
        app.media_generation, generation,
        "already-active Gallery is unchanged"
    );
    app.activate_tab(image);
    assert_eq!(app.image_view, view);
    assert_eq!(app.image.as_ref().expect("restored").texture.id(), texture);
    assert!(Arc::ptr_eq(
        &pixels,
        &app.image.as_ref().expect("restored").decoded
    ));
    assert!(app.thumbnail_view_open);
    app.activate_tab(gallery);
    app.dispatch_tab_command(gallery, CommandId::CloseOtherTabs);
    assert!(
        app.pending_guard.is_some(),
        "Gallery cannot discard a dirty media tab"
    );
    assert_eq!(app.tabs.active_id(), Some(image));
    app.resolve_guard(GuardDecision::Cancel);
    assert_eq!(app.edits[&image], edits);
    app.activate_tab(gallery);
    app.dispatch(CommandId::CloseTab);
    assert!(app.tabs.gallery().is_none());
    assert!(app.gallery_search.is_empty());
    assert_eq!(app.tabs.active_id(), Some(image));
    app.dispatch(CommandId::OpenGallery);
    assert_ne!(app.tabs.gallery(), Some(gallery));
    app.dispatch_tab_command(
        app.tabs.gallery().expect("new Gallery"),
        CommandId::CloseOtherTabs,
    );
    app.resolve_guard(GuardDecision::Discard);
    assert!(app.tabs.tabs().is_empty());
    app.dispatch(CommandId::CloseTab);
    assert_eq!(app.tabs.len(), 1, "last Gallery cannot close");
    assert!(!app.exit_requested);
}

#[test]
fn gallery_search_filters_immediately_rejects_hidden_cards_and_respects_modal_input() {
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_search_filters_immediately_rejects_hidden_cards_and_respects_modal_input",
    ) else {
        return;
    };
    use crate::audio_export::tests::frame;
    use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
    for language in [
        localization::Language::English,
        localization::Language::Japanese,
    ] {
        for density in [1.0, 1.25, 2.0] {
            let mut app = Application::new(None, |_| {}).expect("app");
            let context = localization::test_ui::japanese_context(density);
            localization::set_language(&context, language);
            app.ui_context = Some(context);
            app.gallery_paths = ["alpha.png", "日本 Japan.png", "video.mp4"]
                .map(|name| root.join(name))
                .into();
            let size = egui::vec2(960.0, 576.0);
            frame(&mut app, size, vec![]);
            let output = frame(&mut app, size, vec![]);
            assert_eq!(output.pixels_per_point, density);
            let tree = output.platform_output.accesskit_update.expect("tree");
            let opener = crate::video_rotation::tests::node(
                &tree,
                localization::Text::MenuSearch.in_language(language),
            );
            frame(
                &mut app,
                size,
                vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target_tree: TreeId::ROOT,
                    target_node: opener,
                    data: None,
                })],
            );
            let tree = frame(&mut app, size, vec![])
                .platform_output
                .accesskit_update
                .expect("editor tree");
            let search = crate::video_rotation::tests::node(
                &tree,
                localization::Text::GallerySearch.in_language(language),
            );
            let hidden = crate::video_rotation::tests::node(&tree, "alpha.png");
            let set = |text: &str| {
                egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::SetValue,
                    target_tree: TreeId::ROOT,
                    target_node: search,
                    data: Some(ActionData::Value(text.into())),
                })
            };
            let output = frame(
                &mut app,
                size,
                vec![
                    set("jApAn 日本"),
                    egui::Event::AccessKitActionRequest(ActionRequest {
                        action: Action::Click,
                        target_tree: TreeId::ROOT,
                        target_node: hidden,
                        data: None,
                    }),
                ],
            );
            assert_eq!(app.gallery_search, "jApAn 日本");
            assert!(
                app.path.is_none(),
                "removed card cannot handle a stale click in the query frame"
            );
            let tree = output
                .platform_output
                .accesskit_update
                .expect("filtered tree");
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some("日本 Japan.png"))
            );
            assert!(
                !tree
                    .nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some("alpha.png"))
            );
            let no_match = frame(&mut app, size, vec![set("missing-result")]);
            let text = |output: &egui::FullOutput, value: &str| {
                output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == value)
        })
            };
            assert!(text(
                &no_match,
                localization::Text::NoMatchingFiles.in_language(language)
            ));
            assert!(!text(
                &no_match,
                localization::Text::GalleryDrop.in_language(language)
            ));
            app.pending_guard = Some(GuardedAction::Exit);
            frame(&mut app, size, vec![set("must not replace")]);
            assert_eq!(app.gallery_search, "missing-result");
            app.pending_guard = None;
            app.gallery_paths.clear();
            app.gallery_listing.invalidate();
            let empty = frame(&mut app, size, vec![]);
            assert!(text(
                &empty,
                localization::Text::GalleryDrop.in_language(language)
            ));
            assert!(!text(
                &empty,
                localization::Text::NoMatchingFiles.in_language(language)
            ));
        }
    }
}

#[test]
fn gallery_logo_middle_click_and_tab_drag_use_the_shared_actions() {
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_logo_middle_click_and_tab_drag_use_the_shared_actions",
    ) else {
        return;
    };
    use crate::audio_export::tests::frame;
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    app.ui_context = Some(context.clone());
    let image = tab_transfer::tests::install(
        &mut app,
        root.join("image.png"),
        tab_transfer::tests::decoded(false),
    );
    app.close_tab_unchecked(app.tabs.gallery().expect("Gallery"));
    let size = egui::vec2(960.0, 576.0);
    let settle = |app: &mut Application<_>| {
        frame(app, size, vec![]);
        frame(app, size, vec![])
            .platform_output
            .accesskit_update
            .expect("tree")
    };
    let tree = settle(&mut app);
    let bounds = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("towavue menu"))
        .expect("menu")
        .1
        .bounds()
        .expect("bounds");
    let point = egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.0) as f32,
        ((bounds.y0 + bounds.y1) / 2.0) as f32,
    );
    let pointer = |pos, button, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut app,
        size,
        vec![
            egui::Event::PointerMoved(point),
            pointer(point, egui::PointerButton::Middle, true),
            pointer(point, egui::PointerButton::Middle, false),
        ],
    );
    let gallery = app.tabs.gallery().expect("middle click opens Gallery");
    assert_eq!(app.tabs.active_id(), Some(gallery));
    assert_eq!(app.tabs.tab_ids().collect::<Vec<_>>(), [gallery, image]);
    assert!(!egui::Popup::is_any_open(&context));
    settle(&mut app);
    let start = tab_drag::tests::label_center(&app, gallery);
    let end = tab_drag::tests::drop_point(&context, 2);
    frame(
        &mut app,
        size,
        vec![
            egui::Event::PointerMoved(start),
            pointer(start, egui::PointerButton::Primary, true),
        ],
    );
    frame(&mut app, size, vec![egui::Event::PointerMoved(end)]);
    assert_eq!(
        app.tabs.tab_ids().collect::<Vec<_>>(),
        [gallery, image],
        "hold does not reorder"
    );
    frame(
        &mut app,
        size,
        vec![pointer(end, egui::PointerButton::Primary, false)],
    );
    assert_eq!(app.tabs.tab_ids().collect::<Vec<_>>(), [image, gallery]);
    assert_eq!(app.tabs.active_id(), Some(gallery));
    app.process_shortcut("Ctrl+Tab".parse().expect("next tab"));
    assert_eq!(app.tabs.active_id(), Some(image));
    app.process_shortcut("Ctrl+Shift+Tab".parse().expect("previous tab"));
    assert_eq!(app.tabs.active_id(), Some(gallery));
}

#[test]
fn gallery_tab_is_accessible_and_last_close_stays_visible_but_disabled() {
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_tab_is_accessible_and_last_close_stays_visible_but_disabled",
    ) else {
        return;
    };
    use crate::audio_export::tests::frame;
    for density in [1.0, 1.25, 2.0] {
        let mut app = Application::new(None, |_| {}).expect("app");
        let context = fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(chrome::style);
        context.set_pixels_per_point(density);
        app.ui_context = Some(context);
        let size = egui::vec2(640.0, 480.0);
        let settle = |app: &mut Application<_>| {
            frame(app, size, vec![]);
            frame(app, size, vec![])
                .platform_output
                .accesskit_update
                .expect("tree")
        };
        let tree = settle(&mut app);
        let close = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Close tab: Gallery"))
            .expect("visible close button");
        assert!(close.1.is_disabled());
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Gallery tab"))
        );
        let gallery = app.tabs.gallery().expect("Gallery");
        tab_transfer::tests::install(
            &mut app,
            root.join("image.png"),
            tab_transfer::tests::decoded(false),
        );
        let tree = settle(&mut app);
        let close = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Close tab: Gallery"))
            .expect("close button");
        assert!(!close.1.is_disabled());
        let gallery_node = crate::video_rotation::tests::node(&tree, "Gallery tab");
        frame(
            &mut app,
            size,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: gallery_node,
                    data: None,
                },
            )],
        );
        assert_eq!(app.tabs.active_id(), Some(gallery));
    }
}

#[test]
fn gallery_tab_empty_background_opens_the_shared_pin_list() {
    use crate::audio_export::tests::frame;
    let Some(root) = tests::isolated_test_root(
        "gallery_tests::gallery_tab_empty_background_opens_the_shared_pin_list",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    context.global_style_mut(|style| style.animation_time = 0.);
    app.ui_context = Some(context);
    app.set_folder_pin(root.join("PinnedExample"), true);
    let size = egui::vec2(720., 480.);
    let pos = egui::pos2(60., 240.);
    for _ in 0..3 {
        frame(&mut app, size, vec![]);
    }
    for pressed in [true, false] {
        frame(
            &mut app,
            size,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    frame(&mut app, size, vec![]);
    let output = frame(&mut app, size, vec![]);
    let nodes = output.platform_output.accesskit_update.expect("tree").nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.label() == Some("PinnedExample"))
    );
    assert!(!nodes.iter().any(|(_, n)| n.label() == Some("Media order")));
}
