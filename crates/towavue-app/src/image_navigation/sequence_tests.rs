use super::*;

type App = Application<fn(AppEvent)>;

fn fixture(root: &Path) -> (App, egui::Context, Vec<PathBuf>) {
    fixture_with_notify(root, (|_| {}) as fn(AppEvent))
}

fn fixture_with_notify<N: Fn(AppEvent) + Send + Sync + 'static>(
    root: &Path,
    notify: N,
) -> (Application<N>, egui::Context, Vec<PathBuf>) {
    let mut app = Application::new(None, notify).expect("app");
    let context = fonts::test_context();
    let paths: Vec<_> = (0..100)
        .map(|index| root.join(format!("{index:03}.png")))
        .collect();
    let tab = app.tabs.open_new(paths[0].clone(), MediaKind::Image);
    app.path = Some(paths[0].clone());
    app.displayed_tab = Some(tab);
    app.path_history.entry(tab).or_default().visit(&paths[0]);
    app.media_kind = Some(MediaKind::Image);
    app.state = PlaybackState::Paused;
    app.ui_context = Some(context.clone());
    app.image = Some(
        ImagePresentation::from_decoded(
            &context,
            &paths[0],
            Arc::new(DecodedImage {
                animation_plays: 0,
                format: "test",
                frames: vec![towavue_runtime_windows::DecodedImageFrame {
                    width: 1,
                    height: 1,
                    rgba: vec![0, 255, 0, 255],
                    delay: Duration::ZERO,
                }],
            }),
        )
        .expect("initial original"),
    );
    app.folder_snapshot = Some(FolderSnapshot {
        folder_identity: towavue_core::ShellIdentity::new(vec![]),
        folder_path: root.to_owned(),
        items: paths
            .iter()
            .enumerate()
            .map(|(index, path)| towavue_core::FolderMediaItem {
                identity: towavue_core::ShellIdentity::new(vec![index as u8]),
                path: path.clone(),
                kind: MediaKind::Image,
            })
            .collect(),
        sort_columns: vec![],
        source: FolderSnapshotSource::LiveExplorerView,
        generation: 1,
        captured_at: std::time::SystemTime::UNIX_EPOCH,
    });
    (app, context, paths)
}

fn complete(app: &mut App) {
    app.apply_loaded_images(towavue_runtime_windows::LoadedImages {
        source: None,
        generation: app.image_generation,
        first_index: 0,
        total: 1,
        images: vec![(
            app.path.clone().expect("target"),
            Ok(Arc::new(DecodedImage {
                animation_plays: 0,
                format: "test",
                frames: vec![towavue_runtime_windows::DecodedImageFrame {
                    width: 1,
                    height: 1,
                    rgba: vec![255, 0, 0, 255],
                    delay: Duration::ZERO,
                }],
            })),
        )],
    });
}

fn scrub_frame(app: &mut App, density: f32, events: Vec<egui::Event>) -> Vec<UiAction> {
    let context = app.ui_context.clone().expect("context");
    let mut actions = Vec::new();
    let _ = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(500.0, 300.0),
            )),
            events,
            viewports: [(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(density),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        },
        |_| {
            app.draw_seek_bar(
                &context,
                egui::Rect::from_min_size(egui::pos2(0.0, 270.0), egui::vec2(500.0, 30.0)),
                None,
                &mut actions,
            )
        },
    );
    actions
}

fn scrub_point(index: usize) -> egui::Pos2 {
    egui::pos2(6.5 + 487.0 * index as f32 / 99.0, 270.0)
}

fn scrub_button(index: usize, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: scrub_point(index),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn held_image_scrub_replaces_pending_targets_and_displays_before_release() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::held_image_scrub_replaces_pending_targets_and_displays_before_release",
    ) else {
        return;
    };
    for (density, reading) in [(1.0, false), (1.25, true), (2.0, false)] {
        let (mut app, context, paths) = fixture(&root);
        for (index, path) in paths.iter().enumerate() {
            tab_transfer::tests::bitmap(path);
            let mut bytes = std::fs::read(path).expect("generated bitmap");
            bytes[56] = index as u8;
            std::fs::write(path, bytes).expect("distinct source pixels");
        }
        app.reading_mode = reading;
        let tab = app.tabs.active_id();
        let count = if reading { 50 } else { 100 };
        let point =
            |index: usize| egui::pos2(6.5 + 487.0 * index as f32 / (count - 1) as f32, 270.0);
        let button = |index, pressed| egui::Event::PointerButton {
            pos: point(index),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let loaded = |app: &mut App, target: usize| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while app.image_loading && Instant::now() < deadline {
                app.finish_image_load();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(!app.image_loading && app.image_error.is_none());
            assert_eq!(
                app.image.as_ref().expect("original").decoded.frames[0].rgba,
                [target as u8, 0, 0, 255, 0, 255, 0, 255]
            );
        };
        for _ in 0..3 {
            scrub_frame(&mut app, density, vec![]);
        }
        assert!(
            scrub_frame(
                &mut app,
                density,
                vec![egui::Event::PointerMoved(point(0)), button(0, true)]
            )
            .is_empty()
        );
        let mut stale = None;
        for step in 0..100 {
            let ordinal = (step * 37 + 20) % count;
            let target = if reading { ordinal * 2 } else { ordinal };
            let actions = scrub_frame(
                &mut app,
                density,
                vec![egui::Event::PointerMoved(point(ordinal))],
            );
            assert_eq!(actions.len(), 1, "one latest target per frame");
            assert!(
                matches!(&actions[0], UiAction::ScrubImage(path, ..) if path == &paths[target])
            );
            let duplicate = actions[0].clone();
            app.handle_ui_action(actions[0].clone());
            assert_eq!(app.path.as_ref(), Some(&paths[target]));
            assert_eq!(app.tabs.active_id(), tab);
            assert_eq!(app.reading_mode, reading);
            assert!(
                timeline_input::is_active(&context),
                "navigation must retain its own drag"
            );
            assert!(
                app.image_sequence.steps.is_empty(),
                "scrubbing never queues arrow steps"
            );
            let generation = app.media_generation;
            app.handle_ui_action(duplicate);
            assert_eq!(
                app.media_generation, generation,
                "stale duplicate action is ignored"
            );
            if step == 0 {
                stale = Some((app.image_generation, paths[target].clone()));
            }
            if step == 20 {
                loaded(&mut app, target);
                assert!(
                    timeline_input::is_active(&context),
                    "pixels arrive while still held"
                );
            }
        }
        let generation = app.image_generation;
        assert!(scrub_frame(&mut app, density, vec![]).is_empty());
        assert_eq!(
            app.image_generation, generation,
            "stationary pointer does not restart decoding"
        );
        let (old, path) = stale.expect("old target");
        app.apply_loaded_images(towavue_runtime_windows::LoadedImages {
            source: None,
            generation: old,
            first_index: 0,
            total: 1,
            images: vec![(
                path,
                Err(towavue_runtime_windows::ImageDecodeError::UnknownFormat),
            )],
        });
        assert!(
            app.image_error.is_none(),
            "old completion cannot overwrite the latest target"
        );
        let actions = scrub_frame(&mut app, density, vec![button(count - 1, false)]);
        assert_eq!(actions.len(), 1);
        app.handle_ui_action(actions[0].clone());
        let last = if reading { 98 } else { 99 };
        assert_eq!(app.path.as_ref(), Some(&paths[last]));
        assert!(!timeline_input::is_active(&context));
        loaded(&mut app, last);
        assert!(app.image_handoff.is_none());
        assert!(app.edits.values().all(|history| !history.is_dirty()));
        assert_eq!(context.pixels_per_point(), density);
        assert!(!app.scrubbing_path());
        app.navigate_history(false);
        assert_eq!(app.path.as_ref(), Some(&paths[0]));
        app.navigate_history(true);
        assert_eq!(app.path.as_ref(), Some(&paths[last]));
    }
}

