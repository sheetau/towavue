use super::*;

#[test]
fn japanese_transfer_failures_leave_original_pixels_and_history_available() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::japanese_transfer_failures_leave_original_pixels_and_history_available",
    ) else {
        return;
    };
    for density in [1.0, 1.25, 2.0] {
        let (mut source, _) = app();
        let context = crate::localization::test_ui::japanese_context(density);
        source.ui_context = Some(context.clone());
        source.language_settings.next = localization::Language::English;
        let pixels = decoded(false);
        let id = install(
            &mut source,
            root.join("日本語{original}.png"),
            pixels.clone(),
        );
        source.dispatch(CommandId::FlipHorizontal);
        let history = source.edits.clone();
        assert_eq!(
            source.validate_transfer_window().expect_err("no renderer"),
            "ウィンドウの描画準備が整うまでお待ちください"
        );
        source.about_open = true;
        assert_eq!(
            source.validate_transfer_window().expect_err("dialog"),
            "タブを移動する前にダイアログを閉じてください"
        );
        source.about_open = false;
        source.hosted_graphics = true;
        source.request_tab_drop(id, egui::pos2(1.0, 1.0), egui::Vec2::ZERO);
        let expected = "タブを移動できませんでした: ウィンドウの描画準備が整うまでお待ちください";
        assert_eq!(source.status_notice().as_deref(), Some(expected));
        assert!(source.pending_tab_drop.is_none());
        let mut output = egui::FullOutput::default();
        for _ in 0..3 {
            output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    source.draw_status_bar(ui, &mut Vec::new(), &mut Vec::new());
                },
            );
        }
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == expected && !text.galley.elided)));
        let destination = crate::localization::test_ui::japanese_context(density);
        destination.input_mut(|input| input.max_texture_side = 1);
        let failure = source
            .prepare_image_transfer(id, &destination)
            .err()
            .expect("destination limit");
        assert_eq!(
            failure,
            "画像サイズがこのGPUの画像サイズ上限（1px）を超えています"
        );
        assert!(Arc::ptr_eq(
            &source.image.as_ref().expect("retained image").decoded,
            &pixels
        ));
        assert_eq!(source.edits, history);
        assert_eq!(source.tabs.active().map(|tab| tab.id), Some(id));
        destination.input_mut(|input| input.max_texture_side = 4096);
        assert!(
            source
                .prepare_image_transfer(id, &destination)
                .expect("retry")
                .is_some()
        );
        assert_eq!(source.edits, history);
    }
}

#[test]
fn untitled_transfer_preserves_pixels_edits_view_and_private_original_until_final_close() {
    let Some(_root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::untitled_transfer_preserves_pixels_edits_view_and_private_original_until_final_close",
    ) else {
        return;
    };
    let (mut source, events) = app();
    let (mut destination, _) = app();
    let id = crate::image_paste::tests::inject(&mut source, &events);
    source.dispatch(CommandId::FlipHorizontal);
    source.image_view.zoom = ZoomMode::Actual;
    source.seed_tab_preferences(id);
    source.remember_timeline_height(112.0, false);
    source.remember_timeline_height(72.0, true);
    source.change_strip_setting(|s| s.extent = 123.);
    let pixels = Arc::clone(&source.image.as_ref().expect("image").decoded);
    let private = source.document_input(id).expect("input").path().to_owned();
    let request = source.capture_tab_transfer(id).expect("untitled owner");
    assert!(request.path.is_none() && request.instance.is_some());
    let stage = source
        .prepare_image_transfer(id, destination.ui_context.as_ref().expect("context"))
        .expect("texture rebind");
    let packet = source.take_tab_transfer(&request, stage);
    assert!(private.exists());
    let target = destination.accept_tab_transfer(packet, 0);
    assert!(destination.path.is_none());
    assert_eq!(destination.image_view.zoom, ZoomMode::Actual);
    assert!(!source.filmstrip.tabs.contains_key(&id));
    assert_eq!(destination.strip_settings().extent, 123.);
    assert_eq!(
        destination
            .filmstrip
            .defaults
            .lock()
            .expect("defaults")
            .extent,
        96.
    );
    assert!(!source.timeline_heights.tabs.contains_key(&id));
    assert_eq!(destination.timeline_heights.tabs[&target], [112.0, 72.0]);
    assert_eq!(
        *destination
            .timeline_heights
            .defaults
            .lock()
            .expect("defaults"),
        [96.0; 2]
    );
    assert!(Arc::ptr_eq(
        &pixels,
        &destination.image.as_ref().expect("transferred").decoded
    ));
    assert_eq!(
        destination.edits[&target].operations(),
        [EditOperation::FlipHorizontal]
    );
    assert!(destination.edits[&target].is_dirty());
    assert_eq!(
        destination
            .document_input(target)
            .expect("transferred input")
            .path(),
        private
    );
    destination.close_tab_unchecked(target);
    let deadline = Instant::now() + Duration::from_secs(5);
    while private.exists() {
        assert!(
            Instant::now() < deadline,
            "final close retires private paste storage"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(destination.closed_tabs.is_empty());
}

#[test]
fn keyboard_settings_transfer_reuses_one_utility_and_preserves_the_query_without_media_loading() {
    let Some(_root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::keyboard_settings_transfer_reuses_one_utility_and_preserves_the_query_without_media_loading",
    ) else {
        return;
    };
    for existing in [false, true] {
        let (mut source, _) = app();
        let (mut destination, _) = app();
        source.dispatch(CommandId::OpenKeyboardSettings);
        let id = source
            .tabs
            .keyboard_settings()
            .expect("keyboard transfer fixture");
        source.keyboard_settings.query = "reading".into();
        source
            .tabs
            .take_gallery(source.tabs.gallery().expect("keyboard transfer fixture"));
        if existing {
            destination.dispatch(CommandId::OpenKeyboardSettings);
        }
        let before = destination.tabs.keyboard_settings();
        let request = source
            .capture_tab_transfer(id)
            .expect("keyboard transfer fixture");
        let stage = source
            .prepare_image_transfer(
                id,
                destination
                    .ui_context
                    .as_ref()
                    .expect("keyboard transfer fixture"),
            )
            .expect("keyboard transfer fixture");
        let packet = source.take_tab_transfer(&request, stage);
        let target = destination.accept_tab_transfer(packet, 0);
        assert!(source.tabs.is_empty() && source.exit_requested);
        assert!(destination.keyboard_settings_active());
        assert_eq!(destination.keyboard_settings.query, "reading");
        assert_eq!(destination.tabs.keyboard_settings(), Some(target));
        if existing {
            assert_eq!(Some(target), before);
        }
        assert!(destination.path.is_none() && !destination.image_loading);
        assert_eq!(destination.tabs.tabs().len(), 0);
    }
}
use std::sync::mpsc;
use towavue_runtime_windows::DecodedImageFrame;

type App = Application<Box<dyn Fn(AppEvent) + Send + Sync>>;

#[test]
fn media_transfer_keeps_browser_state_and_navigation_history_on_the_new_tab_id() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::media_transfer_keeps_browser_state_and_navigation_history_on_the_new_tab_id",
    ) else {
        return;
    };
    let (mut source, _) = app();
    let (mut destination, _) = app();
    let first = root.join("first.bmp");
    let second = root.join("second.bmp");
    for path in [&first, &second] {
        bitmap(path);
    }
    let id = install(&mut source, second.clone(), decoded(false));
    let history = source.path_history.entry(id).or_default();
    *history = Default::default();
    history.visit(&first);
    history.visit(&second);
    source.thumbnail_header.query = "second".into();
    source.thumbnail_header.filter = Some(MediaKind::Image);
    install(&mut destination, root.join("neighbor.bmp"), decoded(false));
    assert!(source.history_available(false));
    let target = transfer(&mut source, &mut destination, id);
    assert_ne!(id, target);
    assert!(!source.path_history.contains_key(&id));
    assert_eq!(destination.thumbnail_header.query, "second");
    assert_eq!(destination.thumbnail_header.filter, Some(MediaKind::Image));
    assert!(destination.history_available(false));
    destination.navigate_history(false);
    assert_eq!(destination.path.as_ref(), Some(&first));
    assert!(destination.history_available(true));
}

