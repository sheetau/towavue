use super::*;

#[test]
fn pin_reordering_keeps_the_local_move_cursor_across_the_grid() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::dropping::tests::pin_reordering_keeps_the_local_move_cursor_across_the_grid",
    ) else {
        return;
    };
    use crate::audio_export::tests::frame as draw;
    let mut host = WindowHost::new(None, None).expect("host");
    let source = *host.windows.keys().next().expect("source");
    let app = host.windows.get_mut(&source).expect("app");
    let ctx = fonts::test_context();
    ctx.enable_accesskit();
    ctx.global_style_mut(chrome::style);
    app.ui_context = Some(ctx);
    for name in ["one", "two", "three"] {
        app.set_folder_pin(root.join(name), true);
    }
    let size = egui::vec2(900., 500.);
    for _ in 0..3 {
        draw(app, size, vec![]);
    }
    let output = draw(app, size, vec![]);
    let start = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.angle < 0. && t.galley.text() == "one" => Some(egui::pos2(
                s.clip_rect.center().x,
                t.pos.y - t.galley.size().x * 0.5,
            )),
            _ => None,
        })
        .expect("first pin");
    draw(
        app,
        size,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    let end = egui::pos2(500., 400.);
    draw(app, size, vec![egui::Event::PointerMoved(end)]);
    let feedback = host
        .tab_drag_feedback(|_, _, _| panic!("pins are local"))
        .expect("pin drag");
    assert_eq!(feedback.effect, DropCursor::Move);
    assert_eq!(feedback.source, source);
    assert_eq!(feedback.point, end);
    assert!(feedback.target.is_none() && feedback.destination.is_none());
    let app = host.windows.get_mut(&source).expect("app");
    draw(app, size, vec![pointer(end, false)]);
    assert_eq!(app.pinned_folders().last(), Some(&root.join("one")));
    assert!(host.tab_drag_feedback(|_, _, _| None).is_none());
}

#[test]
fn gallery_drag_reorders_locally_but_rejects_external_targets_and_detach_fallback() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::dropping::tests::gallery_drag_reorders_locally_but_rejects_external_targets_and_detach_fallback",
    ) else {
        return;
    };
    let mut host = WindowHost::new(None, None).expect("host");
    let source = *host.windows.keys().next().expect("source");
    let target = host.add_application(None).expect("target");
    let app = host.windows.get_mut(&source).expect("app");
    let gallery = app.tabs.gallery().expect("Gallery");
    let media = app.tabs.open_new(root.join("media.png"), MediaKind::Image);
    let context = fonts::test_context();
    app.ui_context = Some(context.clone());
    let render = |app: &mut WindowApplication, events| {
        let mut actions = vec![];
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 576.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.draw_top_bar(ui, &mut actions),
        );
        for action in actions {
            app.handle_ui_action(action);
        }
    };
    for _ in 0..3 {
        render(app, vec![]);
    }
    let start = tab_drag::tests::label_center(app, gallery);
    render(
        app,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    let outside = egui::pos2(-40.0, 90.0);
    render(app, vec![egui::Event::PointerMoved(outside)]);
    for destination in [None, Some((target, egui::pos2(100.0, 100.0)))] {
        let feedback = host
            .tab_drag_feedback(|_, _, _| destination)
            .expect("feedback");
        assert_eq!(feedback.effect, DropCursor::Forbidden);
        assert!(feedback.target.is_none());
    }
    let app = host.windows.get_mut(&source).expect("app");
    let end = tab_drag::tests::drop_point(&context, 2);
    render(app, vec![egui::Event::PointerMoved(end)]);
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| None)
            .expect("local")
            .effect,
        DropCursor::Move
    );
    let app = host.windows.get_mut(&source).expect("app");
    render(app, vec![pointer(end, false)]);
    assert_eq!(app.tabs.tab_ids().collect::<Vec<_>>(), vec![media, gallery]);
    for hosted in [false, true] {
        app.hosted_graphics = hosted;
        app.request_tab_drop(gallery, outside, egui::Vec2::ZERO);
        assert!(app.pending_tab_drop.is_none());
        assert!(app.pending_guard.is_none());
        assert!(!app.exit_requested);
    }
}