#[test]
fn image_scrub_cancellation_and_dirty_guard_do_not_resume_an_old_drag() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::image_scrub_cancellation_and_dirty_guard_do_not_resume_an_old_drag",
    ) else {
        return;
    };
    for cause in 0..5 {
        let (mut app, context, paths) = fixture(&root);
        if cause == 0 {
            app.edits
                .entry(app.tabs.active_id().expect("tab"))
                .or_default()
                .push(EditOperation::RotateClockwise, MediaKind::Image);
        }
        for _ in 0..3 {
            scrub_frame(&mut app, 1.0, vec![]);
        }
        scrub_frame(
            &mut app,
            1.0,
            vec![
                egui::Event::PointerMoved(scrub_point(0)),
                scrub_button(0, true),
            ],
        );
        let action = scrub_frame(
            &mut app,
            1.0,
            vec![egui::Event::PointerMoved(scrub_point(50))],
        )
        .remove(0);
        let mut expected = &paths[0];
        if cause == 0 {
            app.handle_ui_action(action.clone());
            assert!(app.pending_guard.is_some());
        } else if cause == 4 {
            let previous = app.tabs.active_id().expect("original tab");
            let tab = app.tabs.open_new(paths[1].clone(), MediaKind::Image);
            app.tabs.activate(previous);
            app.activate_tab(tab);
            expected = &paths[1];
        } else {
            let events = if cause == 1 {
                vec![egui::Event::WindowFocused(false)]
            } else if cause == 3 {
                egui::Popup::open_id(&context, "scrub-blocker".into());
                vec![]
            } else {
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            };
            assert!(scrub_frame(&mut app, 1.0, events).is_empty());
        }
        assert!(!timeline_input::is_active(&context));
        app.handle_ui_action(action);
        assert_eq!(app.path.as_ref(), Some(expected));
    }
}

fn draw(app: &mut App, context: &egui::Context) -> Option<u64> {
    let mut output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            ..Default::default()
        },
        |ui| app.draw_ui(ui, &mut Vec::new()),
    );
    let token = app.image_sequence_token(&output);
    for shape in &mut output.shapes {
        shape.clip_rect = egui::Rect::NOTHING;
    }
    assert_eq!(
        app.image_sequence_token(&output),
        None,
        "clipped-out meshes are not presentations"
    );
    token
}

#[test]
fn quick_taps_and_a_queued_hold_have_separate_history_destinations() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::quick_taps_and_a_queued_hold_have_separate_history_destinations",
    ) else {
        return;
    };
    let (mut app, context, paths) = fixture(&root);
    for path in &paths[..7] {
        tab_transfer::tests::bitmap(path);
    }
    let key: KeyStroke = "Right".parse().expect("key");
    for _ in 0..2 {
        app.process_shortcut(key.clone());
        app.release_image_repeats(&key.key, false);
    }
    app.process_shortcut(key.clone());
    for _ in 0..3 {
        app.repeat_media_shortcut(key.clone());
    }
    app.release_image_repeats(&key.key, false);
    for index in [1, 2, 3, 6] {
        assert_eq!(app.path.as_ref(), Some(&paths[index]));
        app.image_loader.request(Vec::new());
        complete(&mut app);
        let token = draw(&mut app, &context).expect("drawn");
        app.finish_image_sequence_frame(Some(token));
    }
    for index in [2, 1, 0] {
        app.navigate_history(false);
        assert_eq!(app.path.as_ref(), Some(&paths[index]));
    }
    assert!(!app.history_available(false));
    for index in [1, 2, 6] {
        app.navigate_history(true);
        assert_eq!(app.path.as_ref(), Some(&paths[index]));
    }
    assert!(!app.history_available(true));
}

