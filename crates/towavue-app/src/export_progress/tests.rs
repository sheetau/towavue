use super::*;
use towavue_core::{TimeRange, TimelineEdit};

#[test]
fn reading_sliders_show_both_counts_with_and_without_export() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::reading_sliders_show_both_counts_with_and_without_export",
    ) else {
        return;
    };
    for language in [Language::English, Language::Japanese] {
        for density in [1.0, 1.25, 2.0] {
            for exporting in [false, true] {
                let mut app = Application::new(None, |_| {}).expect("app");
                let context = if language == Language::Japanese {
                    crate::localization::test_ui::japanese_context(1.0)
                } else {
                    let context = fonts::test_context();
                    context.global_style_mut(chrome::style);
                    context.enable_accesskit();
                    context
                };
                app.ui_context = Some(context);
                let path = root.join("reading.png");
                let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
                app.media_kind = Some(MediaKind::Image);
                app.path = Some(path.clone());
                app.reading_mode = true;
                app.reading_drag = Some(reading_input::ReadingDrag::new(
                    app.reading_settings,
                    true,
                    f64::from(density),
                ));
                if exporting {
                    app.active_export = Some(active(&path, tab, MediaKind::Image, None, false));
                }
                let mut time = 0.0;
                for delta in [
                    (0.0, 0.0),
                    (0.0, -48.0),
                    (3.0, 0.0),
                    (-48.0, 0.0),
                    (-24.0, 0.0),
                    (0.0, -96.0),
                    (0.0, -96.0),
                ] {
                    app.move_reading_drag((
                        delta.0 * f64::from(density),
                        delta.1 * f64::from(density),
                    ));
                    for _ in 0..3 {
                        time += 0.1;
                        paint(&mut app, egui::vec2(1100.0, 400.0), density, time, vec![]);
                    }
                    time += 0.1;
                    let output = paint(&mut app, egui::vec2(1100.0, 400.0), density, time, vec![]);
                    assert!(app.export_gesture_hint().is_none());
                    assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                        egui::Shape::Text(text) if text.galley.text().starts_with("(\u{2195}) "))));
                    let mut ticks = Vec::new();
                    let mut markers = Vec::new();
                    for shape in &output.shapes {
                        match &shape.shape {
                            egui::Shape::Text(text)
                                if text
                                    .galley
                                    .job
                                    .sections
                                    .first()
                                    .is_some_and(|s| s.format.font_id.size == 10.0) =>
                            {
                                if let Ok(n) = text.galley.text().parse::<usize>() {
                                    ticks.push((n, text.galley.job.sections[0].format.color));
                                }
                            }
                            egui::Shape::Circle(circle)
                                if circle.fill == chrome::TRACK && circle.radius == 6.0 =>
                            {
                                markers.push(circle.center);
                            }
                            _ => {}
                        }
                    }
                    let pages = app.reading_settings.page_count;
                    let first = app.reading_settings.first_page_count;
                    assert_eq!(ticks.len(), 9 + pages);
                    assert_eq!(markers.len(), 2);
                    for (scale, min, selected) in [(&ticks[..9], 2, pages), (&ticks[9..], 1, first)]
                    {
                        for (i, &(n, tint)) in scale.iter().enumerate() {
                            assert_eq!(n, i + min);
                            assert_eq!(tint == chrome::FOREGROUND, n == selected);
                        }
                    }
                    let book = egui::pos2(markers[0].x, markers[1].y);
                    let mut labels = output.shapes.iter().filter_map(|s| match &s.shape {
                        egui::Shape::Text(t)
                            if t.galley.text() == Text::ReadingFirstScale.in_language(language) =>
                        {
                            Some(t)
                        }
                        _ => None,
                    });
                    let label = labels.next().expect("first-spread label");
                    assert!(labels.next().is_none());
                    assert!((label.pos.x - book.x - 15.0).abs() < 1.0);
                    assert_eq!(book.y - markers[0].y, 23.0 + 16.0 * (pages - 2) as f32);
                    let last = book.x + 10.0 + label.galley.size().x + 16.0 * pages as f32;
                    assert!((markers[1].x - (last - 16.0 * (pages - first) as f32)).abs() < 0.01);
                    assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                        egui::Shape::Rect(r) if r.fill == chrome::SURFACE
                            && (r.rect.right() - last - 14.0).abs() < 0.01)));
                }
                assert!(app.finish_reading_drag(true));
                assert_eq!(
                    app.reading_settings,
                    towavue_core::ReadingSettings::default()
                );
                time += 0.1;
                let output = paint(&mut app, egui::vec2(1100.0, 400.0), density, time, vec![]);
                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().starts_with("(\u{2195}) "))));
                assert!(!path.exists(), "UI fixture cannot publish a file");
            }
        }
    }
}