#[test]
fn drag_feedback_tracks_local_ownership_and_restores_after_release_or_cancel() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::dropping::tests::drag_feedback_tracks_local_ownership_and_restores_after_release_or_cancel",
    ) else {
        return;
    };
    let mut host = WindowHost::new(None, None).expect("host");
    let source = *host.windows.keys().next().expect("source");
    let app = host.windows.get_mut(&source).expect("source");
    app.ui_context = Some(fonts::test_context());
    for name in ["a.png", "b.png", "c.png"] {
        app.tabs.open_new(root.join(name), MediaKind::Image);
    }
    let render = |app: &mut WindowApplication, events| {
        let context = app.ui_context.clone().expect("context");
        let mut actions = Vec::new();
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 576.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.draw_top_bar(ui, &mut actions),
        );
        actions
    };
    for _ in 0..3 {
        render(app, vec![]);
    }
    let original = app.tabs.clone();
    let start = tab_drag::tests::label_center(app, original.tabs()[0].id);
    let end = tab_drag::tests::label_center(app, original.tabs()[2].id);
    let no_target = |_: &WindowHost, _, _| None;
    assert!(host.tab_drag_feedback(no_target).is_none());
    for cancel in [false, true] {
        let app = host.windows.get_mut(&source).expect("source");
        app.platform_cursor = egui::CursorIcon::Text;
        render(
            app,
            vec![egui::Event::PointerMoved(start), pointer(start, true)],
        );
        assert!(
            host.tab_drag_feedback(no_target).is_none(),
            "below drag threshold"
        );
        render(
            host.windows.get_mut(&source).expect("source"),
            vec![egui::Event::PointerMoved(end)],
        );
        let feedback = host.tab_drag_feedback(no_target).expect("active drag");
        assert_eq!(feedback.effect, DropCursor::Move);
        assert!(feedback.target.is_none());
        host.windows
            .get_mut(&source)
            .expect("source")
            .graphics_epoch += 1;
        assert!(
            host.tab_drag_feedback(no_target).is_none(),
            "stale graphics identity before redraw"
        );
        host.windows
            .get_mut(&source)
            .expect("source")
            .graphics_epoch -= 1;
        let mut applied = Vec::new();
        host.update_tab_cursor_with(Some(feedback), |_, cursor| applied.push(cursor));
        host.update_tab_cursor_with(Some(feedback), |_, cursor| applied.push(cursor));
        assert_eq!(feedback.effect, DropCursor::Move);
        assert!(
            applied.is_empty(),
            "winit leaves the OLE cursor to the native override"
        );
        for point in [egui::pos2(500.0, 200.0), egui::pos2(-40.0, 90.0)] {
            render(
                host.windows.get_mut(&source).expect("source"),
                vec![egui::Event::PointerMoved(point)],
            );
            let feedback = host.tab_drag_feedback(no_target).expect("owned drag");
            assert_eq!(
                feedback.effect,
                DropCursor::Forbidden,
                "unavailable external transfer, including over the source media"
            );
            host.update_tab_cursor_with(Some(feedback), |_, cursor| applied.push(cursor));
        }
        for events in [vec![egui::Event::PointerGone], vec![], vec![]] {
            render(host.windows.get_mut(&source).expect("source"), events);
            assert_eq!(
                host.tab_drag_feedback(no_target)
                    .expect("capture retained outside")
                    .effect,
                DropCursor::Forbidden
            );
        }
        let app = host.windows.get_mut(&source).expect("source");
        render(app, vec![egui::Event::PointerMoved(end)]);
        if cancel {
            assert!(tab_drag::cancel(app.ui_context.as_ref().expect("context")));
            assert!(
                host.tab_drag_feedback(no_target).is_none(),
                "native cancel needs no redraw"
            );
        } else {
            let actions = render(app, vec![pointer(end, false)]);
            assert!(matches!(actions.as_slice(), [UiAction::ReorderTab(_, _)]));
        }
        let feedback = host.tab_drag_feedback(no_target);
        assert!(feedback.is_none());
        host.update_tab_cursor_with(feedback, |_, cursor| applied.push(cursor));
        assert_eq!(applied.last(), Some(&egui::CursorIcon::Text));
        let restored = applied.len();
        host.update_tab_cursor_with(None, |_, cursor| applied.push(cursor));
        assert_eq!(applied.len(), restored, "restore once");
        let app = host.windows.get_mut(&source).expect("source");
        assert!(render(app, vec![pointer(end, false)]).is_empty());
        assert_eq!(app.tabs, original);
    }
}

