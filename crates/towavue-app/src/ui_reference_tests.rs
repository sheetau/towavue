//! Whole-client readbacks for reviewing the concept's media layouts.
//! Media and Shell state are generated; this does not exercise native input or captions.

use crate::*;
use std::os::windows::process::CommandExt;
use winit::platform::windows::EventLoopBuilderExtWindows;

#[test]
#[ignore = "requires hidden hardware D3D11; writes generated full-client UI readbacks"]
fn media_reference_layouts_reach_the_gpu() {
    let Some(root) =
        tests::isolated_test_root("ui_reference_tests::media_reference_layouts_reach_the_gpu")
    else {
        return;
    };
    // PCM silence has the same declared duration as the seeded paused UI clock.
    // It is opened muted and paused; no user media or audible output is involved.
    let samples = 8_000_u32 * 161;
    let mut wav = Vec::with_capacity(44 + samples as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&8_000_u32.to_le_bytes());
    wav.extend_from_slice(&8_000_u32.to_le_bytes());
    wav.extend_from_slice(b"\x01\0\x08\0data");
    wav.extend_from_slice(&samples.to_le_bytes());
    wav.resize(44 + samples as usize, 128);
    std::fs::write(root.join("Track 2.wav"), wav).expect("generated silent audio");
    assert!(
        std::process::Command::new(
            PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("FFmpeg fixture tools"))
                .join("bin/ffmpeg.exe"),
        )
        .creation_flags(0x0800_0000)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x2060a0:s=320x180:r=1:d=161",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
            "-an"
        ])
        .arg(root.join("Clip 2.mp4"))
        .status()
        .expect("generate video")
        .success()
    );
    // The color dialog validates the file header before previewing the retained pixels.
    assert!(
        std::process::Command::new(
            PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("FFmpeg tools"))
                .join("bin/ffmpeg.exe")
        )
        .creation_flags(0x0800_0000)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x2060a0:s=960x640",
            "-frames:v",
            "1",
            "-pix_fmt",
            "rgb24"
        ])
        .arg(root.join("Color sample.png"))
        .status()
        .expect("generate SDR PNG")
        .success()
    );
    struct Trial {
        root: PathBuf,
        complete: bool,
    }
    impl ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let window = event_loop
                .create_window(Window::default_attributes().with_visible(false))
                .expect("hidden reference window");
            let mut renderer = FrameRenderer::new(&window).expect("hardware D3D11");
            let output = std::env::var_os("TOWAVUE_REFERENCE_RENDER_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| self.root.clone());
            std::fs::create_dir_all(&output).expect("reference output directory");
            for density in [1.0, 1.25, 2.0] {
                pending_palette_pixels(&mut renderer, density);
                transparency_pixels(&mut renderer, density);
                bar_fade_pixels(&mut renderer, density);
                for scene in [
                    "image",
                    "image-deleted",
                    "image-reading",
                    "image-palette",
                    "image-palette-search",
                    "image-files",
                    "image-options",
                    "image-languages",
                    "image-thumbnail_view",
                    "image-filmstrip",
                    "image-thumbnail_view-search",
                    "image-gallery",
                    "image-gallery-search",
                    "image-thumbnail_view-menu",
                    "image-gallery-menu",
                    "image-modal-resize",
                    "image-modal-rotate",
                    "image-modal-color",
                    "image-modal-error",
                    "image-export",
                    "image-export-wait",
                    "audio",
                    "audio-timeline",
                    "audio-timeline-zoomed",
                    "audio-timeline-maximum",
                    "video",
                    "video-timeline",
                ] {
                    let context = fonts::test_context();
                    context.global_style_mut(chrome::style);
                    if matches!(scene, "image-reading" | "image-languages") {
                        fonts::install(&context);
                    }
                    let menu_scene = scene.ends_with("-menu");
                    let palette_scene = matches!(
                        scene,
                        "image-palette" | "image-palette-search" | "image-files" | "image-options"
                    );
                    if scene == "image-modal-color"
                        || menu_scene
                        || scene.starts_with("image-thumbnail_view")
                        || scene.starts_with("image-gallery")
                    {
                        context.enable_accesskit();
                    }
                    let mut app = fixture(&self.root, &context, scene);
                    if scene == "image-deleted" {
                        let id = app.displayed_tab.expect("document");
                        app.deleted_sources.insert(
                            id,
                            source_backing::DeletedSource {
                                path: app.path.clone().expect("logical path"),
                                before: Arc::new(app.folder_snapshot.clone().expect("listing")),
                            },
                        );
                    }
                    let check_outline = scene == "image-thumbnail_view";
                    if check_outline || scene == "image-filmstrip" {
                        app.thumbnail_view
                            .seed_outline_fixture(&context, app.path.as_deref().expect("current"));
                    }
                    app.change_strip_setting(|s| s.visible = scene == "image-filmstrip");
                    if scene.starts_with("image-thumbnail_view") {
                        app.thumbnail_view_open = true;
                    } else if scene.starts_with("image-gallery") {
                        app.gallery_paths = app
                            .folder_snapshot
                            .as_ref()
                            .expect("listing")
                            .items
                            .iter()
                            .map(|item| item.path.clone())
                            .collect();
                        let gallery = app.tabs.gallery().expect("Gallery");
                        app.activate_tab(gallery);
                    }
                    if matches!(
                        scene,
                        "image-thumbnail_view-search" | "image-gallery-search"
                    ) {
                        browser_controls::request_search_focus(&context);
                    }
                    match scene {
                        "image-palette" => app.dispatch(CommandId::ToggleCommandPalette),
                        "image-palette-search" => {
                            app.dispatch(CommandId::ToggleCommandPalette);
                        }
                        "image-files" => app.dispatch(CommandId::SearchCurrentFiles),
                        "image-options" => {
                            app.dispatch(CommandId::ToggleCommandPalette);
                            assert!(app.begin_palette_options(CommandId::CycleVolumeStep));
                        }
                        "image-modal-resize" => app.dispatch(CommandId::ResizeImage),
                        "image-modal-rotate" => app.dispatch(CommandId::FreeRotateImage),
                        "image-modal-color" => app.dispatch(CommandId::AdjustImageColor),
                        "image-modal-error" => {
                            app.export_error = Some(
                                "Generated error details. Existing files remain unchanged.\n"
                                    .repeat(35),
                            )
                        }
                        _ => {}
                    }
                    if scene == "image-reading" {
                        // Seed only the model; no native cursor capture or physical input.
                        app.reading_drag = Some(reading_input::ReadingDrag::new(
                            app.reading_settings,
                            true,
                            f64::from(density),
                        ));
                    }
                    if scene.starts_with("image-export") {
                        let path = app.path.clone().expect("export source");
                        let tab = app.tabs.active().expect("export tab").id;
                        let request = ExportRequest {
                            source: path.clone(),
                            target: path,
                            kind: MediaKind::Image,
                            operations: vec![],
                            hardware_encode: false,
                            video_track: None,
                        };
                        let options = ExportOptions::default();
                        app.active_export = Some(ActiveExport {
                            progress: export_progress::ExportProgress::new(
                                &request,
                                &options,
                                Some(Duration::from_secs(10)),
                            ),
                            // Same-source validation rejects the fixture without file mutation.
                            job: ExportJob::start(request.clone(), |_| {})
                                .expect("export fixture")
                                .into(),
                            tab,
                            request,
                            options,
                            encoded: Duration::from_secs(4),
                            analyzing_audio: false,
                            cancelling: false,
                            continuation: (scene == "image-export-wait")
                                .then_some(GuardedAction::CloseTab(tab)),
                        });
                    }
                    if !scene.starts_with("image") {
                        app.session = Some(
                            PlaybackSession::open_paused(
                                app.path.as_deref().expect("media path"),
                                renderer.graphics_device(),
                                0.0,
                                1.0,
                                Default::default(),
                                |_| {},
                            )
                            .expect("generated paused native session"),
                        );
                        if scene.starts_with("video") {
                            let session = app.session.as_mut().expect("video session");
                            let deadline = Instant::now() + Duration::from_secs(10);
                            while session.pending_video_time().is_none() {
                                assert!(Instant::now() < deadline, "decoded video deadline");
                                std::thread::sleep(Duration::from_millis(1));
                            }
                            assert!(session.advance_pending());
                        }
                    }
                    // Odd viewport widths put both edges of the current image on half pixels.
                    let view_width = if check_outline { 1229.0 } else { 1228.0 };
                    let width = (view_width * density) as u32;
                    let height = (708.0 * density) as u32;
                    renderer
                        .resize_surface(width, height)
                        .expect("surface size");
                    let mut pixels = Vec::new();
                    let mut menu_target = None;
                    let mut color_fields = [None; 2];
                    let deadline = Instant::now() + Duration::from_secs(15);
                    let mut edit_frame = None;
                    for frame in 0.. {
                        if frame >= 4 && (scene != "image-modal-color" || edit_frame.is_some()) {
                            break;
                        }
                        assert!(Instant::now() < deadline, "color source probe completes");
                        let apply_color = scene == "image-modal-color"
                            && frame >= 2
                            && edit_frame.is_none()
                            && app.color_dialog.as_ref().is_some_and(|dialog| {
                                dialog
                                    .preview_texture(
                                        &app.image.as_ref().expect("source image").decoded,
                                    )
                                    .is_some()
                            });
                        if apply_color {
                            edit_frame = Some(frame);
                        }
                        let mut input = egui::RawInput {
                            time: Some(frame as f64 * 0.25),
                            max_texture_side: Some(renderer.max_texture_side()),
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(view_width, 708.0),
                            )),
                            ..Default::default()
                        };
                        input
                            .viewports
                            .entry(egui::ViewportId::ROOT)
                            .or_default()
                            .native_pixels_per_point = Some(density);
                        if scene == "image-palette-search" && frame == 2 {
                            input.events.extend([
                                egui::Event::Key {
                                    key: egui::Key::A,
                                    physical_key: None,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: egui::Modifiers {
                                        ctrl: true,
                                        command: true,
                                        ..Default::default()
                                    },
                                },
                                egui::Event::Text(">open".into()),
                            ]);
                        }
                        if apply_color {
                            for (node, value) in color_fields.into_iter().zip([51.0, 0.0]) {
                                input.events.push(egui::Event::AccessKitActionRequest(
                                    egui::accesskit::ActionRequest {
                                        target_tree: egui::accesskit::TreeId::ROOT,
                                        target_node: node.expect("color field"),
                                        action: egui::accesskit::Action::SetValue,
                                        data: Some(egui::accesskit::ActionData::NumericValue(
                                            value,
                                        )),
                                    },
                                ));
                            }
                        }
                        if menu_scene && frame == 2 {
                            input.events.push(egui::Event::AccessKitActionRequest(
                                egui::accesskit::ActionRequest {
                                    action: egui::accesskit::Action::ShowContextMenu,
                                    target_tree: egui::accesskit::TreeId::ROOT,
                                    target_node: menu_target.expect("thumbnail node"),
                                    data: None,
                                },
                            ));
                        }
                        if matches!(scene, "audio-timeline-zoomed" | "audio-timeline-maximum")
                            && frame == 2
                        {
                            input.events.extend([
                                egui::Event::PointerMoved(egui::pos2(614.0, 630.0)),
                                egui::Event::MouseWheel {
                                    unit: egui::MouseWheelUnit::Point,
                                    delta: egui::vec2(
                                        0.0,
                                        if scene.ends_with("maximum") {
                                            10000.0
                                        } else {
                                            150.0
                                        },
                                    ),
                                    phase: egui::TouchPhase::Move,
                                    modifiers: egui::Modifiers::ALT,
                                },
                            ]);
                        }
                        let mut actions = Vec::new();
                        let ui = context.run_ui(input, |ui| app.draw_ui(ui, &mut actions));
                        assert!(actions.is_empty(), "passive reference rendering");
                        if frame == 1 && app.timeline_open && scene != "audio-timeline-maximum" {
                            // Seed the retained production envelope, so the later readbacks
                            // inspect vector peaks rather than the initial loading texture.
                            app.verification_complete_waveform(true);
                        }
                        if scene == "image-modal-color" && frame <= 1 {
                            let tree = ui
                                .platform_output
                                .accesskit_update
                                .as_ref()
                                .expect("control tree");
                            for (field, label) in
                                color_fields.iter_mut().zip(["Output", "Saturation"])
                            {
                                *field = tree
                                    .nodes
                                    .iter()
                                    .find(|(_, n)| {
                                        n.label() == Some(label) && n.numeric_value().is_some()
                                    })
                                    .map(|(id, _)| *id)
                                    .or(*field);
                            }
                        }
                        if menu_scene && frame == 1 {
                            menu_target = ui
                                .platform_output
                                .accesskit_update
                                .as_ref()
                                .expect("tree")
                                .nodes
                                .iter()
                                .find(|(_, node)| {
                                    node.label() == Some("Portrait.png")
                                        && node.bounds().is_some_and(|bounds| {
                                            bounds.y0 >= 32.0 * f64::from(density)
                                        })
                                        && node.supports_action(
                                            egui::accesskit::Action::ShowContextMenu,
                                        )
                                })
                                .map(|(id, _)| *id);
                        }
                        if menu_scene && frame == 3 {
                            assert!(egui::Popup::is_any_open(&context));
                            let label = if scene == "image-gallery-menu" {
                                "Remove from Recently Opened"
                            } else {
                                "Delete file"
                            };
                            assert!(ui.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)), "scope action is painted");
                        }
                        if frame >= 2 && scene == "image-deleted" {
                            assert!(ui.shapes.iter().any(|shape| matches!(&shape.shape,
                                egui::Shape::Text(text) if text.galley.text().starts_with("(deleted) "))),
                                "deleted prefix is painted in the status path");
                        }
                        if frame >= 2 && scene.starts_with("image-export") {
                            let text = ui
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Text(text)
                                        if text.galley.text().starts_with("Exporting") =>
                                    {
                                        Some(text)
                                    }
                                    _ => None,
                                })
                                .expect("export status text");
                            let bounds = text.galley.rect.translate(text.pos.to_vec2());
                            assert!(
                                bounds.top() >= 678.0 && bounds.bottom() <= 708.0,
                                "export text fits the GPU status viewport: {scene}, {density}: {bounds:?}"
                            );
                        }
                        if !scene.starts_with("image") {
                            // Populate only requested visible durations through the production
                            // delivery interface, independently of asynchronous disk inspection.
                            while let Some(request) = app.playlist.duration_request() {
                                app.playlist
                                    .finish_duration(request, Some(Duration::from_secs(161)));
                            }
                        }
                        renderer.clear([0.0, 0.0, 0.0, 1.0]).expect("clear");
                        if scene.starts_with("video") {
                            let rect = app.video_rect.expect("video layout");
                            assert!(
                                app.session
                                    .as_mut()
                                    .expect("video session")
                                    .draw_current(&mut renderer, rect * density, app.video_uv)
                                    .expect("native video before UI")
                            );
                        }
                        if apply_color {
                            let lookup = app
                                .color_dialog
                                .as_ref()
                                .expect("color dialog")
                                .preview_texture(&app.image.as_ref().expect("source image").decoded)
                                .expect("color lookup");
                            assert!(
                                ui.textures_delta
                                    .set
                                    .iter()
                                    .any(|(id, d)| *id == lookup && d.image.size() == [256, 1])
                            );
                            assert!(!ui.textures_delta.set.iter().any(|(id, _)| *id
                                == app.image.as_ref().expect("source image").texture.id()));
                        }
                        renderer.render_ui(&context, ui).expect("UI submission");
                        pixels = renderer
                            .verification_surface_rgba()
                            .expect("readback before Present");
                        if apply_color {
                            let offset = ((35.0 * density) as usize * width as usize
                                + (614.0 * density) as usize)
                                * 4;
                            assert_eq!(
                                &pixels[offset..offset + 4],
                                &[121, 121, 121, 255],
                                "same-frame GPU preview at {density}"
                            );
                        }
                        renderer.present_surface().expect("Present");
                    }
                    assert_eq!(pixels.len(), (width * height * 4) as usize);
                    let at = |x: f32, y: f32| {
                        let offset = (((y * density) as usize * width as usize)
                            + (x * density) as usize)
                            * 4;
                        &pixels[offset..offset + 4]
                    };
                    // Sample the center of the last physical pixel before the 30-point status row.
                    let seek_y = ((678.0 * density).round() - 0.5) / density;
                    if scene.starts_with("image-modal") {
                        for y in [35.0, 674.0] {
                            let expected = if scene == "image-modal-color" {
                                [121, 121, 121, 255]
                            } else {
                                [32, 96, 160, 255]
                            };
                            assert_eq!(
                                at(614.0, y),
                                expected,
                                "viewport pixel outside the dialog in {scene}"
                            );
                        }
                        // Export errors use an owned Windows dialog, outside this UI surface.
                        if scene != "image-modal-error" {
                            assert!(
                                pixels
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .filter(|p| p[0] > 180 && p[1] > 180 && p[2] > 180)
                                    .count()
                                    > 50,
                                "modal title reaches the GPU at the shared twelve-point size"
                            );
                        }
                    } else if palette_scene {
                        assert!(app.palette_open);
                        assert_eq!(at(614.0, 600.0), [32, 96, 160, 255]);
                        let panel = context
                            .memory(|memory| memory.area_rect("command-palette"))
                            .expect("palette frame");
                        assert!((panel.top() - 38.0).abs() <= 1.0 / density);
                        assert!(panel.bottom() < 678.0 && panel.width() > 300.0);
                    } else if menu_scene {
                        assert!(
                            pixels
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .filter(|p| p[0] > 180 && p[1] > 180 && p[2] > 180)
                                .count()
                                > 200,
                            "thumbnail menu text reaches the GPU"
                        );
                    } else if scene.starts_with("image-thumbnail_view")
                        || scene.starts_with("image-gallery")
                    {
                        let row_top = (678.0 * density) as usize;
                        let row = pixels[(row_top * width as usize * 4)..].as_chunks::<4>().0;
                        assert!(
                            row.iter().filter(|p| p[0] > 64).count() > 20,
                            "browser status controls reach GPU: {scene}/{density}"
                        );
                        if check_outline {
                            let mut bounds = egui::Rect::NOTHING;
                            for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                                if *pixel == [64, 150, 210, 255] {
                                    bounds.extend_with(egui::pos2(
                                        (i % width as usize) as f32,
                                        (i / width as usize) as f32,
                                    ));
                                }
                            }
                            assert!(bounds.is_positive(), "current thumbnail");
                            let center = bounds.center();
                            let start = center.y as isize * width as isize + center.x as isize;
                            let gaps = [-1, 1, -(width as isize), width as isize].map(|step| {
                                let red = |n| pixels[(start + step * n) as usize * 4];
                                let edge = (0..110).find(|&n| red(n) != 64).expect("image edge");
                                let stroke =
                                    (edge..edge + 8).find(|&n| red(n) > 100).expect("outline");
                                stroke - edge
                            });
                            assert_eq!(gaps, [3; 4], "{scene} at {density}");
                        }
                        if scene.ends_with("-search") {
                            assert!(
                                context.text_edit_focused(),
                                "browser search receives focus: {scene}"
                            );
                        }
                    } else if scene.starts_with("image") {
                        if scene == "image-filmstrip" {
                            let half =
                                app.strip_settings().extent.min((144.0 / density).floor()) * 0.5;
                            assert_eq!(
                                at(614.0, 667.0 - half),
                                [64, 150, 210, 255],
                                "centered strip preview"
                            );
                        }
                        assert_eq!(
                            at(614.0, 354.0),
                            [32, 96, 160, 255],
                            "full image reaches media center"
                        );
                        assert_ne!(
                            at(614.0, 10.0),
                            [32, 96, 160, 255],
                            "image cannot cover toolbar"
                        );
                        assert_ne!(
                            at(614.0, 698.0),
                            [32, 96, 160, 255],
                            "image cannot cover status"
                        );
                    } else if scene.starts_with("video") {
                        let center = at(614.0, 354.0);
                        assert!(
                            center[2] > center[0].saturating_add(60),
                            "decoded blue video survives UI composition: {scene}, {density}: {center:?}"
                        );
                        assert_eq!(app.timeline_open, scene == "video-timeline");
                        let rect = app.video_rect.expect("video layout");
                        assert!(
                            rect.top() >= 32.0 && rect.bottom() <= 679.0,
                            "video fits between chrome: {scene}: {rect:?}"
                        );
                        assert!(
                            at(614.0, 10.0)[2] < 100 && at(614.0, 698.0)[2] < 100,
                            "video must not cover toolbar/status"
                        );
                        if scene == "video" {
                            assert_eq!(
                                at(50.0, seek_y),
                                chrome::FOREGROUND.to_array(),
                                "video seek progress"
                            );
                        } else {
                            assert!(rect.bottom() <= 590.0, "editing reserves timeline height");
                        }
                    } else {
                        let list = app.playlist.scroll_rect.expect("audio list viewport");
                        assert!(list.top() >= 32.0 && list.bottom() < 708.0);
                        assert!(
                            list.height() > 200.0,
                            "audio list keeps usable space: {scene}: {list:?}"
                        );
                        let row_pixels = (40..200)
                            .flat_map(|y| (8..300).map(move |x| (x, y)))
                            .filter(|(x, y)| at(*x as f32, *y as f32)[0] > 100)
                            .count();
                        assert!(
                            row_pixels > 100,
                            "audio rows must remain visible above the timeline: {scene}, {density}: {list:?}, {row_pixels} bright pixels"
                        );
                        assert_eq!(app.timeline_open, scene.starts_with("audio-timeline"));
                        if scene == "audio" {
                            assert_eq!(
                                at(50.0, seek_y),
                                chrome::FOREGROUND.to_array(),
                                "paused audio position reaches the compact seek bar"
                            );
                            assert_ne!(
                                at(700.0, seek_y),
                                chrome::FOREGROUND.to_array(),
                                "remaining audio is not painted as played"
                            );
                        }
                        assert!(
                            pixels
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .filter(|p| p[0] > 100)
                                .count()
                                > 1000,
                            "list and transport text reach the GPU"
                        );
                    }
                    std::fs::write(
                        output.join(format!("{scene}-{width}x{height}.rgba")),
                        &pixels,
                    )
                    .expect("write generated readback");
                }
            }
            self.complete = true;
            eprintln!(
                "PASS reference layouts: image/deleted/languages/reading/export status/modals/thumbnail menus, compact/editing audio and compact/editing video at 100/125/200%; full-client GPU readbacks including Gallery/ThumbnailView status and search, palettes, zoomed timeline and a day-long selection at maximum zoom. Generated state with native paused decoding; no native-caption or physical-input evidence."
            );
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }
    let mut trial = Trial {
        root,
        complete: false,
    };
    let mut builder = EventLoop::builder();
    builder.with_any_thread(true);
    builder
        .build()
        .expect("event loop")
        .run_app(&mut trial)
        .expect("reference trial");
    assert!(trial.complete, "GPU reference must not silently skip");
}