#[test]
fn gallery_transfer_preserves_query_and_filter_when_reusing_the_destination() {
    let Some(folder) = crate::tests::isolated_test_root(
        "tab_transfer::tests::gallery_transfer_preserves_query_and_filter_when_reusing_the_destination",
    ) else {
        return;
    };
    let (mut source, _) = app();
    let (mut target, _) = app();
    source.set_gallery_folder(Some(folder.clone()));
    source.gallery_search = "moving query".into();
    source.gallery_guide = true;
    source.gallery_filter = Some(MediaKind::Video);
    let gallery = source.tabs.gallery().expect("source Gallery");
    let existing = target.tabs.gallery().expect("target Gallery");
    // Exercise the transfer payload, leaving native graphics/readiness gates unchanged.
    let request = DetachRequest {
        tab: gallery,
        path: None,
        instance: None,
    };
    let transfer = source.take_tab_transfer(&request, None);
    assert!(source.gallery_search.is_empty() && source.gallery_filter.is_none());
    assert_eq!(target.accept_tab_transfer(transfer, 0), existing);
    assert_eq!(target.gallery_folder.path, Some(folder));
    assert_eq!(target.gallery_search, "moving query");
    assert!(target.gallery_guide && !source.gallery_guide);
    assert_eq!(target.gallery_filter, Some(MediaKind::Video));
    assert_eq!(target.tabs.len(), 1);
}

fn app() -> (App, mpsc::Receiver<AppEvent>) {
    let (sent, received) = mpsc::channel();
    let notify: Box<dyn Fn(AppEvent) + Send + Sync> = Box::new(move |event| {
        let _ = sent.send(event);
    });
    let mut app = Application::new(None, notify).expect("app");
    app.ui_context = Some(fonts::test_context());
    (app, received)
}

pub(crate) fn decoded(animated: bool) -> Arc<DecodedImage> {
    Arc::new(DecodedImage {
        animation_plays: 0,
        format: "test",
        frames: (0..if animated { 2 } else { 1 })
            .map(|index| DecodedImageFrame {
                width: 2,
                height: 2,
                rgba: [index * 127, 80, 200, 255].repeat(4),
                delay: Duration::from_secs(1),
            })
            .collect(),
    })
}

pub(crate) fn install<N: Fn(AppEvent) + Send + Sync + 'static>(
    app: &mut Application<N>,
    path: PathBuf,
    decoded: Arc<DecodedImage>,
) -> TabId {
    let id = app.tabs.open_new(path.clone(), MediaKind::Image);
    app.load_path(path.clone(), MediaKind::Image);
    app.image_generation = app.image_loader.request(Vec::new());
    app.image_loading = false;
    app.clear_image_previews();
    app.image = Some(
        ImagePresentation::from_decoded(app.ui_context.as_ref().expect("context"), &path, decoded)
            .expect("image"),
    );
    app.state = PlaybackState::Paused;
    id
}

pub(crate) fn transfer(source: &mut App, destination: &mut App, id: TabId) -> TabId {
    let request = DetachRequest {
        tab: id,
        path: Some(
            source
                .tabs
                .tabs()
                .iter()
                .find(|tab| tab.id == id)
                .expect("tab")
                .target
                .current_path()
                .expect("file-backed tab")
                .to_owned(),
        ),
        instance: Some(if source.displayed_tab == Some(id) {
            source.media_generation
        } else {
            source.retained_images[&id].instance
        }),
    };
    let stage = source
        .prepare_image_transfer(id, destination.ui_context.as_ref().expect("context"))
        .expect("stage");
    let packet = source.take_tab_transfer(&request, stage);
    destination.accept_tab_transfer(packet, 0)
}

fn finish(app: &mut App, events: &mpsc::Receiver<AppEvent>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.image_loading || app.image_edit_pending {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("image worker");
        // Keep the synthetic Shell snapshot; only exercise the real image workers here.
        if matches!(event, AppEvent::ImagesReady | AppEvent::ImageEdited(_, _)) {
            app.handle_app_event(event);
        }
    }
}

#[test]
fn playback_volume_survives_navigation_transfer_and_close() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::playback_volume_survives_navigation_transfer_and_close",
    ) else {
        return;
    };
    for kind in [MediaKind::Audio, MediaKind::Video] {
        let (mut source, _) = app();
        let (mut destination, _) = app();
        let path = root.join(if kind == MediaKind::Audio {
            "first.wav"
        } else {
            "first.mp4"
        });
        let id = source.tabs.open_new(path.clone(), kind);
        source.path = Some(path.clone());
        source.displayed_tab = Some(id);
        source.media_kind = Some(kind);
        source.media_duration = Some(Duration::from_secs(2));
        source.state = PlaybackState::Paused;
        source.set_playback_volume(0.37);
        source.toggle_playback_mute();
        let neighbor = destination.tabs.open_new(root.join("neighbor.wav"), kind);
        destination
            .tabs
            .close_gallery(destination.tabs.gallery().expect("media-only destination"));
        destination.media_kind = Some(kind);
        destination.set_playback_volume(0.8);
        let request = DetachRequest {
            tab: id,
            path: Some(path),
            instance: Some(source.media_generation),
        };
        let packet = source.take_tab_transfer(&request, None);
        assert!(source.playback_volumes.is_empty());
        let moved = destination.accept_tab_transfer(packet, 0);
        assert_ne!(moved, neighbor, "destination has independent tab IDs");
        assert_eq!(
            destination.playback_volume(),
            0.0,
            "mute moves with the tab"
        );
        destination.toggle_playback_mute();
        assert_eq!(destination.playback_volume(), 0.37);
        destination.tabs.activate(neighbor);
        assert_eq!(destination.playback_volume(), 0.8);
        destination.tabs.activate(moved);
        let next = root.join(if kind == MediaKind::Audio {
            "next.wav"
        } else {
            "next.mp4"
        });
        destination
            .tabs
            .get_mut(moved)
            .expect("tab")
            .target
            .set_current_path(next.clone(), kind);
        destination.load_path(next, kind);
        assert_eq!(
            destination.playback_volume(),
            0.37,
            "same-tab navigation keeps listening level"
        );
        destination.toggle_playback_mute();
        destination.toggle_playback_mute();
        assert_eq!(destination.playback_volume(), 0.37);
        destination.remove_tab(moved, false);
        assert!(!destination.playback_volumes.contains_key(&moved));
        assert_eq!(destination.playback_volume(), 0.8);
    }
}

#[test]
fn edited_image_install_converts_only_the_selected_frame_with_current_sampling() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::edited_image_install_converts_only_the_selected_frame_with_current_sampling",
    ) else {
        return;
    };
    for nearest in [true, false] {
        for index in [1, 0] {
            let (mut app, _) = app();
            let original = Arc::new(DecodedImage {
                animation_plays: 3,
                ..(*decoded(true)).clone()
            });
            install(&mut app, root.join("install.png"), Arc::clone(&original));
            app.nearest_images = nearest;
            app.update_image_sampling();
            let deadline = Instant::now() + Duration::from_secs(60);
            let image = app.image.as_mut().expect("image");
            image.frame_index = index;
            image.next_frame_at = Some(deadline);
            image.plays_left = 2;
            let resize = EditOperation::Resize(
                towavue_core::ImageResize::new(3, 3, towavue_core::ResampleFilter::Nearest)
                    .expect("resize"),
            );
            let resized = Arc::new(
                towavue_runtime_windows::render_image_edits(
                    &original,
                    &[resize],
                    &Default::default(),
                )
                .expect("resized"),
            );
            for pixels in [resized, Arc::clone(&original)] {
                let context = app.ui_context.clone().expect("context");
                let _ = context.tex_manager().write().take_delta();
                COLOR_IMAGE_CONVERSIONS.set(0);
                app.install_edited_image(Arc::clone(&pixels))
                    .expect("install edited/undo image");
                app.update_image_sampling();
                assert_eq!(
                    COLOR_IMAGE_CONVERSIONS.get(),
                    1,
                    "only the selected frame is converted, with final sampling"
                );
                let image = app.image.as_ref().expect("installed");
                assert!(Arc::ptr_eq(&image.decoded, &pixels));
                assert_eq!(image.frame_index, index);
                assert_eq!(image.next_frame_at, Some(deadline));
                assert_eq!(
                    image.plays_left, 2,
                    "edits and undo preserve remaining plays"
                );
                let options = app.image_sampling();
                assert_eq!(image.sampling.get(), options);
                let updates = context.tex_manager().write().take_delta().set;
                assert_eq!(updates.len(), 1);
                assert_eq!(updates[0].0, image.texture.id());
                assert_eq!(updates[0].1.options, options);
                assert!(
                    updates[0].1.image
                        == egui::ImageData::Color(Arc::new(color_image(&pixels.frames[index])))
                );
                let copy = app.image_copy_request().expect("current frame copy");
                assert_eq!(copy.frame_index, index);
                assert!(Arc::ptr_eq(&copy.image, &pixels));
            }
            let image = app.image.as_ref().expect("valid image").clone();
            let mut oversized = (*original).clone();
            oversized.frames[1].width = app
                .ui_context
                .as_ref()
                .expect("context")
                .input(|input| input.max_texture_side as u32)
                + 1;
            for invalid in [
                DecodedImage {
                    animation_plays: 0,
                    format: "empty",
                    frames: vec![],
                },
                oversized,
            ] {
                COLOR_IMAGE_CONVERSIONS.set(0);
                assert!(app.install_edited_image(Arc::new(invalid)).is_err());
                assert_eq!(COLOR_IMAGE_CONVERSIONS.get(), 0);
                assert_eq!(
                    app.image.as_ref().expect("retained image").texture.id(),
                    image.texture.id()
                );
                assert!(Arc::ptr_eq(
                    &app.image.as_ref().expect("retained pixels").decoded,
                    &image.decoded
                ));
            }
        }
    }
}