#[test]
fn drag_cursor_restores_the_previous_owner_when_feedback_changes_windows() {
    let Some(_root) = crate::tests::isolated_test_root(
        "window_host::dropping::tests::drag_cursor_restores_the_previous_owner_when_feedback_changes_windows",
    ) else {
        return;
    };
    let mut host = WindowHost::new(None, None).expect("host");
    let first = *host.windows.keys().next().expect("first");
    let second = host.add_application(None).expect("second");
    host.windows.get_mut(&first).expect("first").platform_cursor = egui::CursorIcon::Text;
    host.windows
        .get_mut(&second)
        .expect("second")
        .platform_cursor = egui::CursorIcon::None;
    let mut applied = Vec::new();
    for source in [first, second] {
        host.update_tab_cursor_with(
            Some(DragFeedback {
                source,
                target: None,
                effect: DropCursor::Move,
                destination: None,
                point: egui::Pos2::ZERO,
            }),
            |app, icon| applied.push((app.window_key.expect("key"), icon)),
        );
    }
    host.update_tab_cursor_with(None, |app, icon| {
        applied.push((app.window_key.expect("key"), icon))
    });
    assert_eq!(
        applied,
        [
            (first, egui::CursorIcon::Text),
            (second, egui::CursorIcon::None),
        ]
    );
    assert!(host.tab_cursor_owner.is_none());
}

fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn frame(app: &mut WindowApplication, focused: bool, events: Vec<egui::Event>) {
    let context = app.ui_context.clone().expect("context");
    let window = app.window.as_ref().expect("window");
    let mut input = app
        .ui_state
        .as_mut()
        .expect("input")
        .take_egui_input(window);
    input.focused = focused;
    input.events = events;
    let mut actions = Vec::new();
    let output = context.run_ui(input, |ui| app.draw_top_bar(ui, &mut actions));
    let renderer = app.renderer.as_mut().expect("renderer");
    renderer.clear([0.0, 0.0, 0.0, 1.0]).expect("clear");
    renderer
        .render_ui(&context, output)
        .expect("tab strip GPU draw");
    renderer.present_surface().expect("present");
    for action in actions {
        app.handle_ui_action(action);
    }
}