#[test]
fn japanese_export_status_tracks_phases_and_fits_cancel_without_changing_progress() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::japanese_export_status_tracks_phases_and_fits_cancel_without_changing_progress",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        for width in [240.0, 640.0] {
            let mut app = Application::new(None, |_| {}).expect("app");
            // paint supplies native density; do not multiply it by a UI zoom.
            let context = crate::localization::test_ui::japanese_context(1.0);
            app.ui_context = Some(context.clone());
            let path = root.join("日本語{original}.mp4");
            let tab = app.tabs.open_new(path.clone(), MediaKind::Video);
            app.active_export = Some(active(
                &path,
                tab,
                MediaKind::Video,
                Some(Duration::from_secs(20)),
                false,
            ));
            let started = app.active_export.as_ref().expect("job").progress.started;
            assert_eq!(
                status(
                    Language::Japanese,
                    app.active_export.as_ref().expect("job"),
                    started + Duration::from_secs(65)
                ),
                "出力を準備中 · 経過時間 1:05"
            );
            let size = egui::vec2(width, 400.0);
            for (analyzing, verifies, phase, fraction) in [
                (false, false, "エンコード中（進捗は推定値）", Some(20.0)),
                (true, false, "音声を解析中（進捗は推定値）", Some(20.0)),
                (
                    false,
                    true,
                    "目標ラウドネスに合わせて音声をエンコード中",
                    None,
                ),
                (true, true, "音声を解析・検証中", None),
            ] {
                let export = app.active_export.as_mut().expect("job");
                export.encoded = Duration::from_secs(4);
                export.analyzing_audio = analyzing;
                export.progress.verifies_loudness = verifies;
                let output = paint(&mut app, size, density, 1.0, vec![]);
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                let node = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some("書き出しの進捗"))
                    .expect("progress");
                assert_eq!(
                    node.0,
                    egui::Id::new("toolbar-export-progress").accesskit_id()
                );
                assert_eq!(node.1.value(), Some(phase));
                match (node.1.numeric_value(), fraction) {
                    (Some(actual), Some(expected)) => assert!((actual - expected).abs() < 0.001),
                    (actual, expected) => assert_eq!(actual, expected),
                }
            }
            for _ in 0..3 {
                paint(&mut app, size, density, 2.0, vec![]);
            }
            let output = paint(&mut app, size, density, 2.1, vec![]);
            let tree = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree");
            let cancel = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some("書き出しをキャンセル"))
                .expect("cancel");
            assert!(!cancel.1.is_disabled());
            let bounds = cancel.1.bounds().expect("bounds");
            let label = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "キャンセル" => {
                        Some(text)
                    }
                    _ => None,
                })
                .expect("painted cancel");
            assert!(!label.galley.elided);
            assert!(f64::from(label.pos.x) >= bounds.x0);
            assert!(f64::from(label.pos.x + label.galley.size().x) <= bounds.x1);
            assert!(bounds.x1 <= f64::from(width));
            let cancel =
                crate::localization::test_ui::action(&output, "書き出しをキャンセル", None);
            paint(&mut app, size, density, 2.2, vec![cancel]);
            let export = app.active_export.as_ref().expect("job");
            assert!(export.cancelling);
            assert_eq!(export.encoded, Duration::from_secs(4));
            assert_eq!(export.request.target, path);
            assert_eq!(
                status(Language::Japanese, export, started),
                "書き出しをキャンセル中…"
            );
            let output = paint(&mut app, size, density, 2.3, vec![]);
            assert!(
                output
                    .platform_output
                    .accesskit_update
                    .expect("tree")
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some("書き出しをキャンセル")
                        && node.is_disabled())
            );
            assert!(!path.exists(), "UI-only job must not publish a file");
        }
    }
}

fn request(path: &Path, kind: MediaKind) -> ExportRequest {
    ExportRequest {
        source: path.into(),
        target: path.into(),
        kind,
        operations: vec![],
        hardware_encode: false,
        video_track: None,
    }
}

fn active(
    path: &Path,
    tab: TabId,
    kind: MediaKind,
    duration: Option<Duration>,
    normalized: bool,
) -> ActiveExport {
    let request = request(path, kind);
    let mut options = ExportOptions::default();
    options.audio.normalization = if normalized {
        towavue_runtime_windows::AudioNormalization::Peak
    } else {
        towavue_runtime_windows::AudioNormalization::Off
    };
    ActiveExport {
        progress: ExportProgress::new(&request, &options, duration),
        // Rejected source alias provides an owned, non-writing worker for UI-only state tests.
        job: ExportJob::start(request.clone(), |_| {})
            .expect("fixture worker")
            .into(),
        request,
        options,
        tab,
        encoded: Duration::ZERO,
        analyzing_audio: normalized,
        cancelling: false,
        continuation: None,
    }
}

fn paint<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &mut Application<N>,
    size: egui::Vec2,
    density: f32,
    time: f64,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let context = app.ui_context.clone().expect("context");
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        time: Some(time),
        events,
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .expect("viewport")
        .native_pixels_per_point = Some(density);
    let mut actions = Vec::new();
    let output = context.run_ui(input, |ui| app.draw_ui(ui, &mut actions));
    assert_eq!(output.pixels_per_point, density);
    for action in actions {
        app.handle_ui_action(action);
    }
    output
}

fn fill(output: &egui::FullOutput) -> Option<egui::Rect> {
    fill_at(output, chrome::TITLE_HEIGHT)
}

fn fill_at(output: &egui::FullOutput, bottom: f32) -> Option<egui::Rect> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Rect(rect)
            if rect.fill == chrome::FOREGROUND
                && (rect.rect.bottom() - bottom).abs() < 0.001
                && rect.rect.height() <= 1.0 =>
        {
            Some(rect.rect)
        }
        _ => None,
    })
}

fn indicator(output: &egui::FullOutput) -> Option<&egui::accesskit::Node> {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree")
        .nodes
        .iter()
        .find_map(|(_, node)| (node.label() == Some("Export progress")).then_some(node))
}

fn loading_indicator(output: &egui::FullOutput) -> Option<&egui::accesskit::Node> {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree")
        .nodes
        .iter()
        .find_map(|(_, node)| (node.label() == Some("Loading progress")).then_some(node))
}

#[test]
fn loading_segment_enters_and_leaves_without_a_full_segment_jump() {
    let (start, end) = indeterminate_span(0.001);
    assert_eq!(start, 0.0);
    assert!(end > 0.0 && end < 0.001);
    let (start, end) = indeterminate_span(0.8);
    assert!(start > 0.0 && end < 1.0);
    assert!((end - start - 0.25).abs() < 0.0001);
    let (start, end) = indeterminate_span(1.599);
    assert_eq!(end, 1.0);
    assert!(end - start < 0.001);
    assert_eq!(indeterminate_span(1.6), (0.0, 0.0));
    for tick in 0..3200 {
        let (start, end) = indeterminate_span(f64::from(tick) / 1000.0);
        assert!(0.0 <= start && start <= end && end <= 1.0);
    }
}