#[test]
fn finite_animation_completion_survives_edit_wait_undo_and_tab_transfer() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::finite_animation_completion_survives_edit_wait_undo_and_tab_transfer",
    ) else {
        return;
    };
    for succeeds in [false, true] {
        let (mut source, _) = app();
        let original = Arc::new(DecodedImage {
            animation_plays: 3,
            ..(*decoded(true)).clone()
        });
        let id = install(&mut source, root.join("finite.png"), original.clone());
        source.folder_watcher = None;
        let resize = EditOperation::Resize(
            towavue_core::ImageResize::new(3, 3, towavue_core::ResampleFilter::Nearest)
                .expect("resize"),
        );
        source.push_visual_edit(resize);
        source.image_edit_worker.clear();
        let deadline = Instant::now() - Duration::from_secs(60);
        source.image.as_mut().expect("image").next_frame_at = Some(deadline);
        let context = source.ui_context.clone().expect("context");
        let _ = context.tex_manager().write().take_delta();
        source.schedule();
        assert_eq!(source.image.as_ref().expect("waiting").plays_left, 3);
        assert_eq!(
            source.image.as_ref().expect("waiting").next_frame_at,
            Some(deadline)
        );
        assert!(context.tex_manager().write().take_delta().set.is_empty());
        if succeeds {
            let resized = towavue_runtime_windows::render_image_edits(
                &original,
                &[resize],
                &Default::default(),
            )
            .expect("resize pixels");
            source.finish_image_edits(source.image_edit_generation, Ok(Arc::new(resized)));
        } else {
            source.finish_image_edits(
                source.image_edit_generation,
                Err("resampling failed".into()),
            );
            source.schedule();
            assert_eq!(source.image.as_ref().expect("failed edit").plays_left, 3);
            source.undo_edit(false);
        }
        source.schedule();
        let assert_finished = |app: &mut App| {
            app.status_message = None;
            app.schedule();
            let image = app.image.as_ref().expect("finished image");
            assert_eq!(image.frame_index, 1);
            assert!(image.next_frame_at.is_none());
            assert_eq!(image.plays_left, 1);
            let now = Instant::now();
            let wakeup = app.idle_wakeup(now);
            let image = app.image.take().expect("finished image");
            assert_eq!(
                app.idle_wakeup(now),
                wakeup,
                "ended image adds no timer; unrelated deadlines survive"
            );
            app.image = Some(image);
            let copy = app.image_copy_request().expect("last frame copy");
            assert_eq!(copy.frame_index, 1);
            assert_eq!(&copy.image.frames[1].rgba[..4], &[127, 80, 200, 255]);
        };
        assert_finished(&mut source);
        if succeeds {
            source.undo_edit(false);
            assert_finished(&mut source);
            assert!(Arc::ptr_eq(
                &source.image.as_ref().expect("undo").decoded,
                &original
            ));
        }
        let other = install(&mut source, root.join("other.png"), decoded(false));
        source.activate_tab(id);
        assert_finished(&mut source);
        assert!(source.retained_images.contains_key(&other));
        let (mut destination, _) = app();
        let moved = transfer(&mut source, &mut destination, id);
        assert_finished(&mut destination);
        let returned = transfer(&mut destination, &mut source, moved);
        assert_eq!(source.tabs.active().map(|tab| tab.id), Some(returned));
        assert_finished(&mut source);
    }
}

#[test]
fn image_animation_suspends_until_resampling_finishes_or_undo_recovers() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::image_animation_suspends_until_resampling_finishes_or_undo_recovers",
    ) else {
        return;
    };
    for succeeds in [false, true] {
        let (mut app, _) = app();
        let original = decoded(true);
        install(
            &mut app,
            root.join("animation-edit.png"),
            Arc::clone(&original),
        );
        app.folder_watcher = None;
        app.nearest_images = true;
        app.update_image_sampling();
        let resize = EditOperation::Resize(
            towavue_core::ImageResize::new(3, 3, towavue_core::ResampleFilter::Nearest)
                .expect("resize"),
        );
        app.push_visual_edit(resize);
        app.image_edit_worker.clear();
        let start = Instant::now() - Duration::from_millis(3500);
        let deadline = start + Duration::from_secs(1);
        app.image.as_mut().expect("image").next_frame_at = Some(deadline);
        let context = app.ui_context.clone().expect("context");
        let _ = context.tex_manager().write().take_delta();
        let assert_suspended = |app: &mut App| {
            let now = Instant::now();
            app.status_message = Some(("notice".into(), now));
            app.schedule();
            let image = app.image.as_ref().expect("retained pixels");
            assert_eq!(
                image.next_frame_at,
                Some(deadline),
                "non-displayed animation must not advance"
            );
            assert_eq!(image.frame_index, 0);
            assert!(context.tex_manager().write().take_delta().set.is_empty());
            assert_eq!(
                app.idle_wakeup(now),
                Some(now + STATUS_MESSAGE_DURATION),
                "status expiry survives without the animation wakeup"
            );
        };
        assert_suspended(&mut app);
        if succeeds {
            let resized = towavue_runtime_windows::render_image_edits(
                &original,
                &[resize],
                &Default::default(),
            )
            .expect("resized animation");
            app.finish_image_edits(app.image_edit_generation, Ok(Arc::new(resized)));
        } else {
            app.finish_image_edits(app.image_edit_generation, Err("resampling failed".into()));
            assert_suspended(&mut app);
            app.undo_edit(false);
            assert!(Arc::ptr_eq(
                &app.image.as_ref().expect("original pixels").decoded,
                &original
            ));
        }
        app.update_image_sampling();
        let _ = context.tex_manager().write().take_delta();
        let now = Instant::now();
        app.schedule();
        let image = app.image.as_ref().expect("resumed animation");
        let next = image.next_frame_at.expect("animation deadline");
        assert!(next > now);
        assert_eq!(
            (next - start).as_millis() % 2000,
            if image.frame_index == 0 { 1000 } else { 0 }
        );
        assert_eq!(image.sampling.get(), app.image_sampling());
        assert_eq!(
            app.image_copy_request().expect("resumed copy").size,
            if succeeds { (3, 3) } else { (2, 2) }
        );
        let updates = context.tex_manager().write().take_delta().set;
        assert_eq!(updates.len(), usize::from(image.frame_index != 0));
        for (_, delta) in updates {
            assert_eq!(delta.options, app.image_sampling());
            assert!(
                delta.image
                    == egui::ImageData::Color(Arc::new(color_image(
                        &image.decoded.frames[image.frame_index]
                    )))
            );
        }
    }
    // A failed first reading page must not freeze other successfully decoded pages.
    let (mut app, _) = app();
    install(&mut app, root.join("reading.png"), decoded(true));
    let mut page = app.image.take().expect("reading page");
    let deadline = Instant::now() - Duration::from_millis(2500);
    page.next_frame_at = Some(deadline);
    app.reading_pages = vec![Ok(page)];
    app.reading_mode = true;
    app.image_error = Some("first page failed".into());
    app.schedule();
    assert!(
        app.reading_pages[0]
            .as_ref()
            .expect("valid page")
            .next_frame_at
            > Some(deadline)
    );
}

