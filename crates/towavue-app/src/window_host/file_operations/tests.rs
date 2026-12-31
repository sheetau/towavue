use super::*;
use crate::file_operations::{Kind, Pending};
use std::sync::mpsc;

#[test]
fn japanese_file_operation_notices_preserve_rename_and_cancelled_delete_ownership() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::japanese_file_operation_notices_preserve_rename_and_cancelled_delete_ownership",
    ) else {
        return;
    };
    let source = root.join("日本語{source}.bmp");
    let target = root.join("日本語{renamed}.bmp");
    let bytes = b"owned rename fixture; no media decoder";
    std::fs::write(&source, bytes).expect("fixture");
    let mut host = WindowHost::new(None, None).expect("host");
    host.language.settings.display = localization::Language::Japanese;
    host.language.settings.next = localization::Language::Japanese;
    let owner = *host.windows.keys().next().expect("owner");
    host.add_application(None).expect("peer");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    for app in host.windows.values_mut() {
        app.language_settings = host.language.settings;
        let tab = app.tabs.open_new(source.clone(), MediaKind::Image);
        app.path = Some(source.clone());
        app.media_kind = Some(MediaKind::Image);
        app.displayed_tab = Some(tab);
        app.state = PlaybackState::Paused;
        app.edits
            .entry(tab)
            .or_default()
            .push(EditOperation::FlipHorizontal, MediaKind::Image);
        app.source_versions.insert(
            tab,
            Some(FileOperationSource::capture(&source).expect("version")),
        );
    }
    let histories: Vec<_> = host.windows.values().map(|app| app.edits.clone()).collect();
    choose(&mut host, owner, Kind::Rename, target.clone());
    assert!(!source.exists());
    assert_eq!(std::fs::read(&target).expect("renamed bytes"), bytes);
    assert_eq!(
        host.windows[&owner].status_notice(),
        Some(format!("ファイルを移動しました: {}", target.display()))
    );
    let occupied = root.join("occupied.bmp");
    std::fs::write(&occupied, b"other document").expect("occupied destination");
    choose(&mut host, owner, Kind::Rename, occupied.clone());
    assert_eq!(
        host.windows[&owner].status_notice().as_deref(),
        Some("指定したパスがすでに存在します。別の名前またはフォルダーを選んでください")
    );
    choose(&mut host, owner, Kind::Move, root.join("missing-folder"));
    assert_eq!(
        host.windows[&owner].status_notice().as_deref(),
        Some("ファイル操作に失敗しました: 保存先のフォルダーを利用できません")
    );
    assert_eq!(
        std::fs::read(&occupied).expect("other document retained"),
        b"other document"
    );
    assert_eq!(std::fs::read(&target).expect("source retained"), bytes);
    let expected = FileOperationSource::capture(&target).expect("renamed version");
    host.file_operation = Some(Transaction {
        place: None,
        owner,
        serial: 500,
        source: target.clone(),
        action: Some((expected.clone(), FileOperationAction::Recycle)),
        suppress_confirmation: false,
        expected,
        waiting_since: None,
        retain_copy: false,
    });
    for app in host.windows.values_mut() {
        app.file_operations.locked = true;
    }
    let cancel = || {
        Ok(towavue_runtime_windows::DeleteConfirmation {
            confirmed: false,
            dont_ask_again: false,
        })
    };
    host.finish_delete_confirmation(owner, 499, cancel());
    assert!(
        host.file_operation.is_some(),
        "stale cancellation cannot unlock the transaction"
    );
    host.finish_delete_confirmation(owner, 500, cancel());
    assert!(host.file_operation.is_none());
    assert_eq!(
        host.windows[&owner].status_notice().as_deref(),
        Some("ファイルの削除をキャンセルしました。")
    );
    for (app, history) in host.windows.values().zip(histories) {
        assert!(!app.file_operations.locked && !app.exit_requested);
        assert_eq!(app.path.as_ref(), Some(&target));
        assert_eq!(app.edits, history);
    }
    assert_eq!(
        std::fs::read(target).expect("cancelled deletion retains bytes"),
        bytes
    );
}

fn choose(host: &mut WindowHost, owner: WindowKey, kind: Kind, target: PathBuf) {
    let path = host.windows[&owner].path.clone().expect("source path");
    choose_at(host, owner, kind, path, target);
}