#[test]
fn folder_order_notice_waits_for_its_request_and_preserves_explicit_feedback() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::folder_order_notice_waits_for_its_request_and_preserves_explicit_feedback",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    context(&mut app);
    app.path = Some(root.join("fixture.png"));
    app.fullscreen = true;
    let size = egui::vec2(480.0, 300.0);
    for time in [0.0, 0.1, 0.2] {
        paint(&mut app, size, 1.0, time, vec![]);
    }
    app.folder_refresh_started = Instant::now() - Duration::from_secs(1);
    app.refresh_folder_snapshot();
    let first = app.pending_folder.as_ref().expect("request").0;
    let started = app.folder_refresh_started;
    assert_eq!(app.folder_notice_delay(started), Some(LOADING_DELAY));
    assert_eq!(
        app.folder_notice_delay(started + Duration::from_millis(199)),
        Some(Duration::from_millis(1))
    );
    assert_eq!(app.folder_notice_delay(started + LOADING_DELAY), None);
    assert!(
        app.status_notice().is_none(),
        "brief background refresh stays quiet"
    );
    let output = paint(&mut app, size, 1.0, 0.3, vec![]);
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay <= LOADING_DELAY,
        "slow refresh must wake even without a fullscreen toolbar"
    );
    assert!(output.shapes.iter().all(|shape| !matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains("Loading folder order"))));
    app.pending_folder = None;
    assert!(
        app.status_notice().is_none() && app.folder_notice_delay(started + LOADING_DELAY).is_none(),
        "fast completion has no delayed notice"
    );
    app.refresh_folder_snapshot();
    assert_ne!(app.pending_folder.as_ref().expect("new request").0, first);
    app.folder_refresh_started = Instant::now() - LOADING_DELAY;
    assert!(
        app.status_notice().is_none(),
        "refresh does not replace the path"
    );
    assert_eq!(app.folder_order_notice(), Some("Loading folder order…"));
    app.refresh_folder_snapshot();
    assert!(
        app.status_notice().is_none(),
        "replacement request cannot inherit the expired delay"
    );
    app.set_status("Folder diagnostic".into());
    assert_eq!(app.status_notice().as_deref(), Some("Folder diagnostic"));
    app.status_message = None;
    app.pending_folder = Some((999, FolderIntent::Open));
    assert_eq!(
        app.status_notice().as_deref(),
        Some("Opening folder…"),
        "explicit open still has immediate feedback"
    );
    assert!(app.folder_notice_delay(Instant::now()).is_none());
}

#[test]
fn expanded_fit_and_progress_share_the_first_visible_client_pixel() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::expanded_fit_and_progress_share_the_first_visible_client_pixel",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 1.5, 2.0] {
        let mut app = Application::new(None, |_| {}).expect("app");
        context(&mut app);
        let ctx = app.ui_context.clone().expect("context");
        let path = root.join("square.png");
        let tab = tab_transfer::tests::install(
            &mut app,
            path.clone(),
            tab_transfer::tests::decoded(false),
        );
        let texture = app.image.as_ref().expect("image").texture.id();
        app.set_expanded_media(true);
        app.image_view.zoom = ZoomMode::Fit;
        app.image_view.selection = Some(UnitRect::FULL);
        app.active_export = Some(active(
            &path,
            tab,
            MediaKind::Video,
            Some(Duration::from_secs(10)),
            false,
        ));
        app.handle_export_event(ExportEvent::Progress(Duration::from_secs(4)));
        // Restored, maximized with a native safe area, then borderless fullscreen.
        for (fullscreen, inset, top) in [(false, 0., 1.), (false, 12., 12.), (true, 0., 0.)] {
            app.fullscreen = fullscreen;
            let size = egui::vec2(960., 960. + top) / density;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
                    top: inset / density,
                    ..Default::default()
                })),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .expect("viewport")
                .native_pixels_per_point = Some(density);
            let output = ctx.run_ui(input, |ui| app.draw_ui(ui, &mut Vec::new()));
            assert_eq!(output.pixels_per_point, density);
            let image = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                        Some(mesh.calc_bounds() * density)
                    }
                    _ => None,
                })
                .expect("fitted image");
            assert_eq!(image.min.round(), egui::pos2(0., top));
            assert_eq!(image.max.round(), egui::pos2(960., 960. + top));
            let line = fill_at(&output, (top + 1.) / density).unwrap_or_else(|| {
                panic!("missing progress at density {density}, top {top}, fullscreen {fullscreen}, indicator {:?}", indicator(&output).and_then(|node| node.bounds()))
            }) * density;
            assert!((line.top() - top).abs() < 0.001 && (line.width() - 384.).abs() < 0.001);
            let bounds = indicator(&output)
                .expect("accessible progress")
                .bounds()
                .expect("bounds");
            assert!((bounds.y0 as f32 * density - top).abs() < 0.001);
        }
    }
}

#[test]
fn reference_io_uses_the_shared_delay_and_clears_on_completion() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::reference_io_uses_the_shared_delay_and_clears_on_completion",
    ) else {
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = Application::new(None, move |event| {
        let _ = tx.send(event);
    })
    .expect("app");
    context(&mut app);
    app.open_reference();
    app.reference_pixels(crate::tab_transfer::tests::decoded(false));
    let size = egui::vec2(960., 540.);
    let delay = LOADING_DELAY.as_secs_f64();
    for (index, (reading, expanded, density, short)) in [
        (false, false, 1., true),
        (false, false, 1.25, false),
        (false, true, 2., false),
        (false, true, 2., true),
        (true, false, 1., true),
        (true, false, 1.25, false),
        (true, true, 2., false),
    ]
    .into_iter()
    .enumerate()
    {
        let start = index as f64;
        app.set_expanded_media(expanded);
        if reading {
            app.close_tab_unchecked(app.tabs.reference().expect("previous board"));
            app.open_reference_path(root.join("board-0.ref"));
            assert!(app.reference.loading());
        } else {
            let path = root.join(format!("board-{index}.ref"));
            assert!(
                app.start_reference_save(towavue_runtime_windows::SaveAsTarget::New(path), None)
            );
        }
        for time in [start, start + delay * 0.9] {
            let output = paint(&mut app, size, density, time, vec![]);
            assert!(loading_indicator(&output).is_none() && fill(&output).is_none());
        }
        // Deliver the real worker completion after the simulated UI interval.
        if !short {
            let output = paint(&mut app, size, density, start + delay + 0.1, vec![]);
            let indicator = loading_indicator(&output).expect("delayed Reference operation");
            assert_eq!(
                indicator.value(),
                Some(if reading { "Loading images" } else { "Saving" })
            );
            assert!(indicator.numeric_value().is_none());
            let bottom = if expanded {
                2.0 / density
            } else {
                chrome::TITLE_HEIGHT
            };
            let line = fill_at(&output, bottom).expect("Reference activity");
            assert!((line.height() * density - 1.0).abs() < 0.001 && line.width() > 0.0);
        }
        loop {
            let event = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("document completion");
            if matches!(event, AppEvent::ReferenceDocument(..)) {
                app.handle_app_event(event);
                break;
            }
        }
        assert!(app.reference_save.is_none() && !app.reference.loading());
        assert_eq!(app.reference.len(), 1);
        let output = paint(&mut app, size, density, start + delay + 0.2, vec![]);
        assert!(loading_indicator(&output).is_none() && fill(&output).is_none());
    }
}