#[test]
fn failed_reedit_rerenders_after_tab_return_or_window_transfer() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::failed_reedit_rerenders_after_tab_return_or_window_transfer",
    ) else {
        return;
    };
    for moved in [false, true] {
        for retry_succeeds in [false, true] {
            let (mut source, events) = app();
            let original = decoded(true);
            let id = install(&mut source, root.join("reedit.png"), Arc::clone(&original));
            let resize = |size| {
                EditOperation::Resize(
                    towavue_core::ImageResize::new(
                        size,
                        size,
                        towavue_core::ResampleFilter::Nearest,
                    )
                    .expect("resize"),
                )
            };
            source.push_visual_edit(resize(3));
            finish_comparison(&mut source, &events);
            let saved = source.edits[&id].operations().to_vec();
            source
                .edits
                .get_mut(&id)
                .expect("history")
                .mark_exported(&saved);
            let old_pixels = Arc::clone(&source.image.as_ref().expect("first resize").decoded);
            source.push_visual_edit(resize(4));
            source.image_edit_worker.clear();
            source.finish_image_edits(
                source.image_edit_generation,
                Err("second resize failed".into()),
            );
            assert!(source.image_error.is_some() && source.image_copy_request().is_none());
            assert!(Arc::ptr_eq(
                &source
                    .image
                    .as_ref()
                    .expect("last successful pixels")
                    .decoded,
                &old_pixels
            ));
            let operations = source.edits[&id].operations().to_vec();
            let (mut target, events, id) = if moved {
                let (mut destination, destination_events) = app();
                let moved_id = transfer(&mut source, &mut destination, id);
                (destination, destination_events, moved_id)
            } else {
                install(&mut source, root.join("neighbor.png"), decoded(false));
                source.activate_tab(id);
                (source, events, id)
            };
            assert!(
                target.image_edit_pending,
                "a failed re-edit must render, not compare the preceding successful pixels"
            );
            assert!(target.image_copy_request().is_none());
            assert!(target.edits[&id].is_dirty());
            assert_eq!(target.edits[&id].operations(), operations);
            assert_eq!(target.edits[&id].saved_operations(), saved);
            assert!(Arc::ptr_eq(
                target
                    .image_edit_source
                    .as_ref()
                    .expect("original retained"),
                &original
            ));
            if retry_succeeds {
                finish_comparison(&mut target, &events);
                let expected = towavue_runtime_windows::render_image_edits(
                    &original,
                    &operations,
                    &Default::default(),
                )
                .expect("expected edit");
                assert_eq!(
                    *target.image.as_ref().expect("retried pixels").decoded,
                    expected
                );
                assert_eq!(
                    target.image_copy_request().expect("retried copy").size,
                    (4, 4)
                );
                assert!(
                    target.edits[&id].is_dirty(),
                    "the old saved pixels cannot mark a different edit clean"
                );
            } else {
                target.image_edit_worker.clear();
                target.finish_image_edits(target.image_edit_generation, Err("retry failed".into()));
                assert!(target.image_error.is_some() && target.image_copy_request().is_none());
                assert!(target.edits[&id].is_dirty());
            }
            target.undo_edit(false);
            finish(&mut target, &events);
            assert!(target.image_error.is_none());
            assert_eq!(target.image_copy_request().expect("undo copy").size, (3, 3));
            assert_eq!(
                target.image.as_ref().expect("saved pixels").decoded,
                old_pixels
            );
            assert!(!target.edits[&id].is_dirty());
        }
    }
}

#[test]
fn settled_image_comparison_survives_tab_switch_and_window_transfer() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::settled_image_comparison_survives_tab_switch_and_window_transfer",
    ) else {
        return;
    };
    let (mut source, events) = app();
    let first = install(&mut source, root.join("edited.png"), decoded(true));
    source.push_visual_edit(EditOperation::Resize(
        towavue_core::ImageResize::new(3, 3, towavue_core::ResampleFilter::Nearest)
            .expect("resize"),
    ));
    finish_comparison(&mut source, &events);
    assert!(source.edits[&first].is_dirty());
    let pixels = Arc::clone(&source.image.as_ref().expect("edited").decoded);
    let texture = source.image.as_ref().expect("edited").texture.id();
    let second = install(&mut source, root.join("neighbor.png"), decoded(false));
    source.activate_tab(first);
    let generation = source.image_edit_generation;
    source.refresh_image_edits();
    assert_eq!(
        source.image_edit_generation, generation,
        "settled comparison remains reusable"
    );
    assert_eq!(
        source.image.as_ref().expect("restored").texture.id(),
        texture
    );
    assert!(Arc::ptr_eq(
        &source.image.as_ref().expect("restored").decoded,
        &pixels
    ));
    source.activate_tab(second);
    let generation = source.image_edit_generation;
    source.activate_tab(first);
    assert_eq!(
        source.image_edit_generation,
        generation.wrapping_add(1),
        "activation invalidates old worker generation but must not submit a fresh comparison"
    );
    let (mut destination, _) = app();
    let generation = destination.image_edit_generation;
    let moved = transfer(&mut source, &mut destination, first);
    assert_eq!(
        destination.image_edit_generation,
        generation.wrapping_add(1),
        "cross-window activation must not repeat a completed comparison"
    );
    assert!(destination.edits[&moved].is_dirty());
    assert!(Arc::ptr_eq(
        &destination.image.as_ref().expect("moved").decoded,
        &pixels
    ));
}

#[test]
fn interrupted_or_changed_image_comparisons_restart_after_tab_return() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::interrupted_or_changed_image_comparisons_restart_after_tab_return",
    ) else {
        return;
    };
    let (mut app, events) = app();
    let first = install(&mut app, root.join("pending.png"), decoded(true));
    app.push_visual_edit(EditOperation::Resize(
        towavue_core::ImageResize::new(3, 3, towavue_core::ResampleFilter::Nearest)
            .expect("resize"),
    ));
    let stale_generation = app.image_edit_generation;
    let instance = app.media_generation;
    let deadline = Instant::now() + Duration::from_secs(5);
    // Receive the materialized pixels, but deliberately leave the comparison unaccepted.
    while app.image_edit_pending {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("render");
        if matches!(event, AppEvent::ImageEdited(..)) {
            app.handle_app_event(event);
        }
    }
    assert_eq!(app.image_edit_compared, None);
    let pixels = Arc::clone(&app.image.as_ref().expect("rendered").decoded);
    let operations = app.edits[&first].operations().to_vec();
    let second = install(&mut app, root.join("other.png"), decoded(false));
    assert!(app.retained_images[&first].comparison.is_none());
    let generation = app.image_edit_generation;
    app.activate_tab(first);
    assert_eq!(
        app.image_edit_generation,
        generation.wrapping_add(2),
        "incomplete comparison must restart"
    );
    assert!(
        !app.image_edit_pending,
        "already materialized pixels do not need rendering again"
    );
    app.handle_app_event(AppEvent::ImageContentCompared(
        stale_generation,
        instance,
        first,
        operations.clone(),
        vec![],
        true,
    ));
    assert_eq!(app.image_edit_compared, None);
    assert!(app.edits[&first].is_dirty());
    finish_comparison(&mut app, &events);
    assert_eq!(app.image_edit_compared, Some(false));
    app.activate_tab(second);
    app.edits
        .get_mut(&first)
        .expect("history")
        .mark_exported(&[EditOperation::FlipHorizontal]);
    let generation = app.image_edit_generation;
    app.activate_tab(first);
    assert_eq!(
        app.image_edit_generation,
        generation.wrapping_add(2),
        "changed saved snapshot needs new evidence"
    );
    assert_eq!(app.image_edit_compared, None);
    app.handle_app_event(AppEvent::ImageContentCompared(
        app.image_edit_generation,
        app.media_generation,
        first,
        operations,
        vec![],
        true,
    ));
    assert_eq!(
        app.image_edit_compared, None,
        "wrong baseline must not become reusable evidence"
    );
    assert!(app.edits[&first].is_dirty());
    finish_comparison(&mut app, &events);
    assert!(Arc::ptr_eq(
        &app.image.as_ref().expect("same render").decoded,
        &pixels
    ));
}