#[test]
fn held_image_keys_preserve_original_order_and_only_repeat_navigation() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::held_image_keys_preserve_original_order_and_only_repeat_navigation",
    ) else {
        return;
    };
    let (mut app, context, paths) = fixture(&root);
    app.process_shortcut("Right".parse().expect("key"));
    app.image_loader.request(Vec::new());
    for _ in 0..99 {
        app.repeat_media_shortcut("Right".parse().expect("key"));
    }
    assert_eq!(app.path.as_ref(), Some(&paths[1]));
    assert_eq!(app.image_sequence.steps.len(), 99);
    for index in 1..=100 {
        assert_eq!(app.path.as_ref(), Some(&paths[index % 100]));
        assert_eq!(draw(&mut app, &context), None, "loading cannot advance");
        complete(&mut app);
        let token = draw(&mut app, &context).expect("original drawn");
        app.finish_image_sequence_frame(Some(token));
        app.image_loader.request(Vec::new());
        app.folder_order.request(None);
    }
    assert!(app.image_sequence.awaiting.is_none());
    assert!(app.image_sequence.steps.is_empty());

    app.repeat_media_shortcut("Left".parse().expect("key"));
    app.image_loader.request(Vec::new());
    assert_eq!(app.path.as_ref(), Some(&paths[99]));
    for _ in 0..300 {
        app.repeat_media_shortcut("Backspace".parse().expect("alias"));
    }
    assert_eq!(
        app.image_sequence.steps.len(),
        44,
        "full held run is folded before overflow"
    );
    assert!(app.image_sequence.steps.iter().all(|step| !step.forward));
    app.release_image_repeats(&Key::Backspace, false);
    assert_eq!(
        app.path.as_ref(),
        Some(&paths[99]),
        "all 300 repeats contribute to the final position"
    );
    assert!(app.image_sequence.steps.is_empty());
    assert!(
        app.status_message
            .as_ref()
            .is_none_or(|(text, _)| !text.contains("queue is full"))
    );

    app.image_sequence.steps.clear();
    for key in ["F11", "Delete", "Ctrl+S", "Alt+Right"] {
        app.repeat_media_shortcut(key.parse().expect("non-image command"));
    }
    assert!(app.image_sequence.steps.is_empty());
    assert!(!app.fullscreen);
    assert_eq!(app.path.as_ref(), Some(&paths[99]));
    for state in (0..4).filter(|&state| state != 2) {
        app.thumbnail_view_open = state == 0;
        app.palette_open = state == 1;
        app.entered_shortcut = if state == 3 {
            vec!["Ctrl+K".parse().expect("prefix")]
        } else {
            vec![]
        };
        app.repeat_media_shortcut("Right".parse().expect("key"));
        assert!(app.image_sequence.steps.is_empty());
    }
    app.entered_shortcut.clear();
    app.shortcuts
        .set(CommandId::NextImage, "N".parse().expect("custom key"));
    app.shortcuts.set(
        CommandId::ToggleFullscreen,
        "Right".parse().expect("rebound key"),
    );
    app.repeat_media_shortcut("Right".parse().expect("key"));
    assert!(!app.fullscreen, "rebound toggles must not repeat");
    assert!(app.image_sequence.steps.is_empty());
    app.repeat_media_shortcut("N".parse().expect("custom key"));
    assert_eq!(
        app.image_sequence
            .steps
            .iter()
            .map(|step| step.forward)
            .collect::<Vec<_>>(),
        [true]
    );
}

#[test]
fn queued_destinations_precede_speculation_without_expanding_neighbors() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::queued_destinations_precede_speculation_without_expanding_neighbors",
    ) else {
        return;
    };
    let (mut app, _, paths) = fixture(&root);
    app.verification_directional_prefetch = false;
    // The fixture's order is the supplied Shell snapshot, not a filename sort.
    app.folder_snapshot
        .as_mut()
        .expect("snapshot")
        .items
        .reverse();
    let paths: Vec<_> = paths.into_iter().rev().collect();
    app.path = Some(paths[0].clone());
    for (forward, steps, expected) in [
        (true, vec![], vec![1, 99, 2, 98, 3, 97, 4, 96, 5]),
        (true, vec![true; 2], vec![1, 2, 99, 98, 3, 97, 4, 96, 5]),
        (true, vec![true; 10], vec![1, 2, 3, 4, 5, 99, 98, 97, 96]),
        (false, vec![false; 3], vec![99, 98, 97, 1, 2, 3, 96, 4, 95]),
        (true, vec![false; 2], vec![99, 98, 1, 2, 3, 97, 4, 96, 5]),
        (
            true,
            vec![false, true, true, false, false, false],
            vec![99, 1, 98, 2, 3, 97, 4, 96, 5],
        ),
    ] {
        app.image_navigation_forward = forward;
        app.image_sequence.steps = steps.iter().copied().map(ImageStep::press).collect();
        assert_eq!(
            app.image_prefetch_paths(),
            Some(
                expected
                    .into_iter()
                    .map(|index| paths[index].clone())
                    .collect()
            ),
            "forward={forward}, steps={steps:?}"
        );
        assert_eq!(
            app.image_sequence
                .steps
                .iter()
                .map(|step| step.forward)
                .collect::<Vec<_>>(),
            steps
        );
    }
    app.image_sequence.steps.clear();
    assert_eq!(
        app.image_prefetch_paths(),
        Some(
            [1, 99, 2, 98, 3, 97, 4, 96, 5]
                .map(|index| paths[index].clone())
                .to_vec()
        ),
        "clearing the queue restores balanced speculation"
    );
    app.reading_mode = true;
    let reading_plan = app.image_prefetch_paths();
    app.image_sequence
        .steps
        .extend([false; 256].into_iter().map(ImageStep::press));
    assert_eq!(app.image_prefetch_paths(), reading_plan);
}