#[test]
fn toolbar_loading_waits_for_sustained_foreground_work_and_clears_without_flashes() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::toolbar_loading_waits_for_sustained_foreground_work_and_clears_without_flashes",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let mut app = Application::new(None, |_| {}).expect("app");
        context(&mut app);
        let path = root.join("image.png");
        let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
        app.path = Some(path.clone());
        app.media_kind = Some(MediaKind::Image);
        app.state = PlaybackState::Paused;
        let size = egui::vec2(960.0, 540.0);
        paint(&mut app, size, density, 0.0, vec![]);
        app.image_loading = true;
        for time in [0.1, 0.25] {
            let output = paint(&mut app, size, density, time, vec![]);
            assert!(fill(&output).is_none() && loading_indicator(&output).is_none());
        }
        let output = paint(&mut app, size, density, 0.35, vec![]);
        let node =
            loading_indicator(&output).expect("sustained loading belongs on the toolbar boundary");
        assert_eq!(node.value(), Some("Loading images"));
        assert!(
            node.numeric_value().is_none(),
            "unknown totals are not percentages"
        );
        let first = fill(&output).expect("white loading segment");
        assert!((first.height() * density - 1.0).abs() < 0.001);
        let next = paint(&mut app, size, density, 0.65, vec![]);
        let moving = fill(&next).expect("moving segment");
        assert!(moving.left() > first.left());
        app.fullscreen = true;
        let hidden = paint(&mut app, size, density, 0.68, vec![]);
        assert!(fill(&hidden).is_none());
        let edge = fill_at(&hidden, 1.0 / density).expect("top edge image loading");
        assert!(
            edge.left() > moving.left(),
            "hiding the toolbar preserves the animation"
        );
        app.fullscreen = false;
        app.image_loading = false;
        let output = paint(&mut app, size, density, 0.7, vec![]);
        assert!(fill(&output).is_none() && loading_indicator(&output).is_none());
        for index in 0..6 {
            app.image_loading = true;
            app.next_media_instance();
            let time = 1.0 + index as f64 * 0.1;
            let output = paint(&mut app, size, density, time, vec![]);
            assert!(
                fill(&output).is_none(),
                "brief navigation never flashes an inherited spinner"
            );
        }
        app.image_loading = false;
        app.media_kind = Some(MediaKind::Video);
        app.state = PlaybackState::Loading;
        paint(&mut app, size, density, 2.0, vec![]);
        assert_eq!(
            loading_indicator(&paint(&mut app, size, density, 2.25, vec![]))
                .expect("media loading")
                .value(),
            Some("Loading media")
        );
        app.state = PlaybackState::Paused;
        app.waveform_loading = true;
        app.timeline_open = true;
        let output = paint(&mut app, size, density, 2.3, vec![]);
        assert!(loading_indicator(&output).is_none() && fill(&output).is_none());
        assert!(
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .any(|(_, node)| node.value() == Some("Loading waveform…"))
        );
        app.timeline_open = false;
        assert!(loading_indicator(&paint(&mut app, size, density, 2.4, vec![])).is_none());
        app.thumbnail_loading = Some(5);
        assert!(
            fill(&paint(&mut app, size, density, 3.0, vec![])).is_none(),
            "background previews are excluded"
        );
        app.timeline_open = true;
        app.active_export = Some(active(&path, tab, MediaKind::Image, None, false));
        let output = paint(&mut app, size, density, 3.4, vec![]);
        assert!(
            indicator(&output).is_some() && loading_indicator(&output).is_none(),
            "export owns the shared boundary"
        );
        app.update_close = Some(updates::Close {
            purpose: updates::ClosePurpose::Update,
            token: 12,
            approved: None,
            committing: false,
        });
        paint(&mut app, size, density, 3.41, vec![]);
        let preparing = paint(&mut app, size, density, 3.65, vec![]);
        assert!(indicator(&preparing).is_some());
        assert!(loading_indicator(&preparing).is_none());
        app.update_close
            .as_mut()
            .expect("pending update")
            .committing = true;
        let committing = paint(&mut app, size, density, 3.7, vec![]);
        assert!(indicator(&committing).is_some());
        assert!(loading_indicator(&committing).is_none());
        app.fullscreen = true;
        let fullscreen = paint(&mut app, size, density, 3.72, vec![]);
        assert!(
            !fullscreen
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .any(
                    |(_, node)| node.role() == egui::accesskit::Role::ProgressIndicator
                        && node.label()
                            == Some(Text::NativeUpdateTitle.in_language(app.language()))
                )
        );
        app.fullscreen = false;
        app.update_close = None;
        assert!(indicator(&paint(&mut app, size, density, 3.75, vec![])).is_some());
        app.active_export.take();
        app.waveform_loading = false;
        assert!(fill(&paint(&mut app, size, density, 3.8, vec![])).is_none());
        app.pending_folder = Some((71, FolderIntent::Open));
        paint(&mut app, size, density, 4.0, vec![]);
        assert_eq!(
            loading_indicator(&paint(&mut app, size, density, 4.25, vec![]))
                .expect("folder loading")
                .value(),
            Some("Opening folder")
        );
        app.pending_folder = Some((72, FolderIntent::Refresh(path.clone())));
        assert!(
            fill(&paint(&mut app, size, density, 4.3, vec![])).is_none(),
            "a new request restarts the quiet delay"
        );
        for time in [4.55, 4.8, 5.0] {
            let output = paint(&mut app, size, density, time, vec![]);
            assert!(
                fill(&output).is_none() && loading_indicator(&output).is_none(),
                "background order refresh has no activity bar"
            );
        }
        app.pending_folder = None;
        app.state = PlaybackState::Faulted;
        for time in [4.4, 4.6, 4.8, 5.0] {
            let output = paint(&mut app, size, density, time, vec![]);
            assert!(
                fill(&output).is_none() && loading_indicator(&output).is_none(),
                "terminal failure removes activity"
            );
        }
        assert!(app.edits.is_empty());
    }
}

