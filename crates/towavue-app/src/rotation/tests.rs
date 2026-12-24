use super::*;
use std::sync::mpsc;

mod modal_gpu;

#[test]
fn japanese_image_rotation_returns_an_edit_without_changing_history_during_preview() {
    use crate::localization::test_ui as ui;
    let Some(_root) = crate::tests::isolated_test_root(
        "rotation::tests::japanese_image_rotation_returns_an_edit_without_changing_history_during_preview",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let (mut app, _) = application();
        let context = app.ui_context.clone().expect("context");
        ui::configure_japanese(&context, density);
        let before = app.edits.clone();
        let mut dialog = app.capture_rotation().expect("image rotation");
        let size = egui::vec2(640.0, 600.0);
        let output = ui::settle(&context, size, |context| dialog.show(context));
        let area = context
            .memory(|memory| memory.area_rect("free-rotate-image"))
            .expect("dialog");
        assert!(
            area.width() < 340.0,
            "compact content must not reserve 400 points: {area:?}"
        );
        let node = &output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree")
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    == Some(
                        Text::RotationAngleInput
                            .in_language(crate::localization::Language::Japanese),
                    )
            })
            .expect("angle input")
            .1;
        let bounds = node.bounds().expect("bounds");
        let input = egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        );
        assert!((input.width() - 120.0).abs() <= 1.0 / density);
        assert!((input.height() - crate::chrome::INPUT_HEIGHT).abs() <= 1.0 / density);
        let dimensions = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().ends_with(" px") => Some(text),
                _ => None,
            })
            .expect("result dimensions below input");
        assert!(
            dimensions.pos.y >= input.bottom(),
            "dimensions occupy the following row"
        );
        assert!(
            (dimensions.pos.x - input.left()).abs() <= 1.0 / density,
            "dimensions align to the input's left edge"
        );
        ui::frame(
            &context,
            size,
            vec![ui::action(&output, "回転角度（度）", Some("-31.74"))],
            |context| dialog.show(context),
        );
        let compact = egui::vec2(320.0, 240.0);
        let output = ui::settle(&context, compact, |context| dialog.show(context));
        ui::visible_button(&output, "適用", compact, true);
        ui::visible_button(&output, "キャンセル", compact, true);
        let actions = ui::frame(
            &context,
            compact,
            vec![ui::action(&output, "適用", None)],
            |context| dialog.show(context),
        )
        .1;
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].expect("rotation").tenths(), -317);
        assert_eq!(app.edits, before);
    }
}

#[test]
fn video_resize_rejects_wrong_media_or_unavailable_source() {
    let (mut app, _) = application();
    app.image_view.selection = Some(UnitRect::FULL);
    app.image_view.zoom = ZoomMode::Custom(2.0);
    app.image_view.pan = (13.0, -7.0);
    let view = app.image_view;
    let edits = app.edits.clone();
    let resize = towavue_core::VideoResize::new(
        (96, 48),
        towavue_core::ResampleFilter::Lanczos,
        (64, 48),
        2.0,
    )
    .expect("resize");
    for kind in [MediaKind::Image, MediaKind::Video, MediaKind::Audio] {
        app.media_kind = Some(kind);
        app.push_visual_edit(EditOperation::ResizeVideo(resize));
        assert_eq!(app.edits, edits);
        assert_eq!(app.image_view, view);
    }
    assert_eq!(
        towavue_runtime_windows::video_edit_geometry(
            (64, 48),
            2.0,
            towavue_runtime_windows::VideoOrientation::default(),
            &[EditOperation::ResizeVideo(resize)],
            16384
        )
        .expect("GPU resize geometry"),
        (96, 48, 1.0)
    );
    let transformed = ImageTransform::new(
        (64, 48),
        &[
            EditOperation::ResizeVideo(resize),
            EditOperation::RotateClockwise,
        ],
    );
    assert_eq!(transformed.size, (48.0, 96.0));
    assert_eq!(transformed.pixel_aspect(2.0), 1.0);
    assert_eq!(
        transformed.uv,
        towavue_runtime_windows::VideoOrientation::default().source_uv()
    );
}

#[test]
fn video_rotation_rejects_missing_video_frame_without_changing_visual_state() {
    let (mut app, _) = application();
    app.media_kind = Some(MediaKind::Video);
    app.image_view.selection = Some(UnitRect::FULL);
    let view = app.image_view;
    app.push_visual_edit(EditOperation::RotateVideo(
        towavue_core::VideoRotation::new(317, (64, 48), 2.0).expect("rotation"),
    ));
    assert_eq!(app.image_view, view);
    assert!(app.edits.is_empty() && !app.image_edit_pending && app.rotation_dialog.is_none());
}

