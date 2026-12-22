use super::*;
use towavue_runtime_windows::{decode_image, export_media};

fn fixture(path: &Path, video: bool) {
    let ffmpeg =
        PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("FFmpeg")).join("bin/ffmpeg.exe");
    let mut command = crate::tests::hidden_command(ffmpeg);
    command.args([
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=120x80:rate=5:duration=1",
    ]);
    if video {
        command.args(["-vf", "setsar=3/2", "-c:v", "ffv1"]);
    } else {
        command.args(["-frames:v", "1"]);
    }
    assert!(command.arg(path).status().expect("owned fixture").success());
}

const PRESETS: &[(CommandId, (u32, u32))] = &[
    (CommandId::SelectAspectSquare, (1, 1)),
    (CommandId::SelectAspectFourThree, (4, 3)),
    (CommandId::SelectAspectThreeFour, (3, 4)),
    (CommandId::SelectAspectThreeTwo, (3, 2)),
    (CommandId::SelectAspectTwoThree, (2, 3)),
    (CommandId::SelectAspectSixteenNine, (16, 9)),
    (CommandId::SelectAspectNineSixteen, (9, 16)),
];

fn verify_video_selection_zoom<N: Fn(AppEvent) + Send + Sync + 'static>(app: &mut Application<N>) {
    let verify_status = |app: &mut Application<_>, expected: &str| {
        assert_eq!(app.visual_selection_status().as_deref(), Some(expected));
        let notice = app.status_message.take();
        // This fixture discards worker notifications; model the ready status bar
        // without letting its unrelated pending-order/waveform notices mask the path.
        let pending_folder = app.pending_folder.take();
        let waveform_loading = std::mem::replace(&mut app.waveform_loading, false);
        let status_context = fonts::test_context();
        status_context
            .set_pixels_per_point(app.ui_context.as_ref().expect("UI").pixels_per_point());
        status_context.enable_accesskit();
        let output = status_context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 300.0),
                )),
                ..Default::default()
            },
            |ui| {
                app.draw_status_bar(ui, &mut Vec::new(), &mut Vec::new());
            },
        );
        let tree = output
            .platform_output
            .accesskit_update
            .expect("status tree");
        assert!(
            tree.nodes.iter().any(|(_, node)| node
                .label()
                .or_else(|| node.value())
                .is_some_and(|text| text == expected)
                && node.role() == egui::accesskit::Role::Button),
            "standalone selection button: {expected}"
        );
        let galley = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().contains(expected) => {
                    Some(&text.galley)
                }
                _ => None,
            })
            .expect("selection label");
        let highlighted: String = galley
            .job
            .sections
            .iter()
            .filter(|section| section.format.color == chrome::FOREGROUND)
            .map(|section| &galley.text()[section.byte_range.start.0..section.byte_range.end.0])
            .collect();
        assert_eq!(
            highlighted,
            if app.view_drag.is_some() {
                expected
            } else {
                ""
            }
        );
        app.status_message = notice;
        app.pending_folder = pending_folder;
        app.waveform_loading = waveform_loading;
    };
    let context = app.ui_context.as_ref().expect("UI").clone();
    context.global_style_mut(chrome::style);
    let saved_view = app.image_view;
    let saved_timeline = app.timeline_open;
    let saved_time = app.time_selection;
    app.timeline_open = true;
    app.time_selection =
        towavue_core::TimeRange::new(MediaTime::ZERO, MediaTime::from_nanoseconds(500_000_000));
    let history = app.edits.clone();
    let position = app.current_position();
    let state = app.state;
    let generation = app.generation;
    let session_generation = app.session.as_ref().expect("session").generation();
    let frame_time = app.session.as_ref().expect("session").current_video_time();
    let time_selection = app.time_selection;
    let geometry = app
        .session
        .as_ref()
        .expect("session")
        .video_geometry()
        .expect("geometry");
    let transform = app.visual_transform((geometry.0, geometry.1));
    let pixels = egui::vec2(
        transform.size.0 * transform.pixel_aspect(geometry.2),
        transform.size.1,
    );
    let viewport = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(600.0, 360.0));
    let frame = |app: &mut Application<_>, events| {
        context.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                events,
                ..Default::default()
            },
            |ui| app.draw_video_edit_overlay(ui, &mut Vec::new(), &mut Vec::new()),
        )
    };
    for density in [1.0, 1.25, 2.0] {
        context.set_pixels_per_point(density);
        for mode in 0..3 {
            app.image_view.fit();
            let selected = UnitRect {
                min: UnitPoint { x: 0.2, y: 0.2 },
                max: UnitPoint { x: 0.6, y: 0.6 },
            };
            app.image_view.selection = Some(selected);
            for _ in 0..3 {
                frame(app, vec![]);
            }
            let before = app.video_rect.expect("fit rect");
            let pointer = selection_rect(before, selected).center();
            frame(app, vec![egui::Event::PointerMoved(pointer)]);
            assert_eq!(
                frame(app, vec![]).platform_output.cursor_icon,
                egui::CursorIcon::ZoomIn
            );
            let button = |pressed| egui::Event::PointerButton {
                pos: pointer,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            if mode == 2 {
                app.process_shortcut("Ctrl+Shift+Y".parse().expect("zoom selection"));
                frame(app, vec![]);
            } else if mode == 1 {
                assert_eq!(
                    frame(app, vec![button(true)]).platform_output.cursor_icon,
                    egui::CursorIcon::ZoomIn
                );
                assert!(matches!(app.image_view.zoom, ZoomMode::Custom(_)));
                assert!(app.image_view.selection.is_none());
                let pressed_rect = app.video_rect;
                let pressed_uv = app.video_uv;
                frame(app, vec![button(false)]);
                assert_eq!(app.video_rect, pressed_rect);
                assert_eq!(app.video_uv, pressed_uv);
            } else {
                frame(app, vec![button(true), button(false)]);
            }
            let scale = (viewport.size() / (pixels * 0.4)).min_elem();
            let displayed = pixels * scale;
            let limit = (displayed - viewport.size()).max(egui::Vec2::ZERO) * 0.5;
            let pan = (pixels * 0.1 * scale).clamp(-limit, limit);
            assert!(
                matches!(app.image_view.zoom, ZoomMode::Custom(value) if (value - scale * density).abs() < 0.001)
            );
            assert!(
                (egui::vec2(app.image_view.pan.0, app.image_view.pan.1) - pan).length() < 0.001
            );
            let full = egui::Rect::from_center_size(viewport.center() + pan, displayed);
            let (expected_rect, expected_uv) =
                crate::video_view::clipped(viewport, full, transform.uv)
                    .expect("visible selection");
            let actual = app.video_rect.expect("same-frame zoomed rect");
            assert!(
                (actual.min - expected_rect.min).length() < 0.001
                    && (actual.max - expected_rect.max).length() < 0.001
            );
            for (actual, expected) in app.video_uv.iter().zip(expected_uv) {
                assert!(
                    (actual.x - expected.x).abs() < 0.0001
                        && (actual.y - expected.y).abs() < 0.0001
                );
            }
            assert!(app.image_view.selection.is_none());
            assert_eq!(app.edits, history);
            assert_eq!(
                (
                    app.state,
                    app.generation,
                    app.current_position(),
                    app.time_selection
                ),
                (state, generation, position, time_selection)
            );
            assert_eq!(
                app.session.as_ref().expect("session").generation(),
                session_generation
            );
            assert_eq!(
                app.session.as_ref().expect("session").current_video_time(),
                frame_time
            );
            let zoomed = app.image_view;
            app.dispatch(CommandId::ZoomSelection);
            assert_eq!(app.image_view, zoomed, "no selection is a no-op");
            frame(app, vec![]);
            assert_eq!(app.video_rect, Some(actual));
        }
        // Exercise right-drag through the real overlay after the same native edits.
        let size = (transform.size.0 as u32, transform.size.1 as u32);
        let crop = PixelCrop {
            x: 4,
            y: 6,
            width: 20,
            height: 18,
        };
        app.image_view.fit();
        app.image_view.selection = Some(crop.unit_rect(size));
        for _ in 0..3 {
            frame(app, vec![]);
        }
        let full = app.video_rect.expect("fit rect");
        let uv = app.video_uv;
        let start = selection_rect(full, crop.unit_rect(size)).center();
        let end = start + egui::vec2(6.0 / size.0 as f32, -4.0 / size.1 as f32) * full.size();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Secondary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(app, vec![egui::Event::PointerMoved(start)]);
        assert_eq!(
            frame(app, vec![button(start, true)])
                .platform_output
                .cursor_icon,
            egui::CursorIcon::Grabbing
        );
        verify_status(app, "Selection(XY:4,6 · 20×18px)");
        frame(
            app,
            vec![egui::Event::PointerMoved(end), button(end, false)],
        );
        assert_eq!(
            app.image_view.selection,
            Some(
                PixelCrop {
                    x: 10,
                    y: 2,
                    ..crop
                }
                .unit_rect(size)
            )
        );
        assert_eq!(app.image_view.pan, (0.0, 0.0));
        assert_eq!(app.image_view.zoom, ZoomMode::Fit);
        assert!(app.view_drag.is_none());
        verify_status(app, "Selection(XY:10,2 · 20×18px)");
        app.dispatch(CommandId::ContractSelection);
        verify_status(app, "Selection(XY:11,3 · 18×16px)");
        app.dispatch(CommandId::ExpandSelection);
        verify_status(app, "Selection(XY:10,2 · 20×18px)");
        app.timeline_open = false;
        assert!(
            app.visual_selection_status().is_none(),
            "hidden visual selection has no status"
        );
        app.timeline_open = true;
        assert_eq!(app.video_rect, Some(full));
        assert_eq!(app.video_uv, uv);
        assert_eq!(app.edits, history);
        assert_eq!(
            (
                app.state,
                app.generation,
                app.current_position(),
                app.time_selection
            ),
            (state, generation, position, time_selection)
        );
        assert_eq!(
            app.session.as_ref().expect("session").generation(),
            session_generation
        );
        assert_eq!(
            app.session.as_ref().expect("session").current_video_time(),
            frame_time
        );
    }
    app.image_view = saved_view;
    app.timeline_open = saved_timeline;
    app.time_selection = saved_time;
}