fn choose_at(host: &mut WindowHost, owner: WindowKey, kind: Kind, path: PathBuf, target: PathBuf) {
    let app = host.windows.get_mut(&owner).expect("owner");
    let (send, receive) = mpsc::channel();
    towavue_runtime_windows::inspect_file_operation_source(path.clone(), move |result| {
        send.send(result).expect("snapshot receiver");
    })
    .expect("snapshot worker");
    let source = receive
        .recv_timeout(Duration::from_secs(5))
        .expect("snapshot callback")
        .expect("source identity");
    use crate::file_operations::Origin;
    let origin = if app.gallery_active() {
        Origin::GalleryTab(app.gallery_folder.path.clone())
    } else {
        Origin::Document(app.path.clone().expect("displayed origin"))
    };
    app.file_operations.serial += 1;
    app.file_operations.pending = Some(Pending {
        place: None,
        serial: app.file_operations.serial,
        tab: app.tabs.active_id().expect("source tab"),
        origin,
        path,
        instance: app.media_generation,
        kind,
        source: Some(source),
    });
    app.pending_dialog = Some(DialogIntent::RelocateFile);
    app.finish_dialog(Ok(Some(target)));
    assert!(app.file_operations.ready.is_some());
    host.start_pending_file_operation();
    assert!(
        host.file_operation.is_some(),
        "{:?}",
        host.windows[&owner].status_message
    );
    let serial = host.windows[&owner].file_operations.serial;
    host.finish_host_file_operation(
        owner,
        serial.wrapping_sub(1),
        Err(Failure::Start(std::io::Error::other("obsolete completion"))),
    );
    assert!(
        host.file_operation.is_some(),
        "obsolete result cannot unlock the transaction"
    );
    for app in host.windows.values_mut() {
        assert!(app.modal_input_blocked());
        app.request_guarded(GuardedAction::Exit);
        assert!(!app.exit_requested);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.file_operation.is_some() || host.windows[&owner].file_operations.ready.is_some() {
        super::super::tests::drain_captured(host);
        host.start_pending_file_operation();
        assert!(Instant::now() < deadline, "file operation deadline");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(host.windows.values().all(|app| !app.file_operations.locked));
    assert!(host.windows[&owner].file_operations.pending.is_none());
}

#[test]
fn relocation_updates_all_tab_owners_without_discarding_edits_and_collision_rolls_back() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::relocation_updates_all_tab_owners_without_discarding_edits_and_collision_rolls_back",
    ) else {
        return;
    };
    let source = root.join("source.bmp");
    let target = root.join("renamed.bmp");
    let folder = root.join("other");
    std::fs::create_dir(&folder).expect("destination");
    std::fs::write(&source, b"owned bytes; UI state test").expect("source");
    let mut host = WindowHost::new(None, None).expect("host");
    let owner = *host.windows.keys().next().expect("first");
    host.add_application(None).expect("second");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    for app in host.windows.values_mut() {
        let id = app.tabs.open_new(source.clone(), MediaKind::Image);
        app.path = Some(source.clone());
        app.media_kind = Some(MediaKind::Image);
        app.displayed_tab = Some(id);
        app.state = PlaybackState::Paused;
        app.image_view.zoom = ZoomMode::Custom(1.7);
        app.image_view.pan = (12.0, -8.0);
        app.edits
            .entry(id)
            .or_default()
            .push(EditOperation::FlipHorizontal, MediaKind::Image);
        app.export_paths.insert(id, root.join("export.bmp"));
        app.source_versions.insert(
            id,
            Some(FileOperationSource::capture(&source).expect("loaded version")),
        );
        app.closed_tabs
            .push_back(closed_tabs::ClosedTab::Media(source.clone(), 1));
    }
    let before: Vec<_> = host
        .windows
        .values()
        .map(|app| {
            (
                app.tabs.active_id(),
                app.tabs.tab_ids().collect::<Vec<_>>(),
                app.edits.clone(),
                app.image_view,
                app.media_generation,
                app.export_paths.clone(),
            )
        })
        .collect();
    choose(&mut host, owner, Kind::Rename, target.clone());
    assert!(!source.exists());
    assert_eq!(
        std::fs::read(&target).expect("renamed bytes"),
        b"owned bytes; UI state test"
    );
    for (app, (active, order, edits, view, instance, exports)) in host.windows.values().zip(&before)
    {
        assert_eq!(app.path.as_ref(), Some(&target));
        assert_eq!(
            app.source_versions.get(&active.expect("active")),
            Some(&Some(
                FileOperationSource::capture(&target).expect("moved version")
            ))
        );
        assert_eq!(app.tabs.active_id(), *active);
        assert_eq!(app.tabs.tab_ids().collect::<Vec<_>>(), *order);
        assert_eq!(app.edits, *edits);
        assert_eq!(app.image_view, *view);
        assert_eq!(app.export_paths, *exports);
        assert_ne!(app.media_generation, *instance);
        assert!(
            matches!(app.closed_tabs.back(), Some(closed_tabs::ClosedTab::Media(path, 1)) if path == &target)
        );
    }
    choose(&mut host, owner, Kind::Move, folder.clone());
    let moved = folder.join("renamed.bmp");
    assert!(!target.exists());
    assert!(
        host.windows
            .values()
            .all(|app| app.path.as_ref() == Some(&moved))
    );
    for app in host.windows.values() {
        assert_eq!(
            app.source_versions.get(&app.tabs.active_id().expect("tab")),
            Some(&Some(
                FileOperationSource::capture(&moved).expect("moved version")
            ))
        );
    }
    let occupied = folder.join("occupied.bmp");
    std::fs::write(&occupied, b"keep destination").expect("collision fixture");
    let instances: Vec<_> = host
        .windows
        .values()
        .map(|app| app.media_generation)
        .collect();
    choose(&mut host, owner, Kind::Rename, occupied.clone());
    assert_eq!(
        std::fs::read(&occupied).expect("destination"),
        b"keep destination"
    );
    assert_eq!(
        std::fs::read(&moved).expect("source remains"),
        b"owned bytes; UI state test"
    );
    for (app, instance) in host.windows.values().zip(instances) {
        assert_eq!(app.path.as_ref(), Some(&moved));
        assert_eq!(app.media_generation, instance);
        assert!(!app.file_operations.busy());
    }
    std::fs::write(
        &moved,
        b"externally changed bytes after the loaded document",
    )
    .expect("external change");
    choose(&mut host, owner, Kind::Rename, folder.join("external.bmp"));
    for app in host.windows.values() {
        assert_eq!(
            app.source_versions.get(&app.tabs.active_id().expect("tab")),
            Some(&None),
            "moving an externally changed file must not authorize it for existing edits"
        );
    }
}