pub(super) fn application() -> (
    Application<impl Fn(AppEvent) + Send + Sync>,
    mpsc::Receiver<AppEvent>,
) {
    let (sender, events) = mpsc::channel();
    let mut app = Application::new(None, move |event| {
        let _ = sender.send(event);
    })
    .expect("app");
    let context = fonts::test_context();
    context.enable_accesskit();
    app.ui_context = Some(context.clone());
    app.shortcuts = shortcuts::defaults();
    let path = PathBuf::from("rotation-dialog.png");
    let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
    app.path = Some(path.clone());
    app.media_kind = Some(MediaKind::Image);
    app.displayed_tab = Some(tab);
    let source = Arc::new(DecodedImage {
        animation_plays: 0,
        format: "test",
        frames: vec![towavue_runtime_windows::DecodedImageFrame {
            width: 8,
            height: 6,
            rgba: (0..48_u8)
                .flat_map(|n| [n * 5, 240 - n * 5, 110, 255])
                .collect(),
            delay: Duration::ZERO,
        }],
    });
    app.image = Some(ImagePresentation::from_decoded(&context, &path, source).expect("image"));
    (app, events)
}

#[test]
fn repeated_rotation_steps_render_once_from_each_edit_baseline_and_fit_without_growing() {
    let (mut app, events) = application();
    let tab = app.tabs.active_id().expect("rotation test fixture");
    let original = app
        .image
        .as_ref()
        .expect("rotation test fixture")
        .decoded
        .clone();
    let finish = |app: &mut Application<_>| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.image_edit_pending {
            app.handle_app_event(
                events
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("rotation test fixture"),
            );
        }
        assert!(app.image_error.is_none());
    };
    for resized in [false, true] {
        let prefix = if resized {
            vec![EditOperation::Resize(
                towavue_core::ImageResize::new(13, 9, towavue_core::ResampleFilter::Nearest)
                    .expect("rotation test fixture"),
            )]
        } else {
            vec![]
        };
        if let Some(operation) = prefix.first() {
            app.push_visual_edit(*operation);
            finish(&mut app);
        }
        let size = app
            .image
            .as_ref()
            .expect("rotation test fixture")
            .dimensions();
        let baseline = app
            .image
            .as_ref()
            .expect("rotation test fixture")
            .decoded
            .clone();
        let mut expected_steps = Vec::new();
        for step in 1..=72 {
            app.image_view.zoom = ZoomMode::Custom(4.0);
            app.image_view.pan = (12.0, 7.0);
            if step % 2 == 0 {
                app.open_rotation();
                let dialog = app.rotation_dialog.as_mut().expect("rotation test fixture");
                dialog.angle = "5".into();
                let (token, value) = (dialog.token, dialog.value().expect("rotation test fixture"));
                app.finish_rotation(token, Some(value));
            } else {
                app.step_rotation(true);
            }
            finish(&mut app);
            let total = ((step * 50 + 1800) % 3600 - 1800) as i16;
            let mut expected = prefix.clone();
            if total != 0 {
                expected.push(EditOperation::RotateImage(
                    ImageRotation::new(total, size).expect("rotation test fixture"),
                ));
            }
            assert_eq!(app.edits[&tab].operations(), expected);
            let rendered = towavue_runtime_windows::render_image_edits(
                &original,
                &expected,
                &towavue_runtime_windows::Cancellation::default(),
            )
            .expect("rotation test fixture");
            let actual = &app.image.as_ref().expect("rotation test fixture").decoded;
            assert_eq!(actual.frames[0].rgba, rendered.frames[0].rgba);
            assert_eq!(
                app.image
                    .as_ref()
                    .expect("rotation test fixture")
                    .dimensions(),
                (rendered.frames[0].width, rendered.frames[0].height)
            );
            assert_eq!(app.image_view.zoom, ZoomMode::Fit);
            assert_eq!(app.image_view.pan, (0.0, 0.0));
            expected_steps.push(expected);
        }
        assert_eq!(
            app.image
                .as_ref()
                .expect("rotation test fixture")
                .decoded
                .frames[0]
                .rgba,
            baseline.frames[0].rgba
        );
        for expected in expected_steps[..71].iter().rev() {
            app.dispatch(CommandId::Undo);
            finish(&mut app);
            assert_eq!(app.edits[&tab].operations(), expected);
        }
        app.dispatch(CommandId::Undo);
        finish(&mut app);
        assert_eq!(app.edits[&tab].operations(), prefix);
    }
}

