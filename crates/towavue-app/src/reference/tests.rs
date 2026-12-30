use super::*;
use CommandId::*;
use egui::{pos2, vec2};

pub(super) fn pixels(w: u32, h: u32) -> Arc<DecodedImage> {
    Arc::new(DecodedImage {
        format: "bmp",
        animation_plays: 1,
        frames: vec![towavue_runtime_windows::DecodedImageFrame {
            width: w,
            height: h,
            delay: Duration::ZERO,
            rgba: vec![200; (w * h * 4) as usize],
        }],
    })
}

fn view() -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))
}

#[test]
fn batches_share_pixels_and_history_is_independent_of_the_camera() {
    let mut scene = Scene::default();
    let p = pixels(80, 120);
    scene.add(
        vec![p.clone(), p.clone(), pixels(140, 80)],
        Some(Pos2::ZERO),
        view(),
        None,
    );
    assert_eq!(scene.retained_bytes(), (80 * 120 + 140 * 80) * 4);
    let first = scene.layers[0].pose;
    for (idx, l) in scene.layers.iter().enumerate() {
        assert!(
            !scene
                .layers
                .iter()
                .skip(idx + 1)
                .any(|other| other.pose.bounds().intersects(l.pose.bounds()))
        );
    }
    scene.selected.remove(&1);
    scene.change(FlipHorizontal);
    scene.change(RotateFineClockwise);
    scene.change(ArrangeReference);
    assert!(scene.layers[0].pose == first);
    let anchor = pos2(108., 245.);
    let world = scene.camera.world(view(), anchor);
    scene.camera.zoom_at(view(), anchor, 1.6);
    assert!(scene.camera.world(view(), anchor).distance(world) < 0.001);
    let zoom = scene.camera.zoom;
    scene.fit(view(), true);
    scene.fit(view(), true);
    assert_eq!(scene.camera.zoom, zoom);
    scene.change(RemoveReference);
    assert_eq!(scene.layers.len(), 1);
    scene.history(false);
    assert_eq!(scene.layers.len(), 3);
    assert!(scene.selected.is_empty());
    assert_eq!(scene.camera.zoom, zoom);
    assert!(Arc::ptr_eq(
        &p,
        &scene.layers[1].image.original().upgrade().expect("source")
    ));
    scene.history(true);
    assert_eq!(scene.layers.len(), 1);
    scene.history(false);
    for _ in 0..4 {
        scene.history(false);
    }
    assert!(scene.layers.is_empty());
    scene.history(true);
    assert!(scene.selected.is_empty());
}

#[test]
fn opacity_steps_preserve_selection_differences_and_skip_noop_history() {
    let mut s = Scene::default();
    s.add(vec![pixels(8, 8); 3], None, view(), None);
    s.selected = [1, 3].into_iter().collect();
    s.layers[2].opacity = 0.02;
    s.change(DecreaseReferenceOpacity);
    let values = |s: &Scene| s.layers.iter().map(|l| l.opacity).collect::<Vec<_>>();
    assert_eq!(values(&s), [0.95, 1., 0.]);
    s.history(false);
    assert_eq!(values(&s), [1., 1., 0.02]);
    s.history(true);
    s.selected = [1].into_iter().collect();
    s.change(IncreaseReferenceOpacity);
    s.change(IncreaseReferenceOpacity);
    assert_eq!(values(&s), [1., 1., 0.]);
    s.history(false);
    assert_eq!(values(&s), [0.95, 1., 0.]);
}

#[test]
fn center_insert_preserves_old_layers_and_explicit_drops_keep_the_pointer_anchor() {
    let mut s = Scene::default();
    s.add(vec![pixels(400, 200)], None, view(), None);
    let first = s.layers[0].pose;
    s.add(vec![pixels(300, 200)], None, view(), None);
    assert!(first == s.layers[0].pose);
    assert!(!first.bounds().intersects(s.layers[1].pose.bounds()));
    let p = pos2(61., 24.);
    s.add(vec![pixels(120, 140)], Some(p), view(), None);
    assert!(s.layers[2].pose.center.distance(p) < 0.001);
    s.selected = [1, 3].into_iter().collect();
    s.change(ReferenceFront);
    let order = |s: &Scene| s.layers.iter().map(|l| l.id).collect::<Vec<_>>();
    assert_eq!(order(&s), [2, 1, 3]);
    s.history(false);
    assert_eq!(order(&s), [1, 2, 3]);
    s.history(true);
    assert_eq!(order(&s), [2, 1, 3]);
    s.change(RemoveReference);
    assert_eq!(order(&s), [2]);
    s.history(false);
    s.selected.insert(2);
    s.history(true);
    assert_eq!(s.selected, [2].into_iter().collect());
    s.history(false);
    assert_eq!(s.selected, [2].into_iter().collect());
    assert_eq!(order(&s), [2, 1, 3]);
}