// Keep the worker pending deterministically while rendering with the normal picker
// and GPU backend. A bright clear exposes even a single missing panel or shadow.
fn bar_fade_pixels(renderer: &mut FrameRenderer, density: f32) {
    let context = fonts::test_context();
    context.set_pixels_per_point(density);
    let size = egui::vec2(144., 96.);
    let width = (size.x * density) as usize;
    renderer
        .resize_surface(width as u32, (size.y * density) as u32)
        .expect("bar surface");
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    for _ in 0..2 {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                ui.painter().rect_filled(rect, 0., Color32::from_gray(64));
                ui.set_opacity(0.5);
                for bar in [rect.with_max_y(24.), rect.with_min_y(72.)] {
                    towavue_runtime_windows::fade_bar(ui, bar, None, |ui| {
                        ui.painter().rect_filled(bar, 0., Color32::WHITE);
                        ui.painter().rect_filled(bar.shrink(6.), 0., Color32::BLACK);
                    });
                }
            },
        );
        renderer.clear([0., 0., 0., 1.]).expect("background");
        renderer.render_ui(&context, output).expect("bar draw");
        let pixels = renderer.verification_surface_rgba().expect("bar pixels");
        let pixel =
            |x: f32, y: f32| pixels[((y * density) as usize * width + (x * density) as usize) * 4];
        assert_eq!(pixel(72., 48.), 64);
        for y in [12., 84.] {
            assert!(pixel(3., y).abs_diff(160) <= 1, "white bar at {density}");
            assert!(
                pixel(72., y).abs_diff(32) <= 1,
                "opaque black covers white before fading at {density}, got {}",
                pixel(72., y)
            );
        }
    }
}