#[test]
fn fine_rotation_shortcuts_apply_one_raster_edit_and_preserve_undo_and_guards() {
    for (key, tenths) in [("Alt+R", 50), ("Alt+L", -50)] {
        let (mut app, events) = application();
        let tab = app.tabs.active_id().expect("tab");
        let source = app.image.as_ref().expect("source").decoded.clone();
        for guard in 0..3 {
            app.reading_mode = guard == 0;
            app.image_edit_pending = guard == 1;
            app.pending_guard = (guard == 2).then_some(GuardedAction::Exit);
            app.process_shortcut(key.parse().expect("fine rotation"));
            assert!(app.edits.is_empty());
        }
        app.reading_mode = false;
        app.image_edit_pending = false;
        app.pending_guard = None;
        app.process_shortcut(key.parse().expect("fine rotation"));
        let rotation = ImageRotation::new(tenths, (8, 6)).expect("rotation");
        assert_eq!(
            app.edits[&tab].operations(),
            &[EditOperation::RotateImage(rotation)]
        );
        assert!(app.rotation_dialog.is_none() && app.image_edit_pending);
        app.process_shortcut(key.parse().expect("pending rotation"));
        assert_eq!(
            app.edits[&tab].operations().len(),
            1,
            "no queued resampling backlog"
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.image_edit_pending {
            app.handle_app_event(
                events
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("materialized step"),
            );
        }
        assert!(app.image_error.is_none());
        assert_eq!(
            app.image.as_ref().expect("rotated").dimensions(),
            rotation.size()
        );
        app.process_shortcut("Ctrl+Z".parse().expect("Undo"));
        assert_eq!(
            app.image.as_ref().expect("original").decoded.frames[0].rgba,
            source.frames[0].rgba
        );
        assert!(!app.edits[&tab].is_dirty());
        app.process_shortcut("Ctrl+Shift+Z".parse().expect("Redo"));
        assert_eq!(
            app.edits[&tab].operations(),
            &[EditOperation::RotateImage(rotation)]
        );
    }
}

#[test]
fn opposite_free_rotations_restore_original_pixels_and_keep_individual_undo_steps() {
    for angle in [50, 317, -450, 900] {
        let (mut app, events) = application();
        let tab = app.tabs.active_id().expect("tab");
        let original = app.image.as_ref().expect("source").decoded.clone();
        let finish = |app: &mut Application<_>| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while app.image_edit_pending
                || (app.image_edit_baseline.is_some()
                    && app.image_edit_compared.is_none()
                    && app.edits.get(&tab).is_some_and(EditHistory::is_dirty))
            {
                app.handle_app_event(
                    events
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .expect("materialized rotation"),
                );
            }
            assert!(app.image_error.is_none());
        };
        for tenths in [angle, -angle] {
            app.dispatch(CommandId::FreeRotateImage);
            let dialog = app.rotation_dialog.as_mut().expect("rotation dialog");
            dialog.angle = format!("{:.1}", f64::from(tenths) / 10.0);
            let token = dialog.token;
            let rotation = dialog.value().expect("rotation geometry");
            app.handle_ui_action(UiAction::FinishRotation(token, Some(rotation)));
            finish(&mut app);
        }
        let restored = app.image.as_ref().expect("two raster edits");
        assert_eq!(restored.dimensions(), (8, 6));
        assert_eq!(restored.decoded.frames[0].rgba, original.frames[0].rgba);
        assert!(!app.edits[&tab].is_dirty());
        assert!(!app.title().contains(" *"));
        for _ in 0..2 {
            app.process_shortcut("Ctrl+Z".parse().expect("Undo shortcut"));
            finish(&mut app);
        }
        assert_eq!(app.image.as_ref().expect("original").dimensions(), (8, 6));
        assert_eq!(
            app.image.as_ref().expect("original").decoded.frames[0].rgba,
            original.frames[0].rgba
        );
        assert!(!app.edits[&tab].is_dirty());
        assert!(!app.title().contains(" *"));
    }
}