#[test]
fn transform_raises_selected_layers_in_one_undo_step() {
    let mut s = Scene::default();
    for _ in 0..3 {
        s.add(vec![pixels(80, 40)], Some(Pos2::ZERO), view(), None);
    }
    s.selected = [1, 2].into_iter().collect();
    let order = |s: &Scene| s.layers.iter().map(|l| l.id).collect::<Vec<_>>();
    let revision = s.revision;
    s.change(ResetReferenceTransform);
    assert_eq!(s.revision, revision);
    s.change(RotateClockwise);
    assert_eq!(order(&s), [3, 1, 2]);
    s.history(false);
    assert_eq!(s.revision, revision);
    assert_eq!(order(&s), [1, 2, 3]);
    s.history(true);
    assert_eq!(order(&s), [3, 1, 2]);
}

#[test]
fn topmost_hit_follows_z_order_and_rotated_source_pixels() {
    let mut s = Scene::default();
    for _ in 0..2 {
        s.add(vec![pixels(240, 160)], Some(Pos2::ZERO), view(), None);
    }
    assert_eq!(s.hit(Pos2::ZERO), Some(2));
    s.change(ReferenceBack);
    assert_eq!(s.hit(Pos2::ZERO), Some(1));
    s.history(false);
    assert_eq!(s.hit(Pos2::ZERO), Some(2));
    s.change(RemoveReference);
    s.layers[0].pose.rotate(std::f32::consts::FRAC_PI_4);
    let pose = s.layers[0].pose;
    assert_eq!(s.hit(pose.bounds().min), None);
    let p = pos2(80., 32.);
    assert!(pose.pixel(pose.point(p)).distance(p) < 0.001);
    assert!(!pose.intersects(Rect::from_center_size(pose.bounds().min, Vec2::splat(3.))));
}

fn frame<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &mut Application<N>,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let context = app.ui_context.clone().expect("context");
    context.run_ui(
        egui::RawInput {
            screen_rect: Some(view()),
            events,
            ..Default::default()
        },
        |ui| {
            app.draw_reference(ui, &mut Vec::new());
        },
    )
}
fn button(p: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn reference_pointer_gestures_commit_once_and_escape_restores_the_live_preview() {
    let Some(_root) = crate::tests::isolated_test_root(
        "reference::tests::reference_pointer_gestures_commit_once_and_escape_restores_the_live_preview",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(crate::fonts::test_context());
    app.dispatch(OpenReference);
    app.reference_pixels(pixels(200, 100));
    let pos = view().center();
    frame(&mut app, vec![egui::Event::PointerMoved(pos)]);
    let dest = pos + vec2(50., 30.);
    frame(&mut app, vec![button(pos, true)]);
    frame(&mut app, vec![egui::Event::PointerMoved(dest)]);
    assert_ne!(app.reference.scene.layers[0].pose.center, Pos2::ZERO);
    assert!(app.dismiss_overlay_or_fullscreen());
    assert_eq!(app.reference.scene.layers[0].pose.center, Pos2::ZERO);
    frame(&mut app, vec![button(dest, false)]);
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(pos), button(pos, true)],
    );
    frame(&mut app, vec![egui::Event::PointerMoved(dest)]);
    frame(&mut app, vec![button(dest, false)]);
    assert_ne!(app.reference.scene.layers[0].pose.center, Pos2::ZERO);
    app.dispatch(Undo);
    assert_eq!(app.reference.scene.layers[0].pose.center, Pos2::ZERO);
    app.dispatch(RotateClockwise);
    app.dispatch(ApplyCrop);
    assert_eq!(app.reference.canvas_size(), Some((100, 200)));
    let a = pos - vec2(35., 50.);
    let b = pos + vec2(35., 50.);
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(a), button(a, true)],
    );
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(b), button(b, false)],
    );
    assert_eq!(
        app.reference.scene.layers[0].pose.crop.size(),
        vec2(200., 100.)
    );
    assert!(
        app.reference
            .surface
            .crop
            .is_some_and(|crop| crop.selection.is_some())
    );
    let status = app.status_info();
    assert!(matches!(
        status.fields[0].action,
        Some(status_info::Action::Palette("selection"))
    ));
    assert!(status.fields[0].text.starts_with("Selection(XY:"));
    assert_eq!(
        status.fields[1].action,
        Some(status_info::Action::ResetCanvas)
    );
    assert!(status.fields.iter().any(|f| matches!(
        f.action,
        Some(status_info::Action::Command(ToggleImageInterpolation))
    )));
    app.dispatch(ApplyCrop);
    assert!(app.reference.surface.crop.is_none());
    let crop = app.reference.scene.layers[0].pose.crop;
    assert!(crop.width() < 200. && crop.height() < 100. && crop.is_positive());
    app.dispatch(Undo);
    assert_eq!(
        app.reference.scene.layers[0].pose.crop.size(),
        vec2(200., 100.)
    );
    app.dispatch(ApplyCrop);
    assert!(app.dismiss_overlay_or_fullscreen());
    assert!(app.reference.surface.crop.is_none());
}