#[test]
fn retained_pixel_equivalence_restores_dirty_state_for_the_same_snapshots() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::retained_pixel_equivalence_restores_dirty_state_for_the_same_snapshots",
    ) else {
        return;
    };
    let (mut app, events) = app();
    let first = install(&mut app, root.join("uniform.png"), decoded(true));
    app.push_visual_edit(EditOperation::FlipHorizontal);
    finish_comparison(&mut app, &events);
    assert_eq!(app.image_edit_compared, Some(true));
    assert!(!app.edits[&first].is_dirty());
    install(&mut app, root.join("neighbor.png"), decoded(false));
    app.edits
        .get_mut(&first)
        .expect("history")
        .mark_exported(&[]);
    assert!(
        app.edits[&first].is_dirty(),
        "history conservatively invalidates pixel evidence"
    );
    let generation = app.image_edit_generation;
    app.activate_tab(first);
    assert_eq!(app.image_edit_generation, generation.wrapping_add(1));
    assert!(
        !app.edits[&first].is_dirty(),
        "identical snapshots reuse the accepted match"
    );
    assert_eq!(
        app.edits[&first].operations(),
        &[EditOperation::FlipHorizontal]
    );
}

fn finish_comparison(app: &mut App, events: &mpsc::Receiver<AppEvent>) {
    let generation = app.image_edit_generation;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("comparison");
        let finished =
            matches!(&event, AppEvent::ImageContentCompared(found, ..) if *found == generation);
        if matches!(
            event,
            AppEvent::ImageEdited(..) | AppEvent::ImageContentCompared(..)
        ) {
            app.handle_app_event(event);
        }
        if finished {
            break;
        }
    }
}

#[test]
fn restored_image_commands_clear_every_dirty_indicator_without_discarding_history() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::restored_image_commands_clear_every_dirty_indicator_without_discarding_history",
    ) else {
        return;
    };
    let sequences: &[&[CommandId]] = &[
        &[CommandId::RotateClockwise; 4],
        &[CommandId::RotateCounterclockwise; 4],
        &[CommandId::FlipHorizontal; 2],
        &[CommandId::FlipVertical; 2],
        &[
            CommandId::RotateClockwise,
            CommandId::FlipHorizontal,
            CommandId::RotateCounterclockwise,
            CommandId::FlipVertical,
        ],
    ];
    let check = |app: &mut App, id, dirty| {
        assert_eq!(app.edits[&id].is_dirty(), dirty);
        assert_eq!(app.command_context().has_unsaved_edits, dirty);
        assert_eq!(app.title().contains(" *"), dirty);
        assert_eq!(
            app.status_details().iter().any(|field| field == "Unsaved"),
            dirty
        );
        let context = app.ui_context.clone().expect("context");
        let mut output = None;
        for _ in 0..3 {
            output = Some(context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 576.0),
                    )),
                    ..Default::default()
                },
                |ui| app.draw_top_bar(ui, &mut Vec::new()),
            ));
        }
        assert_eq!(
            output
                .expect("painted")
                .shapes
                .iter()
                .any(|shape| crate::fluent::painted(
                    &context,
                    &shape.shape,
                    crate::fluent::Kind::Circle
                )
                .is_some()),
            dirty,
            "the painted tab dot must follow the same saved state"
        );
    };
    for animated in [false, true] {
        for sequence in sequences {
            let (mut app, events) = app();
            let mut original = decoded(animated);
            // Asymmetric pixels ensure the first flip/turn is a real change.
            Arc::make_mut(&mut original).frames[0].rgba[..4].copy_from_slice(&[255, 10, 20, 127]);
            let id = install(&mut app, root.join("restored.png"), Arc::clone(&original));
            app.ui_context
                .as_ref()
                .expect("context")
                .global_style_mut(chrome::style);
            app.dispatch(sequence[0]);
            check(&mut app, id, true);
            for command in &sequence[1..] {
                app.dispatch(*command);
            }
            check(&mut app, id, false);
            assert_eq!(app.edits[&id].operations().len(), sequence.len());
            while let Ok(event) = events.try_recv() {
                if matches!(
                    event,
                    AppEvent::ImageEdited(..) | AppEvent::ImageContentCompared(..)
                ) {
                    app.handle_app_event(event);
                }
            }
            check(&mut app, id, false);
            for _ in 0..sequence.len() + 1 {
                app.process_shortcut("Ctrl+Z".parse().expect("Undo shortcut"));
            }
            assert!(app.edits[&id].operations().is_empty());
            check(&mut app, id, false);
            for _ in 0..sequence.len() {
                app.dispatch(CommandId::Redo);
            }
            check(&mut app, id, false);
            assert!(Arc::ptr_eq(
                &app.image.as_ref().expect("original pixels").decoded,
                &original
            ));
            app.dispatch(CommandId::RotateClockwise);
            let exported = app.edits[&id].operations().to_vec();
            app.edits
                .get_mut(&id)
                .expect("history")
                .mark_exported(&exported);
            check(&mut app, id, false);
            for _ in 0..sequence.len() + 1 {
                app.process_shortcut("Ctrl+Z".parse().expect("Undo shortcut"));
            }
            check(&mut app, id, true);
            app.request_guarded(GuardedAction::CloseTab(id));
            assert!(
                app.pending_guard.is_some(),
                "the saved rotated image must still be protected"
            );
        }
    }
}

#[test]
fn final_image_transfer_clears_source_cache_without_dropping_destination_pixels() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::final_image_transfer_clears_source_cache_without_dropping_destination_pixels",
    ) else {
        return;
    };
    let (mut source, _) = app();
    let (mut destination, _) = app();
    let audio_path = root.join("remaining.wav");
    let audio = source.tabs.open_new(audio_path.clone(), MediaKind::Audio);
    source.load_path(audio_path, MediaKind::Audio);
    let audio_instance = source.media_generation;
    let id = install(&mut source, root.join("moving.png"), decoded(false));
    let image = source.image.as_ref().expect("original").clone();
    let weak = Arc::downgrade(&image.decoded);
    let texture = image.texture.id();
    source.image_texture_cache.entries.push_back(image.into());
    let moved = transfer(&mut source, &mut destination, id);
    assert_eq!(source.tabs.active().expect("remaining audio").id, audio);
    assert_eq!(source.media_generation, audio_instance);
    assert!(source.image_texture_cache.entries.is_empty());
    assert!(
        source
            .ui_context
            .as_ref()
            .expect("source context")
            .tex_manager()
            .read()
            .meta(texture)
            .is_none()
    );
    assert!(Arc::ptr_eq(
        &weak.upgrade().expect("destination owns pixels"),
        &destination.image.as_ref().expect("moved original").decoded
    ));
    assert_eq!(
        destination
            .image
            .as_ref()
            .expect("moved original")
            .decoded
            .frames[0]
            .rgba,
        [0, 80, 200, 255].repeat(4)
    );
    destination.close_tab_unchecked(moved);
    assert!(weak.upgrade().is_none());
}