fn context<N: Fn(AppEvent) + Send + Sync + 'static>(app: &mut Application<N>) {
    let context = fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(chrome::style);
    app.ui_context = Some(context);
}

#[test]
fn export_preparation_shows_elapsed_time_and_animates_until_output_advances() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::export_preparation_shows_elapsed_time_and_animates_until_output_advances",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        for normalized in [false, true] {
            let mut app = Application::new(None, |_| {}).expect("app");
            context(&mut app);
            let path = root.join("source.mp4");
            let tab = app.tabs.open_new(path.clone(), MediaKind::Video);
            app.active_export = Some(active(
                &path,
                tab,
                MediaKind::Video,
                Some(Duration::from_secs(20)),
                normalized,
            ));
            let export = app.active_export.as_ref().expect("job");
            let started = export.progress.started;
            assert_eq!(
                status(Language::English, export, started + Duration::from_secs(65)),
                format!(
                    "{} · elapsed 1:05",
                    preparation_label(Language::English, normalized)
                )
            );
            assert_eq!(
                taskbar_progress(Some(export)),
                towavue_runtime_windows::TaskbarProgress::Indeterminate
            );
            let size = egui::vec2(480.0, 360.0);
            let mut positions = Vec::new();
            for time in [0.0, 0.1, 0.4] {
                let output = paint(&mut app, size, density, time, vec![]);
                let node = indicator(&output).expect("preparation indicator");
                assert_eq!(
                    node.value(),
                    Some(preparation_label(Language::English, normalized))
                );
                assert!(node.numeric_value().is_none());
                positions.push(fill(&output).expect("moving segment").left());
            }
            assert!(positions.windows(2).any(|pair| pair[0] != pair[1]));
            app.handle_export_event(ExportEvent::Progress(Duration::from_secs(2)));
            let output = paint(&mut app, size, density, 0.5, vec![]);
            let fraction = indicator(&output)
                .expect("encoding indicator")
                .numeric_value()
                .expect("fraction");
            assert!((fraction - if normalized { 55.0 } else { 10.0 }).abs() < 0.001);
            assert_eq!(
                status(
                    Language::English,
                    app.active_export.as_ref().expect("job"),
                    started
                ),
                "Encoded 0:02"
            );
            // A fallback encoder restarts its own output clock, not the job clock.
            app.handle_export_event(ExportEvent::Progress(Duration::ZERO));
            assert_eq!(
                status(
                    Language::English,
                    app.active_export.as_ref().expect("job"),
                    started + Duration::from_secs(70)
                ),
                "Preparing output · elapsed 1:10"
            );
            app.handle_ui_action(UiAction::CancelExport);
            assert_eq!(
                status(
                    Language::English,
                    app.active_export.as_ref().expect("job"),
                    started
                ),
                "Cancelling export…"
            );
            app.handle_export_event(ExportEvent::Finished(Err(ExportError::Cancelled)));
            assert!(app.active_export.is_none());
        }
    }
}

#[test]
fn export_progress_only_unknown_running_jobs_request_animation_repaints() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::export_progress_only_unknown_running_jobs_request_animation_repaints",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let path = root.join("source.wav");
    let tab = app.tabs.open_new(path.clone(), MediaKind::Audio);
    let context = fonts::test_context();
    let mut time = 0.0;
    for mode in 0..7 {
        let mut export = active(
            &path,
            tab,
            MediaKind::Audio,
            (mode == 1 || mode >= 4).then_some(Duration::from_secs(10)),
            false,
        );
        if mode == 1 {
            export.encoded = Duration::from_secs(1);
        }
        if mode == 4 || mode == 5 {
            export.request.operations.push(EditOperation::SetRate(4.0));
            export.progress = ExportProgress::new(
                &export.request,
                &export.options,
                Some(Duration::from_secs(10)),
            );
            export.analyzing_audio = true;
        }
        export.cancelling = mode == 3 || mode == 5;
        let mut delay = Duration::ZERO;
        for _ in 0..6 {
            let output = context.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    draw(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 32.0)),
                        (mode != 0).then_some(&mut export),
                        None,
                    );
                },
            );
            delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            time += 0.1;
        }
        if mode == 2 || mode == 4 || mode == 6 {
            assert!(
                delay <= Duration::from_millis(60),
                "running unknown amount of work"
            );
        } else {
            assert!(
                delay > Duration::from_secs(1),
                "mode {mode} should settle: {delay:?}"
            );
        }
    }
}

pub(crate) fn hardware_round_trip<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &mut Application<N>,
) {
    assert!(app.active_export.is_none());
    let source = app.path.clone().expect("hardware source");
    let tab = app.tabs.active().expect("tab").id;
    let history = app.edits.clone();
    let state = app.state;
    let generation = app.media_generation;
    app.active_export = Some(active(
        &source,
        tab,
        MediaKind::Video,
        Some(Duration::from_secs(8)),
        true,
    ));
    for (analyzing, time, expected) in [
        (true, 2, Some(12.5)),
        (false, 2, Some(62.5)),
        (false, 8, Some(99.0)),
        (false, 0, None),
    ] {
        app.handle_export_event(if analyzing {
            ExportEvent::AnalyzingAudio(Duration::from_secs(time))
        } else {
            ExportEvent::Progress(Duration::from_secs(time))
        });
        app.render_frame();
        let tree = crate::video_rotation::tests::frame(app, vec![]);
        let node = &tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Export progress"))
            .expect("hardware toolbar progress")
            .1;
        match expected {
            Some(expected) => {
                assert!((node.numeric_value().expect("fraction") - expected).abs() < 0.001)
            }
            None => assert!(node.numeric_value().is_none()),
        }
        assert!(app.playback_error.is_none(), "{:?}", app.playback_error);
    }
    app.active_export.as_mut().expect("job").progress.duration = None;
    app.render_frame();
    app.handle_ui_action(UiAction::CancelExport);
    app.render_frame();
    let tree = crate::video_rotation::tests::frame(app, vec![]);
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Export progress")
                && node.value() == Some("Cancelling export")
                && node.numeric_value().is_none())
    );
    app.active_export.take();
    app.refresh_title();
    app.render_frame();
    let tree = crate::video_rotation::tests::frame(app, vec![]);
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Export progress"))
    );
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
        "PASS hardware export progress: native app rendering, two-pass/fallback/indeterminate/cancel/clear, unchanged edits/transport and CPU transfers 0"
    );
}