#[test]
fn directional_prefetch_control_preserves_bounds_queue_priority_and_reading() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::directional_prefetch_control_preserves_bounds_queue_priority_and_reading",
    ) else {
        return;
    };
    let (mut app, _, paths) = fixture(&root);
    assert!(app.verification_directional_prefetch);
    for (forward, expected) in [
        (true, vec![1, 2, 3, 4, 5, 6, 7, 8, 99]),
        (false, vec![99, 98, 97, 96, 95, 94, 93, 92, 1]),
    ] {
        app.image_navigation_forward = forward;
        assert_eq!(
            app.image_prefetch_paths(),
            Some(expected.into_iter().map(|i| paths[i].clone()).collect())
        );
    }
    app.image_navigation_forward = true;
    app.image_sequence
        .steps
        .extend([false, true, true].into_iter().map(ImageStep::press));
    assert_eq!(
        app.image_prefetch_paths(),
        Some(
            [99, 1, 2, 3, 4, 5, 6, 7, 8]
                .map(|i| paths[i].clone())
                .to_vec()
        )
    );
    app.image_sequence.steps.clear();
    app.reading_mode = true;
    let spread = app.image_prefetch_paths();
    app.verification_directional_prefetch = false;
    assert_eq!(app.image_prefetch_paths(), spread);
    app.reading_mode = false;
    app.verification_directional_prefetch = true;
    for size in [3, 2, 1] {
        app.folder_snapshot
            .as_mut()
            .expect("snapshot")
            .items
            .truncate(size);
        assert_eq!(
            app.image_prefetch_paths(),
            (size > 1).then(|| paths[1..size].to_vec())
        );
    }
}

#[test]
fn image_navigation_retargets_pending_folder_refresh_without_restarting_it() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::image_navigation_retargets_pending_folder_refresh_without_restarting_it",
    ) else {
        return;
    };
    let (mut app, context, paths) = fixture(&root);
    // Model a pending completion without depending on native enumeration timing.
    let generation = app.folder_order.request(None);
    app.pending_folder = Some((generation, FolderIntent::Refresh(paths[0].clone())));
    for (key, index) in [("Right", 1), ("Right", 2), ("Left", 1), ("Right", 2)] {
        app.process_shortcut(key.parse().expect("navigation key"));
        app.image_loader.request(Vec::new());
        assert_eq!(app.path.as_ref(), Some(&paths[index]));
        assert!(
            matches!(&app.pending_folder,
            Some((current, FolderIntent::Refresh(path))) if *current == generation && path == &paths[index]),
            "same-folder navigation reuses the request and retargets its completion"
        );
        complete(&mut app);
        let token = draw(&mut app, &context);
        app.finish_image_sequence_frame(token);
    }
    app.refresh_folder_snapshot();
    assert!(
        matches!(&app.pending_folder,
        Some((current, FolderIntent::Refresh(path))) if *current != generation && path == &paths[2]),
        "explicit/watcher refresh still invalidates earlier work"
    );
    for destination in [
        root.join("new.png"),
        root.join("elsewhere").join("next.png"),
    ] {
        let previous = app.pending_folder.as_ref().expect("pending refresh").0;
        app.navigate_to_unchecked(destination.clone());
        app.image_loader.request(Vec::new());
        assert!(
            matches!(&app.pending_folder,
            Some((current, FolderIntent::Refresh(path))) if *current != previous && path == &destination),
            "unknown items and different folders require a fresh request"
        );
    }
    assert!(
        app.folder_snapshot.is_none(),
        "different folder loses old order"
    );
    app.folder_order.request(None);
}

#[test]
fn initial_image_burst_waits_for_original_presentation_and_folder_order() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::initial_image_burst_waits_for_original_presentation_and_folder_order",
    ) else {
        return;
    };
    for folder_ready in [true, false] {
        let (mut app, context, paths) = fixture(&root);
        let snapshot = app.folder_snapshot.take().expect("order");
        if folder_ready {
            app.folder_snapshot = Some(snapshot.clone());
        }
        app.displayed_tab = None;
        app.image = None;
        app.load_path(paths[0].clone(), MediaKind::Image);
        // Control both asynchronous completions without decoding missing fixture paths.
        app.image_loader.request(Vec::new());
        app.folder_order.request(None);
        let generation = app.image_generation;
        for forward in [true, true, false, true] {
            app.dispatch(if forward {
                CommandId::NextSameKind
            } else {
                CommandId::PreviousSameKind
            });
            app.image_loader.request(Vec::new());
        }
        assert_eq!(
            app.path.as_ref(),
            Some(&paths[0]),
            "first original must not be skipped"
        );
        assert_eq!(
            app.image_generation, generation,
            "burst must not restart initial loading"
        );
        assert_eq!(
            app.image_sequence
                .steps
                .iter()
                .map(|step| step.forward)
                .collect::<Vec<_>>(),
            [true, true, false, true]
        );
        assert_eq!(draw(&mut app, &context), None);
        let order = [0, 1, 2, 1, 2];
        for (step, index) in order.into_iter().enumerate() {
            complete(&mut app);
            assert_eq!(app.path.as_ref(), Some(&paths[index]));
            let token = draw(&mut app, &context).expect("original is drawn");
            if step == 0 && !folder_ready {
                app.finish_image_sequence_frame(Some(token));
                assert_eq!(app.path.as_ref(), Some(&paths[0]));
                assert_eq!(
                    app.image_sequence.steps.len(),
                    4,
                    "late order must not discard input"
                );
                app.pending_folder = None;
                app.apply_folder_snapshot(snapshot.clone());
            }
            app.finish_image_sequence_frame(Some(token));
            app.image_loader.request(Vec::new());
            app.folder_order.request(None);
            app.finish_image_sequence_frame(Some(token));
            assert_eq!(app.path.as_ref(), Some(&paths[order[(step + 1).min(4)]]));
        }
        assert!(app.image_sequence.awaiting.is_none() && app.image_sequence.steps.is_empty());
    }
}