#[test]
fn image_transfer_rebinds_current_pixels_and_preserves_animation_edits_and_view() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::image_transfer_rebinds_current_pixels_and_preserves_animation_edits_and_view",
    ) else {
        return;
    };
    #[cfg(feature = "shell-lifecycle-verification")]
    let shell_lifetime = crate::tests::shell_lifetime_trial();
    for animated in [false, true] {
        for state in [PlaybackState::Playing, PlaybackState::Paused] {
            let (mut source, _) = app();
            let (mut destination, _) = app();
            let pixels_source = Arc::new(DecodedImage {
                animation_plays: 3,
                ..(*decoded(animated)).clone()
            });
            let id = install(
                &mut source,
                root.join("not-on-disk.png"),
                Arc::clone(&pixels_source),
            );
            let neighbor = install(
                &mut destination,
                root.join("other-not-on-disk.png"),
                decoded(false),
            );
            source.state = state;
            source.image_view.zoom = ZoomMode::Custom(2.5);
            source.image_view.selection = Some(UnitRect {
                min: UnitPoint { x: 0.1, y: 0.2 },
                max: UnitPoint { x: 0.8, y: 0.9 },
            });
            source
                .edits
                .entry(id)
                .or_default()
                .push(EditOperation::FlipHorizontal, MediaKind::Image);
            let history = source.edits[&id].clone();
            let view = source.image_view;
            let image = source.image.as_mut().expect("image");
            image.frame_index = usize::from(animated);
            image.next_frame_at = animated.then(|| Instant::now() + Duration::from_secs(60));
            image.plays_left = 2;
            image.sampling.set(TextureOptions::NEAREST);
            let deadline = image.next_frame_at;
            let pixels = color_image(&pixels_source.frames[image.frame_index]);
            image.texture.set(pixels.clone(), TextureOptions::NEAREST);
            let sampler = image.sampling.clone();
            let source_id = image.texture.id();
            let destination_context = destination.ui_context.clone().expect("context");
            let _ = destination_context.tex_manager().write().take_delta();
            let moved = transfer(&mut source, &mut destination, id);
            assert!(source.tabs.tabs().is_empty() && source.image.is_none());
            assert!(source.edits.is_empty() && source.pending_guard.is_none());
            assert!(destination.retained_images.contains_key(&neighbor));
            assert_eq!(destination.edits[&moved], history);
            assert_eq!(destination.image_view, view);
            assert_eq!(destination.state, state);
            assert!(!destination.image_loading);
            let image = destination.image.as_ref().expect("moved image");
            assert!(Arc::ptr_eq(&image.decoded, &pixels_source));
            assert_eq!(image.frame_index, usize::from(animated));
            assert_eq!(image.next_frame_at, deadline);
            assert_eq!(
                image.plays_left, 2,
                "window transfer preserves remaining plays"
            );
            assert_eq!(image.sampling.get(), TextureOptions::NEAREST);
            assert!(!std::rc::Rc::ptr_eq(&image.sampling, &sampler));
            let delta = destination_context.tex_manager().write().take_delta();
            let upload = delta
                .set
                .iter()
                .find(|(id, _)| *id == image.texture.id())
                .expect("destination upload");
            assert!(
                upload.1.image == egui::ImageData::Color(Arc::new(pixels)),
                "current frame pixels uploaded to destination context"
            );
            assert_eq!(upload.1.options, TextureOptions::NEAREST);
            assert!(
                source
                    .ui_context
                    .as_ref()
                    .expect("source context")
                    .tex_manager()
                    .write()
                    .take_delta()
                    .free
                    .contains(&source_id)
            );
            let returned = transfer(&mut destination, &mut source, moved);
            assert_eq!(source.edits[&returned], history);
            assert!(Arc::ptr_eq(
                &source.image.as_ref().expect("returned").decoded,
                &pixels_source
            ));
        }
    }
    #[cfg(feature = "shell-lifecycle-verification")]
    if let Some(trial) = shell_lifetime {
        trial.finish();
    }
}

#[test]
fn image_transfer_stages_all_textures_before_removing_source_state() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::image_transfer_stages_all_textures_before_removing_source_state",
    ) else {
        return;
    };
    let (mut source, _) = app();
    let (destination, _) = app();
    let id = install(&mut source, root.join("source.png"), decoded(false));
    let page = Arc::new(DecodedImage {
        animation_plays: 0,
        format: "test",
        frames: vec![DecodedImageFrame {
            width: 4,
            height: 4,
            rgba: vec![255; 64],
            delay: Duration::ZERO,
        }],
    });
    source
        .reading_pages
        .push(Ok(ImagePresentation::from_decoded(
            source.ui_context.as_ref().expect("context"),
            Path::new("page.png"),
            page,
        )
        .expect("page")));
    source
        .edits
        .entry(id)
        .or_default()
        .push(EditOperation::FlipHorizontal, MediaKind::Image);
    let context = destination.ui_context.as_ref().expect("context");
    context.input_mut(|input| input.max_texture_side = 2);
    let image = source.image.as_ref().expect("source").texture.id();
    assert!(source.prepare_image_transfer(id, context).is_err());
    assert_eq!(source.tabs.active().expect("source tab").id, id);
    assert_eq!(source.image.as_ref().expect("source").texture.id(), image);
    assert_eq!(source.reading_pages.len(), 1);
    assert!(source.edits[&id].is_dirty());
    assert!(destination.tabs.tabs().is_empty());
}

#[test]
fn transferred_pending_image_edit_restarts_from_shared_source_and_undo_restores_it() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::transferred_pending_image_edit_restarts_from_shared_source_and_undo_restores_it",
    ) else {
        return;
    };
    let (mut source, _) = app();
    let (mut destination, events) = app();
    let original = decoded(false);
    let id = install(
        &mut source,
        root.join("not-on-disk.png"),
        Arc::clone(&original),
    );
    source.push_visual_edit(EditOperation::Resize(
        towavue_core::ImageResize::new(4, 4, towavue_core::ResampleFilter::Nearest)
            .expect("resize"),
    ));
    let stale = source.image_edit_generation;
    assert!(source.image_edit_pending);
    assert!(
        source
            .image
            .as_ref()
            .expect("source pixels")
            .held_edit_view
            .is_some()
    );
    let history = source.edits[&id].clone();
    let moved = transfer(&mut source, &mut destination, id);
    assert!(destination.image_edit_pending);
    assert!(
        destination
            .image
            .as_ref()
            .expect("rebound pixels")
            .held_edit_view
            .is_some()
    );
    assert!(Arc::ptr_eq(
        destination.image_edit_source.as_ref().expect("original"),
        &original
    ));
    source.finish_image_edits(stale, Err("old window result".into()));
    assert!(source.image_error.is_none());
    finish(&mut destination, &events);
    assert!(destination.image_materialized && destination.image_error.is_none());
    assert!(
        destination
            .image
            .as_ref()
            .expect("edited pixels")
            .held_edit_view
            .is_none()
    );
    assert_eq!(destination.edits[&moved], history);
    assert_eq!(
        destination.image.as_ref().expect("resized").dimensions(),
        (4, 4)
    );
    let returned = transfer(&mut destination, &mut source, moved);
    assert!(!source.image_edit_pending && source.image_materialized);
    assert_eq!(source.edits[&returned], history);
    source.undo_edit(false);
    assert!(Arc::ptr_eq(
        &source.image.as_ref().expect("undo").decoded,
        &original
    ));
}

pub(crate) fn bitmap(path: &Path) {
    let mut bytes = vec![0_u8; 62];
    bytes[..2].copy_from_slice(b"BM");
    bytes[2..6].copy_from_slice(&62_u32.to_le_bytes());
    bytes[10..14].copy_from_slice(&54_u32.to_le_bytes());
    bytes[14..18].copy_from_slice(&40_u32.to_le_bytes());
    bytes[18..22].copy_from_slice(&2_u32.to_le_bytes());
    bytes[22..26].copy_from_slice(&1_u32.to_le_bytes());
    bytes[26..28].copy_from_slice(&1_u16.to_le_bytes());
    bytes[28..30].copy_from_slice(&24_u16.to_le_bytes());
    bytes[34..38].copy_from_slice(&8_u32.to_le_bytes());
    bytes[54..].copy_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
    std::fs::write(path, bytes).expect("generated bitmap");
}