pub(crate) fn exercise(host: &mut WindowHost, event_loop: &ActiveEventLoop) {
    let keys: Vec<_> = host.windows.keys().copied().collect();
    let (source, target) = (keys[0], keys[1]);
    let source_tabs = host.windows[&source].tabs.clone();
    let target_tabs = host.windows[&target].tabs.clone();
    let app = host.windows.get_mut(&source).expect("source");
    let path = app
        .path
        .as_ref()
        .expect("path")
        .with_file_name("merged-memory.png");
    let decoded = tab_transfer::tests::decoded(true);
    let tab = tab_transfer::tests::install(app, path, Arc::clone(&decoded));
    app.edits
        .entry(tab)
        .or_default()
        .push(EditOperation::FlipHorizontal, MediaKind::Image);
    let edits = app.edits[&tab].clone();
    app.thumbnail_view_open = true;
    let original_count = host.windows.len();
    for key in [source, target] {
        for _ in 0..3 {
            frame(
                host.windows.get_mut(&key).expect("app"),
                key == source,
                vec![],
            );
        }
    }
    // A fully prepared native Gallery could transfer through utility commands,
    // but external drag admission and stale queued drops must both reject it.
    let app = host.windows.get_mut(&source).expect("source");
    let gallery = app.tabs.gallery().expect("Gallery");
    let request = app
        .tab_detach_request(gallery)
        .expect("otherwise transferable native Gallery");
    let start = tab_drag::tests::label_center(app, gallery);
    let outside_gallery = egui::pos2(-40.0, 90.0);
    frame(
        app,
        true,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    frame(app, true, vec![egui::Event::PointerMoved(outside_gallery)]);
    let destination = tab_drag::tests::drop_point(
        host.windows[&target].ui_context.as_ref().expect("context"),
        1,
    );
    for pick in [None, Some((target, destination))] {
        let feedback = host
            .tab_drag_feedback(|_, _, _| pick)
            .expect("Gallery drag");
        assert_eq!(feedback.effect, DropCursor::Forbidden);
        assert!(feedback.target.is_none());
    }
    let app = host.windows.get_mut(&source).expect("source");
    frame(app, true, vec![pointer(outside_gallery, false)]);
    assert!(app.pending_tab_drop.is_none());
    app.pending_tab_drop = Some((request, outside_gallery, egui::Vec2::ZERO));
    host.update_tab_drops_with(event_loop, false, |_, _, _| Some((target, destination)));
    assert_eq!(host.windows[&source].tabs.gallery(), Some(gallery));
    assert_eq!(host.windows[&target].tabs, target_tabs);
    assert_eq!(host.windows.len(), original_count);
    let app = host.windows.get_mut(&source).expect("source");
    app.activate_tab(tab);
    for _ in 0..3 {
        frame(app, true, vec![]);
    }
    let point = tab_drag::tests::drop_point(
        host.windows[&target].ui_context.as_ref().expect("context"),
        1,
    );
    assert_eq!(host.windows[&target].incoming_gap(point), Some(1));
    let start = tab_drag::tests::label_center(&host.windows[&source], tab);
    let outside = egui::pos2(-40.0, 90.0);
    frame(
        host.windows.get_mut(&source).expect("source"),
        true,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    frame(
        host.windows.get_mut(&source).expect("source"),
        true,
        vec![egui::Event::PointerMoved(outside)],
    );
    assert!(host.windows[&source].pending_tab_drop.is_none());
    // Hidden HWNDs deliberately cannot pass WindowFromPoint. Inject only hit testing;
    // UI drag ownership, coordinates, layout validation and transfer are production paths.
    assert!(host.window_at_drop(source, outside).is_none());
    host.update_tab_drops_with(event_loop, false, |_, _, _| Some((target, point)));
    assert_eq!(host.windows[&target].incoming_tab_pointer, Some(point));
    assert!(
        host.windows[&source]
            .tab_ghost
            .as_ref()
            .is_some_and(|ghost| ghost.layer.is_some()),
        "captured tab ghost"
    );
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| Some((target, point)))
            .expect("feedback")
            .effect,
        DropCursor::Move
    );
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| None)
            .expect("feedback")
            .effect,
        DropCursor::NewWindow
    );

    let origin = host.windows[&source]
        .window
        .as_ref()
        .expect("source")
        .inner_position()
        .expect("origin");
    let source_density = host.windows[&source]
        .ui_context
        .as_ref()
        .expect("context")
        .pixels_per_point();
    let mut checked_monitors = 0;
    for monitor in event_loop.available_monitors() {
        let position = monitor.position();
        let size = monitor.size();
        let mut screen = (
            position.x + size.width as i32 / 2,
            position.y + size.height as i32 / 2,
        );
        let client = |point: (i32, i32)| {
            egui::pos2(
                (point.0 - origin.x) as f32 / source_density,
                (point.1 - origin.y) as f32 / source_density,
            )
        };
        if tab_drag::over_tab_region(
            host.windows[&source].ui_context.as_ref().expect("context"),
            client(screen),
        ) {
            screen.1 += 64;
        }
        frame(
            host.windows.get_mut(&source).expect("source"),
            true,
            vec![egui::Event::PointerMoved(client(screen))],
        );
        host.update_tab_drops_with(event_loop, false, |_, _, _| None);
        let ghost = host.windows[&source].tab_ghost.as_ref().expect("gesture");
        let (x, y, w, h) = ghost
            .layer
            .as_ref()
            .expect("ghost")
            .verification_bounds()
            .expect("layer bounds");
        assert_eq!((x + ghost.offset.0, y + ghost.offset.1), screen);
        assert!(w > h && h > 0, "tab-sized ghost");
        checked_monitors += 1;
    }
    assert!(checked_monitors > 0);
    eprintln!(
        "PASS native tab ghost geometry on {checked_monitors} monitors; hidden window, scripted positions"
    );
    frame(
        host.windows.get_mut(&source).expect("source"),
        true,
        vec![egui::Event::PointerMoved(outside)],
    );
    host.update_tab_drops_with(event_loop, false, |_, _, _| Some((target, point)));
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| Some((target, point)))
            .expect("merge feedback")
            .effect,
        DropCursor::Move
    );
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| None)
            .expect("detach feedback")
            .effect,
        DropCursor::NewWindow
    );
    frame(
        host.windows.get_mut(&target).expect("target"),
        false,
        vec![],
    );
    let request = host.windows[&source]
        .tab_detach_request(tab)
        .expect("request");
    host.windows.get_mut(&target).expect("target").export_error = Some("injected modal".into());
    host.update_tab_drops_with(event_loop, false, |_, _, _| Some((target, point)));
    assert!(host.windows[&target].incoming_tab_pointer.is_none());
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| Some((target, point)))
            .expect("feedback")
            .effect,
        DropCursor::Forbidden
    );

    assert_eq!(
        host.tab_drag_feedback(|_, _, _| Some((target, point)))
            .expect("blocked feedback")
            .effect,
        DropCursor::Forbidden
    );
    assert!(
        host.merge_tab_drop(source, &request, target, point)
            .is_err()
    );
    assert_eq!(host.windows[&source].edits[&tab], edits);
    host.windows.get_mut(&target).expect("target").export_error = None;
    host.windows
        .get_mut(&target)
        .expect("target")
        .thumbnail_view_open = true;
    let body = point + egui::vec2(0.0, 100.0);
    assert_eq!(host.windows[&target].incoming_gap(body), Some(1));
    host.update_tab_drops_with(event_loop, false, |_, _, _| Some((target, body)));
    assert_eq!(host.windows[&target].incoming_tab_pointer, Some(body));
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| Some((target, body)))
            .expect("body feedback")
            .effect,
        DropCursor::Move
    );
    let context = host.windows[&target]
        .ui_context
        .clone()
        .expect("target context");
    // Age only the layout frame count. A default synthetic timestamp advances
    // by 1/60 s and can overtake the native clock used by the next real frame.
    let time = context.input(|input| input.time);
    for _ in 0..2 {
        let _ = context.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |_| {},
        );
    }
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| Some((target, body)))
            .expect("stale target")
            .effect,
        DropCursor::Forbidden,
        "unknown target layout cannot silently detach"
    );
    for _ in 0..3 {
        frame(
            host.windows.get_mut(&target).expect("target"),
            false,
            vec![],
        );
    }
    host.update_tab_drops_with(event_loop, false, |_, _, _| Some((target, point)));
    assert_eq!(host.windows[&target].incoming_tab_pointer, Some(point));
    frame(
        host.windows.get_mut(&source).expect("source"),
        true,
        vec![pointer(outside, false)],
    );
    assert!(host.windows[&source].pending_tab_drop.is_some());
    host.update_tab_drops_with(event_loop, false, |_, _, _| Some((target, body)));
    assert_eq!(
        host.windows.len(),
        original_count,
        "merge must not detach another HWND"
    );
    assert_eq!(host.windows[&source].tabs.tabs(), source_tabs.tabs());
    assert_eq!(host.windows[&source].tabs.active(), source_tabs.active());
    let app = host.windows.get_mut(&target).expect("target");
    assert!(app.incoming_tab_pointer.is_none());
    let moved = app.tabs.active().expect("moved tab").id;
    assert_eq!(app.tabs.tab_ids().nth(1), Some(moved));
    assert_eq!(app.edits[&moved], edits);
    assert!(
        app.thumbnail_view_open,
        "the transferred tab retains its overlay"
    );
    assert!(Arc::ptr_eq(
        &app.image.as_ref().expect("image").decoded,
        &decoded
    ));
    assert!(
        host.merge_tab_drop(source, &request, target, point)
            .is_err(),
        "stale release cannot replay"
    );
    let welcome = host.add_application(None).expect("Welcome");
    host.start_pending(event_loop, false);
    for _ in 0..3 {
        frame(
            host.windows.get_mut(&welcome).expect("Welcome"),
            false,
            vec![],
        );
    }
    let point = tab_drag::tests::drop_point(
        host.windows[&welcome].ui_context.as_ref().expect("context"),
        0,
    );
    let request = host.windows[&target]
        .tab_detach_request(moved)
        .expect("return request");
    let returned = host
        .merge_tab_drop(target, &request, welcome, point)
        .expect("Welcome insertion");
    assert_eq!(host.windows[&welcome].tabs.tabs()[0].id, returned);
    assert_eq!(host.windows[&welcome].edits[&returned], edits);
    let app = host.windows.get_mut(&welcome).expect("Welcome source");
    app.window
        .as_ref()
        .expect("window")
        .set_outer_position(winit::dpi::PhysicalPosition::new(50, 50));
    for _ in 0..3 {
        frame(app, true, vec![]);
    }
    let start = tab_drag::tests::label_center(app, returned);
    let outside = egui::pos2(240.0, 200.0);
    let origin = app
        .window
        .as_ref()
        .expect("window")
        .inner_position()
        .expect("origin");
    let density = app.ui_context.as_ref().expect("context").pixels_per_point();
    let release = winit::dpi::PhysicalPosition::new(
        origin.x + (outside.x * density).round() as i32,
        origin.y + (outside.y * density).round() as i32,
    );
    // Native release and grab offset are separately quantized to physical pixels.
    let expected = winit::dpi::PhysicalPosition::new(
        release.x - (start.x * density).round() as i32,
        release.y - (start.y * density).round() as i32,
    );
    frame(
        app,
        true,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    frame(app, true, vec![egui::Event::PointerMoved(outside)]);
    frame(app, true, vec![pointer(outside, false)]);
    assert!(app.pending_tab_drop.is_some());
    let previous: Vec<_> = host.windows.keys().copied().collect();
    // Over the source media area, native picking excludes the source and finds
    // no other unobscured destination. Cross-window body merging was checked above.
    host.update_tab_drops_with(event_loop, false, |_, _, _| None);
    assert!(
        host.drag_cursor.is_none(),
        "release disposes the helper before transfer"
    );
    let detached = *host
        .windows
        .keys()
        .find(|key| !previous.contains(key))
        .expect("detached window");
    let app = &host.windows[&detached];
    opening_tests::assert_drop_client_position(
        app.window.as_ref().expect("window"),
        expected,
        release,
    );
    let moved = app.tabs.active().expect("detached tab").id;
    assert_eq!(app.edits[&moved], edits);
    assert!(Arc::ptr_eq(
        &app.image.as_ref().expect("image").decoded,
        &decoded
    ));
    assert!(host.windows[&welcome].tabs.tabs().is_empty());
    host.windows
        .get_mut(&detached)
        .expect("detached")
        .exit_requested = true;
    host.remove_closed();
    assert_eq!(host.windows[&target].tabs.tabs(), target_tabs.tabs());
    host.windows
        .get_mut(&target)
        .expect("target")
        .activate_tab(target_tabs.active().expect("original active").id);
    // A last tab may merge elsewhere, but cannot create another lone window.
    let app = host.windows.get_mut(&welcome).expect("single-tab source");
    for _ in 0..3 {
        frame(app, true, vec![]);
    }
    let last = app.tabs.tab_ids().next().expect("last Gallery tab");
    assert_eq!(app.tabs.tab_ids().count(), 1);
    let start = tab_drag::tests::label_center(app, last);
    frame(app, true, vec![pointer(start, true)]);
    frame(app, true, vec![egui::Event::PointerMoved(body)]);
    assert_eq!(
        host.tab_drag_feedback(|_, _, _| None)
            .expect("last-tab feedback")
            .effect,
        DropCursor::Forbidden
    );
    let before = host.windows.len();
    frame(
        host.windows.get_mut(&welcome).expect("source"),
        true,
        vec![pointer(body, false)],
    );
    host.update_tab_drops_with(event_loop, false, |_, _, _| None);
    assert_eq!(host.windows.len(), before);
    assert!(host.windows[&welcome].tabs.tab_ids().any(|id| id == last));
    assert!(host.drag_cursor.is_none());
    host.windows
        .get_mut(&welcome)
        .expect("Welcome")
        .exit_requested = true;
    host.remove_closed();
    assert_eq!(host.windows.len(), original_count);
    eprintln!(
        "PASS hosted tab drop: captured drag/hover merges dirty in-memory animation at toolbar gaps, including thumbnail_view-open hosts; external media-area release merges; source media-area release detaches; GPU insertion line, captured tab geometry and move/new-window/forbidden effects; last-tab detach/modal/stale-release rejection; source and destination neighbors retained; OS hit selection injected for hidden windows"
    );
}