#[test]
fn numeric_rotation_dialog_validates_accessible_input_apply_and_escape_without_mutating_the_app() {
    let (mut app, _) = application();
    app.dispatch(CommandId::FreeRotateImage);
    let context = app.ui_context.clone().expect("context");
    let mut dialog = app.rotation_dialog.take().expect("dialog");
    let frame = |dialog: &mut RotationDialog, events| {
        let mut action = None;
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                action = dialog.show(ui.ctx());
            },
        );
        (action, output)
    };
    frame(&mut dialog, vec![]);
    let (_, output) = frame(&mut dialog, vec![]);
    let tree = output.platform_output.accesskit_update.expect("tree");
    let input = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Rotation angle in degrees"))
        .map(|(id, _)| *id)
        .expect("angle field");
    let set = |text: &str| crate::video_rotation::tests::numeric_access(input, text);
    let modal_width =
        || context.memory(|mem| mem.area_rect("free-rotate-image").expect("modal").width());
    let initial = modal_width();
    let long = "9".repeat(128);
    frame(&mut dialog, vec![egui::Event::Paste(long.clone())]);
    let (_, editing) = frame(&mut dialog, vec![]);
    assert_eq!(modal_width(), initial);
    assert!(
        editing
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, egui::Shape::Text(t)
        if t.galley.text() == long && t.pos.x < shape.clip_rect.left()
            && t.pos.x + t.galley.size().x <= shape.clip_rect.right() + 1.0))
    );
    for value in ["NaN", "inf"] {
        let before = dialog.angle.clone();
        let (action, _) = frame(&mut dialog, vec![set(value)]);
        assert!(action.is_none());
        assert_eq!(
            dialog.angle, before,
            "nonfinite numeric requests are rejected"
        );
    }
    for (value, expected) in [("180.1", 1800), ("-180.1", -1800)] {
        frame(&mut dialog, vec![set(value)]);
        assert_eq!(dialog.value().expect("clamped input").tenths(), expected);
    }
    let (_, output) = frame(&mut dialog, vec![set("31.74")]);
    assert_eq!(dialog.value().expect("rounded").tenths(), 317);
    let tree = output.platform_output.accesskit_update.expect("tree");
    let apply = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Apply"))
        .map(|(id, _)| *id)
        .expect("apply");
    let (action, _) = frame(
        &mut dialog,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: apply,
                data: None,
            },
        )],
    );
    assert_eq!(action.flatten().expect("apply").tenths(), 317);
    let (action, _) = frame(
        &mut dialog,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(action, Some(None));
    assert!(app.edits.is_empty());
    for angle in ["-180", "180", "0", "-0.04"] {
        dialog.angle = angle.into();
        assert!(dialog.value().is_some());
    }
    dialog.transform.size = (10000.0, 10000.0);
    dialog.angle = "45".into();
    assert!(dialog.value().is_none(), "expanded canvas exceeds budget");
}

#[test]
fn rotation_preview_mesh_preserves_view_scale_and_edited_source_uvs() {
    let transform = ImageTransform::new(
        (8, 6),
        &[
            EditOperation::Crop(PixelCrop {
                x: 1,
                y: 1,
                width: 6,
                height: 4,
            }),
            EditOperation::RotateClockwise,
            EditOperation::FlipHorizontal,
        ],
    );
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 200.0));
    let uv = transformed_image_mesh(egui::TextureId::Managed(0), rect, transform)
        .vertices
        .into_iter()
        .map(|v| v.uv)
        .collect::<Vec<_>>();
    for angle in [-1800, -900, -317, -1, 0, 1, 317, 900, 1800] {
        let mesh = rotated_mesh(egui::TextureId::Managed(0), rect, transform, angle);
        assert_eq!(mesh.vertices.iter().map(|v| v.uv).collect::<Vec<_>>(), uv);
        assert!(
            ((mesh.vertices[3].pos - mesh.vertices[0].pos).length() - rect.width()).abs() < 0.001
        );
        assert!(
            ((mesh.vertices[12].pos - mesh.vertices[0].pos).length() - rect.height()).abs() < 0.001
        );
        assert!((mesh.calc_bounds().center() - rect.center()).length() < 0.001);
        let actual = (mesh.vertices[3].pos - mesh.vertices[0].pos).normalized();
        let (sin, cos) = (f32::from(angle) / 10.0).to_radians().sin_cos();
        assert!(
            (actual - egui::vec2(cos, sin)).length() < 0.001,
            "clockwise preview at {angle}"
        );
    }
}