#[test]
fn image_transfer_resumes_only_missing_pages_and_keeps_loading_preview() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::image_transfer_resumes_only_missing_pages_and_keeps_loading_preview",
    ) else {
        return;
    };
    for mode in 0..=4 {
        let partial = mode != 0;
        let primary_failed = mode == 2 || mode == 4;
        let hidden_source = mode >= 3;
        let (mut source, _) = app();
        let (mut destination, events) = app();
        let last = root.join("remaining.bmp");
        bitmap(&last);
        let paths = if partial {
            vec![
                root.join("not-on-disk.png"),
                root.join("second-not-on-disk.png"),
                root.join("failed-not-on-disk.png"),
                last.clone(),
            ]
        } else {
            vec![last.clone()]
        };
        let original = decoded(false);
        let neighbor = decoded(true);
        let id = install(&mut source, paths[0].clone(), Arc::clone(&original));
        let mut shell_paths = paths.clone();
        if hidden_source {
            // The first three reading pages omit a retained source outside this spread.
            shell_paths.rotate_left(1);
        }
        let snapshot = FolderSnapshot {
            folder_identity: towavue_core::ShellIdentity::new(vec![0]),
            folder_path: root.clone(),
            items: shell_paths
                .iter()
                .enumerate()
                .map(|(index, path)| towavue_core::FolderMediaItem {
                    identity: towavue_core::ShellIdentity::new(vec![index as u8]),
                    path: path.clone(),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 19,
            captured_at: std::time::SystemTime::UNIX_EPOCH,
        };
        if partial {
            source.reading_mode = true;
            source.reading_settings.page_count = if hidden_source { 3 } else { 4 };
            source.reading_settings.first_page_count = source.reading_settings.page_count;
            source.reading_settings.axis = towavue_core::ReadingAxis::Vertical;
            source.reading_settings.reversed = true;
            source.folder_snapshot = Some(snapshot.clone());
            if hidden_source {
                source.reading_focus = snapshot
                    .items
                    .iter()
                    .find(|item| item.path == paths[1])
                    .cloned();
            }
            source
                .reading_pages
                .push(Ok(ImagePresentation::from_decoded(
                    source.ui_context.as_ref().expect("context"),
                    &paths[1],
                    Arc::clone(&neighbor),
                )
                .expect("loaded neighbor")));
            source
                .reading_pages
                .push(Err("known failed neighbor".into()));
        } else {
            source.image = None;
        }
        if primary_failed {
            source.image = None;
            source.image_error = Some("known primary failure".into());
        }
        source.image_loading = true;
        source.pending_image_previews.insert(last.clone());
        source.finish_image_preview(
            last.clone(),
            source.image_preview_generation,
            towavue_runtime_windows::CachedImagePreview {
                image: towavue_runtime_windows::PreviewImage {
                    width: 1,
                    height: 1,
                    rgba: vec![0, 0, 255, 255].into(),
                },
                source_size: (2, 1),
            },
        );
        let pixels = Arc::clone(&source.image_previews[&last].pixels);
        let stale_generation = source.image_generation;
        let destination_id = transfer(&mut source, &mut destination, id);
        assert!(destination.image_loading);
        if hidden_source {
            assert_eq!(destination.reading_focus_path(), Some(&paths[1]));
            let preview = destination
                .retained_tab_preview(destination_id, Some(&paths[0]))
                .expect("reading preview");
            let tab_preview::RetainedPreview::Reading { pages, .. } = preview else {
                panic!("reading")
            };
            assert_eq!(pages.len(), 3, "hidden original does not add a fourth page");
        }
        assert_eq!(
            destination.image_request_offset,
            if partial { 3 } else { 0 }
        );
        assert!(Arc::ptr_eq(
            &destination.image_previews[&last].pixels,
            &pixels
        ));
        let context = destination.ui_context.clone().expect("destination context");
        let _ = context.run_ui(Default::default(), |ui| {
            ui.label("preview recovery fixture");
        });
        assert!(
            destination
                .restored_ui_textures(&context)
                .iter()
                .any(|(id, delta)| {
                    *id == destination.image_previews[&last].texture.id()
                        && delta.image == egui::ImageData::Color(Arc::clone(&pixels))
                }),
            "retained loading previews must be uploaded after graphics recovery"
        );
        if partial {
            assert_eq!(destination.reading_pages.len(), 2);
            let generation = destination.image_generation;
            destination.apply_folder_snapshot(snapshot);
            assert_eq!(
                destination.image_generation, generation,
                "unchanged Shell order must not restart a resumed request"
            );
        }
        source.apply_loaded_images(towavue_runtime_windows::LoadedImages {
            source: None,
            generation: stale_generation,
            first_index: 0,
            total: 1,
            images: vec![(paths[0].clone(), Ok(decoded(false)))],
        });
        assert!(
            source.image.is_none(),
            "old owner rejects its queued completion"
        );
        finish(&mut destination, &events);
        assert!(!destination.image_loading && destination.image_previews.is_empty());
        if partial {
            assert_eq!(destination.reading_pages.len(), 3);
            assert!(Arc::ptr_eq(
                &destination.reading_pages[0]
                    .as_ref()
                    .expect("retained page")
                    .decoded,
                &neighbor
            ));
            assert_eq!(
                destination.reading_pages[1]
                    .as_ref()
                    .err()
                    .map(String::as_str),
                Some("known failed neighbor")
            );
            assert_eq!(
                destination.reading_pages[2]
                    .as_ref()
                    .expect("new page")
                    .dimensions(),
                (2, 1)
            );
            if primary_failed {
                assert_eq!(
                    destination.image_error.as_deref(),
                    Some("known primary failure")
                );
            } else {
                assert!(Arc::ptr_eq(
                    &destination
                        .image
                        .as_ref()
                        .expect("retained primary")
                        .decoded,
                    &original
                ));
                assert!(destination.image_error.is_none());
            }
        } else {
            assert_eq!(
                destination
                    .image
                    .as_ref()
                    .expect("first decoded image")
                    .dimensions(),
                (2, 1)
            );
        }
    }
}

#[test]
fn unopened_transfer_preserves_source_view_and_moves_owned_settings_without_loading() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::unopened_transfer_preserves_source_view_and_moves_owned_settings_without_loading",
    ) else {
        return;
    };
    for (kind, name) in [
        (MediaKind::Image, "new.png"),
        (MediaKind::Video, "new.mp4"),
        (MediaKind::Audio, "new.wav"),
    ] {
        let (mut source, _) = app();
        let (destination, _) = app();
        let pixels = decoded(false);
        let active = install(&mut source, root.join("displayed.png"), Arc::clone(&pixels));
        let generation = source.media_generation;
        let path = root.join(name);
        let id = source.tabs.open_new(path.clone(), kind);
        source.seed_playback_volume(id);
        source.tabs.activate(active);
        let export = root.join("export-target");
        source.export_paths.insert(id, export.clone());
        let request = source.capture_tab_transfer(id).expect("unopened identity");
        assert!(request.instance.is_none());
        assert!(
            source.tab_detach_request(id).is_err(),
            "native readiness gate remains required"
        );
        let stage = source
            .prepare_image_transfer(id, destination.ui_context.as_ref().expect("context"))
            .expect("no staging needed");
        assert!(stage.is_none());
        let TabTransfer::Media(transfer) = source.take_tab_transfer(&request, stage) else {
            panic!("media transfer")
        };
        assert!(matches!(transfer.media, MediaTransfer::Unopened));
        assert_eq!(
            transfer.target.current_path().expect("file-backed tab"),
            path
        );
        assert_eq!(transfer.export_path, Some(export));
        assert_eq!(transfer.playback_volume.is_some(), kind != MediaKind::Image);
        assert_eq!(source.tabs.active_id(), Some(active));
        assert_eq!(source.displayed_tab, Some(active));
        assert_eq!(source.media_generation, generation);
        assert!(Arc::ptr_eq(
            &source.image.as_ref().expect("foreground pixels").decoded,
            &pixels
        ));
        assert!(source.session.is_none() && source.retained_playback.is_empty());
        assert!(
            source.capture_tab_transfer(id).is_err(),
            "removed owner cannot replay"
        );
    }
}

#[test]
fn unopened_transfer_identity_changes_on_activation_and_path_replacement() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::unopened_transfer_identity_changes_on_activation_and_path_replacement",
    ) else {
        return;
    };
    let (mut source, _) = app();
    let gallery = source.tabs.active_id().expect("Gallery");
    let path = root.join("unopened.png");
    let id = source.tabs.open_new(path.clone(), MediaKind::Image);
    source.tabs.activate(gallery);
    let before = source.capture_tab_transfer(id).expect("unopened");
    source
        .tabs
        .get_mut(id)
        .expect("tab")
        .target
        .set_current_path(root.join("replaced.png"), MediaKind::Image);
    let replaced = source.capture_tab_transfer(id).expect("replaced");
    assert_ne!(before.path, replaced.path);
    source
        .tabs
        .get_mut(id)
        .expect("tab")
        .target
        .set_current_path(path.clone(), MediaKind::Image);
    source.displayed_tab = Some(id);
    source.path = Some(path);
    source.media_generation = 0;
    let loaded = source.capture_tab_transfer(id).expect("loaded");
    assert_ne!(
        before.instance, loaded.instance,
        "unopened differs even from generation zero"
    );
}