#[test]
fn next_image_burst_keeps_the_first_unpresented_original() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::next_image_burst_keeps_the_first_unpresented_original",
    ) else {
        return;
    };
    let (mut app, context, paths) = fixture(&root);
    for _ in 0..100 {
        app.dispatch(CommandId::NextSameKind);
        // Do not depend on missing-file worker timing; completion is controlled by the test.
        app.image_loader.request(Vec::new());
    }
    assert_eq!(
        app.path.as_ref(),
        Some(&paths[1]),
        "do not supersede an unseen original"
    );
    assert_eq!(app.image_sequence.steps.len(), 99);
    assert_eq!(
        draw(&mut app, &context),
        None,
        "held image is not target presentation"
    );
    for index in 1..=100 {
        complete(&mut app);
        assert_eq!(app.path.as_ref(), Some(&paths[index % 100]));
        let token = draw(&mut app, &context).expect("new original mesh");
        app.finish_image_sequence_frame(Some(token + 1000));
        assert_eq!(
            app.path.as_ref(),
            Some(&paths[index % 100]),
            "stale ack is ignored"
        );
        assert_eq!(
            draw(&mut app, &context),
            Some(token),
            "drawing alone does not advance"
        );
        app.finish_image_sequence_frame(Some(token));
        app.image_loader.request(Vec::new());
        app.finish_image_sequence_frame(Some(token));
        assert_eq!(
            app.path.as_ref(),
            Some(&paths[if index == 100 { 0 } else { (index + 1) % 100 }]),
            "each acknowledged original advances exactly once"
        );
    }
    assert!(app.image_sequence.awaiting.is_none() && app.image_sequence.steps.is_empty());
}

#[test]
fn sequence_preserves_direction_order_and_has_a_notified_capacity() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::sequence_preserves_direction_order_and_has_a_notified_capacity",
    ) else {
        return;
    };
    let (mut app, context, paths) = fixture(&root);
    for (index, forward) in [true, true, false, true, false, false]
        .into_iter()
        .enumerate()
    {
        app.navigate(forward, true);
        app.image_loader.request(Vec::new());
        if index == 0 {
            complete(&mut app);
        }
    }
    for index in [1, 2, 1, 2, 1, 0] {
        complete(&mut app);
        assert_eq!(app.path.as_ref(), Some(&paths[index]));
        let token = draw(&mut app, &context);
        app.finish_image_sequence_frame(token);
        app.image_loader.request(Vec::new());
    }
    app.navigate(true, true);
    for _ in 0..300 {
        app.navigate(true, true);
    }
    app.image_loader.request(Vec::new());
    assert_eq!(app.image_sequence.steps.len(), 256);
    assert_eq!(app.path.as_ref(), Some(&paths[1]));
    assert!(
        app.status_message
            .as_ref()
            .is_some_and(|(message, _)| message.contains("queue is full"))
    );
}

#[test]
fn sequence_is_cancelled_by_source_order_failure_departure_and_modal_changes() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::sequence_is_cancelled_by_source_order_failure_departure_and_modal_changes",
    ) else {
        return;
    };
    for ending in 0..8 {
        let (mut app, context, paths) = fixture(&root);
        app.navigate(true, true);
        app.navigate(true, true);
        app.image_loader.request(Vec::new());
        let mut snapshot = app.folder_snapshot.clone().expect("snapshot");
        snapshot.generation += 1;
        snapshot.items.push(towavue_core::FolderMediaItem {
            identity: towavue_core::ShellIdentity::new(vec![200]),
            path: root.join("unrelated.mp4"),
            kind: MediaKind::Video,
        });
        app.apply_folder_snapshot(snapshot.clone());
        assert_eq!(
            app.image_sequence.steps.len(),
            1,
            "unchanged ordering keeps pending steps"
        );
        match ending {
            0 => {
                let stale = app.image_sequence.awaiting;
                app.jump_images(7);
                app.finish_image_sequence_frame(stale);
                assert_eq!(app.path.as_ref(), Some(&paths[8]));
                assert!(app.image_sequence.steps.is_empty());
                complete(&mut app);
                let token = draw(&mut app, &context);
                app.finish_image_sequence_frame(token);
            }
            1 => {
                app.load_path(paths[5].clone(), MediaKind::Image);
                assert!(
                    app.image_sequence.steps.is_empty(),
                    "direct open drops old directions"
                );
                complete(&mut app);
                let token = draw(&mut app, &context);
                app.finish_image_sequence_frame(token);
            }
            2 => {
                app.take_image_tab_state();
            }
            3 => {
                app.close_tab_unchecked(app.tabs.active().expect("tab").id);
            }
            4 => {
                snapshot.items.reverse();
                app.apply_folder_snapshot(snapshot);
            }
            5 => app.apply_loaded_images(towavue_runtime_windows::LoadedImages {
                source: None,
                generation: app.image_generation,
                first_index: 0,
                total: 1,
                images: vec![(
                    paths[1].clone(),
                    Err(towavue_runtime_windows::ImageDecodeError::UnknownFormat),
                )],
            }),
            _ => {
                complete(&mut app);
                let token = draw(&mut app, &context);
                if ending == 6 {
                    app.palette_open = true;
                } else {
                    app.push_edit(EditOperation::RotateClockwise);
                }
                app.finish_image_sequence_frame(token);
                assert_eq!(app.path.as_ref(), Some(&paths[1]));
            }
        }
        app.image_loader.request(Vec::new());
        assert!(
            app.image_sequence.awaiting.is_none() && app.image_sequence.steps.is_empty(),
            "ending {ending}"
        );
    }
}

#[test]
fn approved_guard_keeps_the_first_unpresented_target() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::approved_guard_keeps_the_first_unpresented_target",
    ) else {
        return;
    };
    let (mut app, context, paths) = fixture(&root);
    app.push_edit(EditOperation::RotateClockwise);
    app.navigate(true, true);
    assert!(app.pending_guard.is_some());
    assert_eq!(app.path.as_ref(), Some(&paths[0]));
    app.resolve_guard(GuardDecision::Discard);
    app.image_loader.request(Vec::new());
    for _ in 0..4 {
        app.navigate(true, true);
    }
    assert_eq!(app.path.as_ref(), Some(&paths[1]));
    assert_eq!(app.image_sequence.steps.len(), 4);
    for path in &paths[1..=5] {
        complete(&mut app);
        assert_eq!(app.path.as_ref(), Some(path));
        let token = draw(&mut app, &context);
        app.finish_image_sequence_frame(token);
        app.image_loader.request(Vec::new());
    }
    assert!(app.image_sequence.awaiting.is_none());
}