#[test]
fn rotation_dialog_rejects_changed_context_and_unavailable_sources() {
    for case in 0..12 {
        let (mut app, _) = application();
        app.dispatch(CommandId::FreeRotateImage);
        let token = app.rotation_dialog.as_ref().expect("dialog").token;
        let mut value = ImageRotation::new(317, (8, 6)).expect("value");
        match case {
            0 => {
                app.tabs
                    .open_new(PathBuf::from("other.png"), MediaKind::Image);
            }
            1 => app.media_generation += 1,
            2 => app.image_edit_generation += 1,
            3 => app.path = Some(PathBuf::from("other.png")),
            4 => app.image = None,
            5 => app.reading_mode = true,
            6 => app.image_edit_pending = true,
            7 => app.image_error = Some("test failure".into()),
            8 => app.media_kind = Some(MediaKind::Video),
            9 => {
                let tab = app.tabs.active().expect("tab").id;
                app.edits
                    .entry(tab)
                    .or_default()
                    .push(EditOperation::FlipHorizontal, MediaKind::Image);
            }
            10 => value = ImageRotation::new(317, (6, 8)).expect("wrong geometry"),
            11 => app.image = application().0.image.take(),
            _ => unreachable!(),
        }
        let edits = app.edits.clone();
        let view = app.image_view;
        app.handle_ui_action(UiAction::FinishRotation(token, Some(value)));
        assert!(app.rotation_dialog.is_none(), "case {case}");
        assert_eq!(app.edits, edits, "case {case}");
        assert_eq!(app.image_view, view, "case {case}");
    }
    for case in 0..6 {
        let (mut app, _) = application();
        match case {
            0 => app.image = None,
            1 => app.reading_mode = true,
            2 => app.image_edit_pending = true,
            3 => app.image_error = Some("test failure".into()),
            4 => app.media_kind = Some(MediaKind::Video),
            5 => app.media_kind = Some(MediaKind::Audio),
            _ => unreachable!(),
        }
        app.dispatch(CommandId::FreeRotateImage);
        assert!(app.rotation_dialog.is_none(), "case {case}");
        assert!(app.edits.is_empty());
    }
}