#[test]
fn ordinary_rate_analysis_is_indeterminate_until_encoding() {
    let mut request = request(Path::new("source.wav"), MediaKind::Audio);
    for kind in [MediaKind::Audio, MediaKind::Video] {
        request.kind = kind;
        for normalized in [false, true] {
            let mut options = ExportOptions::default();
            options.audio.normalization = if normalized {
                towavue_runtime_windows::AudioNormalization::Peak
            } else {
                towavue_runtime_windows::AudioNormalization::Off
            };
            for rate in [0.25, 4.0] {
                request.operations = vec![EditOperation::SetRate(rate)];
                let progress =
                    ExportProgress::new(&request, &options, Some(Duration::from_secs(20)));
                for seconds in [0, 1, 20] {
                    assert_eq!(progress.fraction(Duration::from_secs(seconds), true), None);
                }
                let halfway = progress.duration.expect("duration") / 2;
                assert_eq!(
                    progress.fraction(halfway, false),
                    Some(if normalized { 0.75 } else { 0.5 })
                );
            }
        }
    }
}

#[test]
fn export_progress_uses_snapshot_trim_timeline_rate_and_two_pass_estimates() {
    let mut request = request(Path::new("source.wav"), MediaKind::Audio);
    let time = |seconds| media_time(Duration::from_secs(seconds));
    let range = |start, end| TimeRange::new(time(start), time(end)).expect("range");
    request.operations = vec![
        EditOperation::SetTrimStart(time(2)),
        EditOperation::SetTrimEnd(time(18)),
        EditOperation::Timeline(TimelineEdit::Delete(range(3, 7))),
        EditOperation::Timeline(TimelineEdit::Stretch(range(0, 4), time(8))),
        EditOperation::SetRate(2.0),
    ];
    for normalized in [false, true] {
        let mut options = ExportOptions::default();
        options.audio.normalization = if normalized {
            towavue_runtime_windows::AudioNormalization::Peak
        } else {
            towavue_runtime_windows::AudioNormalization::Off
        };
        options.output = ExportOutput::AudioOnly;
        let progress = ExportProgress::new(&request, &options, Some(Duration::from_secs(20)));
        assert_eq!(progress.duration, Some(Duration::from_secs(8)));
        assert_eq!(
            progress.fraction(Duration::from_secs(2), true),
            Some(if normalized { 0.125 } else { 0.25 })
        );
        assert_eq!(
            progress.fraction(Duration::from_secs(2), false),
            Some(if normalized { 0.625 } else { 0.25 })
        );
        assert_eq!(
            progress.fraction(Duration::from_secs(80), false),
            Some(0.99)
        );
        assert_eq!(progress.fraction(Duration::ZERO, normalized), None);
        assert!(
            ExportProgress::new(&request, &options, None)
                .duration
                .is_none()
        );
    }
    for kind in [MediaKind::Image, MediaKind::Audio, MediaKind::Video] {
        request.kind = kind;
        assert!(
            ExportProgress::new(&request, &ExportOptions::default(), Some(Duration::ZERO))
                .duration
                .is_none()
        );
        request.operations.clear();
        let progress = ExportProgress::new(
            &request,
            &ExportOptions::default(),
            Some(Duration::from_secs(20)),
        );
        assert_eq!(progress.duration.is_none(), kind == MediaKind::Image);
    }
}

#[test]
fn export_progress_toolbar_geometry_uia_hover_and_lightweight_loading() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::export_progress_toolbar_geometry_uia_hover_and_lightweight_loading",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        for width in [240.0, 480.0, 960.0] {
            let mut app = Application::new(None, |_| {}).expect("app");
            context(&mut app);
            let path = root.join("source.png");
            let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
            app.path = Some(path.clone());
            app.media_kind = Some(MediaKind::Image);
            app.image_loading = true;
            let size = egui::vec2(width, 400.0);
            for i in 0..3 {
                paint(&mut app, size, density, i as f64, vec![]);
            }
            let idle = paint(&mut app, size, density, 3.0, vec![]);
            assert!(
                fill(&idle).is_some()
                    && loading_indicator(&idle).is_some()
                    && indicator(&idle).is_none(),
                "sustained image loading is distinct from export progress"
            );
            app.image_loading = false;
            app.active_export = Some(active(
                &path,
                tab,
                MediaKind::Video,
                Some(Duration::from_secs(10)),
                false,
            ));
            app.handle_export_event(ExportEvent::Progress(Duration::from_secs(4)));
            let before = app.edits.clone();
            for (i, events) in [
                vec![],
                vec![egui::Event::PointerMoved(egui::pos2(width * 0.4, 31.75))],
                vec![egui::Event::PointerButton {
                    pos: egui::pos2(width * 0.4, 31.75),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                vec![egui::Event::PointerButton {
                    pos: egui::pos2(width * 0.4, 31.75),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            ]
            .into_iter()
            .enumerate()
            {
                let output = paint(&mut app, size, density, 4.0 + i as f64, events);
                let rect = fill(&output).expect("toolbar fill");
                assert!((rect.height() * density - 1.0).abs() < 0.001);
                assert!((rect.width() - width * 0.4).abs() < 0.001);
                assert_eq!(rect.left(), 0.0);
                let node = indicator(&output).expect("accessible progress");
                assert_eq!(node.role(), egui::accesskit::Role::ProgressIndicator);
                assert!((node.numeric_value().expect("fraction") - 40.0).abs() < 0.001);
                assert!(!node.supports_action(egui::accesskit::Action::Focus));
                assert!(!node.supports_action(egui::accesskit::Action::SetValue));
            }
            let status = paint(&mut app, size, density, 7.5, vec![]);
            let cancel = status
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some("Cancel export"))
                .expect("Cancel button")
                .1
                .bounds()
                .expect("bounds");
            assert!(
                (cancel.y1 - cancel.y0 - f64::from(chrome::STATUS_BUTTON_SIZE)).abs()
                    <= 1.0 / f64::from(density)
            );
            assert!(
                ((cancel.y0 + cancel.y1) * 0.5 - 385.0).abs() <= 0.51 / f64::from(density),
                "{cancel:?}"
            );
            assert!(status.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "Cancel")));
            let area = app
                .ui_context
                .as_ref()
                .expect("context")
                .memory(|memory| memory.area_rect("export-status"))
                .expect("export status area");
            let message = status
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().starts_with("Exporting") => {
                        Some(text)
                    }
                    _ => None,
                })
                .expect("export message");
            let tolerance = 1.0 / density;
            assert!((cancel.x0 as f32 - area.left() - chrome::TAB_PADDING).abs() <= tolerance);
            assert!((message.pos.x - cancel.x1 as f32 - 5.0).abs() <= tolerance);
            assert!(
                message.pos.x + message.galley.size().x
                    <= area.right() - chrome::TAB_PADDING + tolerance
            );
            assert_eq!(app.edits, before);
            assert_eq!(app.tabs.active().expect("tab").id, tab);
            assert_eq!(
                app.active_export.as_ref().expect("job").encoded,
                Duration::from_secs(4)
            );
            app.fullscreen = true;
            // The previous gesture ended on the toolbar. Fullscreen now
            // exposes the same progress while the pointer stays at that edge.
            paint(&mut app, size, density, 7.6, vec![]);
            let hovered = paint(&mut app, size, density, 7.9, vec![]);
            assert!(fill(&hovered).is_some() && indicator(&hovered).is_some());
            let full = paint(
                &mut app,
                size,
                density,
                8.0,
                vec![egui::Event::PointerMoved(egui::pos2(width * 0.4, 200.))],
            );
            assert!(fill(&full).is_none());
            assert_eq!(
                indicator(&full).expect("top edge progress").numeric_value(),
                indicator(&hovered)
                    .expect("toolbar progress")
                    .numeric_value()
            );
            let line = fill_at(&full, 1.0 / density).expect("top edge export progress");
            assert!(line.top().abs() < 0.001);
            assert!((line.width() - width * 0.4).abs() < 0.001);
            assert!(
                full.platform_output
                    .accesskit_update
                    .expect("tree")
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some("Cancel export"))
            );
            app.fullscreen = false;
            let restored = paint(&mut app, size, density, 9.0, vec![]);
            assert!(fill(&restored).is_some() && indicator(&restored).is_some());
        }
    }
}