#[test]
fn native_render_frame_advances_the_sequence_only_after_the_new_original() {
    run_native_sequence(
        "image_navigation::sequence_tests::native_render_frame_advances_the_sequence_only_after_the_new_original",
        false,
        false,
        false,
    );
}

#[test]
#[ignore = "generates 100 large JPEGs; requires FFMPEG_DIR and hardware D3D11; correctness, not a latency benchmark"]
fn native_initial_large_images_preserve_every_accepted_step() {
    run_native_sequence(
        "image_navigation::sequence_tests::native_initial_large_images_preserve_every_accepted_step",
        true,
        false,
        false,
    );
}

#[test]
fn native_folder_notifications_preserve_initial_navigation_burst() {
    run_native_sequence(
        "image_navigation::sequence_tests::native_folder_notifications_preserve_initial_navigation_burst",
        false,
        true,
        false,
    );
}

#[test]
#[ignore = "generates 100 large JPEGs; requires FFMPEG_DIR, Shell and hardware D3D11; correctness, not latency"]
fn native_folder_notifications_preserve_initial_large_image_burst() {
    run_native_sequence(
        "image_navigation::sequence_tests::native_folder_notifications_preserve_initial_large_image_burst",
        true,
        true,
        false,
    );
}

#[test]
fn native_held_navigation_settles_after_release_from_middle_and_late_positions() {
    run_native_sequence(
        "image_navigation::sequence_tests::native_held_navigation_settles_after_release_from_middle_and_late_positions",
        false,
        false,
        true,
    );
}