fn transparency_pixels(renderer: &mut FrameRenderer, density: f32) {
    let context = fonts::test_context();
    context.set_pixels_per_point(density);
    let size = egui::vec2(144.0, 96.0);
    let width = (size.x * density) as usize;
    renderer
        .resize_surface(width as u32, (size.y * density) as u32)
        .expect("alpha surface");
    let texture = context.load_texture(
        "alpha samples",
        egui::ColorImage::new(
            [3, 1],
            vec![
                Color32::TRANSPARENT,
                Color32::from_white_alpha(128),
                Color32::BLACK,
            ],
        ),
        egui::TextureOptions::NEAREST,
    );
    for enabled in [false, true, true, false] {
        transparency::set(&context, enabled);
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| {
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                let image =
                    egui::Rect::from_min_size(egui::pos2(12.0, 12.0), egui::vec2(108.0, 24.0));
                let card = image.translate(egui::vec2(0.0, 48.0));
                transparency::behind_image(ui.painter(), image);
                ui.painter().image(texture.id(), image, uv, Color32::WHITE);
                media_preview::image(
                    ui,
                    texture.id(),
                    card,
                    uv,
                    card.expand2(egui::vec2(10.0, 0.0)),
                );
            },
        );
        renderer
            .clear([0.0, 0.0, 0.0, 1.0])
            .expect("black background");
        renderer.render_ui(&context, output).expect("alpha draw");
        let pixels = renderer.verification_surface_rgba().expect("alpha pixels");
        let pixel =
            |x: f32, y: f32| pixels[((y * density) as usize * width + (x * density) as usize) * 4];
        let track = if enabled { chrome::TRACK.r() } else { 0 };
        let surface = if enabled { chrome::BORDER.r() } else { 0 };
        for (y, first) in [(18.0, track), (66.0, surface)] {
            assert_eq!(pixel(6.0, y), 0, "letterbox");
            assert_eq!(pixel(18.0, y), first, "transparent at {density}");
            assert_eq!(pixel(30.0, y), surface);
            assert_eq!(pixel(42.0, y), first);
            assert!(
                pixel(54.0, y).abs_diff(128 + surface / 2) <= 1,
                "half alpha at {density}"
            );
            assert_eq!(pixel(102.0, y), 0, "opaque black");
        }
    }
}