#[test]
fn export_progress_unknown_length_freezes_on_cancel_and_all_terminal_events_clear() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::export_progress_unknown_length_freezes_on_cancel_and_all_terminal_events_clear",
    ) else {
        return;
    };
    for terminal in 0..3 {
        let mut app = Application::new(None, |_| {}).expect("app");
        context(&mut app);
        let path = root.join("source.jpg");
        let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
        app.path = Some(path.clone());
        app.media_kind = Some(MediaKind::Image);
        app.active_export = Some(active(&path, tab, MediaKind::Image, None, false));
        let size = egui::vec2(640.0, 480.0);
        let first = paint(&mut app, size, 1.25, 1.0, vec![]);
        let first = fill(&first).expect("indeterminate");
        let moved = paint(&mut app, size, 1.25, 1.8, vec![]);
        assert_ne!(fill(&moved).expect("moving"), first);
        assert!(
            indicator(&moved)
                .expect("unknown progress")
                .numeric_value()
                .is_none()
        );
        app.handle_ui_action(UiAction::CancelExport);
        let frozen = paint(&mut app, size, 1.25, 2.0, vec![]);
        assert_eq!(
            indicator(&frozen).expect("cancelling").value(),
            Some("Cancelling export")
        );
        app.handle_export_event(ExportEvent::Progress(Duration::from_secs(10)));
        app.handle_export_event(ExportEvent::AnalyzingAudio(Duration::from_secs(20)));
        assert_eq!(
            app.active_export.as_ref().expect("cancelled").encoded,
            Duration::ZERO
        );
        let later = paint(&mut app, size, 1.25, 8.0, vec![]);
        assert_eq!(fill(&later), fill(&frozen));
        app.handle_export_event(ExportEvent::Finished(match terminal {
            0 => Ok(towavue_runtime_windows::ExportOutcome {
                used_hardware_encoder: false,
            }),
            1 => Err(ExportError::Cancelled),
            _ => Err(ExportError::Failed("fixture failure".into())),
        }));
        let finished = paint(&mut app, size, 1.25, 9.0, vec![]);
        assert!(fill(&finished).is_none() && indicator(&finished).is_none());
        assert!(app.active_export.is_none());
        assert_eq!(app.export_error.is_some(), terminal == 2);
        assert_eq!(app.export_notice.is_some(), terminal == 0);
        if terminal == 0 {
            let shown = app.status_message.as_ref().expect("success notice").1;
            assert_eq!(app.export_notice_target(shown), Some(path.as_path()));
        }
        app.handle_export_event(ExportEvent::Progress(Duration::from_secs(30)));
        assert!(
            app.active_export.is_none(),
            "late progress cannot recreate the bar"
        );
    }
}

#[test]
fn export_progress_real_normalized_save_tracks_job_after_tab_switch_and_finishes_cleanly() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::export_progress_real_normalized_save_tracks_job_after_tab_switch_and_finishes_cleanly",
    ) else {
        return;
    };
    let source = root.join("source.mkv");
    crate::audio_export_tests::fixture(&source);
    for output in [ExportOutput::Media, ExportOutput::AudioOnly] {
        normalized_save(&root, &source, output);
    }
}