#[test]
fn video_aspect_presets_follow_pixel_aspect_rotation_and_visual_context_without_editing_time() {
    let Some(root) = crate::tests::isolated_test_root(
        "selection_aspect::tests::video_aspect_presets_follow_pixel_aspect_rotation_and_visual_context_without_editing_time",
    ) else {
        return;
    };
    let source = root.join("source.mkv");
    fixture(&source, true);
    struct Trial {
        source: PathBuf,
    }
    use winit::application::ApplicationHandler;
    use winit::event_loop::{ActiveEventLoop, EventLoop};
    use winit::window::{Window, WindowId};
    impl ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let window = Arc::new(
                event_loop
                    .create_window(Window::default_attributes().with_visible(false))
                    .expect("hidden window"),
            );
            let renderer = match FrameRenderer::new(&window) {
                Ok(renderer) => renderer,
                Err(error) => {
                    eprintln!("SKIP aspect video: D3D11 unavailable: {error}");
                    event_loop.exit();
                    return;
                }
            };
            let mut app = Application::new(None, |_| {}).expect("app");
            app.window = Some(window);
            app.renderer = Some(renderer);
            app.ui_context = Some(fonts::test_context());
            app.shortcuts = shortcuts::defaults();
            let tab = app.tabs.open_new(self.source.clone(), MediaKind::Video);
            app.load_path(self.source.clone(), MediaKind::Video);
            app.media_duration = Some(Duration::from_secs(1));
            let deadline = Instant::now() + Duration::from_secs(10);
            while app
                .session
                .as_ref()
                .and_then(PlaybackSession::video_geometry)
                .is_none()
            {
                app.load_next_frame();
                app.advance_media();
                assert!(
                    Instant::now() < deadline,
                    "video geometry: {:?}",
                    app.status_message
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            if app.state == PlaybackState::Playing {
                app.toggle_pause();
            }
            let geometry = app
                .session
                .as_ref()
                .expect("session")
                .video_geometry()
                .expect("geometry");
            assert_eq!(geometry, (120, 80, 1.5));
            verify_video_selection_zoom(&mut app);
            app.timeline_open = false;
            app.dispatch(CommandId::SelectAspectSquare);
            assert!(
                app.image_view.selection.is_none(),
                "viewing has no selection preset"
            );
            app.timeline_open = true;
            app.time_selection = towavue_core::TimeRange::new(
                MediaTime::ZERO,
                MediaTime::from_nanoseconds(500_000_000),
            );
            let time_history = app.edits.clone();
            let position = app.current_position();
            app.process_shortcut("Ctrl+K".parse().expect("prefix"));
            app.process_shortcut("1".parse().expect("square"));
            assert!(app.time_selection.is_none());
            assert_eq!(app.edits, time_history);
            assert_eq!(app.current_position(), position);
            assert_eq!(app.state, PlaybackState::Paused);
            assert_eq!(
                PixelCrop::from_selection(
                    app.image_view.selection.expect("selection"),
                    (120, 80),
                    MediaKind::Video
                ),
                Some(PixelCrop {
                    x: 34,
                    y: 0,
                    width: 52,
                    height: 80
                })
            );
            app.dispatch(CommandId::RotateClockwise);
            verify_video_selection_zoom(&mut app);
            let history = app.edits[&tab].clone();
            for (command, aspect) in PRESETS {
                app.dispatch(*command);
                let expected =
                    PixelCrop::centered_aspect((80, 120), MediaKind::Video, *aspect, 1.0 / 1.5)
                        .expect("aspect");
                assert_eq!(
                    app.image_view.selection,
                    Some(expected.unit_rect((80, 120)))
                );
                assert_eq!(app.edits[&tab], history);
            }
            app.dispatch(CommandId::SelectAspectSquare);
            let selected = PixelCrop::from_selection(
                app.image_view.selection.expect("selection"),
                (80, 120),
                MediaKind::Video,
            )
            .expect("pixels");
            assert_eq!(
                selected,
                PixelCrop {
                    x: 0,
                    y: 34,
                    width: 80,
                    height: 52
                }
            );
            app.process_shortcut("Ctrl+Y".parse().expect("crop"));
            assert_eq!(
                app.edits[&tab].operations().last(),
                Some(&EditOperation::Crop(selected))
            );
            app.dispatch(CommandId::Undo);
            assert_eq!(app.edits[&tab].operations(), history.operations());
            app.dispatch(CommandId::Redo);
            assert_eq!(app.visual_transform((120, 80)).size, (80.0, 52.0));
            verify_video_selection_zoom(&mut app);
            eprintln!(
                "PASS aspect video: actual SAR, rotated presets, context, time-selection isolation, crop and Undo/Redo"
            );
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: winit::event::WindowEvent) {
        }
    }
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let mut builder = EventLoop::builder();
    builder.with_any_thread(true);
    builder
        .build()
        .expect("event loop")
        .run_app(&mut Trial { source })
        .expect("video trial");
}