fn pending_palette_pixels(renderer: &mut FrameRenderer, density: f32) {
    let context = fonts::test_context();
    context.set_pixels_per_point(density);
    context.global_style_mut(chrome::style);
    let size = egui::vec2(640.0, 420.0);
    let width = (size.x * density) as usize;
    renderer
        .resize_surface(width as u32, (size.y * density) as u32)
        .expect("picker surface");
    let mut picker = palette::CommandPalette::default();
    let bindings = shortcuts::defaults();
    let frame = |renderer: &mut FrameRenderer, picker: &mut palette::CommandPalette, sources| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let output = context.run_ui(input, |_| {
            let (action, close) = picker.show_with_sources(
                &context,
                CommandContext::default(),
                &bindings,
                32.0,
                sources,
            );
            assert!(action.is_none() && !close);
        });
        renderer.clear([1.0; 4]).expect("bright background");
        renderer.render_ui(&context, output).expect("picker draw");
        renderer.verification_surface_rgba().expect("picker pixels")
    };
    for _ in 0..3 {
        frame(renderer, &mut picker, Default::default());
    }
    let previous = frame(renderer, &mut picker, Default::default());
    let rect = context.memory(|m| m.area_rect("command-palette").expect("settled picker"));
    let below_input = ((rect.top() + f32::from(chrome::PADDING) + chrome::ROW_HEIGHT + 3.0)
        * density)
        .ceil() as usize
        * width
        * 4;
    let bottom =
        ((rect.bottom() - 2.0) * density) as usize * width + (rect.center().x * density) as usize;
    assert!(
        previous[bottom * 4..bottom * 4 + 3]
            .iter()
            .all(|channel| *channel < 32),
        "dark picker over the bright backdrop"
    );
    for folders in [false, true] {
        picker.open_everything(folders);
        for _ in 0..2 {
            let pending = frame(
                renderer,
                &mut picker,
                palette::OpenSources {
                    can_search: true,
                    ..Default::default()
                },
            );
            assert_eq!(
                context.memory(|m| m.area_rect("command-palette")),
                Some(rect)
            );
            let first_difference = previous[below_input..]
                .iter()
                .zip(&pending[below_input..])
                .position(|(a, b)| a != b)
                .map(|byte| {
                    let pixel = (byte + below_input) / 4;
                    (pixel % width, pixel / width)
                });
            assert_eq!(
                first_difference, None,
                "pending body, shadow and surrounding pixels at {density}"
            );
        }
    }
}