#[test]
fn compact_rotation_dialog_scrolls_to_apply_and_cancel_controls() {
    let (mut app, _) = application();
    app.dispatch(CommandId::FreeRotateImage);
    let mut dialog = app.rotation_dialog.take().expect("dialog");
    let context = app.ui_context.clone().expect("context");
    let frame = |dialog: &mut RotationDialog, events| {
        let mut action = None;
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 300.0),
                )),
                events,
                ..Default::default()
            },
            |ui| action = dialog.show(ui.ctx()),
        );
        (
            action,
            output.platform_output.accesskit_update.expect("tree"),
        )
    };
    frame(&mut dialog, vec![]);
    for _ in 0..12 {
        frame(
            &mut dialog,
            vec![
                egui::Event::PointerMoved(egui::pos2(160.0, 150.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    delta: egui::vec2(0.0, -150.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let (_, tree) = frame(&mut dialog, vec![]);
    for label in ["Apply", "Cancel"] {
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .expect("button");
        let bounds = node.bounds().expect("bounds");
        assert!(
            bounds.x0 >= 0.0 && bounds.x1 <= 320.0 && bounds.y0 >= 0.0 && bounds.y1 <= 300.0,
            "{label}: {bounds:?}"
        );
    }
    let cancel = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Cancel"))
        .expect("cancel")
        .0;
    let (action, _) = frame(
        &mut dialog,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: cancel,
                data: None,
            },
        )],
    );
    assert_eq!(action, Some(None));
}

#[test]
fn rotation_modal_routes_keyboard_and_drag_input_and_restores_selection_focus() {
    let (mut app, _) = application();
    let context = app.ui_context.clone().expect("context");
    let frame = |app: &mut Application<_>, events| {
        let mut actions = Vec::new();
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.draw_ui(ui, &mut actions),
        );
        for action in actions {
            app.handle_ui_action(action);
        }
        output.platform_output.accesskit_update.expect("tree")
    };
    app.image_view.selection = Some(UnitRect::FULL);
    frame(&mut app, vec![]);
    selection::focus_first(&context, app.selection_identity());
    frame(&mut app, vec![]);
    let focus = context
        .memory(|memory| memory.focused())
        .expect("selection focus");
    assert!(selection::has_focus(&context));
    app.process_shortcut("Ctrl+Shift+R".parse().expect("shortcut"));
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let tree = frame(
        &mut app,
        vec![
            key(
                egui::Key::A,
                egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..egui::Modifiers::NONE
                },
            ),
            egui::Event::Text("-31.7".into()),
        ],
    );
    assert_eq!(
        app.rotation_dialog
            .as_ref()
            .expect("dialog")
            .value()
            .expect("angle")
            .tenths(),
        -317
    );
    let (slider, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == egui::accesskit::Role::SpinButton
                && node.label() == Some("Rotation angle in degrees")
        })
        .expect("slider");
    let bounds = node.bounds().expect("slider bounds");
    frame(
        &mut app,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: *slider,
                data: Some(egui::accesskit::ActionData::NumericValue(45.0)),
            },
        )],
    );
    assert_eq!(
        app.rotation_dialog
            .as_ref()
            .expect("dialog")
            .value()
            .expect("slider angle")
            .tenths(),
        450
    );
    context.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    frame(&mut app, vec![]);
    let pos = egui::pos2(
        ((bounds.x0 + bounds.x1) * 0.5) as f32,
        ((bounds.y0 + bounds.y1) * 0.5) as f32,
    );
    frame(
        &mut app,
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
    let moved = pos + egui::vec2(-60.0, 0.0);
    frame(&mut app, vec![egui::Event::PointerMoved(moved)]);
    frame(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: moved,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(
        app.rotation_dialog
            .as_ref()
            .expect("dialog")
            .value()
            .expect("dragged angle")
            .tenths()
            < 450
    );
    assert!(app.edits.is_empty());
    frame(
        &mut app,
        vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
    );
    assert!(app.rotation_dialog.is_none());
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert_eq!(context.memory(|memory| memory.focused()), Some(focus));
    assert!(app.edits.is_empty());
    assert_eq!(app.image_view.selection, Some(UnitRect::FULL));
    {
        let overlay = CommandId::ToggleCommandPalette;
        app.dispatch(overlay);
        frame(&mut app, vec![]);
        app.dispatch(CommandId::FreeRotateImage);
        assert!(!app.palette_open);
        assert_eq!(app.guard_return_focus.map(|(_, id)| id), Some(focus));
        frame(&mut app, vec![]);
        frame(
            &mut app,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        assert!(app.rotation_dialog.is_none());
        assert_eq!(context.memory(|memory| memory.focused()), Some(focus));
        assert!(app.edits.is_empty());
    }
}

#[test]
fn rotation_dialog_commit_is_atomic_cancel_and_identity_preserve_state_and_old_tokens_cannot_apply()
{
    let (mut app, events) = application();
    let tab = app.tabs.active().expect("tab").id;
    app.push_visual_edit(EditOperation::RotateClockwise);
    app.image_view.selection = Some(UnitRect::FULL);
    app.image_view.zoom = ZoomMode::Custom(2.0);
    app.image_view.pan = (13.0, -7.0);
    let view = app.image_view;
    let history = app.edits.clone();
    for zero in [false, true] {
        app.process_shortcut("Ctrl+Shift+R".parse().expect("shortcut"));
        let dialog = app.rotation_dialog.as_ref().expect("dialog");
        let token = dialog.token;
        let identity = dialog.value().expect("zero");
        assert_eq!(identity.source_size(), (6, 8));
        app.handle_ui_action(UiAction::FinishRotation(token, zero.then_some(identity)));
        assert!(app.rotation_dialog.is_none());
        assert_eq!(app.image_view, view);
        assert_eq!(app.edits, history);
    }
    app.dispatch(CommandId::FreeRotateImage);
    let stale = app.rotation_dialog.as_ref().expect("dialog").token;
    app.handle_ui_action(UiAction::FinishRotation(stale, None));
    app.dispatch(CommandId::FreeRotateImage);
    let token = app.rotation_dialog.as_ref().expect("dialog").token;
    let value = ImageRotation::new(317, (6, 8)).expect("value");
    app.handle_ui_action(UiAction::FinishRotation(stale, Some(value)));
    assert_eq!(
        app.rotation_dialog
            .as_ref()
            .expect("new dialog retained")
            .token,
        token
    );
    app.dispatch(CommandId::CloseTab);
    app.request_guarded(GuardedAction::Exit);
    assert!(app.rotation_dialog.is_some() && app.pending_guard.is_none());
    app.handle_ui_action(UiAction::FinishRotation(token, Some(value)));
    assert!(app.rotation_dialog.is_none() && app.image_edit_pending);
    assert_eq!(
        app.edits[&tab].operations(),
        &[
            EditOperation::RotateClockwise,
            EditOperation::RotateImage(value)
        ]
    );
    assert!(app.image_view.selection.is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.image_edit_pending {
        app.handle_app_event(
            events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("materialized"),
        );
    }
    assert!(app.image_materialized && app.image_error.is_none());
    assert_eq!(
        app.image.as_ref().expect("image").dimensions(),
        value.size()
    );
    let committed = app.edits.clone();
    app.handle_ui_action(UiAction::FinishRotation(token, Some(value)));
    assert_eq!(app.edits, committed);
    app.dispatch(CommandId::Undo);
    assert_eq!(
        app.edits[&tab].operations(),
        &[EditOperation::RotateClockwise]
    );
}

#[test]
fn image_edit_modals_use_the_media_preview_and_keep_cancel_apply_and_undo_consistent() {
    let Some(_root) = crate::tests::isolated_test_root(
        "rotation::tests::image_edit_modals_use_the_media_preview_and_keep_cancel_apply_and_undo_consistent",
    ) else {
        return;
    };
    use crate::video_rotation::tests::{access, node};
    for density in [1.0, 1.25, 2.0] {
        for resize in [false, true] {
            for compact in [false, true] {
                let (mut app, events) = application();
                let context = app.ui_context.clone().expect("context");
                context.set_pixels_per_point(density);
                let size = if compact {
                    egui::vec2(320.0, 240.0)
                } else {
                    egui::vec2(960.0, 708.0)
                };
                let frame = |app: &mut Application<_>, input| {
                    let mut actions = Vec::new();
                    let output = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            events: input,
                            ..Default::default()
                        },
                        |ui| {
                            app.draw_ui(ui, &mut actions);
                            if context.current_pass_index() == 0 {
                                context.request_discard("image modal placement control");
                            }
                        },
                    );
                    for action in actions {
                        app.handle_ui_action(action);
                    }
                    output
                };
                app.push_visual_edit(EditOperation::FlipHorizontal);
                app.image_view.zoom = ZoomMode::Custom(90.0);
                app.image_view.pan = (19.0, -13.0);
                app.image_view.selection = Some(UnitRect::FULL);
                let texture = app.image.as_ref().expect("image").texture.id();
                let meshes = |output: &egui::FullOutput| {
                    output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                                Some((shape.clip_rect, mesh.clone()))
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                };
                for _ in 0..3 {
                    frame(&mut app, vec![]);
                }
                let baseline = meshes(&frame(&mut app, vec![]));
                assert_eq!(baseline.len(), 1);
                let view = app.image_view;
                let history = app.edits.clone();
                let decoded = app.image.as_ref().expect("original").decoded.clone();
                let command = if resize {
                    CommandId::ResizeImage
                } else {
                    CommandId::FreeRotateImage
                };
                let modal_id = if resize {
                    "resize-image"
                } else {
                    "free-rotate-image"
                };
                let apply = "Apply";
                app.dispatch(command);
                for _ in 0..3 {
                    frame(&mut app, vec![]);
                }
                let tree = frame(&mut app, vec![])
                    .platform_output
                    .accesskit_update
                    .expect("tree");
                if resize {
                    frame(
                        &mut app,
                        vec![access(node(&tree, "Keep aspect ratio"), None)],
                    );
                    frame(
                        &mut app,
                        vec![access(node(&tree, "Width in pixels"), Some("20"))],
                    );
                    frame(
                        &mut app,
                        vec![access(node(&tree, "Height in pixels"), Some("4"))],
                    );
                } else {
                    frame(
                        &mut app,
                        vec![crate::video_rotation::tests::numeric_access(
                            node(&tree, "Rotation angle in degrees"),
                            "31.7",
                        )],
                    );
                }
                for _ in 0..3 {
                    frame(&mut app, vec![]);
                }
                let preview_output = frame(&mut app, vec![]);
                let preview = meshes(&preview_output);
                assert_eq!(
                    preview.len(),
                    1,
                    "one preview replaces the image, with no duplicate inside the panel"
                );
                assert_eq!(
                    preview[0]
                        .1
                        .vertices
                        .iter()
                        .map(|v| v.uv)
                        .collect::<Vec<_>>(),
                    baseline[0]
                        .1
                        .vertices
                        .iter()
                        .map(|v| v.uv)
                        .collect::<Vec<_>>(),
                    "existing source sampling and flip mapping survive preview"
                );
                if resize {
                    let bounds = preview[0].1.calc_bounds();
                    assert!((bounds.width() / bounds.height() - 5.0).abs() < 0.001);
                    assert!(preview[0].0.expand(0.1).contains_rect(bounds));
                } else {
                    let edge = preview[0].1.vertices[3].pos - preview[0].1.vertices[0].pos;
                    assert!((edge.angle().to_degrees() - 31.7).abs() < 0.01);
                    assert!(
                        (edge.length()
                            - (baseline[0].1.vertices[3].pos - baseline[0].1.vertices[0].pos)
                                .length())
                        .abs()
                            < 0.01
                    );
                }
                let panel = context
                    .memory(|memory| memory.area_rect(modal_id))
                    .expect("panel");
                let media = preview[0].0;
                assert!(
                    media.expand(0.1).contains_rect(panel),
                    "panel={panel:?}, media={media:?}"
                );
                assert!(
                    (media.right() - panel.right()).abs() <= 9.0
                        && (media.bottom() - panel.bottom()).abs() <= 9.0,
                    "preview controls anchor at bottom right"
                );
                assert_eq!(app.image_view, view);
                assert_eq!(app.edits, history);
                assert!(Arc::ptr_eq(
                    &app.image.as_ref().expect("preview source").decoded,
                    &decoded
                ));
                assert!(!app.image_edit_pending);
                let cancel = node(
                    preview_output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("tree"),
                    "Cancel",
                );
                frame(&mut app, vec![access(cancel, None)]);
                assert!(app.rotation_dialog.is_none() && app.resize_dialog.is_none());
                assert_eq!(app.image_view, view);
                assert_eq!(app.edits, history);
                assert_eq!(
                    meshes(&frame(&mut app, vec![])),
                    baseline,
                    "Cancel restores the exact prior presentation"
                );
                if compact {
                    continue;
                }
                app.dispatch(command);
                for _ in 0..3 {
                    frame(&mut app, vec![]);
                }
                let tree = frame(&mut app, vec![])
                    .platform_output
                    .accesskit_update
                    .expect("tree");
                if resize {
                    frame(
                        &mut app,
                        vec![access(node(&tree, "Keep aspect ratio"), None)],
                    );
                    frame(
                        &mut app,
                        vec![access(node(&tree, "Width in pixels"), Some("20"))],
                    );
                    frame(
                        &mut app,
                        vec![access(node(&tree, "Height in pixels"), Some("4"))],
                    );
                } else {
                    frame(
                        &mut app,
                        vec![crate::video_rotation::tests::numeric_access(
                            node(&tree, "Rotation angle in degrees"),
                            "31.7",
                        )],
                    );
                }
                let output = frame(&mut app, vec![]);
                let preview = meshes(&output);
                let apply = node(
                    output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("tree"),
                    apply,
                );
                frame(&mut app, vec![access(apply, None)]);
                assert!(app.image_edit_pending);
                for _ in 0..3 {
                    assert_eq!(
                        meshes(&frame(&mut app, vec![])),
                        preview,
                        "Apply holds the on-media preview until resampled pixels arrive"
                    );
                }
                let deadline = Instant::now() + Duration::from_secs(10);
                while app.image_edit_pending {
                    app.handle_app_event(
                        events
                            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                            .expect("materialized edit"),
                    );
                }
                assert!(app.image_error.is_none());
                let id = app.tabs.active_id().expect("tab");
                assert_eq!(
                    app.edits[&id].operations().len(),
                    history[&id].operations().len() + 1
                );
                let expected = if resize {
                    (20, 4)
                } else {
                    ImageRotation::new(317, (8, 6)).expect("angle").size()
                };
                assert_eq!(app.image.as_ref().expect("result").dimensions(), expected);
                app.dispatch(CommandId::Undo);
                while app.image_edit_pending {
                    app.handle_app_event(
                        events.recv_timeout(Duration::from_secs(10)).expect("Undo"),
                    );
                }
                assert_eq!(app.edits[&id].operations(), history[&id].operations());
                assert_eq!(
                    app.image.as_ref().expect("restored source").decoded.frames[0].rgba,
                    decoded.frames[0].rgba
                );
            }
        }
    }
}