fn run_native_sequence(test_name: &str, large: bool, native_order: bool, held: bool) {
    let Some(root) = crate::tests::isolated_test_root(test_name) else {
        return;
    };
    struct Trial {
        root: PathBuf,
        large: bool,
        native_order: bool,
        held: bool,
    }
    use winit::platform::windows::EventLoopBuilderExtWindows;
    impl ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let window = Arc::new(
                event_loop
                    .create_window(
                        Window::default_attributes()
                            .with_visible(false)
                            .with_inner_size(LogicalSize::new(640, 480)),
                    )
                    .expect("owned window"),
            );
            let mut renderer = match FrameRenderer::new(&window) {
                Ok(renderer) => renderer,
                Err(error) => {
                    eprintln!("SKIP native image sequence: hardware D3D11 unavailable: {error}");
                    event_loop.exit();
                    return;
                }
            };
            let size = window.inner_size();
            renderer
                .resize_surface(size.width, size.height)
                .expect("surface");
            let (notify, events) = std::sync::mpsc::channel();
            let (mut app, context, mut paths) = fixture_with_notify(&self.root, move |event| {
                let _ = notify.send(event);
            });
            if self.large {
                paths = super::performance_tests::large_jpeg_fixture(&self.root);
            } else {
                for path in &mut paths {
                    path.set_extension("bmp");
                    super::performance_tests::bitmap_fixture(path);
                }
            }
            if self.held {
                for (index, path) in paths.iter().enumerate() {
                    let mut bytes = std::fs::read(path).expect("owned BMP");
                    bytes[55] = index as u8;
                    bytes[58] = index as u8;
                    std::fs::write(path, bytes).expect("distinct original pixels");
                }
            }
            app.ui_state = Some(egui_winit::State::new(
                context,
                egui::ViewportId::ROOT,
                &window,
                Some(window.scale_factor() as f32),
                None,
                Some(renderer.max_texture_side()),
            ));
            app.window = Some(window);
            app.renderer = Some(renderer);
            app.fullscreen = true;
            let mut snapshot = app.folder_snapshot.take().expect("order");
            for (item, path) in snapshot.items.iter_mut().zip(&paths) {
                item.path = path.clone();
            }
            app.tabs
                .active_mut()
                .expect("tab")
                .target
                .set_current_path(paths[0].clone(), MediaKind::Image);
            app.displayed_tab = None;
            app.image = None;
            app.load_path(paths[0].clone(), MediaKind::Image);
            if self.held {
                app.pending_folder = None;
                app.folder_order.request(None);
                app.apply_folder_snapshot(snapshot);
                held::native_release_trial(&mut app, &paths);
                event_loop.exit();
                return;
            }
            if self.native_order {
                for _ in 0..100 {
                    app.process_shortcut("Right".parse().expect("navigation key"));
                }
                assert_eq!(app.image_sequence.steps.len(), 100);
                let mut ordered = Vec::new();
                let mut presented = 0;
                let mut completions = 0;
                let mut order_source = None;
                let deadline = Instant::now() + Duration::from_secs(60);
                while presented <= 100 {
                    assert!(
                        Instant::now() < deadline,
                        "native sequence timeout at {presented}"
                    );
                    while let Ok(event) = events.try_recv() {
                        let previous = app
                            .folder_snapshot
                            .as_ref()
                            .map(|snapshot| snapshot.generation);
                        app.handle_app_event(event);
                        if let Some(snapshot) = &app.folder_snapshot
                            && Some(snapshot.generation) != previous
                        {
                            completions += 1;
                            let mut current: Vec<_> = snapshot
                                .items_of_kind(MediaKind::Image)
                                .map(|item| item.path.clone())
                                .collect();
                            assert_eq!(current.len(), paths.len());
                            assert!(paths.iter().all(|path| current.contains(path)));
                            let first = current
                                .iter()
                                .position(|path| path == &paths[0])
                                .expect("initial source");
                            current.rotate_left(first);
                            if ordered.is_empty() {
                                ordered = current;
                                order_source = Some(snapshot.source);
                            } else {
                                assert_eq!(
                                    current, ordered,
                                    "unchanged fixture retains Shell order"
                                );
                            }
                        }
                    }
                    let path = app.path.clone().expect("current source");
                    let generation = app.media_generation;
                    assert_eq!(app.image_sequence.awaiting, Some(generation));
                    app.render_frame();
                    assert!(app.image_error.is_none());
                    if app.image_sequence.awaiting != Some(generation) {
                        assert!(!ordered.is_empty(), "order must arrive before advancement");
                        assert_eq!(path, ordered[presented % ordered.len()]);
                        presented += 1;
                        assert_eq!(
                            app.image_sequence.steps.len(),
                            100_usize.saturating_sub(presented)
                        );
                    } else {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                assert!(completions > 0);
                assert!(
                    app.image_sequence.steps.is_empty() && app.image_sequence.awaiting.is_none()
                );
                assert!(app.playback_error.is_none());
                eprintln!(
                    "PASS native folder navigation: 101 original presentations, 100 initial shortcut commands, {completions} real folder completions, source={order_source:?}, large={}; real decode/prefetch and app-event handlers, hidden GPU/Present, no physical input or latency claim",
                    self.large
                );
                event_loop.exit();
                return;
            }
            // Delay only Shell order; original decoding and prefetch use real workers.
            app.folder_order.request(None);
            for _ in 0..100 {
                app.dispatch(CommandId::NextSameKind);
            }
            app.render_frame();
            assert_eq!(
                app.path.as_ref(),
                Some(&paths[0]),
                "initial load cannot be superseded"
            );
            assert_eq!(app.image_sequence.steps.len(), 100);
            let deadline = Instant::now() + Duration::from_secs(10);
            while app.image_loading {
                assert!(Instant::now() < deadline, "initial original decode timeout");
                app.render_frame();
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(app.image_error.is_none());
            assert_eq!(
                app.image.as_ref().expect("decoded original").dimensions(),
                if self.large { (4096, 2304) } else { (2, 1) }
            );
            assert_eq!(
                app.path.as_ref(),
                Some(&paths[0]),
                "presented original waits for folder order"
            );
            assert_eq!(app.image_sequence.steps.len(), 100);
            app.pending_folder = None;
            app.apply_folder_snapshot(snapshot);
            app.render_frame();
            assert_eq!(
                app.path.as_ref(),
                Some(&paths[1]),
                "ready order releases the first queued direction"
            );
            for index in 1..=100 {
                assert_eq!(app.path.as_ref(), Some(&paths[index % 100]));
                let generation = app.media_generation;
                let deadline = Instant::now() + Duration::from_secs(10);
                while app.image_sequence.awaiting == Some(generation) {
                    assert!(
                        Instant::now() < deadline,
                        "original presentation timeout at step {index}"
                    );
                    app.render_frame();
                    assert!(
                        app.image_error.is_none(),
                        "original decode failed at step {index}"
                    );
                    if app.image_sequence.awaiting == Some(generation) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                assert_eq!(
                    app.path.as_ref(),
                    Some(&paths[if index == 100 { 0 } else { (index + 1) % 100 }]),
                    "the production render_frame must acknowledge and advance exactly once"
                );
            }
            assert!(app.image_sequence.awaiting.is_none() && app.image_sequence.steps.is_empty());
            assert!(app.playback_error.is_none());
            eprintln!(
                "PASS native image sequence: {}, 100 steps queued during initial loading, real decode/prefetch workers, late scripted order retained, render_frame GPU/Present acknowledgement; hidden window, not physical keys or a latency benchmark",
                if self.large {
                    "100 generated 4096x2304 JPEGs"
                } else {
                    "100 generated 2x1 BMPs"
                }
            );
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }
    let mut builder = EventLoop::builder();
    builder.with_any_thread(true);
    builder
        .build()
        .expect("event loop")
        .run_app(&mut Trial {
            root,
            large,
            native_order,
            held,
        })
        .expect("native sequence");
}

#[test]
fn fresh_direct_and_gallery_opens_preserve_complete_shell_order() {
    run_first_open_order_routes(
        "image_navigation::sequence_tests::fresh_direct_and_gallery_opens_preserve_complete_shell_order",
        false,
    );
}

#[test]
#[ignore = "read-only initial-open routes for TOWAVUE_SHELL_REFERENCE_DIR; isolated settings, no visible window"]
fn reference_direct_and_gallery_opens_preserve_complete_shell_order() {
    run_first_open_order_routes(
        "image_navigation::sequence_tests::reference_direct_and_gallery_opens_preserve_complete_shell_order",
        true,
    );
}

fn run_first_open_order_routes(test_name: &str, reference: bool) {
    let Some(root) = crate::tests::isolated_test_root(test_name) else {
        return;
    };
    let folder = if reference {
        PathBuf::from(
            std::env::var_os("TOWAVUE_SHELL_REFERENCE_DIR").expect("explicit reference folder"),
        )
    } else {
        let folder = root.join("media");
        std::fs::create_dir(&folder).expect("owned folder");
        for index in 0..128 {
            super::performance_tests::bitmap_fixture(&folder.join(format!("{index:03}.bmp")));
        }
        folder
    };
    let mut order = FolderOrderProvider::new().expect("baseline Shell provider");
    let baseline = order.snapshot(&folder).expect("baseline native order");
    assert_ne!(baseline.source, FolderSnapshotSource::NaturalNameFallback);
    let paths = baseline
        .items_of_kind(MediaKind::Image)
        .map(|item| item.path.clone())
        .collect::<Vec<_>>();
    assert!(!paths.is_empty());
    if !reference {
        assert_eq!(paths.len(), 128);
    }
    for gallery in [false, true] {
        for index in [0, paths.len() / 2, paths.len() - 1] {
            let (notify, events) = std::sync::mpsc::channel();
            let mut app = Application::new(None, move |event| {
                let _ = notify.send(event);
            })
            .expect("fresh app");
            app.ui_context = Some(fonts::test_context());
            assert!(app.folder_snapshot.is_none());
            if gallery {
                assert_eq!(
                    app.tabs.active_id(),
                    Some(app.tabs.gallery().expect("Gallery"))
                );
                app.handle_ui_action(UiAction::Recent(menu::RecentAction::Open(
                    paths[index].clone(),
                    towavue_runtime_windows::RecentKind::File,
                    menu::OpenTarget::Tab,
                )));
            } else {
                app.open_external(paths[index].clone(), false);
            }
            assert!(
                app.folder_snapshot.is_none(),
                "do not publish speculative order before Shell completion"
            );
            let started = Instant::now();
            while app.folder_snapshot.is_none() {
                let event = events
                    .recv_timeout(Duration::from_secs(30))
                    .expect("native completion event");
                app.handle_app_event(event);
                assert!(
                    started.elapsed() < Duration::from_secs(30),
                    "initial folder load timed out"
                );
            }
            let snapshot = app.folder_snapshot.as_ref().expect("initial snapshot");
            assert_ne!(snapshot.source, FolderSnapshotSource::NaturalNameFallback);
            assert_eq!(snapshot.sort_columns, baseline.sort_columns);
            assert!(
                snapshot
                    .items
                    .iter()
                    .map(|item| &item.path)
                    .eq(baseline.items.iter().map(|item| &item.path)),
                "first applied order must be complete and match the Shell baseline"
            );
            assert_eq!(app.path.as_ref(), Some(&paths[index]));
            let source = snapshot.source;
            // Folder enumeration can finish before the first image decoder. Card
            // ownership is available after that independent completion arrives.
            while app.displayed_tab.is_none() {
                let event = events
                    .recv_timeout(Duration::from_secs(30))
                    .expect("first image completion");
                app.handle_app_event(event);
                assert!(
                    started.elapsed() < Duration::from_secs(30),
                    "initial image load timed out"
                );
            }
            let tab = app.displayed_tab.expect("image tab");
            let position = app
                .preview_folder(tab, &paths[index])
                .expect("shared hover-card folder position");
            assert_eq!(position.index, index);
            assert_eq!(position.count, paths.len());
            eprintln!(
                "FIRST_OPEN gallery={gallery} index={index} count={} source={:?}",
                paths.len(),
                source
            );
        }
    }
    // The isolated-test parent removes generated media/settings after all child
    // workers exit. Reference media is outside that owned root.
}

#[test]
fn queued_image_steps_stop_at_folder_ends_without_reloading_or_wrapping() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::queued_image_steps_stop_at_folder_ends_without_reloading_or_wrapping",
    ) else {
        return;
    };
    for forward in [false, true] {
        let (mut app, _, paths) = fixture(&root);
        let path = if forward {
            paths.last().expect("last")
        } else {
            &paths[0]
        };
        app.path = Some(path.clone());
        app.tabs
            .active_mut()
            .expect("tab")
            .target
            .set_current_path(path.clone(), MediaKind::Image);
        app.dispatch(CommandId::FolderNavigationStop);
        let generation = app.media_generation;
        app.image_sequence.awaiting = Some(generation);
        for _ in 0..50 {
            app.navigate_image(forward);
        }
        assert_eq!(app.image_sequence.steps.len(), 50);
        app.finish_image_sequence_frame(Some(generation));
        assert_eq!(app.path.as_ref(), Some(path));
        assert_eq!(app.media_generation, generation);
        assert!(app.image_sequence.steps.is_empty() && app.image_sequence.awaiting.is_none());
        assert!(app.pending_guard.is_none());
    }
}

mod held;

#[test]
fn precision_image_scrub_retains_its_offset_across_live_navigation_and_status_paint() {
    let Some(root) = crate::tests::isolated_test_root(
        "image_navigation::sequence_tests::precision_image_scrub_retains_its_offset_across_live_navigation_and_status_paint",
    ) else {
        return;
    };
    let (mut app, context, paths) = fixture(&root);
    for path in &paths {
        tab_transfer::tests::bitmap(path);
    }
    for _ in 0..3 {
        scrub_frame(&mut app, 1.0, vec![]);
    }
    scrub_frame(
        &mut app,
        1.0,
        vec![
            egui::Event::PointerMoved(scrub_point(0)),
            scrub_button(0, true),
        ],
    );
    scrub_frame(
        &mut app,
        1.0,
        vec![egui::Event::PointerMoved(egui::pos2(4.0, 180.0))],
    );
    for (x, target) in [(204.0, 20), (304.0, 30)] {
        let actions = scrub_frame(
            &mut app,
            1.0,
            vec![egui::Event::PointerMoved(egui::pos2(x, 180.0))],
        );
        assert!(
            matches!(actions.as_slice(), [UiAction::ScrubImage(path, ..)] if path == &paths[target])
        );
        for action in actions {
            app.handle_ui_action(action);
        }
        assert_eq!(app.path.as_ref(), Some(&paths[target]));
        assert!(timeline_input::is_active(&context));
        assert!(
            app.status_notice()
                .is_none_or(|text| !text.starts_with("Seeking"))
        );
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 300.0),
                )),
                ..Default::default()
            },
            |ui| {
                app.draw_status_bar(ui, &mut Vec::new(), &mut Vec::new());
            },
        );
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text().starts_with("Seeking"))));
        // Resume drawing the owner before it retires from egui's response cache.
        scrub_frame(&mut app, 1.0, vec![]);
    }
    let actions = scrub_frame(
        &mut app,
        1.0,
        vec![egui::Event::PointerButton {
            pos: egui::pos2(304.0, 180.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(
        actions.is_empty(),
        "release keeps the already displayed precision target"
    );
    assert!(!timeline_input::is_active(&context));
    assert!(
        app.status_notice()
            .is_none_or(|text| !text.starts_with("Seeking"))
    );
    assert!(app.edits.values().all(|history| !history.is_dirty()));
}

mod reading;