#[test]
fn fitted_image_meets_the_inside_edges_of_both_chrome_borders() {
    let Some(root) = tests::isolated_test_root(
        "ui_reference_tests::fitted_image_meets_the_inside_edges_of_both_chrome_borders",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let context = fonts::test_context();
        context.global_style_mut(chrome::style);
        let mut app = fixture(&root, &context, "image");
        let texture = app.image.as_ref().expect("image").texture.id();
        let mut output = egui::FullOutput::default();
        for _ in 0..3 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(880.0, 320.0),
                )),
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(density);
            output = context.run_ui(input, |ui| app.draw_ui(ui, &mut Vec::new()));
        }
        let image = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture => Some(mesh.calc_bounds()),
                _ => None,
            })
            .expect("fitted image");
        let panel = |name| {
            egui::containers::panel::PanelState::load(&context, egui::Id::new(name))
                .expect("chrome panel")
                .outer_rect
        };
        let toolbar_end = (panel("tabs").bottom() * density).round();
        let lower_start = (panel("status").top() * density).round() - 1.0;
        assert!(
            (image.top() * density - toolbar_end).abs() < 0.02,
            "{density}: {image:?}, toolbar end {toolbar_end}"
        );
        assert!(
            (image.bottom() * density - lower_start).abs() < 0.02,
            "{density}: {image:?}, lower border {lower_start}"
        );
        for center in [toolbar_end - 0.5, lower_start + 0.5] {
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::LineSegment { points, stroke }
                if stroke.color == chrome::BORDER && (stroke.width * density - 1.0).abs() < 0.01
                    && (points[0].y * density - center).abs() < 0.02 && points[1].x - points[0].x > 870.0
            )), "missing border at {center} with density {density}");
        }
        assert!(transparency::restored_tile(&context).is_none());
        app.dispatch(CommandId::ToggleTransparencyBackground);
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(880.0, 320.0),
            )),
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(density);
        for first in [true, false] {
            let output = context.run_ui(input.clone(), |ui| app.draw_ui(ui, &mut Vec::new()));
            let (tile, delta) = transparency::restored_tile(&context).expect("checker tile");
            assert_eq!(delta.options, egui::TextureOptions::NEAREST_REPEAT);
            assert_eq!(
                output.textures_delta.set.iter().any(|(id, _)| *id == tile),
                first
            );
            assert!(
                output
                    .shapes
                    .windows(2)
                    .any(|pair| matches!((&pair[0].shape, &pair[1].shape),
                        (egui::Shape::Mesh(background), egui::Shape::Mesh(media))
                        if background.texture_id == tile && media.texture_id == texture
                            && background.calc_bounds() == media.calc_bounds()
                    )),
                "checker follows the fitted image at {density}"
            );
        }
    }
}