#[test]
fn loaded_source_version_survives_retention_and_transfer_without_authorizing_new_disk_bytes() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::loaded_source_version_survives_retention_and_transfer_without_authorizing_new_disk_bytes",
    ) else {
        return;
    };
    let path = root.join("version.png");
    std::fs::write(&path, b"owned original version").expect("source");
    let initial =
        towavue_runtime_windows::FileOperationSource::capture(&path).expect("initial version");
    let (mut source, _) = app();
    let (mut target, _) = app();
    let id = install(&mut source, path.clone(), decoded(false));
    source.image_loading = true;
    let completion = |generation, version| towavue_runtime_windows::LoadedImages {
        source: version,
        generation,
        first_index: 0,
        total: 1,
        images: vec![(path.clone(), Ok(decoded(false)))],
    };
    source.apply_loaded_images(completion(
        source.image_generation.wrapping_sub(1),
        Some(initial.clone()),
    ));
    assert!(
        !source.source_versions.contains_key(&id),
        "obsolete completion has no ownership"
    );
    source.apply_loaded_images(completion(source.image_generation, Some(initial.clone())));
    assert_eq!(source.source_versions[&id], Some(initial.clone()));
    source
        .edits
        .entry(id)
        .or_default()
        .push(EditOperation::FlipHorizontal, MediaKind::Image);
    let history = source.edits[&id].clone();
    // install() cancels its real decoder asynchronously before injecting pixels.
    // Let those readers release the fixture before simulating an external writer.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !source.source_readers_idle() {
        assert!(Instant::now() < deadline, "fixture readers must finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    std::fs::write(&path, b"externally changed file bytes").expect("external change");
    let changed =
        towavue_runtime_windows::FileOperationSource::capture(&path).expect("new disk version");
    assert_ne!(changed, initial);
    source.image_loading = true;
    source.apply_loaded_images(completion(source.image_generation, Some(changed)));
    assert_eq!(
        source.source_versions[&id],
        Some(initial.clone()),
        "reloading pixels cannot authorize overwriting external changes for existing edits"
    );
    let other = install(&mut source, root.join("other.png"), decoded(false));
    assert!(source.retained_images.contains_key(&id));
    assert_eq!(source.source_versions[&id], Some(initial.clone()));
    source.tabs.activate(id);
    source.load_path(path.clone(), MediaKind::Image);
    assert_eq!(source.source_versions[&id], Some(initial.clone()));
    let request = source.capture_tab_transfer(id).expect("transfer identity");
    let stage = source
        .prepare_image_transfer(id, target.ui_context.as_ref().expect("target context"))
        .expect("stage");
    let transfer = source.take_tab_transfer(&request, stage);
    assert!(!source.source_versions.contains_key(&id));
    assert!(source.tabs.tabs().iter().any(|tab| tab.id == other));
    let moved = target.accept_tab_transfer(transfer, 0);
    assert_eq!(target.source_versions[&moved], Some(initial));
    assert_eq!(target.edits[&moved], history);
    target.navigate_to_unchecked(root.join("next.png"));
    assert!(
        !target.source_versions.contains_key(&moved),
        "navigation begins a new document"
    );
    target.source_versions.insert(moved, None);
    target.remove_tab(moved, true);
    assert!(
        !target.source_versions.contains_key(&moved),
        "close retires unavailable versions too"
    );
}

#[test]
fn unavailable_source_version_is_preserved_through_tab_transfer() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::unavailable_source_version_is_preserved_through_tab_transfer",
    ) else {
        return;
    };
    let (mut source, _) = app();
    let (mut target, _) = app();
    let path = root.join("unverifiable.png");
    std::fs::write(&path, b"owned bytes").expect("fixture");
    let id = install(&mut source, path.clone(), decoded(false));
    source.source_versions.insert(id, None);
    let request = source.capture_tab_transfer(id).expect("identity");
    let stage = source
        .prepare_image_transfer(id, target.ui_context.as_ref().expect("context"))
        .expect("stage");
    let transfer = source.take_tab_transfer(&request, stage);
    let moved = target.accept_tab_transfer(transfer, 0);
    assert_eq!(target.source_versions.get(&moved), Some(&None));
    target.image_loading = true;
    target.apply_loaded_images(towavue_runtime_windows::LoadedImages {
        source: Some(
            towavue_runtime_windows::FileOperationSource::capture(&path).expect("current bytes"),
        ),
        generation: target.image_generation,
        first_index: 0,
        total: 1,
        images: vec![(path, Ok(decoded(false)))],
    });
    assert_eq!(
        target.source_versions.get(&moved),
        Some(&None),
        "unknown original cannot acquire a later version"
    );
}

#[test]
fn reference_transfer_keeps_the_board_lease_history_camera_and_folder() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::reference_transfer_keeps_the_board_lease_history_camera_and_folder",
    ) else {
        return;
    };
    for parked in [false, true] {
        let (mut source, _) = app();
        let (mut destination, _) = app();
        destination.reference_registry = source.reference_registry.clone();
        destination.open_reference();
        let existing = destination.tabs.reference().expect("other board");
        source.open_reference();
        let id = source.tabs.reference().expect("source board");
        source
            .tabs
            .take_gallery(source.tabs.gallery().expect("gallery"));
        let path = root.join("moving.ref");
        source.reference.path = Some(path.clone());
        source.reference.lease = source.reference_registry.reserve(&path);
        let original = decoded(false);
        source.reference_pixels(original.clone());
        source.reference_command(CommandId::ZoomIn);
        let zoom = source.reference.zoom();
        source.open_reference_browser();
        source.thumbnail_header.query = "move me".into();
        if parked {
            source.open_reference();
        }
        let request = source.capture_tab_transfer(id).expect("ready");
        let packet = source.take_tab_transfer(&request, None);
        assert_eq!(source.exit_requested, !parked);
        assert!(!source.tabs.is_reference(id) && source.closed_tabs.is_empty());
        assert!(source.reference_registry.reserve(&path).is_none());
        let moved = destination.accept_tab_transfer(packet, 0);
        assert_ne!(moved, existing);
        assert_eq!(destination.tabs.reference(), Some(moved));
        assert!(destination.tabs.is_reference(existing));
        assert_eq!(destination.reference_at(&path), Some(moved));
        assert_eq!(destination.reference.zoom(), zoom);
        assert!(destination.reference.dirty());
        assert_eq!(destination.reference.len(), 1);
        assert!(destination.thumbnail_view_open);
        assert_eq!(destination.thumbnail_header.query, "move me");
        assert_eq!(destination.thumbnail_header.tab, Some(moved));
        destination.reference_command(CommandId::Undo);
        assert_eq!(destination.reference.len(), 0);
        destination.reference_command(CommandId::Redo);
        assert_eq!(destination.reference.len(), 1);
        assert!(Arc::strong_count(&original) > 1);
        destination.close_tab_unchecked(moved);
        assert!(source.reference_registry.reserve(&path).is_some());
    }
}

#[test]
fn reference_transfer_waits_for_read_and_save_notifications() {
    let Some(root) = crate::tests::isolated_test_root(
        "tab_transfer::tests::reference_transfer_waits_for_read_and_save_notifications",
    ) else {
        return;
    };
    let (mut source, _) = app();
    source.open_reference();
    let id = source.tabs.reference().expect("board");
    source.reference_save = Some(reference::Saving {
        _worker: LatestTask::new("test-reference-save").expect("worker"),
        destination: Arc::new(root.join("moving.ref")),
        continuation: None,
    });
    assert!(source.capture_tab_transfer(id).is_err());
    source.reference_save = None;
    source.reference_paths(vec![root.join("missing.png")], None);
    assert!(source.reference.loading());
    assert!(source.capture_tab_transfer(id).is_err());
    assert!(source.tabs.is_reference(id));
}
