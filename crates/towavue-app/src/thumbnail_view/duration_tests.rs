use super::*;

#[test]
fn gallery_and_thumbnail_view_durations_are_centered_and_audio_pixels_are_tinted() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::duration_tests::gallery_and_thumbnail_view_durations_are_centered_and_audio_pixels_are_tinted",
    ) else {
        return;
    };
    let paths = [
        root.join("movie.mp4"),
        root.join("audio.flac"),
        root.join("image.png"),
    ];
    let snapshot = FolderSnapshot {
        folder_identity: towavue_core::ShellIdentity::new(vec![]),
        folder_path: root.clone(),
        items: paths
            .iter()
            .map(|path| towavue_core::FolderMediaItem {
                identity: towavue_core::ShellIdentity::new(vec![]),
                path: path.clone(),
                kind: MediaKind::from_path(path).expect("fixture kind"),
            })
            .collect(),
        sort_columns: vec![],
        source: towavue_core::FolderSnapshotSource::LiveExplorerView,
        generation: 1,
        captured_at: std::time::SystemTime::now(),
    };
    for density in [1.0, 1.25, 2.0] {
        for (width, gallery) in [(260.0, true), (660.0, true), (660.0, false)] {
            let context = crate::fonts::test_context();
            context.global_style_mut(crate::chrome::style);
            let mut strip =
                ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                    .expect("preview worker");
            let mut textures = Vec::new();
            for (index, duration) in [
                Some(Duration::from_secs(65)),
                Some(Duration::from_secs(3601)),
                None,
            ]
            .into_iter()
            .enumerate()
            {
                let texture = context.load_texture(
                    format!("badge-fixture-{index}"),
                    egui::ColorImage::filled([3, 2], Color32::WHITE),
                    egui::TextureOptions::LINEAR,
                );
                textures.push(texture.id());
                strip
                    .previews
                    .insert(paths[index].clone(), Ok((texture, duration)));
            }
            for enabled in [true, false] {
                for _ in 0..3 {
                    let mut actions = Vec::new();
                    let output = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, if gallery { 1100.0 } else { 500.0 }),
                            )),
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
                        |ui| {
                            if gallery {
                                strip.show_recent(ui, &paths, 1, enabled, &mut actions);
                            } else {
                                strip.show_legacy_horizontal(
                                    ui.ctx(),
                                    ui.max_rect(),
                                    Some(&snapshot),
                                    Some(&paths[0]),
                                    enabled,
                                    &mut actions,
                                );
                            }
                        },
                    );
                    assert!(actions.is_empty());
                    assert_eq!(output.pixels_per_point, density);
                    let backgrounds = output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == crate::chrome::TRACK.gamma_multiply(0.6))).count();
                    assert_eq!(backgrounds, 2, "only video/audio durations receive badges");
                    for (index, seconds) in [65, 3601].into_iter().enumerate() {
                        let label = format_time(media_time(Duration::from_secs(seconds)));
                        let (text_index, text) = output
                            .shapes
                            .iter()
                            .enumerate()
                            .find_map(|(index, shape)| match &shape.shape {
                                egui::Shape::Text(text) if text.galley.text() == label => {
                                    Some((index, text))
                                }
                                _ => None,
                            })
                            .expect("duration label");
                        let egui::Shape::Rect(background) = &output.shapes[text_index - 1].shape
                        else {
                            panic!("backdrop before duration text");
                        };
                        assert_eq!(background.fill, crate::chrome::TRACK.gamma_multiply(0.6));
                        let inset = background.rect.shrink2(egui::vec2(4.0, 2.0));
                        assert!((inset.size() - text.galley.size()).length() < 0.001);
                        assert!((inset.left() - text.pos.x).abs() < 0.001);
                        let font = &text.galley.job.sections[0].format.font_id;
                        assert_eq!(font.size, crate::chrome::TEXT_SM);
                        let cap = context.fonts_mut(|fonts| {
                            fonts.layout_no_wrap("H".into(), font.clone(), Color32::WHITE)
                        });
                        // Image edges may be fractional. Verify the snapped capital
                        // center against the badge without moving the image anchor.
                        let delta =
                            (text.pos.y + cap.mesh_bounds.center().y - inset.center().y) * density;
                        assert!(
                            (-0.76..=0.26).contains(&delta),
                            "duration cap offset: {delta}"
                        );
                        assert_eq!(
                            background.corner_radius,
                            egui::CornerRadius::same(crate::chrome::RADIUS_XS)
                        );
                        let image_index = output.shapes.iter().position(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == textures[index])).expect("ready thumbnail");
                        assert!(image_index < text_index - 1, "badge is above its thumbnail");
                        let egui::Shape::Mesh(mesh) = &output.shapes[image_index].shape else {
                            panic!("thumbnail mesh");
                        };
                        let bounds = if index != 1 {
                            mesh.calc_bounds()
                        } else if let egui::Shape::Rect(card) =
                            &output.shapes[image_index - 1].shape
                        {
                            card.rect
                        } else {
                            panic!("audio Gallery or thumbnail_view card background")
                        };
                        if index == 1 {
                            let egui::Shape::Rect(card) = &output.shapes[image_index - 1].shape
                            else {
                                panic!("audio background");
                            };
                            assert_eq!(card.fill, crate::chrome::BORDER);
                            assert_eq!(card.corner_radius, egui::CornerRadius::ZERO);
                            let wave = mesh.calc_bounds();
                            assert!((bounds.width() / bounds.height() - 2.0).abs() < 0.001);
                            assert!((wave.height() / bounds.height() - 2.0 / 3.0).abs() < 0.001);
                            assert!(wave.center().distance(bounds.center()) < 0.001);
                            assert!((wave.width() - bounds.width()).abs() < 0.001);
                        }
                        assert!(
                            (background.rect.left()
                                - (bounds.right() - background.rect.width() - 4.0)
                                    .max(bounds.center().x))
                            .abs()
                                < 0.01
                        );
                        assert!(
                            (background.rect.top()
                                - (bounds.bottom() - background.rect.height() - 4.0)
                                    .max(bounds.center().y))
                            .abs()
                                < 0.01
                        );
                        let color = if index == 1 {
                            crate::chrome::MUTED
                        } else {
                            Color32::WHITE
                        };
                        assert!(
                            mesh.vertices.iter().any(|v| v.color == color),
                            "audio tint is independent of video pixels"
                        );

                        assert!(
                            output.shapes[text_index]
                                .clip_rect
                                .contains_rect(background.rect)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn gallery_diagonal_and_duration_placement_balance_extreme_aspect_ratios() {
    let cell = Rect::from_min_size(egui::pos2(64.0, 40.0), Vec2::splat(136.0));
    for size in [
        Vec2::splat(100.0),
        egui::vec2(1920.0, 1080.0),
        egui::vec2(1080.0, 1920.0),
        egui::vec2(1.0, 10000.0),
        egui::vec2(10000.0, 1.0),
    ] {
        for scale in [1.0, 1.05] {
            let image = gallery_thumbnail(cell, size, scale);
            assert!((image.size().length() - layout::DIAMETER * scale).abs() < 0.001);
            assert_eq!(image.center(), cell.center());
            for badge_size in [egui::vec2(32.0, 17.0), egui::vec2(78.0, 17.0)] {
                let badge = duration_background(image, badge_size, false);
                assert!(badge.left() >= cell.center().x && badge.top() >= cell.center().y);
                // A long badge may enter the gutter, but never the next cell.
                assert!(cell.expand(GALLERY_GAP / 2.0).contains_rect(badge));
            }
        }
    }
}

#[test]
fn gallery_image_bounds_own_hover_and_clicks_while_cell_whitespace_stays_inert() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::duration_tests::gallery_image_bounds_own_hover_and_clicks_while_cell_whitespace_stays_inert",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.global_style_mut(crate::chrome::style);
        context.global_style_mut(|style| {
            style.interaction.tooltip_delay = 60.0;
            // Test the actual frame boundary independently of egui's five-point
            // nearest-widget assistance, which applies both before and after zoom.
            style.interaction.interact_radius = 0.0;
        });
        context.enable_accesskit();
        let mut strip =
            ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                .expect("worker");
        let path = root.join("portrait.png");
        let texture = context.load_texture(
            "portrait",
            egui::ColorImage::filled([16, 64], Color32::RED),
            egui::TextureOptions::LINEAR,
        );
        let texture_id = texture.id();
        strip.previews.insert(path.clone(), Ok((texture, None)));
        let mut time = 0.0;
        let mut frame = |events| {
            time += 0.08;
            let mut actions = Vec::new();
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(660.0, 600.0),
                )),
                time: Some(time),
                events,
                focused: true,
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(density);
            let output = context.run_ui(input, |ui| {
                strip.show_recent_with_policy(
                    ui,
                    std::slice::from_ref(&path),
                    (1, crate::thumbnail_menu::Scope::Gallery),
                    true,
                    &mut actions,
                    PreparationPolicy::Paused,
                );
            });
            let bounds = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => {
                        Some(mesh.calc_bounds())
                    }
                    _ => None,
                })
                .expect("thumbnail");
            let node = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some("portrait.png"))
                .expect("image button")
                .1
                .bounds()
                .expect("bounds");
            assert!((node.x0 - f64::from(bounds.left())).abs() < 0.05);
            assert!((node.x1 - f64::from(bounds.right())).abs() < 0.05);
            let uv = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => {
                        Some(Rect::from_min_max(mesh.vertices[0].uv, mesh.vertices[3].uv))
                    }
                    _ => None,
                })
                .expect("thumbnail UV");
            (bounds, output.platform_output.cursor_icon, actions, uv)
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let idle = frame(vec![]).0;
        let blank = idle.center() + egui::vec2(45.0, 0.0);
        assert!(!idle.contains(blank));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(blank)],
            vec![button(blank, true)],
            vec![button(blank, false)],
        ] {
            let (bounds, cursor, actions, _) = frame(events);
            assert_eq!(bounds, idle, "cell whitespace does not enlarge the image");
            assert_eq!(cursor, egui::CursorIcon::Default);
            assert!(actions.is_empty(), "cell whitespace does not open media");
        }
        frame(vec![egui::Event::PointerMoved(idle.center())]);
        let halfway = frame(vec![]);
        assert_eq!(halfway.0, idle, "zoom retains frame and input bounds");
        assert!(halfway.3.width() < 1.0 && halfway.3.width() > 1.0 / 1.15);
        for _ in 0..40 {
            frame(vec![]);
        }
        let zoomed = frame(vec![]);
        assert_eq!(zoomed.0, idle);
        assert!((zoomed.3.width() - 1.0 / 1.15).abs() < 0.001);
        assert!(zoomed.3.center().distance(egui::pos2(0.5, 0.5)) < 0.001);
        let outside = egui::pos2(idle.right() + 2.0, idle.center().y);
        frame(vec![
            egui::Event::PointerMoved(outside),
            button(outside, true),
        ]);
        assert!(
            frame(vec![button(outside, false)]).2.is_empty(),
            "zoom adds no clickable area"
        );
        let inside = idle.center();
        frame(vec![
            egui::Event::PointerMoved(inside),
            button(inside, true),
        ]);
        let (_, _, actions, _) = frame(vec![button(inside, false)]);
        assert!(
            matches!(actions.as_slice(), [UiAction::OpenMedia(opened, true)] if opened == &path)
        );
    }
}