#[test]
fn shift_move_snaps_nearby_edges_and_corners_with_a_zoom_independent_threshold() {
    let mut scene = Scene::default();
    scene.add(
        vec![pixels(100, 100), pixels(100, 100)],
        Some(Pos2::ZERO),
        view(),
        None,
    );
    scene.layers[0].pose.center = pos2(50., 50.);
    scene.layers[1].pose.center = pos2(250., 50.);
    scene.selected.remove(&scene.layers[0].id);
    let bounds = scene.bounds(true);
    assert_eq!(scene.snap(bounds, vec2(-96., 4.)), vec2(-100., 0.));
    assert_eq!(scene.snap(bounds, vec2(-96., 97.)), vec2(-100., 100.));
    assert_eq!(scene.snap(bounds, vec2(-96., 200.)), vec2(-96., 200.));
    assert_eq!(scene.snap(bounds, vec2(-95., 5.)), vec2(-95., 5.));
    scene.camera.zoom = 2.;
    assert_eq!(scene.snap(bounds, vec2(-96., 4.)), vec2(-96., 4.));
    assert_eq!(scene.snap(bounds, vec2(-98., 2.)), vec2(-100., 0.));
    let mut board = Board {
        scene,
        ..Default::default()
    };
    assert_eq!(board.canvas_size(), Some((300, 100)));
    assert_eq!(
        board
            .selection_status(localization::Language::English)
            .as_deref(),
        Some("Selection(XY:200,0 · 100×100px · 0°)")
    );
    board.scene.layers[1].pose.center.x -= 100.;
    assert_eq!(board.canvas_size(), Some((200, 100)));
}