fn normalized_save(root: &Path, source: &Path, output: ExportOutput) {
    let original = std::fs::read(source).expect("source bytes");
    let (send, events) = std::sync::mpsc::channel();
    let mut app = Application::new(None, move |event| {
        let _ = send.send(event);
    })
    .expect("app");
    context(&mut app);
    let tab = app.tabs.open_new(source.into(), MediaKind::Video);
    app.path = Some(source.into());
    app.displayed_tab = Some(tab);
    app.state = PlaybackState::Paused;
    crate::source_save::tests::loaded(&mut app, tab, source);
    app.media_kind = Some(MediaKind::Video);
    app.media_duration = Some(Duration::from_secs(1));
    app.audio_export_settings.insert(
        tab,
        AudioExportOptions {
            normalization: towavue_runtime_windows::AudioNormalization::Peak,
            ..Default::default()
        },
    );
    app.edits
        .entry(tab)
        .or_default()
        .push(EditOperation::SetRate(2.0), MediaKind::Video);
    let target = root.join(if output == ExportOutput::Media {
        "saved.avi"
    } else {
        "saved.wav"
    });
    if output == ExportOutput::Media {
        assert!(app.start_test_save_as(target.clone(), None));
    } else {
        assert!(app.start_export(
            tab,
            source.into(),
            MediaKind::Video,
            target.clone(),
            None,
            output
        ));
    }
    assert_eq!(
        app.active_export.as_ref().expect("job").progress.duration,
        Some(Duration::from_millis(500))
    );
    assert!(app.active_export.as_ref().expect("job").analyzing_audio);
    let other = app.tabs.open_new(root.join("other.jpg"), MediaKind::Image);
    app.path = Some(root.join("other.jpg"));
    app.displayed_tab = Some(other);
    app.media_kind = Some(MediaKind::Image);
    app.media_duration = Some(Duration::from_secs(300));
    let size = egui::vec2(640.0, 480.0);
    let mut analyzed = false;
    let mut encoded = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut time = 0.0;
    while app.active_export.is_some() {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("worker event");
        {
            analyzed |= matches!(
                &event,
                AppEvent::Export(ExportEvent::AnalyzingAudio(_))
                    | AppEvent::SaveAs(_, towavue_runtime_windows::SaveAsEvent::AnalyzingAudio(_))
            );
            encoded |= matches!(
                &event,
                AppEvent::Export(ExportEvent::Progress(_))
                    | AppEvent::SaveAs(_, towavue_runtime_windows::SaveAsEvent::Progress(_))
            );
            app.handle_app_event(event);
            crate::source_save::tests::publish_ready(&mut app);
            time += 0.1;
            let output = paint(&mut app, size, 1.0, time, vec![]);
            if let Some(export) = &app.active_export {
                assert_eq!(export.tab, tab);
                assert_eq!(export.progress.duration, Some(Duration::from_millis(500)));
                let value = indicator(&output).expect("job progress").numeric_value();
                if export.analyzing_audio || export.encoded.is_zero() {
                    assert!(
                        value.is_none(),
                        "preparation/count/normalize are indeterminate"
                    );
                } else {
                    assert!(value.expect("encoding estimate") < 100.0);
                }
            } else {
                assert!(indicator(&output).is_none() && fill(&output).is_none());
            }
        }
    }
    assert!(analyzed && encoded);
    assert!(app.export_error.is_none(), "{:?}", app.export_error);
    assert_eq!(
        app.edits[&tab].is_dirty(),
        output == ExportOutput::AudioOnly,
        "only ordinary media save marks the original history saved"
    );
    assert_eq!(app.tabs.active().expect("other tab").id, other);
    assert!(target.is_file());
    let shown = app.status_message.as_ref().expect("success notice").1;
    assert_eq!(app.export_notice_target(shown), Some(target.as_path()));
    assert_eq!(std::fs::read(source).expect("source unchanged"), original);
}

#[test]
fn loudness_progress_stays_indeterminate_through_encoding_verification_and_retries() {
    let request = ExportRequest {
        source: "source.wav".into(),
        target: "target.wav".into(),
        kind: MediaKind::Audio,
        operations: vec![],
        hardware_encode: false,
        video_track: None,
    };
    let mut options = ExportOptions::default();
    options.audio.normalization =
        towavue_runtime_windows::AudioNormalization::Loudness(Default::default());
    let progress = ExportProgress::new(&request, &options, Some(Duration::from_secs(10)));
    for analyzing in [true, false, true, false, true] {
        for second in [0, 1, 5, 10] {
            assert_eq!(
                progress.fraction(Duration::from_secs(second), analyzing),
                None
            );
        }
    }
}

#[test]
fn folder_order_refresh_appends_muted_path_text_without_a_progress_bar() {
    let Some(root) = crate::tests::isolated_test_root(
        "export_progress::tests::folder_order_refresh_appends_muted_path_text_without_a_progress_bar",
    ) else {
        return;
    };
    for language in [Language::English, Language::Japanese] {
        for density in [1.0, 1.25, 2.0] {
            let mut app = Application::new(None, |_| {}).expect("app");
            context(&mut app);
            if language == Language::Japanese {
                crate::localization::test_ui::configure_japanese(
                    app.ui_context.as_ref().expect("context"),
                    1.0,
                );
            }
            let path = root.join("photo.png");
            app.tabs.open_new(path.clone(), MediaKind::Image);
            app.path = Some(path.clone());
            app.media_kind = Some(MediaKind::Image);
            let size = egui::vec2(960.0, 540.0);
            app.pending_folder = Some((7, FolderIntent::Refresh(path.clone())));
            app.folder_refresh_started = Instant::now() - Duration::from_secs(1);
            let notice = Text::LoadingFolderOrderNotice.in_language(language);
            for (frame, waiting) in [true, true, false, true].into_iter().enumerate() {
                app.pending_folder =
                    waiting.then(|| (7 + frame as u64, FolderIntent::Refresh(path.clone())));
                let output = paint(&mut app, size, density, frame as f64, vec![]);
                assert!(fill(&output).is_none() && loading_indicator(&output).is_none());
                let label = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.pos.y >= size.y - chrome::STATUS_HEIGHT
                                && text.galley.text().contains("photo.png") =>
                        {
                            Some(text)
                        }
                        _ => None,
                    })
                    .expect("retained path label");
                assert_eq!(label.galley.text().contains(notice), waiting);
                if waiting {
                    assert!(label.galley.text().ends_with(notice));
                }
                assert!(
                    label
                        .galley
                        .job
                        .sections
                        .iter()
                        .all(|section| section.format.color == chrome::MUTED
                            || section.format.color == egui::Color32::PLACEHOLDER)
                );
            }
            app.set_status("Explicit diagnostic".into());
            let output = paint(&mut app, size, density, 4.0, vec![]);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text()=="Explicit diagnostic" && text.galley.job.sections.iter().all(|section| section.format.color == chrome::FOREGROUND))));
            assert!(output.shapes.iter().all(|shape| !matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text().contains(notice))));
        }
    }
}