pub(super) fn fixture(
    root: &Path,
    context: &egui::Context,
    scene: &str,
) -> Application<fn(AppEvent)> {
    let mut app = Application::new(None, (|_| {}) as fn(AppEvent)).expect("reference app");
    let kind = if scene.starts_with("image") {
        MediaKind::Image
    } else if scene.starts_with("video") {
        MediaKind::Video
    } else {
        MediaKind::Audio
    };
    let names = if scene == "image-languages" {
        [
            "日本語.png",
            "한국어.png",
            "العربية.png",
            "हिन्दी.png",
            "ภาษาไทย.png",
        ]
    } else if kind == MediaKind::Image {
        [
            "Landscape.png",
            if scene == "image-modal-color" {
                "Color sample.png"
            } else {
                "Study.png"
            },
            "Portrait.png",
            "Texture.png",
            "Diagram.png",
        ]
    } else if kind == MediaKind::Video {
        [
            "Clip 1.mp4",
            "Clip 2.mp4",
            "Clip 3.mp4",
            "Clip 4.mp4",
            "Clip 5.mp4",
        ]
    } else {
        [
            "Track 1.wav",
            "Track 2.wav",
            "Track 3.wav",
            "Track 4.wav",
            "Track 5.wav",
        ]
    };
    let path = root.join(names[1]);
    let tab = app.tabs.open_new(path.clone(), kind);
    app.path = Some(path.clone());
    app.displayed_tab = Some(tab);
    app.media_kind = Some(kind);
    app.state = PlaybackState::Paused;
    app.ui_context = Some(context.clone());
    app.folder_snapshot = Some(FolderSnapshot {
        folder_identity: towavue_core::ShellIdentity::new(vec![0]),
        folder_path: root.to_path_buf(),
        items: names
            .iter()
            .enumerate()
            .map(|(index, name)| towavue_core::FolderMediaItem {
                identity: towavue_core::ShellIdentity::new(vec![index as u8]),
                path: root.join(name),
                kind,
            })
            .collect(),
        sort_columns: vec![],
        source: FolderSnapshotSource::NaturalNameFallback,
        generation: 1,
        captured_at: std::time::SystemTime::UNIX_EPOCH,
    });
    if kind == MediaKind::Image {
        app.image = Some(
            ImagePresentation::from_decoded(
                context,
                &path,
                Arc::new(DecodedImage {
                    animation_plays: 0,
                    format: "png",
                    frames: vec![towavue_runtime_windows::DecodedImageFrame {
                        width: 960,
                        height: 640,
                        rgba: [32, 96, 160, 255].repeat(960 * 640),
                        delay: Duration::ZERO,
                    }],
                }),
            )
            .expect("generated image"),
        );
        for name in &names[2..] {
            app.tabs.open_new(root.join(name), kind);
        }
        assert!(app.tabs.activate(tab));
    } else {
        app.media_duration = Some(Duration::from_secs(161));
        app.clock = Some(PlaybackClock::paused(
            media_time(Duration::from_secs(50)),
            1.0,
        ));
        app.timeline_open = scene.contains("-timeline");
        if scene == "audio-timeline-maximum" {
            app.media_duration = Some(Duration::from_secs(86400));
            app.clock = Some(PlaybackClock::paused(
                media_time(Duration::from_secs(43200)),
                1.0,
            ));
        }
        if app.timeline_open {
            app.time_selection = towavue_core::TimeRange::new(
                media_time(Duration::from_secs(80)),
                media_time(Duration::from_secs(100)),
            );
            if scene == "audio-timeline-maximum" {
                app.time_selection = towavue_core::TimeRange::new(
                    MediaTime::ZERO,
                    media_time(Duration::from_secs(86400)),
                );
            }
            let mut waveform = egui::ColorImage::filled([512, 64], Color32::TRANSPARENT);
            for x in 0..512 {
                // Full-height endpoints expose rounded waveform clipping in readbacks.
                let amplitude = if !(8..504).contains(&x) {
                    32
                } else {
                    4 + (x * 17 % 25)
                };
                for y in (32 - amplitude)..(32 + amplitude) {
                    waveform[(x, y)] = Color32::WHITE;
                }
            }
            app.waveform = Some(
                context
                    .load_texture("generated waveform", waveform, TextureOptions::LINEAR)
                    .into(),
            );
        }
    }
    app
}