#[test]
fn cancelled_or_stale_destination_never_submits_a_mutation() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::cancelled_or_stale_destination_never_submits_a_mutation",
    ) else {
        return;
    };
    let source = root.join("source.bmp");
    std::fs::write(&source, b"untouched").expect("source");
    let mut app = Application::new(None, |_| {}).expect("app");
    let tab = app.tabs.open_new(source.clone(), MediaKind::Image);
    app.path = Some(source.clone());
    app.media_kind = Some(MediaKind::Image);
    app.displayed_tab = Some(tab);
    for stale in [false, true] {
        app.file_operations.pending = Some(Pending {
            place: None,
            serial: 1,
            tab,
            path: source.clone(),
            origin: crate::file_operations::Origin::Document(source.clone()),
            instance: app.media_generation,
            kind: Kind::Rename,
            source: None,
        });
        app.pending_dialog = Some(DialogIntent::RelocateFile);
        if stale {
            app.media_generation += 1;
        }
        app.finish_dialog(if stale {
            Ok(Some(root.join("wrong.bmp")))
        } else {
            Ok(None)
        });
        assert!(app.file_operations.pending.is_none() && app.file_operations.ready.is_none());
        assert_eq!(
            std::fs::read(&source).expect("source remains"),
            b"untouched"
        );
    }
}