#[test]
fn gallery_video_geometry_excludes_transparent_padding_and_preserves_black_pixels() {
    let mut rgba = vec![0; 12 * 8 * 4];
    for y in 0..8 {
        for x in 4..7 {
            rgba[(y * 12 + x) * 4 + 3] = 255;
        }
    }
    let image = towavue_runtime_windows::PreviewImage {
        width: 12,
        height: 8,
        rgba: std::sync::Arc::new(rgba),
    };
    let uv = video_thumbnail_uv(&image);
    assert_eq!(
        uv,
        Rect::from_min_max(egui::pos2(4.0 / 12.0, 0.0), egui::pos2(7.0 / 12.0, 1.0))
    );
    let rect = gallery_thumbnail(
        Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(136.0)),
        egui::vec2(12.0, 8.0) * uv.size(),
        1.0,
    );
    assert!((rect.width() / rect.height() - 3.0 / 8.0).abs() < 0.001);
    assert!((rect.size().length() - layout::DIAMETER).abs() < 0.001);
}

#[test]
#[ignore = "requires hidden hardware D3D11; optional generated Gallery readbacks"]
fn gallery_grid_reaches_gpu_without_card_backgrounds() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::duration_tests::gallery_grid_reaches_gpu_without_card_backgrounds",
    ) else {
        return;
    };
    struct Trial {
        root: PathBuf,
        complete: bool,
    }
    impl winit::application::ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
            let window = event_loop
                .create_window(winit::window::Window::default_attributes().with_visible(false))
                .expect("hidden window");
            let mut renderer = towavue_runtime_windows::FrameRenderer::new(&window).expect("D3D11");
            for density in [1.0, 1.25, 2.0] {
                let context = crate::fonts::test_context();
                context.global_style_mut(crate::chrome::style);
                let mut strip = ThumbnailView::new(
                    PreviewCache::new(self.root.join("cache")).expect("cache"),
                    || {},
                )
                .expect("worker");
                let mut paths = Vec::new();
                let mut textures = Vec::new();
                for (index, size) in [
                    [160, 90],
                    [90, 160],
                    [128, 128],
                    [1, 320],
                    [320, 1],
                    [240, 100],
                    [100, 240],
                    [128, 128],
                    [160, 90],
                    [90, 160],
                    [240, 100],
                    [128, 128],
                ]
                .into_iter()
                .enumerate()
                {
                    let extension = if index == 11 { "wav" } else { "mp4" };
                    let path = self.root.join(format!("generated-{index}.{extension}"));
                    // Solid white represents a full-scale waveform envelope.
                    let color = if index == 11 {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(70 + index as u8 * 10, 115, 180)
                    };
                    let texture = context.load_texture(
                        format!("fixture-{index}"),
                        egui::ColorImage::filled(size, color),
                        egui::TextureOptions::LINEAR,
                    );
                    textures.push(texture.id());
                    strip.previews.insert(
                        path.clone(),
                        Ok((texture, Some(Duration::from_secs(65 + index as u64 * 360)))),
                    );
                    paths.push(path);
                }
                let width = (1160.0 * density) as u32;
                let height = (740.0 * density) as u32;
                renderer.resize_surface(width, height).expect("surface");
                let mut idle_bounds: Option<Rect> = None;
                let mut audio_hover: Option<Rect> = None;
                for frame in 0..32 {
                    let mut input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1160.0, 740.0),
                        )),
                        max_texture_side: Some(renderer.max_texture_side()),
                        time: Some(frame as f64 * 0.1),
                        focused: true,
                        ..Default::default()
                    };
                    input
                        .viewports
                        .entry(egui::ViewportId::ROOT)
                        .or_default()
                        .native_pixels_per_point = Some(density);
                    if frame >= 3 {
                        input.events.push(egui::Event::PointerMoved(if frame >= 16 {
                            audio_hover.expect("audio panel").center()
                        } else {
                            idle_bounds.expect("idle bounds").center()
                        }));
                    }
                    let output = context.run_ui(input, |ui| {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, crate::chrome::BACKGROUND);
                        crate::welcome::show(
                            ui,
                            &mut Default::default(),
                            ("", &mut None),
                            &paths,
                            true,
                            None,
                            |ui, _, _, _| {
                                strip.show_recent_with_policy(
                                    ui,
                                    &paths,
                                    (1, crate::thumbnail_menu::Scope::Gallery),
                                    true,
                                    &mut vec![],
                                    PreparationPolicy::Paused,
                                );
                                vec![crate::gallery_rail::Month {
                                    date: Some((2026, 9)),
                                    offset: 0.0,
                                }]
                            },
                        );
                    });
                    let bounds = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh) if mesh.texture_id == textures[0] => {
                                Some(mesh.calc_bounds())
                            }
                            _ => None,
                        })
                        .expect("first image");
                    let unhovered_bounds = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh) if mesh.texture_id == textures[2] => {
                                Some(mesh.calc_bounds())
                            }
                            _ => None,
                        })
                        .expect("unhovered image");
                    assert_eq!(output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if textures.contains(&mesh.texture_id))).count(), paths.len(), "all cards remain painted at frame {frame}");
                    let audio_index = output.shapes.iter().position(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == textures[11])).expect("audio waveform");
                    let egui::Shape::Rect(audio_background) = &output.shapes[audio_index - 1].shape
                    else {
                        panic!("audio background before waveform");
                    };
                    let audio_bounds = audio_background.rect;
                    audio_hover = Some(audio_bounds);
                    if frame == 2 {
                        idle_bounds = Some(bounds);
                    }
                    if frame == 7 {
                        let idle = idle_bounds.expect("idle frame");
                        assert_eq!(bounds.center(), idle.center());
                        // Clipping reconstructs fractional bounds through center/size math.
                        assert!(
                            bounds.min.distance(idle.min) * density < 0.001
                                && bounds.max.distance(idle.max) * density < 0.001,
                            "hover zoom stays inside the original frame: {bounds:?}, {idle:?}"
                        );
                    }
                    let rail_marker = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(shape)
                                if shape.fill == crate::chrome::FOREGROUND
                                    && shape.rect.width() == crate::gallery_rail::WIDTH
                                    && shape.rect.height() <= 1.01 =>
                            {
                                Some(shape.rect)
                            }
                            _ => None,
                        })
                        .expect("one-pixel rail marker");
                    renderer.clear([0.0, 0.0, 0.0, 1.0]).expect("clear");
                    renderer.render_ui(&context, output).expect("UI");
                    if frame == 2 || frame == 7 || frame == 31 {
                        let pixels = renderer.verification_surface_rgba().expect("readback");
                        // A square cell corner lies outside its inscribed thumbnail.
                        let at = |x: f32, y: f32| {
                            let start = (((y * density) as usize * width as usize)
                                + (x * density) as usize)
                                * 4;
                            &pixels[start..start + 4]
                        };
                        assert_eq!(at(66.0, 54.0), &crate::chrome::BACKGROUND.to_array());
                        let marker_x = rail_marker.center().x;
                        assert_eq!(
                            at(marker_x, rail_marker.center().y),
                            &crate::chrome::FOREGROUND.to_array(),
                            "header fade must not dim the rail"
                        );
                        for dy in [-1.0, 1.0] {
                            assert_ne!(
                                at(marker_x, rail_marker.center().y + dy / density),
                                &crate::chrome::FOREGROUND.to_array(),
                                "rail occupies exactly one physical row"
                            );
                        }
                        assert_eq!(
                            at(audio_bounds.center().x, audio_bounds.top() + 3.0),
                            &crate::chrome::BORDER.to_array()
                        );
                        assert_eq!(
                            at(audio_bounds.left() + 8.0, audio_bounds.center().y),
                            &crate::chrome::MUTED.to_array()
                        );
                        assert_eq!(
                            at(audio_bounds.left() + 8.0, audio_bounds.bottom() - 3.0),
                            &crate::chrome::BORDER.to_array()
                        );
                        if frame == 31 {
                            assert_eq!(
                                at(
                                    audio_bounds.center().x,
                                    audio_bounds.center().y - audio_bounds.height() * 0.36
                                ),
                                &crate::chrome::MUTED.to_array(),
                                "zoom expands waveform beyond its original two-thirds height"
                            );
                        }
                        assert_eq!(
                            at(bounds.center().x, bounds.center().y),
                            &[70, 115, 180, 255]
                        );
                        assert_eq!(
                            at(unhovered_bounds.center().x, unhovered_bounds.center().y),
                            &[90, 115, 180, 255],
                            "unhovered card remains visible at frame {frame}"
                        );
                        if let Some(directory) = std::env::var_os("TOWAVUE_REFERENCE_RENDER_DIR") {
                            std::fs::write(
                                PathBuf::from(directory)
                                    .join(format!("gallery-{frame}-{width}x{height}.rgba")),
                                pixels,
                            )
                            .expect("readback file");
                        }
                    }
                    renderer.present_surface().expect("Present");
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
    let mut trial = Trial {
        root,
        complete: false,
    };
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
fn strip_duration_stops_at_matching_left_inset() {
    let size = egui::vec2(40., 17.);
    for (width, left) in [(80., 36.), (48., 4.), (24., 4.)] {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 96.));
        let badge = duration_background(rect, size, true);
        assert_eq!(badge.left(), left);
        assert!(badge.center().x >= rect.center().x);
    }
}