#[test]
fn folder_navigation_uses_recent_path_and_never_imports_a_directory() {
    let Some(root) = crate::tests::isolated_test_root(
        "reference::tests::folder_navigation_uses_recent_path_and_never_imports_a_directory",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(crate::fonts::test_context());
    app.dispatch(OpenReference);
    let recent = root.join("recent");
    let other = root.join("other");
    for dir in [&recent, &other] {
        std::fs::create_dir(dir).expect("folder");
        crate::tab_transfer::tests::bitmap(&dir.join("inside.bmp"));
    }
    app.recent_folders = vec![recent.clone(), other.clone()];
    assert_eq!(app.file_search_root(), None);
    app.open_reference_browser();
    app.switch_thumbnail_source();
    assert!(app.gallery_view_active());
    app.close_thumbnail_view();
    app.handle_recent_action(menu::RecentAction::Open(
        recent.clone(),
        towavue_runtime_windows::RecentKind::Folder,
        menu::OpenTarget::Replace,
    ));
    let end = Instant::now() + Duration::from_secs(15);
    while app.pending_folder.is_some() {
        assert!(Instant::now() < end, "initial folder enumeration");
        app.finish_folder_load();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.file_search_root(), Some(recent.as_path()));
    app.dispatch(SearchCurrentFiles);
    assert!(app.palette_open);
    app.cancel_command_overlay();
    for (command, expected) in [
        (None, &other),
        (Some(HistoryBack), &recent),
        (Some(HistoryForward), &other),
    ] {
        if let Some(command) = command {
            app.dispatch(command);
        } else {
            app.handle_recent_action(menu::RecentAction::Open(
                other.clone(),
                towavue_runtime_windows::RecentKind::Folder,
                menu::OpenTarget::Replace,
            ));
        }
        let end = Instant::now() + Duration::from_secs(15);
        while app.pending_folder.is_some() {
            app.finish_folder_load();
            assert!(Instant::now() < end, "folder enumeration");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.thumbnail_view_open && !app.gallery_view_active());
        assert_eq!(app.file_search_root(), Some(expected.as_path()));
        assert!(!app.reference.pending());
        app.close_thumbnail_view();
    }
    app.dispatch(ToggleGalleryView);
    assert!(app.gallery_view_active());
    app.dispatch(HistoryBack);
    while app.pending_folder.is_some() {
        assert!(Instant::now() < end, "history enumeration");
        app.finish_folder_load();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.reference_folder(), Some(recent.as_path()));
    assert!(app.gallery_view_active());
    app.enqueue_dropped_path(recent.clone());
    app.seal_dropped_paths();
    assert!(app.thumbnail_view_open && !app.gallery_view_active());
    assert!(!app.reference.pending());
    assert!(matches!(
        app.pending_folder,
        Some((_, FolderIntent::OpenReplacing(..)))
    ));
}

#[test]
fn reference_tab_keeps_snapshots_after_source_removal_and_rejects_late_batches() {
    let Some(root) = crate::tests::isolated_test_root(
        "reference::tests::reference_tab_keeps_snapshots_after_source_removal_and_rejects_late_batches",
    ) else {
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = Application::new(None, move |event| {
        let _ = tx.send(event);
    })
    .expect("app");
    let ctx = crate::fonts::test_context();
    app.ui_context = Some(ctx.clone());
    app.shortcuts = shortcuts::defaults();
    app.dispatch(OpenReference);
    let id = app.tabs.reference().expect("board");
    app.dispatch(OpenReference);
    assert_eq!(app.tabs.len(), 3);
    assert_ne!(app.tabs.reference(), Some(id));
    app.dispatch(CloseTab);
    assert_eq!(app.tabs.reference(), Some(id));
    assert!(app.tabs.active().is_none() && app.reference_active());
    let path = root.join("ref.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    app.enqueue_dropped_path(path.clone());
    app.enqueue_dropped_path(path.clone());
    app.seal_dropped_paths();
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.reference.busy {
        let event = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("import");
        if matches!(event, AppEvent::ReferenceLoaded(..)) {
            app.handle_app_event(event);
        }
    }
    assert_eq!(app.reference.len(), 2);
    assert!(Arc::ptr_eq(
        &app.reference.scene.layers[0].image,
        &app.reference.scene.layers[1].image
    ));
    std::fs::remove_file(path).expect("no open file lease");
    app.dispatch(OpenGallery);
    app.activate_tab(id);
    assert_eq!(app.reference.len(), 2);
    let output = frame(&mut app, Vec::new());
    assert_eq!(
        output
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
            .count(),
        2
    );
    assert!(
        !command_definitions()
            .iter()
            .find(|d| d.id == DeleteFile)
            .expect("delete")
            .is_enabled(app.command_context())
    );
    app.process_shortcut(
        "Delete"
            .parse::<towavue_core::KeySequence>()
            .expect("key")
            .strokes()[0]
            .clone(),
    );
    assert_eq!(app.reference.len(), 0);
    app.dispatch(Undo);
    assert_eq!(app.reference.len(), 2);
    app.dispatch(ToggleFolderView);
    assert!(app.gallery_view_active());
    app.close_thumbnail_view();
    app.dispatch(CloseTab);
    assert!(app.pending_guard.is_some());
    app.resolve_guard(GuardDecision::Discard);
    assert!(app.tabs.reference().is_none());
    app.dispatch(OpenReference);
    app.finish_reference_load(
        id,
        Batch {
            origin: None,
            transform: None,
            images: vec![
                ReferenceStore::default()
                    .store(&pixels(10, 10))
                    .expect("pixels"),
            ],
            skipped: false,
            anchor: None,
        },
    );
    assert_eq!(app.reference.len(), 0);
}

#[test]
fn image_tab_snapshot_retains_lossless_orientation_without_copying_pixels() {
    let source = pixels(50, 100);
    let mut scene = Scene::default();
    let transform = ImageTransform::new(
        (50, 100),
        &[
            EditOperation::RotateClockwise,
            EditOperation::FlipHorizontal,
        ],
    );
    scene.add(
        vec![source.clone()],
        Some(Pos2::ZERO),
        view(),
        Some(transform),
    );
    let pose = scene.layers[0].pose;
    assert!((pose.bounds().size() - vec2(100., 50.)).length() < 0.001);
    assert!(Arc::ptr_eq(
        &scene.layers[0].image.original().upgrade().expect("source"),
        &source
    ));
    assert!(pose.point(Pos2::ZERO).distance(pose.bounds().min) < 0.001);
}

#[test]
fn edge_drag_preserves_the_opposite_side_and_rotated_pixel_mapping() {
    let Some(_root) = crate::tests::isolated_test_root(
        "reference::tests::edge_drag_preserves_the_opposite_side_and_rotated_pixel_mapping",
    ) else {
        return;
    };
    use egui::CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(crate::fonts::test_context());
    app.dispatch(OpenReference);
    app.reference_pixels(pixels(200, 100));
    app.dispatch(RotateFineClockwise);
    frame(&mut app, vec![]);
    let scene = &app.reference.scene;
    let original = scene.layers[0].pose;
    let bounds = original.bounds();
    let screen = |p| scene.camera.screen(app.reference.surface.view, p);
    let rect = Rect::from_min_max(screen(bounds.min), screen(bounds.max));
    assert!(view().contains_rect(rect));
    for (at, expected) in [
        (rect.left_top(), ResizeNwSe),
        (rect.right_top(), ResizeNeSw),
        (rect.right_bottom(), ResizeNwSe),
        (rect.left_bottom(), ResizeNeSw),
        (rect.left_center(), ResizeHorizontal),
        (rect.right_center(), ResizeHorizontal),
        (rect.center_top(), ResizeVertical),
        (rect.center_bottom(), ResizeVertical),
    ] {
        assert_eq!(
            frame(&mut app, vec![egui::Event::PointerMoved(at)])
                .platform_output
                .cursor_icon,
            expected
        );
    }
    let start = rect.right_center();
    let end = start + vec2(20., 24.);
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(start), button(start, true)],
    );
    let output = frame(&mut app, vec![egui::Event::PointerMoved(end)]);
    assert_eq!(output.platform_output.cursor_icon, ResizeHorizontal);
    frame(&mut app, vec![button(end, false)]);
    let pose = app.reference.scene.layers[0].pose;
    assert!(pose.bounds().width() > bounds.width());
    assert!((pose.bounds().left() - bounds.left()).abs() < 0.001);
    assert!(pose.bounds().height() > bounds.height());
    assert!((pose.bounds().aspect_ratio() - bounds.aspect_ratio()).abs() < 0.001);
    assert!((pose.bounds().center().y - bounds.center().y).abs() < 0.001);
    for p in [pos2(3., 5.), pos2(140., 90.)] {
        assert!(pose.pixel(pose.point(p)).distance(p) < 0.001);
    }
    app.dispatch(Undo);
    assert!(app.reference.scene.layers[0].pose == original);
}

#[test]
fn canvas_orientation_keeps_edit_axes_screen_relative_through_history_and_reset() {
    let mut scene = Scene::default();
    scene.add(vec![pixels(80, 40)], Some(pos2(100., 40.)), view(), None);
    scene.camera.center = pos2(30., 10.);
    scene.camera.zoom = 2.;
    scene.selected.clear();
    scene.change(RotateClockwise);
    scene.change(FlipHorizontal);
    let pose = scene.layers[0].pose;
    assert_eq!(pose.center, pos2(100., 40.));
    assert_eq!(pose.axes, [Vec2::Y, Vec2::X]);
    scene.selected.insert(1);
    scene.change(FlipHorizontal);
    assert_eq!(scene.layers[0].pose.axes, [Vec2::Y, -Vec2::X]);
    scene.history(false);
    assert!(scene.layers[0].pose == pose);
    scene.selected.clear();
    scene.change(ResetReferenceTransform);
    assert_eq!(scene.layers[0].pose.center, pos2(100., 40.));
    assert_eq!(scene.layers[0].pose.axes, [Vec2::X, Vec2::Y]);
    assert_eq!(scene.camera.center, pos2(30., 10.));
    assert_eq!(scene.camera.zoom, 2.);
    scene.history(true);
    assert_eq!(scene.layers[0].pose.axes, [Vec2::X, -Vec2::Y]);
    assert!(scene.selected.is_empty());
    scene.selected.insert(1);
    scene.layers[0].pose.crop.max.x = 45.;
    scene.layers[0].pose.axes[0] *= 2.;
    scene.change(ResetReferenceTransform);
    assert_eq!(scene.layers[0].pose.axes, [Vec2::X, Vec2::Y]);
    assert_eq!(scene.layers[0].pose.crop.max.x, 45.);
    assert_eq!(scene.layers[0].pose.center, pos2(100., 40.));
}

#[test]
fn selection_reports_only_the_single_layer_transform_relative_to_the_canvas() {
    let mut board = Board::default();
    board.scene.add(vec![pixels(80, 40); 2], None, view(), None);
    let label = |b: &Board| {
        b.selection_status(localization::Language::English)
            .expect("selection metrics")
    };
    assert!(!label(&board).contains('°'));
    board.scene.selected.remove(&2);
    board.scene.change(FlipVertical);
    board.scene.change(RotateClockwise);
    board.scene.orient_canvas(FlipHorizontal);
    board.scene.orient_canvas(RotateFineClockwise);
    assert_eq!(board.canvas_label(), "1° H");
    assert!(label(&board).ends_with(" · 90° V)"));
    board.reset_canvas();
    assert!(label(&board).ends_with(" · 90° V)"));
    board.scene.change(FlipHorizontal);
    assert!(label(&board).ends_with(" · 270° H V)"));
    board.scene.change(ResetReferenceTransform);
    assert!(label(&board).ends_with(" · 0°)"));
    board.scene.history(false);
    assert!(label(&board).ends_with(" · 270° H V)"));
}

#[test]
fn equal_drop_prefers_reading_order_without_moving_previous_layers() {
    let mut scene = Scene::default();
    scene.add(vec![pixels(30, 40)], Some(Pos2::ZERO), view(), None);
    let first = scene.layers[0].pose;
    let anchor = pos2(400., 300.);
    scene.add(vec![pixels(100, 80); 4], Some(anchor), view(), None);
    assert!(scene.layers[0].pose == first);
    assert!(scene.bounds(true).center().distance(anchor) < 0.001);
    let rects: Vec<_> = scene.layers[1..].iter().map(|l| l.pose.bounds()).collect();
    assert!(rects[0].right() < rects[1].left());
    assert!(rects[2].right() < rects[3].left());
    assert!((rects[0].bottom() - rects[1].bottom()).abs() < 0.001);
    assert!((rects[2].top() - rects[3].top()).abs() < 0.001);
    let gap = rects[2].top() - rects[0].bottom();
    assert!(gap > 1. && gap < 1.5);
    scene.history(false);
    assert_eq!(scene.layers.len(), 1);
    assert!(scene.layers[0].pose == first);
}

#[test]
fn imported_batch_fills_the_same_holes_as_manual_arrangement() {
    let mut scene = Scene::default();
    // Strict rows waste the space below the short image. Compactness can
    // take priority over order, but the layers keep their original z order.
    scene.add(
        vec![pixels(100, 100), pixels(100, 204), pixels(100, 100)],
        Some(Pos2::ZERO),
        view(),
        None,
    );
    let bounds = scene.bounds(true);
    assert!(bounds.area() < 43_000.);
    let [first, tall, last] = [0, 1, 2].map(|i| scene.layers[i].pose);
    assert!(first.center.y < last.center.y);
    assert!((first.center.x - last.center.x).abs() < 0.01);
    assert!(tall.bounds().height() > 200.);
    scene.change(ArrangeReference);
    assert!((scene.bounds(true).area() - bounds.area()).abs() < 1.);
}

#[test]
fn packing_avoids_overlap_across_the_gap_search_cutoff() {
    for count in [16, 256, 257] {
        let mut scene = Scene::default();
        scene.add(vec![pixels(20, 30); count], Some(Pos2::ZERO), view(), None);
        for (i, l) in scene.layers.iter_mut().enumerate() {
            l.pose.rotate(i as f32 * 0.31);
            l.pose.axes = l.pose.axes.map(|v| v * (1. + (i % 9) as f32));
        }
        scene.selected.remove(&1);
        let untouched = scene.layers[0].pose;
        scene.change(ArrangeReference);
        assert!(scene.layers[0].pose == untouched);
        for (i, l) in scene.layers.iter().enumerate().skip(1) {
            let bounds = l.pose.bounds();
            assert!(
                scene.layers[1..i]
                    .iter()
                    .all(|prev| !prev.pose.bounds().intersects(bounds))
            );
        }
    }
}

#[test]
fn packing_fills_the_gap_beside_a_tall_image_and_keeps_the_original_sides() {
    let mut scene = Scene::default();
    scene.add(
        vec![pixels(100, 204), pixels(100, 100), pixels(100, 100)],
        Some(Pos2::ZERO),
        view(),
        None,
    );
    for (layer, center) in
        scene
            .layers
            .iter_mut()
            .zip([pos2(200., 0.), pos2(-200., -90.), pos2(-200., 90.)])
    {
        layer.pose.center = center;
    }
    let previous = scene.bounds(true).center();
    scene.change(ArrangeReference);
    assert!(scene.bounds(true).area() < 43_000.);
    assert!(scene.bounds(true).center().distance(previous) < 0.001);
    assert!(scene.layers[0].pose.center.x > scene.layers[1].pose.center.x);
    assert!(scene.layers[1].pose.center.y < scene.layers[2].pose.center.y);
    scene.history(false);
    assert_eq!(scene.layers[0].pose.center, pos2(200., 0.));
}

#[test]
fn arrangement_preserves_unequal_images_and_selection_fills_the_view() {
    let mut scene = Scene::default();
    scene.add(
        vec![
            pixels(80, 20),
            pixels(50, 80),
            pixels(60, 60),
            pixels(70, 80),
        ],
        Some(Pos2::ZERO),
        view(),
        None,
    );
    let sizes: Vec<_> = scene.layers.iter().map(|l| l.pose.axes).collect();
    scene.change(ArrangeReference);
    let bounds = scene.bounds(true);
    for (l, axes) in scene.layers.iter().zip(sizes) {
        assert_eq!(l.pose.axes, axes);
    }
    for (i, layer) in scene.layers.iter().enumerate() {
        for other in &scene.layers[..i] {
            assert!(!layer.pose.bounds().intersects(other.pose.bounds()));
        }
    }
    assert!(bounds.area() < 25_000.);
    scene.fit(view(), true);
    let ratio = bounds.size() * scene.camera.zoom / view().size();
    assert!((ratio.x.max(ratio.y) - 1.).abs() < 0.0001);
}

#[test]
fn reference_defaults_do_not_take_over_video_or_image_shortcuts() {
    use towavue_core::{CommandContext, ShortcutMatch};
    let bindings = crate::shortcuts::defaults();
    let board = CommandContext {
        reference: true,
        reference_images: true,
        reference_selection: 2,
        ..Default::default()
    };
    let video = CommandContext {
        media_kind: Some(MediaKind::Video),
        has_video_frame: true,
        ..Default::default()
    };
    for (key, command, context) in [
        ("Space", FitReferenceSelection, board),
        ("Shift+A", ArrangeReference, board),
        ("Shift+0", ResetReferenceTransform, board),
        ("Space", TogglePause, video),
        ("Ctrl+C", CopyImage, video),
    ] {
        assert_eq!(
            bindings.resolve(&[key.parse().expect("stroke")], context),
            ShortcutMatch::Command(command)
        );
    }
}

#[test]
fn first_double_click_fits_and_repeat_and_shifted_zero_reach_the_board() {
    let Some(_root) = crate::tests::isolated_test_root(
        "reference::tests::first_double_click_fits_and_repeat_and_shifted_zero_reach_the_board",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    app.ui_context = Some(crate::fonts::test_context());
    app.dispatch(OpenReference);
    app.reference_pixels(pixels(200, 100));
    app.reference.scene.selected.clear();
    let p = view().center();
    frame(&mut app, vec![egui::Event::PointerMoved(p)]);
    // The first layout fits the imported image to the actual viewport.
    app.reference.scene.camera.zoom = 1.;
    for n in 0..2 {
        frame(&mut app, vec![button(p, true)]);
        frame(&mut app, vec![button(p, false)]);
        assert_eq!(app.reference.scene.selected.len(), 1);
        assert_eq!(app.reference.scene.camera.zoom > 1., n == 1);
    }
    app.dispatch(RotateClockwise);
    app.repeat_media_shortcut("Ctrl+Z".parse().expect("undo"));
    assert_eq!(app.reference.scene.layers[0].pose.axes[0], Vec2::X);
    app.repeat_media_shortcut("Ctrl+Shift+Z".parse().expect("redo"));
    assert_eq!(app.reference.scene.layers[0].pose.axes[0], Vec2::Y);
    app.modifiers = winit::keyboard::ModifiersState::SHIFT;
    let key = app.key_stroke_for(
        &crate::WinitKey::Character(")".into()),
        winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::Digit0),
    );
    assert_eq!(key, Some("Shift+0".parse().expect("reset")));
}

#[test]
fn reference_history_only_pixels_are_reused_then_retired_by_edit_count() {
    let store = ReferenceStore::default();
    let mut board = Scene::default();
    let img = store.store(&pixels(50, 40)).expect("first");
    let weak = Arc::downgrade(&img);
    board.insert(vec![img], None, view(), None);
    board.change(RemoveReference);
    let duplicate = store.store(&pixels(50, 40)).expect("reimport");
    assert!(Arc::ptr_eq(
        &weak.upgrade().expect("undo retained"),
        &duplicate
    ));
    drop(duplicate);
    board.insert(
        vec![store.store(&pixels(70, 40)).expect("other")],
        None,
        view(),
        None,
    );
    for _ in 0..101 {
        board.change(RotateClockwise);
    }
    assert!(weak.upgrade().is_none());
    for _ in 0..100 {
        board.history(false);
    }
    assert_eq!(board.layers.len(), 1);
    assert_eq!(board.layers[0].pose.axes[0], Vec2::Y);
}

#[test]
fn reference_files_restore_embedded_layers_and_independent_save_points() {
    let Some(root) = crate::tests::isolated_test_root(
        "reference::tests::reference_files_restore_embedded_layers_and_independent_save_points",
    ) else {
        return;
    };
    let path = root.join("board.ref");
    let (tx, rx) = std::sync::mpsc::channel();
    let notify: Box<dyn Fn(AppEvent) + Send + Sync> = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let mut app = Application::new(None, notify).expect("app");
    app.ui_context = Some(crate::fonts::test_context());
    let document = || loop {
        let event = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("document result");
        if matches!(event, AppEvent::ReferenceDocument(..)) {
            break event;
        }
    };
    app.dispatch(OpenReference);
    let id = app.tabs.reference().expect("board");
    assert!(!app.tab_dirty(id));
    app.reference.surface.view = view();
    let image = pixels(38, 20);
    app.reference
        .scene
        .add(vec![image.clone(), image], None, view(), None);
    app.reference.scene.change(FlipVertical);
    let pose = app.reference.scene.layers[0].pose;
    app.reference
        .scene
        .rotate_canvas(pos2(21., 17.), std::f32::consts::FRAC_PI_2);
    assert!(app.tab_dirty(id));
    assert!(app.start_reference_save(
        towavue_runtime_windows::SaveAsTarget::New(path.clone()),
        None
    ));
    app.handle_app_event(document());
    assert!(path.is_file());
    assert!(!app.tab_dirty(id));
    app.reference.reset_canvas();
    assert!(!app.tab_dirty(id));
    for (forward, reverse) in [
        (RotateClockwise, RotateCounterclockwise),
        (FlipHorizontal, FlipHorizontal),
        (RotateFineClockwise, RotateFineCounterclockwise),
    ] {
        app.reference.scene.change(forward);
        assert!(app.tab_dirty(id));
        app.reference.scene.change(reverse);
        assert!(!app.tab_dirty(id));
    }
    app.dispatch(RemoveReference);
    assert!(app.tab_dirty(id));
    app.dispatch(Undo);
    assert!(!app.tab_dirty(id));
    app.dispatch(Redo);
    assert!(app.tab_dirty(id));
    app.dispatch(OpenReference);
    let second = app.tabs.reference().expect("second");
    assert_ne!(id, second);
    assert_eq!(app.reference.len(), 0);
    app.open_viewed(path.clone(), true);
    assert_eq!(app.tabs.reference(), Some(id));
    assert_eq!(app.reference.len(), 0);
    app.dispatch(CloseTab);
    assert!(app.pending_guard.is_some());
    app.resolve_guard(GuardDecision::Cancel);
    assert!(app.tab_dirty(id));
    app.dispatch(CloseTab);
    app.resolve_guard(GuardDecision::Discard);
    assert!(app.board(id).is_none());
    app.dispatch(ReopenClosedTab);
    app.handle_app_event(document());
    assert_eq!(app.reference.len(), 2);
    assert!(Arc::ptr_eq(
        &app.reference.scene.layers[0].image,
        &app.reference.scene.layers[1].image
    ));
    assert!(app.reference.scene.layers[0].pose == pose);
    assert_eq!(app.reference.scene.canvas_angle(), 0.);
    app.dispatch(Undo);
    assert_eq!(app.reference.len(), 2);
    assert!(!app.reference.dirty());
    let reopened = app.tabs.reference().expect("reopened");
    app.dispatch(SelectAll);
    app.dispatch(RemoveReference);
    assert!(app.tab_dirty(reopened));
    app.dispatch(CloseTab);
    app.resolve_guard(GuardDecision::Save);
    app.handle_app_event(document());
    assert!(!app.tabs.is_reference(reopened));
    assert!(app.tabs.is_reference(second));
    app.open_viewed(path, true);
    app.handle_app_event(document());
    assert_eq!(app.reference.len(), 0);
    assert!(!app.reference.dirty());
}

#[test]
fn palette_opens_tabs_unless_same_tab_was_requested_on_reference() {
    let Some(root) = crate::tests::isolated_test_root(
        "reference::tests::palette_opens_tabs_unless_same_tab_was_requested_on_reference",
    ) else {
        return;
    };
    let path = root.join("select.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let (tx, rx) = std::sync::mpsc::channel();
    let notify: Box<dyn Fn(AppEvent) + Send + Sync> = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let mut app = Application::new(None, notify).expect("app");
    app.ui_context = Some(crate::fonts::test_context());
    app.dispatch(OpenReference);
    let board = app.tabs.reference().expect("board");
    let action = |target| {
        menu::RecentAction::Open(
            path.clone(),
            towavue_runtime_windows::RecentKind::File,
            target,
        )
    };
    app.handle_recent_action(action(menu::OpenTarget::Tab));
    let media = app.tabs.active_id().expect("media");
    assert_ne!(board, media);
    let count = app.tabs.len();
    app.activate_tab(board);
    app.handle_recent_action(action(menu::OpenTarget::Tab));
    assert_eq!(app.tabs.active_id(), Some(media));
    assert_eq!(app.tabs.len(), count);
    app.activate_tab(board);
    app.handle_recent_action(action(menu::OpenTarget::Replace));
    app.dispatch(OpenReference);
    let other = app.tabs.reference().expect("other");
    loop {
        let event = rx.recv_timeout(Duration::from_secs(10)).expect("import");
        if matches!(event, AppEvent::ReferenceLoaded(..)) {
            app.handle_app_event(event);
            break;
        }
    }
    assert_eq!(app.tabs.reference(), Some(other));
    assert_eq!(app.reference.len(), 0);
    assert_eq!(app.board(board).expect("owner").len(), 1);
    app.request_guarded(GuardedAction::CloseTabs(vec![board, other]));
    assert_eq!(app.tabs.reference(), Some(board));
    app.resolve_guard(GuardDecision::Discard);
    assert!(!app.tabs.is_reference(board) && !app.tabs.is_reference(other));
}

#[test]
fn empty_board_uses_bound_actions_ignores_zoom_and_yields_to_first_image() {
    let Some(_root) = crate::tests::isolated_test_root(
        "reference::tests::empty_board_uses_bound_actions_ignores_zoom_and_yields_to_first_image",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let ctx = crate::fonts::test_context();
    ctx.global_style_mut(chrome::style);
    app.ui_context = Some(ctx.clone());
    app.dispatch(OpenReference);
    assert!(app.reference_notice().is_none());
    let zoom = app.reference.zoom();
    app.dispatch(ZoomIn);
    frame(
        &mut app,
        vec![
            egui::Event::PointerMoved(view().center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0., 1.),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(app.reference.zoom(), zoom);
    let out = frame(&mut app, vec![]);
    let center = |out: &egui::FullOutput, label: &str| {
        out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        })
    };
    for command in [
        OpenFile,
        OpenFolder,
        ToggleGalleryView,
        PinnedFolders,
        GoToFile,
    ] {
        let p = center(
            &out,
            towavue_core::localization::command_text(command).in_language(app.language()),
        )
        .expect("clickable action");
        frame(
            &mut app,
            vec![egui::Event::PointerMoved(p), button(p, true)],
        );
        let mut actions = vec![];
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(view()),
                events: vec![button(p, false)],
                ..Default::default()
            },
            |ui| app.draw_reference(ui, &mut actions),
        );
        assert!(actions == [UiAction::Command(command)]);
    }
    app.reference_pixels(pixels(200, 100));
    let out = frame(&mut app, vec![]);
    assert!(center(&out, Text::ReferenceStart.in_language(app.language())).is_none());
    let zoom = app.reference.zoom();
    app.dispatch(ZoomIn);
    assert!(app.reference.zoom() > zoom);
}

#[test]
fn start_groups_align_and_entire_hover_survives_resizes() {
    let Some(_root) = crate::tests::isolated_test_root(
        "reference::tests::start_groups_align_and_entire_hover_survives_resizes",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let ctx = crate::fonts::test_context();
    ctx.global_style_mut(chrome::style);
    app.ui_context = Some(ctx.clone());
    app.dispatch(OpenReference);
    for density in [1., 1.25, 1.5, 2.] {
        ctx.set_pixels_per_point(density);
        for width in [801., 389., 412., 601.] {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, 391.));
            let render = |events| {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| app.reference_start(ui, true, &mut Vec::new()),
                )
            };
            render(vec![]);
            let out = render(vec![]);
            let label = |key: Text| {
                out.shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t)
                            if t.galley.text() == key.in_language(app.language()) =>
                        {
                            Some(Rect::from_min_size(t.pos, t.galley.size()))
                        }
                        _ => None,
                    })
                    .expect("start label")
            };
            let title = label(Text::Reference);
            let body = label(Text::ReferenceStart);
            let open = label(Text::CommandOpenFile);
            for other in [title, open] {
                assert!(
                    (other.left() - body.left()).abs() <= 1.,
                    "left edges {title:?} {body:?} {open:?}"
                );
            }
            assert!(body.top() - title.bottom() >= 5.);
            assert!(open.top() - body.bottom() >= 5.);
            for id in [
                OpenFile,
                OpenFolder,
                ToggleGalleryView,
                PinnedFolders,
                GoToFile,
            ] {
                let pos = label(towavue_core::localization::command_text(id)).center();
                let highlighted = render(vec![egui::Event::PointerMoved(pos)]);
                let (clip, rect) = highlighted
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.fill == chrome::SURFACE && r.rect.contains(pos) =>
                        {
                            Some((s.clip_rect, r.rect))
                        }
                        _ => None,
                    })
                    .expect("hover fill");
                assert!(
                    clip.contains_rect(rect.expand(0.5 / density)),
                    "clipped hover {rect:?} within {clip:?} at {density}"
                );
            }
        }
    }
}