#[test]
fn image_aspect_presets_use_edited_geometry_preserve_history_and_export_selected_pixels() {
    let Some(root) = crate::tests::isolated_test_root(
        "selection_aspect::tests::image_aspect_presets_use_edited_geometry_preserve_history_and_export_selected_pixels",
    ) else {
        return;
    };
    let source = root.join("source.png");
    fixture(&source, false);
    let source_bytes = std::fs::read(&source).expect("source");
    let decoded = Arc::new(decode_image(&source).expect("decode"));
    let mut app = Application::new(None, |_| {}).expect("app");
    let context = fonts::test_context();
    app.ui_context = Some(context.clone());
    app.shortcuts = shortcuts::defaults();
    let tab = app.tabs.open_new(source.clone(), MediaKind::Image);
    app.path = Some(source.clone());
    app.media_kind = Some(MediaKind::Image);
    app.image = Some(
        ImagePresentation::from_decoded(&context, &source, Arc::clone(&decoded)).expect("image"),
    );
    app.image_view.zoom = ZoomMode::Custom(2.0);
    app.image_view.pan = (12.0, -9.0);
    for rotation in [false, true] {
        if rotation {
            app.dispatch(CommandId::RotateClockwise);
        }
        app.image_view.zoom = ZoomMode::Custom(2.0);
        app.image_view.pan = (12.0, -9.0);
        let size = if rotation { (80, 120) } else { (120, 80) };
        let history = app.edits.clone();
        for (index, (id, ratio)) in PRESETS.iter().enumerate() {
            app.process_shortcut("Ctrl+K".parse().expect("prefix"));
            app.process_shortcut((index + 1).to_string().parse().expect("preset"));
            let expected =
                PixelCrop::centered_aspect(size, MediaKind::Image, *ratio, 1.0).expect("bounds");
            assert_eq!(
                app.image_view.selection,
                Some(expected.unit_rect(size)),
                "{id:?}"
            );
            assert_eq!(app.edits, history);
            assert_eq!(app.image_view.zoom, ZoomMode::Custom(2.0));
            assert_eq!(app.image_view.pan, (12.0, -9.0));
            let _ = context.run_ui(egui::RawInput::default(), |ui| {
                app.selection_controls(
                    ui,
                    egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(size.0 as f32, size.1 as f32),
                    ),
                    size,
                )
            });
            assert!(selection::has_focus(&context));
        }
    }
    app.dispatch(CommandId::SelectAspectSquare);
    let before = app.image_view.selection;
    let history = app.edits.clone();
    let image = app.image.take();
    app.dispatch(CommandId::SelectAspectSixteenNine);
    assert_eq!(
        app.image_view.selection, before,
        "loading does not replace selection"
    );
    app.image = image;
    for blocked in 0..4 {
        app.reading_mode = blocked == 0;
        app.image_edit_pending = blocked == 1;
        app.pending_guard = (blocked == 2).then_some(GuardedAction::Exit);
        app.image_error = (blocked == 3).then(|| "fixture error".into());
        app.dispatch(CommandId::SelectAspectSixteenNine);
        assert_eq!(app.image_view.selection, before);
        assert_eq!(app.edits, history);
        app.reading_mode = false;
        app.image_edit_pending = false;
        app.pending_guard = None;
        app.image_error = None;
    }
    app.dispatch(CommandId::ContractSelection);
    assert_eq!(
        app.selection_bounds().expect("contracted").0,
        PixelCrop {
            x: 1,
            y: 21,
            width: 78,
            height: 78,
        }
    );
    app.dispatch(CommandId::ExpandSelection);
    assert_eq!(app.image_view.selection, before);
    app.dispatch(CommandId::ExpandSelection);
    assert_eq!(
        app.selection_bounds().expect("clamped").0,
        PixelCrop {
            x: 0,
            y: 19,
            width: 80,
            height: 82,
        }
    );
    app.image_view.selection = before;
    assert_eq!(app.edits, history);
    let copied = app.image_copy_request().expect("copy snapshot");
    assert_eq!(copied.size, (80, 80));
    app.dispatch(CommandId::ApplyCrop);
    assert_eq!(
        app.edits[&tab].operations().last(),
        Some(&EditOperation::Crop(PixelCrop {
            x: 0,
            y: 20,
            width: 80,
            height: 80
        }))
    );
    let target = root.join("crop.png");
    export_media(&ExportRequest {
        source: source.clone(),
        target: target.clone(),
        kind: MediaKind::Image,
        operations: app.edits[&tab].operations().to_vec(),
        hardware_encode: false,
        video_track: None,
    })
    .expect("export");
    let exported = decode_image(&target).expect("reopen").frames.remove(0);
    assert_eq!((exported.width, exported.height), (80, 80));
    let transform = app.visual_transform((120, 80));
    for y in 0..80 {
        for x in 0..80 {
            let uv = bilinear_uv(
                transform.uv,
                (x as f32 + 0.5) / 80.0,
                (y as f32 + 0.5) / 80.0,
            );
            let offset = ((uv.y * 80.0) as usize * 120 + (uv.x * 120.0) as usize) * 4;
            let output = (y * 80 + x) * 4;
            assert_eq!(
                &exported.rgba[output..output + 4],
                &decoded.frames[0].rgba[offset..offset + 4]
            );
        }
    }
    app.dispatch(CommandId::Undo);
    assert_eq!(
        app.edits[&tab].operations(),
        &[EditOperation::RotateClockwise]
    );
    app.dispatch(CommandId::Redo);
    assert_eq!(app.visual_transform((120, 80)).size, (80.0, 80.0));
    assert_eq!(
        std::fs::read(source).expect("source preserved"),
        source_bytes
    );
    // A materialized image already includes the preceding rotation/crop/resize history.
    app.image = Some(
        ImagePresentation::from_decoded(
            &context,
            &target,
            Arc::new(DecodedImage {
                animation_plays: 0,
                format: "png",
                frames: vec![exported],
            }),
        )
        .expect("materialized image"),
    );
    app.image_materialized = true;
    let history = app.edits.clone();
    app.dispatch(CommandId::SelectAspectFourThree);
    assert_eq!(
        app.image_view.selection,
        Some(
            PixelCrop {
                x: 0,
                y: 10,
                width: 80,
                height: 60
            }
            .unit_rect((80, 80))
        )
    );
    assert_eq!(app.edits, history);
}