pub(crate) fn exercise(host: &mut WindowHost) {
    let owner = *host.windows.keys().next().expect("source window");
    let source = host.windows[&owner].path.clone().expect("video source");
    let moved = source.with_file_name("relocated-video.mp4");
    // Earlier transfer checks can leave the first frame queued for presentation.
    // Establish an actual displayed reference before testing exact-frame recovery.
    for app in host.windows.values_mut() {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.media_kind == Some(MediaKind::Video)
            && app
                .session
                .as_ref()
                .is_some_and(|session| session.current_video_time().is_none())
        {
            app.load_next_frame();
            app.render_frame();
            assert!(Instant::now() < deadline, "reference video frame");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let retained: Vec<_> = host
        .windows
        .iter()
        .flat_map(|(key, app)| {
            app.retained_playback
                .iter()
                .filter(|(_, saved)| saved.path == source)
                .map(|(id, saved)| {
                    (
                        *key,
                        *id,
                        saved.position(),
                        saved.state,
                        saved.view,
                        saved.instance,
                    )
                })
        })
        .collect();
    assert!(
        !retained.is_empty(),
        "real background source owners are required"
    );
    let before: Vec<_> = host
        .windows
        .iter()
        .map(|(key, app)| {
            (
                *key,
                app.current_position(),
                app.state,
                app.image_view,
                app.edits.clone(),
                app.session
                    .as_ref()
                    .and_then(PlaybackSession::current_video_time),
                app.media_generation,
            )
        })
        .collect();
    for target in [moved.clone(), source.clone()] {
        choose(host, owner, Kind::Rename, target.clone());
        let version =
            FileOperationSource::capture(&target).expect("relocated native source version");
        for (key, id, position, state, view, instance) in &retained {
            assert_eq!(
                host.windows[key].source_versions.get(id),
                Some(&Some(version.clone())),
                "retained native playback follows the verified source version"
            );
            let saved = &host.windows[key].retained_playback[id];
            assert_eq!(saved.path, target);
            assert_eq!(saved.state, *state);
            assert_eq!(saved.view, *view);
            assert_ne!(saved.instance, *instance);
            assert!(saved.recovery_position.is_none());
            if *state != PlaybackState::Playing {
                assert_eq!(saved.position(), *position);
            }
        }
        for (key, position, state, view, edits, frame, _) in &before {
            let app = host.windows.get_mut(key).expect("window");
            if app.path.as_ref() == Some(&target) && app.session.is_some() {
                assert_eq!(
                    app.source_versions
                        .get(&app.displayed_tab.expect("active playback tab")),
                    Some(&Some(version.clone())),
                    "active native playback retains its verified document version"
                );
            }
            assert_eq!(app.current_position(), *position);
            assert_eq!(app.state, *state);
            assert_eq!(app.image_view, *view);
            assert_eq!(app.edits, *edits);
            let deadline = Instant::now() + Duration::from_secs(5);
            while app
                .session
                .as_ref()
                .is_some_and(|session| session.current_video_time().is_none())
            {
                app.load_next_frame();
                app.render_frame();
                assert!(Instant::now() < deadline, "reopened video frame");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(
                app.session
                    .as_ref()
                    .and_then(PlaybackSession::current_video_time),
                *frame
            );
        }
    }
    for (key, _, _, _, _, _, old_instance) in before {
        let app = host.windows.get_mut(&key).expect("window");
        let duration = app.media_duration;
        app.handle_app_event(AppEvent::Duration(
            source.clone(),
            old_instance,
            Ok(Duration::from_secs(999)),
        ));
        assert_eq!(
            app.media_duration, duration,
            "pre-move metadata cannot affect the new owner"
        );
    }
    eprintln!(
        "PASS native file relocation: shared-device video owners release readers across rename round trips; active paused frames and edits/views, retained background positions/views, and fresh metadata ownership are verified"
    );
}

#[test]
fn batch_move_skips_collisions_and_continues_with_unrelated_files() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::batch_move_skips_collisions_and_continues_with_unrelated_files",
    ) else {
        return;
    };
    let current = root.join("current.bmp");
    let folder = root.join("destination");
    std::fs::create_dir(&folder).expect("destination");
    let paths = ["a.bmp", "b.bmp", "c.bmp", "d.bmp"].map(|name| root.join(name));
    for path in paths.iter().chain([&current]) {
        std::fs::write(path, b"original").expect("source");
    }
    std::fs::write(folder.join("c.bmp"), b"untouched").expect("collision");
    let mut host = WindowHost::new(None, None).expect("host");
    let owner = *host.windows.keys().next().expect("window");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    let app = host.windows.get_mut(&owner).expect("app");
    let active = app.tabs.open_new(current.clone(), MediaKind::Image);
    app.path = Some(current.clone());
    app.displayed_tab = Some(active);
    app.media_kind = Some(MediaKind::Image);
    app.state = PlaybackState::Paused;
    let (tx, rx) = mpsc::channel();
    towavue_runtime_windows::inspect_file_operation_sources(paths.to_vec(), move |files| {
        tx.send(files).expect("receiver")
    })
    .expect("worker");
    let mut sources = VecDeque::from(
        rx.recv_timeout(Duration::from_secs(5))
            .expect("snapshot")
            .expect("identities"),
    );
    app.file_operations.remaining = sources.split_off(1);
    choose_at(
        &mut host,
        owner,
        Kind::Move,
        paths[0].clone(),
        folder.clone(),
    );
    for (index, path) in paths.iter().enumerate() {
        assert_eq!(path.exists(), index == 2);
    }
    assert_eq!(
        std::fs::read(folder.join("b.bmp")).expect("second moved"),
        b"original"
    );
    assert_eq!(
        std::fs::read(folder.join("c.bmp")).expect("existing file"),
        b"untouched"
    );
    assert_eq!(host.windows[&owner].path.as_ref(), Some(&current));
}

#[test]
fn inactive_relocation_keeps_displayed_owner_and_refreshes_the_current_folder() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::inactive_relocation_keeps_displayed_owner_and_refreshes_the_current_folder",
    ) else {
        return;
    };
    let current = root.join("current.bmp");
    let source = root.join("inactive.bmp");
    let renamed = root.join("renamed.bmp");
    let destination = root.join("other");
    std::fs::create_dir(&destination).expect("owned destination");
    std::fs::write(&current, b"current document").expect("current");
    std::fs::write(&source, b"inactive document").expect("inactive");
    let mut host = WindowHost::new(None, None).expect("host");
    let owner = *host.windows.keys().next().expect("window");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    let app = host.windows.get_mut(&owner).expect("app");
    let active = app.tabs.open_new(current.clone(), MediaKind::Image);
    let background = app.tabs.open_new(source.clone(), MediaKind::Image);
    app.tabs.activate(active);
    app.path = Some(current.clone());
    app.displayed_tab = Some(active);
    app.media_kind = Some(MediaKind::Image);
    app.state = PlaybackState::Paused;
    app.image_view.zoom = ZoomMode::Custom(2.0);
    app.edits
        .entry(active)
        .or_default()
        .push(EditOperation::FlipHorizontal, MediaKind::Image);
    let history = app.edits.clone();
    let generation = app.media_generation;
    choose_at(
        &mut host,
        owner,
        Kind::Rename,
        source.clone(),
        renamed.clone(),
    );
    assert!(!source.exists() && renamed.exists());
    assert_eq!(
        host.windows[&owner]
            .tabs
            .tabs()
            .iter()
            .find(|tab| tab.id == background)
            .expect("background")
            .target
            .current_path()
            .expect("file-backed tab"),
        renamed
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    while !host.windows[&owner]
        .folder_snapshot
        .as_ref()
        .is_some_and(|s| s.items.iter().any(|item| item.path == renamed))
    {
        super::super::tests::drain_captured(&mut host);
        assert!(
            Instant::now() < deadline,
            "refreshed Shell order after inactive rename"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    choose_at(
        &mut host,
        owner,
        Kind::Move,
        renamed.clone(),
        destination.clone(),
    );
    assert!(!renamed.exists() && destination.join("renamed.bmp").exists());
    let deadline = Instant::now() + Duration::from_secs(8);
    while !host.windows[&owner]
        .folder_snapshot
        .as_ref()
        .is_some_and(|s| {
            s.items.iter().any(|item| item.path == current)
                && s.items.iter().all(|item| item.path != renamed)
        })
    {
        super::super::tests::drain_captured(&mut host);
        assert!(
            Instant::now() < deadline,
            "refreshed Shell order after inactive move"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let app = &host.windows[&owner];
    assert_eq!(app.tabs.active_id(), Some(active));
    assert_eq!(app.path.as_ref(), Some(&current));
    assert_eq!(app.media_generation, generation);
    assert_eq!(app.image_view.zoom, ZoomMode::Custom(2.0));
    assert_eq!(app.edits, history);
    assert_eq!(app.state, PlaybackState::Paused);
    assert!(!app.image_loading);
    assert_eq!(
        std::fs::read(current).expect("current preserved"),
        b"current document"
    );
}

#[test]
#[ignore = "recycles one owned unopened fixture through the host and native Shell"]
fn inactive_recycling_keeps_current_media_and_refreshes_thumbnail_view_membership() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::inactive_recycling_keeps_current_media_and_refreshes_thumbnail_view_membership",
    ) else {
        return;
    };
    let current = root.join("current.bmp");
    let source = root.join("unopened.bmp");
    std::fs::write(&current, b"current document").expect("current");
    std::fs::write(&source, b"owned recycled fixture").expect("unopened");
    let mut host = WindowHost::new(None, None).expect("host");
    let owner = *host.windows.keys().next().expect("window");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    // No confirmation window or persistent preference write in this owned trial.
    host.delete_confirmation_suppressed = true;
    let app = host.windows.get_mut(&owner).expect("app");
    let active = app.tabs.open_new(current.clone(), MediaKind::Image);
    app.path = Some(current.clone());
    app.displayed_tab = Some(active);
    app.media_kind = Some(MediaKind::Image);
    app.state = PlaybackState::Paused;
    app.thumbnail_view_open = true;
    app.image_view.zoom = ZoomMode::Custom(2.0);
    app.edits
        .entry(active)
        .or_default()
        .push(EditOperation::FlipHorizontal, MediaKind::Image);
    let history = app.edits.clone();
    let generation = app.media_generation;
    app.begin_file_relocation_at(Kind::Delete, source.clone());
    assert_eq!(
        app.file_operations.pending.as_ref().expect("request").path,
        source
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.windows[&owner].file_operations.ready.is_none() {
        super::super::tests::drain_captured(&mut host);
        assert!(Instant::now() < deadline, "source inspection");
        std::thread::sleep(Duration::from_millis(2));
    }
    host.start_pending_file_operation();
    assert!(host.file_operation.is_some());
    while host.file_operation.is_some()
        || !host.windows[&owner]
            .folder_snapshot
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot.items.iter().any(|item| item.path == current)
                    && snapshot.items.iter().all(|item| item.path != source)
            })
    {
        super::super::tests::drain_captured(&mut host);
        assert!(
            Instant::now() < deadline,
            "native recycle and refreshed Shell listing"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let app = &host.windows[&owner];
    assert!(!source.exists());
    assert_eq!(app.tabs.active_id(), Some(active));
    assert_eq!(app.path.as_ref(), Some(&current));
    assert_eq!(app.media_generation, generation);
    assert_eq!(app.edits, history);
    assert_eq!(app.image_view.zoom, ZoomMode::Custom(2.0));
    assert!(app.thumbnail_view_open && !app.image_loading && !app.file_operations.busy());
    assert_eq!(
        std::fs::read(current).expect("current retained"),
        b"current document"
    );
    eprintln!(
        "PASS inactive recycle: exact owned target removed, current document/view/edits retained, real Shell listing refreshed; no dialog or physical input"
    );
}

#[test]
fn cross_window_drag_binds_the_sender_and_rejects_a_stale_transfer() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::cross_window_drag_binds_the_sender_and_rejects_a_stale_transfer",
    ) else {
        return;
    };
    let mut host = WindowHost::new(None, None).expect("host");
    let owner = *host.windows.keys().next().expect("source");
    let peer = host.add_application(None).expect("peer");
    let path = root.join("drag.bmp");
    let mut ids = Vec::new();
    for (key, file) in [(owner, path.clone()), (peer, root.join("other.bmp"))] {
        let app = host.windows.get_mut(&key).expect("app");
        ids.push(app.tabs.open_new(file, MediaKind::Image));
    }
    assert_eq!(ids[0], ids[1], "tab IDs are window-local");
    host.windows
        .get_mut(&owner)
        .expect("owner")
        .start_thumbnail_view_transfer(&path);
    let hover = [WindowEvent::HoveredFile(path.clone())];
    assert!(host.route_thumbnail_view_transfer(peer, &hover, false));
    assert!(host.windows[&peer].file_drop.transfer.is_none());
    assert!(host.route_thumbnail_view_transfer(peer, &hover, true));
    assert_eq!(
        host.windows[&peer]
            .file_drop
            .transfer
            .as_ref()
            .expect("receiver")
            .sender,
        Some(owner)
    );
    let release = [WindowEvent::DroppedFile(path.clone())];
    assert!(host.route_thumbnail_view_transfer(peer, &release, false));
    host.windows
        .get_mut(&owner)
        .expect("owner")
        .start_thumbnail_view_transfer(&path);
    assert!(!host.route_thumbnail_view_transfer(peer, &release, false));
    assert!(host.windows[&peer].file_drop.transfer.is_none());
}

#[test]
fn thumbnail_view_move_keeps_the_sender_slot_and_protects_dirty_documents() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::thumbnail_view_move_keeps_the_sender_slot_and_protects_dirty_documents",
    ) else {
        return;
    };
    for (case, count, index, dirty, other_window) in [
        ("middle", 3, 1, false, false),
        ("tail", 3, 2, false, false),
        ("last", 1, 0, false, false),
        ("edited", 3, 1, true, false),
        ("peer", 3, 0, false, true),
        ("hovered-tab", 3, 1, false, false),
        ("hovered-edited", 3, 1, true, false),
    ] {
        let folder = root.join(case);
        let destination = folder.join("destination");
        std::fs::create_dir_all(&destination).expect("folder");
        let paths: Vec<_> = ["z.bmp", "a.bmp", "b.bmp"]
            .into_iter()
            .take(count)
            .map(|s| folder.join(s))
            .collect();
        for path in &paths {
            crate::tab_transfer::tests::bitmap(path);
        }
        let path = paths[index].clone();
        let moved = destination.join(path.file_name().expect("name"));
        let mut host = WindowHost::new(None, None).expect("host");
        *host.captured_events.lock().expect("events") = Some(VecDeque::new());
        let sender = *host.windows.keys().next().expect("sender");
        let owner = if other_window {
            host.add_application(None).expect("peer")
        } else {
            sender
        };
        let app = host.windows.get_mut(&sender).expect("app");
        let tab = app.tabs.open_new(path.clone(), MediaKind::Image);
        app.path = Some(path.clone());
        app.displayed_tab = Some(tab);
        app.media_kind = Some(MediaKind::Image);
        app.state = PlaybackState::Paused;
        app.ui_context = Some(crate::fonts::test_context());
        app.thumbnail_view_open = true;
        if dirty {
            app.edits
                .entry(tab)
                .or_default()
                .push(EditOperation::FlipHorizontal, MediaKind::Image);
        }
        app.folder_snapshot = Some(FolderSnapshot {
            folder_identity: towavue_core::ShellIdentity::new(vec![]),
            folder_path: folder.clone(),
            items: paths
                .iter()
                .enumerate()
                .map(|(i, path)| towavue_core::FolderMediaItem {
                    path: path.clone(),
                    kind: MediaKind::Image,
                    identity: towavue_core::ShellIdentity::new(vec![i as u8]),
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::NaturalNameFallback,
            generation: 1,
            captured_at: std::time::SystemTime::now(),
        });
        let place = app
            .drag_neighbour(&path)
            .map(|next| crate::file_operations::DragPlace {
                tab,
                next,
                sender: other_window.then_some(sender),
            });
        let destination_tab = if case.starts_with("hovered-") {
            app.thumbnail_header
                .switch_tab(Some(tab), app.ui_context.as_ref());
            let peer = destination.join("peer.bmp");
            crate::tab_transfer::tests::bitmap(&peer);
            let target = app.tabs.open_new(peer, MediaKind::Image);
            app.tabs.activate(tab);
            app.activate_tab(target);
            app.thumbnail_view_open = true;
            // The native drop is accepted only once the hover preview is ready.
            app.image_loading = false;
            app.state = PlaybackState::Paused;
            Some(target)
        } else {
            None
        };
        let app = host.windows.get_mut(&owner).expect("owner");
        if other_window {
            let peer = destination.join("other.bmp");
            crate::tab_transfer::tests::bitmap(&peer);
            app.displayed_tab = Some(app.tabs.open_new(peer.clone(), MediaKind::Image));
            app.path = Some(peer);
            app.media_kind = Some(MediaKind::Image);
            app.state = PlaybackState::Paused;
        }
        app.file_operations.pending = Some(Pending {
            place,
            serial: 1,
            tab: app.displayed_tab.expect("tab"),
            origin: crate::file_operations::Origin::Document(app.path.clone().expect("path")),
            path: path.clone(),
            instance: app.media_generation,
            kind: Kind::Move,
            source: None,
        });
        app.file_operations.ready = Some((
            FileOperationSource::capture(&path).expect("version"),
            FileOperationAction::MoveToFolder(destination),
        ));
        host.start_pending_file_operation();
        let deadline = Instant::now() + Duration::from_secs(10);
        while host.file_operation.is_some() {
            super::super::tests::drain_captured(&mut host);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!path.exists() && moved.exists(), "{case}");
        let app = &host.windows[&sender];
        let expected = if count == 1 {
            &moved
        } else if index + 1 == count {
            &paths[index - 1]
        } else {
            &paths[index + 1]
        };
        if let Some(target) = destination_tab {
            assert_eq!(app.tabs.active_id(), Some(target));
            assert!(app.thumbnail_view_open, "destination remains open");
            let neighbour = app
                .tabs
                .tabs()
                .iter()
                .find(|t| t.target.current_path() == Some(expected))
                .expect("neighbour tab")
                .id;
            let app = host.windows.get_mut(&sender).expect("sender");
            app.activate_tab(neighbour);
            assert!(app.thumbnail_view_open, "sender restored: {case}");
            app.close_thumbnail_view();
            app.activate_tab(target);
            assert!(app.thumbnail_view_open, "sender did not affect destination");
            app.activate_tab(neighbour);
            assert!(
                !app.thumbnail_view_open,
                "explicit close wins on later visits"
            );
        } else {
            assert!(app.thumbnail_view_open, "{case}");
        }
        let app = &host.windows[&sender];
        assert_eq!(app.path.as_ref(), Some(expected), "{case}");
        if dirty {
            assert!(app.edits[&tab].is_dirty());
            assert_ne!(app.tabs.active_id(), Some(tab));
        } else {
            assert_eq!(app.tabs.active_id(), Some(tab));
        }
    }
}

#[test]
fn gallery_rename_and_move_follow_open_tabs_without_registering_a_new_visit() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::file_operations::tests::gallery_rename_and_move_follow_open_tabs_without_registering_a_new_visit",
    ) else {
        return;
    };
    let source = root.join("original.bmp");
    let renamed = root.join("renamed.bmp");
    let folder = root.join("dest");
    std::fs::create_dir(&folder).expect("destination");
    crate::tab_transfer::tests::bitmap(&source);
    let mut host = WindowHost::new(None, None).expect("host");
    let owner = *host.windows.keys().next().expect("owner");
    host.add_application(None).expect("second window");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    let peer = *host
        .windows
        .keys()
        .find(|key| **key != owner)
        .expect("peer");
    let app = host.windows.get_mut(&peer).expect("peer");
    let tab = app.tabs.open_new(source.clone(), MediaKind::Image);
    app.path = Some(source.clone());
    app.media_kind = Some(MediaKind::Image);
    app.state = PlaybackState::Paused;
    app.displayed_tab = Some(tab);
    let app = host.windows.get_mut(&owner).expect("gallery");
    let gallery = app.tabs.gallery().expect("gallery");
    app.tabs.activate(gallery);
    app.state = PlaybackState::Paused;
    app.recent_files = Some(
        towavue_runtime_windows::RecentFiles::new(root.join("recent.txt"), || {}).expect("history"),
    );
    app.recent_files
        .as_ref()
        .expect("worker")
        .record(source.clone());
    let wait = |host: &mut WindowHost, expected: &[PathBuf]| {
        let app = host.windows.get_mut(&owner).expect("gallery");
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.gallery_paths != expected || app.recent_paths != expected {
            app.handle_app_event(AppEvent::RecentFilesReady);
            assert!(
                Instant::now() < deadline,
                "history update: {:?}",
                app.gallery_paths
            );
            std::thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(app.tabs.active_id(), Some(gallery));
        assert!(app.path.is_none());
    };
    wait(&mut host, std::slice::from_ref(&source));
    choose_at(&mut host, owner, Kind::Rename, source, renamed.clone());
    wait(&mut host, std::slice::from_ref(&renamed));
    assert_eq!(host.windows[&peer].path.as_ref(), Some(&renamed));
    choose_at(&mut host, owner, Kind::Move, renamed, folder.clone());
    wait(&mut host, &[]);
    let moved = folder.join("renamed.bmp");
    let app = host.windows.get_mut(&peer).expect("peer");
    assert_eq!(app.path.as_ref(), Some(&moved));
    assert!(moved.exists());
    app.viewed_media.qualify(tab, &moved);
    assert_eq!(app.viewed_media.take_pending(), [(moved.clone(), true)]);

    // A later explicit visit can qualify again. Simulate the recycle report
    // without sending a fixture to the user's Recycle Bin.
    let app = host.windows.get_mut(&owner).expect("gallery");
    app.recent_files
        .as_ref()
        .expect("worker")
        .record(moved.clone());
    wait(&mut host, std::slice::from_ref(&moved));
    let app = host.windows.get_mut(&owner).expect("gallery");
    app.finish_gallery_operation(Kind::Move, &moved, &FileOperationOutcome::Skipped);
    app.finish_gallery_operation(
        Kind::Move,
        &moved,
        &FileOperationOutcome::CopiedButSourceRetained(root.join("copy.bmp")),
    );
    let other = root.join("other.bmp");
    crate::tab_transfer::tests::bitmap(&other);
    app.recent_files
        .as_ref()
        .expect("worker")
        .record(other.clone());
    wait(&mut host, &[other.clone(), moved.clone()]);
    host.windows
        .get_mut(&owner)
        .expect("gallery")
        .finish_gallery_operation(Kind::Delete, &moved, &FileOperationOutcome::Recycled);
    wait(&mut host, &[other]);
}
