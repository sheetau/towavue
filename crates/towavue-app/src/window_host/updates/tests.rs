use super::*;

#[test]
fn japanese_update_notices_preserve_states_external_details_and_guarded_edits() {
    use crate::localization::{Language, Settings};
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::japanese_update_notices_preserve_states_external_details_and_guarded_edits",
    ) else {
        return;
    };
    let path = root.join("日本語 {source}.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let original = std::fs::read(&path).expect("source");
    for density in [1.0, 1.25, 2.0] {
        let (mut host, first, second) = host();
        let id = attach(&mut host, second, &path, true);
        host.language.settings = Settings {
            display: Language::Japanese,
            next: Language::English,
            saving: false,
        };
        for app in host.windows.values_mut() {
            app.language_settings = host.language.settings;
            let context = crate::fonts::test_context();
            crate::localization::test_ui::configure_japanese(&context, density);
            app.ui_context = Some(context);
        }
        let history = host.windows[&second].edits.clone();
        let check = |host: &mut WindowHost, expected: &str| {
            for app in host.windows.values_mut() {
                assert_eq!(
                    app.update_panel
                        .as_ref()
                        .and_then(crate::updates::Panel::text),
                    Some(expected)
                );
                assert!(!app.exit_requested);
                let context = app.ui_context.clone().expect("context");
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
                            app.draw_update_panel(ui.ctx(), &mut Vec::new());
                        },
                    );
                }
                assert_eq!(output.pixels_per_point, density);
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == expected && text.galley.rows.len()==1)), "painted status: {expected}");
            }
            assert_eq!(host.windows[&second].edits, history);
        };

        host.updates.enabled = false;
        host.check_updates(true);
        check(
            &mut host,
            "自動更新は、インストールされた製品版で利用できます。",
        );
        host.updates.enabled = true;
        host.check_updates(true);
        assert!(host.updates.checking && host.updates.manual && host.updates.next_check.is_some());
        check(&mut host, "更新を確認中…");
        host.update_event(UpdateEvent::Current);
        assert!(!host.updates.checking && !host.updates.manual);
        check(&mut host, "利用できる新しい更新はありません。");
        host.update_status("retained automatic-check notice");
        host.update_event(UpdateEvent::Current);
        check(&mut host, "retained automatic-check notice");
        host.updates.deferring = true;
        host.update_event(UpdateEvent::Deferred);
        assert!(!host.updates.deferring);
        check(&mut host, "更新は次回起動時にインストールされます。");

        let detail = "native {detail} 日本語.png 0x80004005";
        let expected = format!("更新を利用できません: {detail}");
        host.update_event(UpdateEvent::Unavailable(detail.into()));
        assert!(!host.updates.enabled && host.updates.next_check.is_none());
        check(&mut host, &expected);
        host.update_status("replace this transient notice");
        host.check_updates(true);
        check(&mut host, &expected);
        host.update_event(UpdateEvent::Error {
            message: detail.into(),
            startup: false,
            operation: None,
        });
        check(&mut host, &expected);

        let failure: towavue_runtime_windows::update::UpdateError =
            towavue_runtime_windows::update::SignedUpdate::authenticate(b"invalid", b"invalid")
                .expect_err("malformed signed metadata")
                .into();
        assert_eq!(
            failure.to_string(),
            "invalid or unsupported update metadata"
        );
        host.update_event(UpdateEvent::Unavailable(failure.clone()));
        check(
            &mut host,
            "更新を利用できません: 更新情報が不正か、対応していない形式です",
        );
        host.check_updates(true);
        check(
            &mut host,
            "更新を利用できません: 更新情報が不正か、対応していない形式です",
        );
        host.update_event(UpdateEvent::Error {
            message: failure,
            startup: false,
            operation: None,
        });
        check(
            &mut host,
            "更新を利用できません: 更新情報が不正か、対応していない形式です",
        );

        host.windows.get_mut(&second).expect("second").about_open = true;
        host.begin_update(false);
        assert!(host.updates.attempt.is_none());
        check(
            &mut host,
            "更新をインストールする前に、すべてのウィンドウで実行中の操作を完了してください。",
        );
        host.windows.get_mut(&second).expect("second").about_open = false;
        for (reason, expected) in [
            (
                Text::UpdateCancelled,
                "更新をキャンセルしました。ウィンドウは開いたままです。",
            ),
            (
                Text::UpdateCancelledChanged,
                "ウィンドウの状態が変わったため、更新をキャンセルしました。",
            ),
            (
                Text::UpdateCancelledSave,
                "ウィンドウの状態が変わったか保存がキャンセルされたため、更新をキャンセルしました。",
            ),
            (Text::UpdateStartFailed, "更新を開始できませんでした。"),
            (
                Text::UpdateCancelledByLaunch,
                "別の起動要求があったため、更新をキャンセルしました。",
            ),
        ] {
            host.begin_update(false);
            let token = host.updates.attempt.as_ref().expect("guarding").token;
            assert!(host.windows[&first].update_is_held());
            assert!(host.windows[&second].pending_guard.is_some());
            host.cancel_update(reason);
            assert!(host.updates.attempt.is_none());
            assert_eq!(host.updates.cancelling, Some(token));
            check(&mut host, expected);
            host.update_event(UpdateEvent::Cancelled(token));
            assert!(host.updates.cancelling.is_none());
            assert!(host.windows[&second].edits[&id].is_dirty());
        }
        host.begin_language_restart(first, Language::English);
        host.cancel_update(Text::UpdateCancelled);
        check(
            &mut host,
            Text::LanguageRestartCancelled.in_language(Language::Japanese),
        );
        assert!(host.language_restart_ready().is_none());
    }
    assert_eq!(std::fs::read(&path).expect("unchanged source"), original);
}

#[test]
fn language_restart_coordinates_dirty_windows_and_never_commits_an_update() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::language_restart_coordinates_dirty_windows_and_never_commits_an_update",
    ) else {
        return;
    };
    let path = root.join("original.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let original = std::fs::read(&path).expect("source bytes");
    let (mut host, first, second) = host();
    let third = host.add_application(None).expect("clean peer");
    host.windows.get_mut(&third).expect("third").state = PlaybackState::Paused;
    let a = attach(&mut host, first, &path, true);
    let b = attach(&mut host, second, &path, true);
    host.language.settings.next = localization::Language::Japanese;
    let edits: Vec<_> = host.windows.values().map(|app| app.edits.clone()).collect();

    // The real native-response boundary routes through the host, without showing UI.
    let app = host.windows.get_mut(&first).expect("origin");
    app.open_native_prompt(FallbackPrompt::LanguageRestart(
        localization::Language::Japanese,
        "saved".into(),
    ));
    let (_, buttons) = app.native_prompt_content(app.native_prompt.as_ref().expect("prompt"));
    assert!(matches!(buttons, PromptButtons::RestartApplication));
    app.finish_native_prompt(Ok(PromptResponse::Yes));
    crate::window_host::tests::drain_captured(&mut host);
    let token = host.updates.attempt.as_ref().expect("guards").token;
    assert!(host.windows[&third].update_is_held());
    host.windows
        .get_mut(&first)
        .expect("first")
        .resolve_guard(GuardDecision::Discard);
    // An update worker cannot approve or terminate a language restart.
    host.update_event(UpdateEvent::HandoffReady(token));
    host.update_event(UpdateEvent::Committed(token));
    assert!(host.windows.values().all(|app| !app.exit_requested));
    host.windows
        .get_mut(&second)
        .expect("second")
        .resolve_guard(GuardDecision::Cancel);
    crate::window_host::tests::drain_captured(&mut host);
    host.advance_update();
    assert!(host.updates.attempt.is_none() && host.updates.cancelling.is_none());
    assert!(host.language_restart_ready().is_none());
    assert_eq!(
        host.windows
            .values()
            .map(|app| app.edits.clone())
            .collect::<Vec<_>>(),
        edits
    );
    assert!(
        host.windows
            .values()
            .all(|app| !app.exit_requested && app.update_close.is_none())
    );

    // A late save continuation from the cancelled attempt cannot approve a new one.
    host.begin_language_restart(first, localization::Language::Japanese);
    let next = host.updates.attempt.as_ref().expect("new guards").token;
    assert_ne!(next, token);
    host.windows
        .get_mut(&first)
        .expect("first")
        .perform_guarded(GuardedAction::CoordinatedExit(token));
    assert!(!host.windows[&first].update_is_held());
    host.windows
        .get_mut(&first)
        .expect("first")
        .resolve_guard(GuardDecision::Discard);
    host.windows
        .get_mut(&second)
        .expect("second")
        .resolve_guard(GuardDecision::Discard);
    host.advance_update();
    assert_eq!(
        host.language_restart_ready(),
        Some(localization::Language::English)
    );
    assert!(host.windows.values().all(|app| app.exit_requested));
    assert!(
        host.windows[&first].edits[&a].is_dirty() && host.windows[&second].edits[&b].is_dirty()
    );
    assert_eq!(std::fs::read(&path).expect("original retained"), original);
    assert!(host.updates.cancelling.is_none() && !host.updates.deferring);
}

#[test]
fn language_restart_rejects_busy_stale_and_changed_owners() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::language_restart_rejects_busy_stale_and_changed_owners",
    ) else {
        return;
    };
    let (mut host, first, second) = host();
    host.language.settings.next = localization::Language::Japanese;
    host.windows.get_mut(&second).expect("peer").about_open = true;
    host.begin_language_restart(first, localization::Language::Japanese);
    assert!(host.updates.attempt.is_none());
    host.windows.get_mut(&second).expect("peer").about_open = false;
    host.begin_language_restart(first, localization::Language::English);
    assert!(
        host.updates.attempt.is_none(),
        "stale notice must not restart"
    );
    host.language.settings.saving = true;
    host.begin_language_restart(first, localization::Language::Japanese);
    assert!(host.updates.attempt.is_none());
    host.language.settings.saving = false;
    let path = root.join("source.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let id = attach(&mut host, second, &path, true);
    host.begin_language_restart(first, localization::Language::Japanese);
    let changed = host.windows[&second].edits[&id].clone();
    host.windows
        .get_mut(&first)
        .expect("approved peer")
        .edits
        .insert(id, changed);
    host.advance_update();
    assert!(host.updates.attempt.is_none() && host.language_restart_ready().is_none());
    assert!(host.windows.values().all(|app| !app.exit_requested));
}

fn host() -> (WindowHost, WindowKey, WindowKey) {
    let mut host = WindowHost::new(None, None).expect("host");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    let first = *host.windows.keys().next().expect("first");
    let second = host.add_application(None).expect("second");
    for app in host.windows.values_mut() {
        app.state = PlaybackState::Paused;
    }
    host.updates.enabled = true;
    host.updates.headless_prompt = true;
    (host, first, second)
}

fn attach(host: &mut WindowHost, key: WindowKey, path: &Path, dirty: bool) -> TabId {
    let app = host.windows.get_mut(&key).expect("window");
    let id = app.tabs.open_new(path.to_owned(), MediaKind::Image);
    app.path = Some(path.to_owned());
    app.displayed_tab = Some(id);
    app.media_kind = Some(MediaKind::Image);
    app.state = PlaybackState::Paused;
    app.ui_context = Some(crate::fonts::test_context());
    app.source_versions.insert(
        id,
        Some(towavue_runtime_windows::FileOperationSource::capture(path).expect("source")),
    );
    if dirty {
        app.edits
            .entry(id)
            .or_default()
            .push(EditOperation::FlipHorizontal, MediaKind::Image);
    }
    id
}

fn ready(host: &mut WindowHost, phase: UpdatePhase, startup: bool) {
    host.update_event(UpdateEvent::Ready {
        version: "1.0.1".parse().expect("version"),
        phase,
        startup,
    });
}

fn choose(host: &mut WindowHost, key: WindowKey, action: Action) {
    let app = host.windows.get_mut(&key).expect("window");
    app.handle_update_action(action);
    crate::window_host::tests::drain_captured(host);
}

#[test]
fn focus_checks_are_silent_and_manual_checks_reach_the_active_owner() {
    let Some(_root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::focus_checks_are_silent_and_manual_checks_reach_the_active_owner",
    ) else {
        return;
    };
    let (mut host, first, second) = host();
    host.last_active_window = Some(second);
    host.update_status("unchanged");
    host.check_updates_on_focus();
    let deadline = host.updates.next_check;
    host.check_updates_on_focus();
    assert!(host.updates.checking && host.updates.focus_check);
    assert_eq!(deadline, host.updates.next_check);
    host.update_event(UpdateEvent::Error {
        message: "offline".into(),
        startup: false,
        operation: None,
    });
    assert!(!host.updates.checking);
    assert_eq!(
        host.windows[&first]
            .update_panel
            .as_ref()
            .and_then(crate::updates::Panel::text)
            .expect("unchanged panel"),
        "unchanged"
    );
    host.check_updates_on_focus();
    choose(&mut host, second, Action::Check);
    assert!(host.updates.manual_pending);
    host.update_event(UpdateEvent::Current);
    assert!(host.updates.checking && host.updates.manual && !host.updates.manual_pending);
    ready(&mut host, UpdatePhase::Ready, false);
    assert!(host.windows[&first].update_notice.is_none());
    assert!(host.windows[&second].update_notice.is_some());
    choose(&mut host, second, Action::NextLaunch);
    host.update_event(UpdateEvent::Deferred);
    let periodic = host.updates.next_check;
    host.check_updates_on_focus();
    assert!(host.updates.focus_check);
    // The service returns Current for automatic checks of a scheduled update.
    host.update_event(UpdateEvent::Current);
    assert_eq!(periodic, host.updates.next_check);
    assert!(!host.updates.checking && host.updates.notice.is_none());
    choose(&mut host, second, Action::Check);
    assert!(host.updates.manual);
    ready(&mut host, UpdatePhase::NextLaunch, false);
    assert!(host.windows[&second].update_notice.is_some());
}

#[test]
fn download_needs_a_matching_choice_and_reminders_ignore_focus() {
    let (mut host, first, second) = host();
    let version = ReleaseVersion(1, 1, 2);
    host.check_updates(false);
    host.update_event(UpdateEvent::Available(version));
    assert_eq!(
        host.windows[&first].update_notice,
        Some(Notice::Available(version))
    );
    assert!(host.windows.values().all(|app| app.update_panel.is_none()));
    choose(&mut host, first, Action::Install);
    choose(&mut host, first, Action::NextLaunch);
    choose(&mut host, first, Action::Download(ReleaseVersion(1, 1, 3)));
    assert!(!host.updates.deferring && host.updates.attempt.is_none() && !host.updates.downloading);
    choose(&mut host, first, Action::RemindLater);
    let next = host.updates.next_check.expect("reminder");
    assert!(next > Instant::now());
    host.check_updates_on_focus();
    host.advance_update();
    assert!(!host.updates.checking && host.updates.notice.is_none());
    assert_eq!(host.updates.next_check, Some(next));
    host.last_active_window = Some(second);
    choose(&mut host, second, Action::Check);
    assert!(host.updates.manual && host.updates.checking);
    host.update_event(UpdateEvent::Available(version));
    assert_eq!(
        host.windows[&second].update_notice,
        Some(Notice::Available(version))
    );
    choose(&mut host, second, Action::Download(version));
    assert!(host.updates.downloading && host.updates.notice.is_none());
    choose(&mut host, second, Action::Check);
    assert!(!host.updates.manual_pending);
    assert!(host.windows.values().all(|app| matches!(app.update_panel, Some(crate::updates::Panel::Downloading(v, 0)) if v == version)));
    ready(&mut host, UpdatePhase::Ready, false);
    assert!(!host.updates.downloading);
    assert!(host.windows.values().all(|app| app.update_panel.is_none()));
    choose(&mut host, second, Action::NextLaunch);
    assert!(host.updates.deferring);
}

#[test]
fn downloaded_notice_waits_for_a_native_owner_window() {
    let Some(_root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::downloaded_notice_waits_for_a_native_owner_window",
    ) else {
        return;
    };
    let (mut host, _, _) = host();
    host.updates.headless_prompt = false;
    ready(&mut host, UpdatePhase::Ready, true);
    assert!(host.updates.notice.is_some());
    assert!(
        host.windows
            .values()
            .all(|app| app.update_notice.is_none() && app.native_prompt.is_none())
    );
}

#[test]
fn ready_update_requires_a_choice_and_errors_keep_their_reason() {
    let Some(_root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::ready_update_requires_a_choice_and_errors_keep_their_reason",
    ) else {
        return;
    };
    let (mut host, first, _) = host();
    ready(&mut host, UpdatePhase::Ready, false);
    let app = host.windows.get_mut(&first).expect("window");
    assert!(app.native_prompt.is_none() && app.update_notice.is_some());
    assert!(!app.modal_input_blocked());
    assert!(!app.dismiss_overlay_or_fullscreen());
    host.advance_update();
    assert!(host.windows[&first].update_notice.is_some());
    assert!(host.updates.attempt.is_none() && !host.updates.deferring);
    choose(&mut host, first, Action::NextLaunch);
    assert!(host.updates.deferring);
    host.update_event(UpdateEvent::Deferred);
    assert!(host.updates.notice.is_none());
    assert!(host.windows.values().all(|app| !app.exit_requested));
    host.update_event(UpdateEvent::Unavailable(
        "Run Setup to recover the installation.".into(),
    ));
    host.check_updates(true);
    assert!(!host.updates.enabled && host.updates.next_check.is_none());
    assert_eq!(
        host.updates.unavailable.as_deref(),
        Some("Update unavailable: Run Setup to recover the installation.")
    );
    assert_eq!(
        host.windows[&first]
            .update_panel
            .as_ref()
            .and_then(crate::updates::Panel::text),
        host.updates.unavailable.as_deref()
    );
}

#[test]
fn update_all_window_discard_waits_for_helper_ack_and_cancellation_preserves_edits() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::update_all_window_discard_waits_for_helper_ack_and_cancellation_preserves_edits",
    ) else {
        return;
    };
    let path = root.join("source.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let (mut host, first, second) = host();
    let id = attach(&mut host, second, &path, true);
    ready(&mut host, UpdatePhase::Ready, false);
    choose(&mut host, first, Action::Install);
    let token = host.updates.attempt.as_ref().expect("guarding").token;
    assert!(host.windows[&first].update_is_held());
    let approved = host.windows.get_mut(&first).expect("approved peer");
    assert!(!approved.dialog_input_blocked_for_update_save(Some(token)));
    assert!(approved.dialog_input_blocked_for_update_save(Some(token + 1)));
    approved.about_open = true;
    assert!(
        approved.dialog_input_blocked_for_update_save(Some(token)),
        "ordinary dialogs still block publication"
    );
    approved.about_open = false;
    assert!(
        matches!(host.windows[&second].pending_guard, Some(GuardedAction::CoordinatedExit(t)) if t == token)
    );
    assert!(host.windows.values().all(|app| !app.exit_requested));
    host.windows
        .get_mut(&second)
        .expect("second")
        .resolve_guard(GuardDecision::Cancel);
    host.advance_update();
    host.clear_stale_update_guards();
    assert!(host.updates.attempt.is_none());
    assert!(
        host.windows
            .values()
            .all(|app| !app.exit_requested && app.update_close.is_none())
    );
    assert!(host.windows[&second].edits[&id].is_dirty());
    host.update_event(UpdateEvent::HandoffReady(token));
    assert!(host.updates.attempt.is_none());
    crate::window_host::tests::drain_captured(&mut host);
    host.update_event(UpdateEvent::Cancelled(token));

    ready(&mut host, UpdatePhase::Failed, false);
    choose(&mut host, first, Action::Install);
    host.windows
        .get_mut(&second)
        .expect("second")
        .resolve_guard(GuardDecision::Discard);
    host.advance_update();
    let next = host.updates.attempt.as_ref().expect("preparing");
    assert!(next.step == Step::Preparing);
    let next = next.token;
    assert_ne!(next, token);
    host.update_event(UpdateEvent::HandoffReady(token));
    assert_eq!(
        host.updates
            .attempt
            .as_ref()
            .expect("ignore stale helper")
            .token,
        next
    );
    assert!(host.windows.values().all(|app| !app.exit_requested));
    host.update_event(UpdateEvent::HandoffReady(next));
    assert!(host.update_committing());
    choose(&mut host, first, Action::Cancel);
    assert!(
        host.update_committing(),
        "commit point cannot be reversed by a late click"
    );
    host.update_event(UpdateEvent::Committed(token));
    assert!(host.windows.values().all(|app| !app.exit_requested));
    host.update_event(UpdateEvent::Committed(next));
    assert!(host.windows.values().all(|app| app.exit_requested));
}

#[test]
fn update_cancel_before_ready_event_and_stale_save_continuations_never_close_windows() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::update_cancel_before_ready_event_and_stale_save_continuations_never_close_windows",
    ) else {
        return;
    };
    let (mut host, first, _) = host();
    ready(&mut host, UpdatePhase::Ready, false);
    choose(&mut host, first, Action::Install);
    let token = host.updates.attempt.as_ref().expect("preparing").token;
    // Deliberately route worker readiness before the queued UI cancellation.
    host.windows
        .get_mut(&first)
        .expect("first")
        .handle_update_action(Action::Cancel);
    host.update_event(UpdateEvent::HandoffReady(token));
    assert!(!host.update_committing());
    crate::window_host::tests::drain_captured(&mut host);
    host.update_event(UpdateEvent::Cancelled(token));
    let app = host.windows.get_mut(&first).expect("first");
    app.request_guarded(GuardedAction::CoordinatedExit(token));
    app.perform_guarded(GuardedAction::CoordinatedExit(token));
    assert!(!app.exit_requested && app.pending_guard.is_none());
    app.pending_guard = Some(GuardedAction::CoordinatedExit(token));
    host.clear_stale_update_guards();
    assert!(host.windows[&first].pending_guard.is_none());
    // The OS Close button cancels the attempt even while a dirty guard is open.
    let path = root.join("source.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    attach(&mut host, first, &path, true);
    ready(&mut host, UpdatePhase::Ready, false);
    choose(&mut host, first, Action::Install);
    host.windows
        .get_mut(&first)
        .expect("first")
        .request_guarded(GuardedAction::Exit);
    host.advance_update();
    host.clear_stale_update_guards();
    assert!(host.updates.attempt.is_none());
    assert!(host.windows.values().all(|app| !app.exit_requested));
}

#[test]
fn update_next_launch_runs_only_before_primary_startup_and_failures_require_a_choice() {
    let Some(_root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::update_next_launch_runs_only_before_primary_startup_and_failures_require_a_choice",
    ) else {
        return;
    };
    let (mut host, first, _) = host();
    ready(&mut host, UpdatePhase::Ready, false);
    choose(&mut host, first, Action::NextLaunch);
    assert!(host.updates.deferring && host.updates.attempt.is_none());
    host.update_event(UpdateEvent::Deferred);
    assert!(host.updates.notice.is_none());
    assert!(host.windows.values().all(|app| !app.exit_requested));
    ready(&mut host, UpdatePhase::NextLaunch, true);
    assert!(
        host.updates.attempt.is_none(),
        "a forwarded launch already released the startup gate"
    );
    for app in host.windows.values_mut() {
        app.update_notice = None;
    }
    host.updates.startup = true;
    ready(&mut host, UpdatePhase::Failed, true);
    assert!(!host.updates.startup && host.updates.attempt.is_none());
    assert_eq!(host.updates.notice, Some(Notice::Ready { failed: true }));
    for app in host.windows.values_mut() {
        app.update_notice = None;
        app.native_prompt = None;
    }
    host.updates.startup = true;
    ready(&mut host, UpdatePhase::NextLaunch, true);
    assert!(host.updates.startup);
    assert!(
        host.updates
            .attempt
            .as_ref()
            .is_some_and(|a| a.step == Step::Preparing)
    );
}

#[test]
fn update_approved_peer_is_invalidated_by_real_source_save_and_active_exports_delay_install() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::update_approved_peer_is_invalidated_by_real_source_save_and_active_exports_delay_install",
    ) else {
        return;
    };
    let path = root.join("source.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let before = std::fs::read(&path).expect("original");
    let (mut host, first, second) = host();
    let first_id = attach(&mut host, first, &path, true);
    attach(&mut host, second, &path, false);
    ready(&mut host, UpdatePhase::Ready, false);
    choose(&mut host, first, Action::Install);
    assert!(host.windows[&second].update_is_held());
    host.windows
        .get_mut(&first)
        .expect("first")
        .resolve_guard(GuardDecision::Save);
    assert!(host.windows[&first].active_export.is_some());
    let deadline = Instant::now() + Duration::from_secs(15);
    while host.source_save.is_some() || host.windows[&first].active_export.is_some() {
        assert!(Instant::now() < deadline, "save publication");
        crate::window_host::tests::drain_captured(&mut host);
        host.advance_source_save();
        host.advance_update();
        std::thread::sleep(Duration::from_millis(2));
    }
    host.advance_update();
    host.clear_stale_update_guards();
    assert!(
        host.updates.attempt.is_none(),
        "peer edits changed after its approval"
    );
    assert!(
        host.windows
            .values()
            .all(|app| !app.exit_requested && app.export_error.is_none())
    );
    assert!(!host.windows[&first].edits[&first_id].is_dirty());
    assert_ne!(std::fs::read(&path).expect("saved"), before);
    let token = host.updates.cancelling.expect("cancel worker");
    host.update_event(UpdateEvent::Cancelled(token));
    let app = host.windows.get_mut(&first).expect("first");
    app.edits
        .get_mut(&first_id)
        .expect("history")
        .push(EditOperation::FlipVertical, MediaKind::Image);
    assert!(app.save_source(None));
    ready(&mut host, UpdatePhase::Ready, false);
    // The other window may show the notification, but its Install choice must
    // not approve or terminate an export running in this first window.
    choose(&mut host, second, Action::Install);
    assert!(host.updates.attempt.is_none());
    while host.source_save.is_some() || host.windows[&first].active_export.is_some() {
        assert!(Instant::now() < deadline, "second save publication");
        crate::window_host::tests::drain_captured(&mut host);
        host.advance_source_save();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn update_prepare_status_has_no_modal_and_keeps_escape_at_supported_densities() {
    update_status_in_language(crate::localization::Language::English);
}

#[test]
fn japanese_relaunch_has_no_panel_and_obeys_modal_and_commit_guards() {
    update_status_in_language(crate::localization::Language::Japanese);
}

fn update_status_in_language(language: crate::localization::Language) {
    let name = if language == crate::localization::Language::Japanese {
        "window_host::updates::tests::japanese_relaunch_has_no_panel_and_obeys_modal_and_commit_guards"
    } else {
        "window_host::updates::tests::update_prepare_status_has_no_modal_and_keeps_escape_at_supported_densities"
    };
    let Some(_root) = crate::tests::isolated_test_root(name) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    for density in [1.0, 1.25, 2.0] {
        for (fullscreen, committing, native) in [
            (false, false, false),
            (false, true, false),
            (true, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let context = crate::fonts::test_context();
            if language == crate::localization::Language::Japanese {
                crate::localization::test_ui::configure_japanese(&context, density);
            }
            context.global_style_mut(chrome::style);
            context.set_pixels_per_point(density);
            context.enable_accesskit();
            app.fullscreen = fullscreen;
            app.native_prompt = native.then_some(FallbackPrompt::ExportBusy);
            app.update_close = Some(Close {
                token: 1,
                purpose: ClosePurpose::Update,
                approved: Some(app.edits.clone()),
                committing,
            });
            assert!(app.modal_input_blocked());
            for pass in 0..3 {
                let mut actions = Vec::new();
                let events = if pass == 2 {
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]
                } else {
                    Vec::new()
                };
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600.0, 360.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| app.draw_ui(ui, &mut actions),
                );
                assert!(!output.shapes.is_empty());
                assert!(context.memory(|memory| memory.top_modal_layer().is_none()));
                if pass == 1 {
                    let tree = output
                        .platform_output
                        .accesskit_update
                        .expect("accessibility");
                    assert!(!tree.nodes.iter().any(|(_, node)| {
                        node.label() == Some(Text::NativeUpdateTitle.in_language(language))
                    }));
                    if !fullscreen {
                        assert!(context.memory(|m| m.area_rect("update-status").is_some()));
                        assert_eq!(
                            tree.nodes.iter().any(|(_, node)| {
                                node.label() == Some(Text::UpdateCancel.in_language(language))
                            }),
                            !committing
                        );
                    }
                }
                assert_eq!(
                    actions
                        .iter()
                        .any(|a| matches!(a, UiAction::Update(Action::Cancel))),
                    !committing && !native && pass == 2,
                    "density {density}, fullscreen {fullscreen}, committing {committing}, native {native}, pass {pass}"
                );
            }
        }
    }
}

#[test]
fn update_untitled_save_as_cancel_keeps_private_pixels_and_late_save_cannot_exit() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::update_untitled_save_as_cancel_keeps_private_pixels_and_late_save_cannot_exit",
    ) else {
        return;
    };
    let (mut host, first, second) = host();
    let app = host.windows.get_mut(&first).expect("first");
    app.ui_context = Some(crate::fonts::test_context());
    app.open_pasted_image(crate::image_paste::tests::fixture())
        .expect("owned paste");
    let id = app.tabs.active_id().expect("pasted image");
    app.dispatch(CommandId::RotateClockwise);
    let original = app.document_input(id).expect("retained pixels");
    ready(&mut host, UpdatePhase::Ready, false);
    choose(&mut host, first, Action::Install);
    let token = host.updates.attempt.as_ref().expect("guards").token;
    assert!(host.windows[&second].update_is_held());
    let app = host.windows.get_mut(&first).expect("first");
    // Inject the pending native picker boundary, without displaying a picker.
    app.pending_dialog = Some(DialogIntent::Export {
        tab: id,
        source: original.logical_path().to_owned(),
        kind: MediaKind::Image,
        generation: app.media_generation,
        output: ExportOutput::Media,
        continuation: app.pending_guard.take(),
    });
    app.finish_test_dialog(Ok(None));
    crate::window_host::tests::drain_captured(&mut host);
    host.advance_update();
    host.clear_stale_update_guards();
    assert!(host.updates.attempt.is_none());
    assert!(host.windows[&first].path.is_none() && host.windows[&first].edits[&id].is_dirty());
    assert_eq!(
        host.windows[&first]
            .document_input(id)
            .expect("pixels kept"),
        original
    );
    host.update_event(UpdateEvent::Cancelled(token));
    ready(&mut host, UpdatePhase::Ready, false);
    choose(&mut host, first, Action::Install);
    let next = host.updates.attempt.as_ref().expect("new guards").token;
    let target = root.join("saved.png");
    let app = host.windows.get_mut(&first).expect("first");
    let continuation = app.pending_guard.take();
    assert!(app.start_test_save_as(target.clone(), continuation));
    choose(&mut host, second, Action::Cancel);
    let deadline = Instant::now() + Duration::from_secs(15);
    while host.source_save.is_some() || host.windows[&first].active_export.is_some() {
        assert!(Instant::now() < deadline, "accepted Save as completion");
        crate::window_host::tests::drain_captured(&mut host);
        host.advance_source_save();
        host.advance_update();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        host.windows
            .values()
            .all(|app| !app.exit_requested && app.export_error.is_none())
    );
    assert_eq!(host.windows[&first].path.as_ref(), Some(&target));
    assert!(!host.windows[&first].edits[&id].is_dirty());
    assert!(target.is_file());
    host.update_event(UpdateEvent::HandoffReady(next));
    assert!(host.updates.attempt.is_none());
}

#[test]
#[ignore = "requires hidden native D3D11 windows; injected update events, no installation"]
fn native_update_startup_gate_recovers_initial_media_and_dirty_cancel_keeps_every_window() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::native_update_startup_gate_recovers_initial_media_and_dirty_cancel_keeps_every_window",
    ) else {
        return;
    };
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let path = root.join("initial.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    struct Trial {
        host: WindowHost,
        path: PathBuf,
        deadline: Instant,
        completed: bool,
    }
    impl ApplicationHandler<Event> for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            self.host.updates.startup = true;
            self.host.start_pending(event_loop, false);
            assert!(
                self.host.windows.values().all(
                    |app| app.window.is_none() && app.initial_path.as_ref() == Some(&self.path)
                )
            );
            ready(&mut self.host, UpdatePhase::NextLaunch, true);
            self.host.start_pending(event_loop, false);
            assert!(
                self.host
                    .windows
                    .values()
                    .all(|app| app.window.is_none() && app.media_kind.is_none())
            );
            let token = self
                .host
                .updates
                .attempt
                .as_ref()
                .expect("startup handoff")
                .token;
            self.host.update_event(UpdateEvent::Error {
                message: "Controlled helper failure".into(),
                startup: false,
                operation: Some(token),
            });
            self.host.update_event(UpdateEvent::Cancelled(token));
            self.host.add_application(None).expect("second");
            self.host.start_pending(event_loop, false);
            assert_eq!(self.host.windows.len(), 2);
            assert!(self.host.windows.values().all(|app| {
                app.window.as_ref().expect("native window").is_visible() == Some(false)
            }));
        }
        fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
            self.host.route(event);
        }
        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            self.host.window_event(event_loop, id, event);
        }
        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            assert!(Instant::now() < self.deadline, "native update deadline");
            if !self.completed {
                let first = *self.host.windows.keys().next().expect("first");
                let app = &self.host.windows[&first];
                if app.image_loading || app.image.is_none() {
                    self.host.prepare_wait();
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        Instant::now() + Duration::from_millis(10),
                    ));
                    return;
                }
                assert_eq!(app.path.as_ref(), Some(&self.path));
                let app = self.host.windows.get_mut(&first).expect("first");
                let id = app.tabs.active_id().expect("initial media");
                app.edits
                    .entry(id)
                    .or_default()
                    .push(EditOperation::FlipHorizontal, MediaKind::Image);
                ready(&mut self.host, UpdatePhase::Ready, false);
                self.host
                    .windows
                    .get_mut(&first)
                    .expect("first")
                    .render_frame();
                choose(&mut self.host, first, Action::Install);
                assert!(matches!(
                    self.host.windows[&first].pending_guard,
                    Some(GuardedAction::CoordinatedExit(_))
                ));
                self.host
                    .windows
                    .get_mut(&first)
                    .expect("first")
                    .resolve_guard(GuardDecision::Cancel);
                self.host.advance_update();
                self.host.clear_stale_update_guards();
                assert!(self.host.updates.attempt.is_none());
                assert!(
                    self.host
                        .windows
                        .values()
                        .all(|app| app.window.is_some() && !app.exit_requested)
                );
                assert!(self.host.windows[&first].edits[&id].is_dirty());
                // A launch during final retirement resumes a worker, without
                // consuming a scheduled update as a new primary launch.
                let retired_epoch = self.host.updates.worker_epoch;
                self.host.updates.shutdown_requested = true;
                self.host.update_wait();
                assert!(self.host.updates.worker_epoch > retired_epoch);
                assert!(!self.host.updates.startup);
                self.host.route(Event::Update(
                    retired_epoch,
                    UpdateEvent::Ready {
                        version: "1.0.2".parse().expect("version"),
                        phase: UpdatePhase::NextLaunch,
                        startup: true,
                    },
                ));
                assert!(self.host.updates.notice.is_none() && self.host.updates.attempt.is_none());
                for app in self.host.windows.values_mut() {
                    app.exit_requested = true;
                }
                self.completed = true;
            }
            self.host.about_to_wait(event_loop);
        }
    }
    let mut builder = EventLoop::<Event>::with_user_event();
    builder.with_any_thread(true);
    configure_mouse_input(&mut builder);
    let event_loop = builder.build().expect("event loop");
    let host = WindowHost::new(Some(path.clone()), Some(event_loop.create_proxy())).expect("host");
    *host.captured_events.lock().expect("events") = Some(VecDeque::new());
    let mut trial = Trial {
        host,
        path,
        deadline: Instant::now() + Duration::from_secs(20),
        completed: false,
    };
    event_loop
        .run_app(&mut trial)
        .expect("native update control");
    assert!(trial.completed);
    eprintln!(
        "PASS hidden native update: scheduled startup did not open media/windows; failed preparation restored initial media; dirty cancellation retained two native windows and edits"
    );
}

#[test]
fn language_restart_save_as_cancel_and_late_save_preserve_windows() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::language_restart_save_as_cancel_and_late_save_preserve_windows",
    ) else {
        return;
    };
    let (mut host, first, second) = host();
    let app = host.windows.get_mut(&first).expect("first");
    app.ui_context = Some(crate::fonts::test_context());
    app.open_pasted_image(crate::image_paste::tests::fixture())
        .expect("owned paste");
    let id = app.tabs.active_id().expect("pasted image");
    app.dispatch(CommandId::RotateClockwise);
    let original = app.document_input(id).expect("retained pixels");
    host.language.settings.next = localization::Language::Japanese;
    host.begin_language_restart(first, localization::Language::Japanese);
    let token = host.updates.attempt.as_ref().expect("guards").token;
    assert!(host.windows[&second].update_is_held());
    let app = host.windows.get_mut(&first).expect("first");
    // Inject the pending native picker boundary, without displaying a picker.
    app.pending_dialog = Some(DialogIntent::Export {
        tab: id,
        source: original.logical_path().to_owned(),
        kind: MediaKind::Image,
        generation: app.media_generation,
        output: ExportOutput::Media,
        continuation: app.pending_guard.take(),
    });
    app.finish_test_dialog(Ok(None));
    crate::window_host::tests::drain_captured(&mut host);
    host.advance_update();
    host.clear_stale_update_guards();
    assert!(host.updates.attempt.is_none());
    assert!(host.windows[&first].path.is_none() && host.windows[&first].edits[&id].is_dirty());
    assert_eq!(
        host.windows[&first]
            .document_input(id)
            .expect("pixels kept"),
        original
    );
    host.update_event(UpdateEvent::Cancelled(token));
    host.language.settings.next = localization::Language::Japanese;
    host.begin_language_restart(first, localization::Language::Japanese);
    let next = host.updates.attempt.as_ref().expect("new guards").token;
    let target = root.join("saved.png");
    let app = host.windows.get_mut(&first).expect("first");
    let continuation = app.pending_guard.take();
    assert!(app.start_test_save_as(target.clone(), continuation));
    choose(&mut host, second, Action::Cancel);
    let deadline = Instant::now() + Duration::from_secs(15);
    while host.source_save.is_some() || host.windows[&first].active_export.is_some() {
        assert!(Instant::now() < deadline, "accepted Save as completion");
        crate::window_host::tests::drain_captured(&mut host);
        host.advance_source_save();
        host.advance_update();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        host.windows
            .values()
            .all(|app| !app.exit_requested && app.export_error.is_none())
    );
    assert_eq!(host.windows[&first].path.as_ref(), Some(&target));
    assert!(!host.windows[&first].edits[&id].is_dirty());
    assert!(target.is_file());
    host.update_event(UpdateEvent::HandoffReady(next));
    assert!(host.updates.attempt.is_none());
    // An uncancelled Save as approves closure only after successful publication.
    host.windows
        .get_mut(&first)
        .expect("first")
        .dispatch(CommandId::FlipHorizontal);
    assert!(host.windows[&first].edits[&id].is_dirty());
    host.begin_language_restart(first, localization::Language::Japanese);
    let saved = root.join("saved-again.png");
    let app = host.windows.get_mut(&first).expect("first");
    let continuation = app.pending_guard.take();
    assert!(app.start_test_save_as(saved.clone(), continuation));
    assert!(host.windows.values().all(|app| !app.exit_requested));
    let deadline = Instant::now() + Duration::from_secs(15);
    while host.language_restart_ready().is_none() {
        assert!(
            Instant::now() < deadline,
            "restart after successful Save as"
        );
        crate::window_host::tests::drain_captured(&mut host);
        host.advance_source_save();
        host.advance_update();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(saved.is_file());
    assert!(!host.windows[&first].edits[&id].is_dirty());
    assert!(host.windows.values().all(|app| app.exit_requested));
}

#[test]
fn update_worker_restart_refusal_uses_host_language_without_changing_edits() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::update_worker_restart_refusal_uses_host_language_without_changing_edits",
    ) else {
        return;
    };
    let source = root.join("owned.bmp");
    crate::tab_transfer::tests::bitmap(&source);
    let bytes = std::fs::read(&source).expect("source bytes");
    let (mut host, first, second) = host();
    attach(&mut host, second, &source, true);
    let edits = host.windows[&second].edits.clone();
    for (language, expected) in [
        (
            localization::Language::Japanese,
            "更新を利用できません: 更新通知の送信先を利用できません",
        ),
        (
            localization::Language::English,
            "Update unavailable: Missing update event proxy",
        ),
    ] {
        host.language.settings.display = language;
        host.updates.shutdown_requested = true;
        let _ = host.update_wait();
        assert!(host.updates.service.is_none() && host.updates.attempt.is_none());
        for key in [first, second] {
            assert_eq!(
                host.windows[&key]
                    .update_panel
                    .as_ref()
                    .and_then(crate::updates::Panel::text),
                Some(expected)
            );
            assert!(!host.windows[&key].exit_requested);
        }
        assert_eq!(host.windows[&second].edits, edits);
        assert_eq!(std::fs::read(&source).expect("source retained"), bytes);
    }
}

#[test]
fn update_session_round_trip_keeps_order_uncommitted_edits_and_paste_until_all_windows_restore() {
    use super::session::*;
    use towavue_runtime_windows::{FileOperationSource, RetainedSource};
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::updates::tests::update_session_round_trip_keeps_order_uncommitted_edits_and_paste_until_all_windows_restore",
    ) else {
        return;
    };
    let path = root.join("日本 語.bmp");
    crate::tab_transfer::tests::bitmap(&path);
    let (mut old, second, first) = host();
    // The later-created window was active at restart and should be restored
    // as the primary window without reordering either window's tabs.
    old.last_active_window = Some(first);
    let id = attach(&mut old, first, &path, true);
    let app = old.windows.get_mut(&first).expect("first");
    app.image_view.zoom = ZoomMode::Custom(1.75);
    app.image_view.pan = (2.0, -3.0);
    let original = RetainedSource::capture(&FileOperationSource::capture(&path).expect("stamp"))
        .expect("original");
    let app = old.windows.get_mut(&second).expect("second");
    let paste = app.tabs.open_untitled_image();
    app.source_backings.insert(paste, original);
    app.edits
        .entry(paste)
        .or_default()
        .push(EditOperation::FlipVertical, MediaKind::Image);
    app.tabs.reorder(paste, 0);
    let history = old.windows[&first].edits[&id].clone();
    let key = token().expect("token");
    let mut bundle = Snapshot::capture(&old)
        .expect("snapshot")
        .store(key.clone())
        .expect("save");
    let dir = std::env::temp_dir().join(format!("towavue-restart-{key}"));
    assert_eq!(std::fs::read_dir(&dir).expect("files").count(), 2);
    bundle.keep = true;
    drop(bundle);
    drop(old);
    let mut new = WindowHost::new(None, None).expect("host");
    new.resume_update(key).expect("resume");
    assert_eq!(new.windows.len(), 2);
    for (index, app) in new.windows.values_mut().enumerate() {
        assert!(dir.exists());
        app.ui_context = Some(crate::fonts::test_context());
        let restore = app.restart_window.take().expect("pending");
        app.restore_window(restore).expect("restored");
        let active = app.tabs.active_id().expect("active");
        assert!(app.edits[&active].is_dirty());
        if index == 0 {
            assert_eq!(app.edits[&active], history);
            assert_eq!(app.image_view.zoom, ZoomMode::Custom(1.75));
            assert_eq!(app.image_view.pan, (2.0, -3.0));
            assert_eq!(app.path.as_ref(), Some(&path));
        } else {
            assert_eq!(app.tabs.tab_ids().next(), Some(active));
            assert!(app.source_backings[&active].original_path().exists());
            assert!(app.path.is_none());
        }
    }
    assert!(!dir.exists());
}

#[test]
fn update_progress_and_manual_dismissal_leave_other_status_and_input_available() {
    let (mut host, first, _) = host();
    host.update_event(UpdateEvent::Downloading {
        version: ReleaseVersion(1, 1, 1),
        percent: 42,
    });
    let app = host.windows.get_mut(&first).expect("first");
    assert!(matches!(
        app.update_panel,
        Some(crate::updates::Panel::Downloading(_, 42))
    ));
    assert!(!app.modal_input_blocked());
    ready(&mut host, UpdatePhase::Ready, false);
    let app = host.windows.get_mut(&first).expect("first");
    assert!(!app.modal_input_blocked());
    assert!(app.update_notice.is_some());
    app.update_notice = None;
    host.update_status_text(Text::UpdateComplete);
    let app = host.windows.get_mut(&first).expect("first");
    assert!(matches!(
        app.update_panel,
        Some(crate::updates::Panel::Message(..))
    ));
    let ctx = crate::fonts::test_context();
    let mut draw = |events| {
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| app.draw_update_panel(ui.ctx(), &mut vec![]),
        );
    };
    draw(vec![]);
    draw(vec![]);
    let area = ctx
        .memory(|m| m.area_rect("update-status"))
        .expect("result");
    let pos = area.right_center() - egui::vec2(18., 0.);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw(vec![egui::Event::PointerMoved(pos), button(true)]);
    draw(vec![button(false)]);
    assert!(app.update_panel.is_none());
}

#[test]
fn update_result_expires_even_while_hovered() {
    let (mut host, first, _) = host();
    host.update_status_text(Text::UpdateComplete);
    let app = host.windows.get_mut(&first).expect("app");
    let ctx = crate::fonts::test_context();
    let draw = |app: &mut Application<_>, events| {
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| app.draw_update_panel(ui.ctx(), &mut vec![]),
        );
    };
    draw(app, vec![]);
    draw(app, vec![]);
    let pos = ctx
        .memory(|m| m.area_rect("update-status"))
        .expect("result")
        .center();
    draw(app, vec![egui::Event::PointerMoved(pos)]);
    let Some(crate::updates::Panel::Message(_, until)) = &mut app.update_panel else {
        panic!("expected timed completion");
    };
    *until = Instant::now();
    draw(app, vec![]);
    assert!(app.update_panel.is_none());
}

#[test]
fn offer_and_ready_share_one_row_and_route_each_button_to_its_own_action() {
    let (mut host, first, _) = host();
    let app = host.windows.get_mut(&first).expect("app");
    let version = ReleaseVersion(1, 1, 2);
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.global_style_mut(chrome::style);
        context.set_pixels_per_point(density);
        for (notice, primary, dismiss) in [
            (
                Notice::Available(version),
                Action::Download(version),
                Action::RemindLater,
            ),
            (
                Notice::Ready { failed: false },
                Action::Install,
                Action::NextLaunch,
            ),
        ] {
            app.update_notice = Some(notice);
            let mut draw = |events| {
                let mut actions = Vec::new();
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(720., 400.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| app.draw_update_panel(ui.ctx(), &mut actions),
                );
                actions
            };
            for _ in 0..3 {
                assert!(draw(vec![]).is_empty());
            }
            let area = context
                .memory(|m| m.area_rect("update-status"))
                .expect("notice");
            assert!((area.height() - 36.).abs() < 1., "{area:?}");
            for (offset, action) in [(60., primary), (18., dismiss)] {
                let pos = area.right_center() - egui::vec2(offset, 0.);
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                assert!(draw(vec![egui::Event::PointerMoved(pos), button(true)]).is_empty());
                assert!(
                    draw(vec![button(false)]) == [UiAction::Update(action)],
                    "expected {action:?} at {pos:?} in {area:?}"
                );
            }
        }
    }
}

#[test]
fn verification_keeps_the_download_row_anchored_until_ready() {
    let (mut host, first, _) = host();
    let version = ReleaseVersion(1, 1, 1);
    let media = egui::Rect::from_min_max(egui::pos2(26., 80.), egui::pos2(650., 385.));
    for density in [1.0, 1.25, 2.0] {
        let ctx = crate::fonts::test_context();
        ctx.set_pixels_per_point(density);
        let mut last = None;
        for percent in [0, 0, 9, 10, 99, 100] {
            host.update_event(UpdateEvent::Downloading { version, percent });
            let app = host.windows.get_mut(&first).expect("app");
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                chrome::set_modal_bounds(ui.ctx(), media);
                app.draw_update_panel(ui.ctx(), &mut vec![]);
            });
            let area = ctx.memory(|m| m.area_rect("update-status")).expect("area");
            let title = format!(
                "{}: {}%",
                Text::UpdateDownloading.in_language(app.language()),
                percent.min(99)
            );
            if last.is_some() {
                assert!(
                    output.shapes.iter().any(|shape| {
                        matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == title)
                    }),
                    "{title}"
                );
                assert!(
                    (area.right() - 642.).abs() < 1. && (area.bottom() - 377.).abs() < 1.,
                    "{area:?}"
                );
            }
            if percent == 100 {
                assert_eq!(last, Some(area));
            }
            last = Some(area);
        }
    }
    ready(&mut host, UpdatePhase::Ready, false);
    assert!(matches!(
        host.windows[&first].update_notice,
        Some(Notice::Ready { .. })
    ));
}

#[test]
fn update_panel_fits_the_title_and_elides_only_when_constrained() {
    let (mut host, first, _) = host();
    let app = host.windows.get_mut(&first).expect("app");
    let ctx = crate::fonts::test_context();
    for density in [1.0, 1.25, 2.0] {
        let media = egui::Rect::from_min_max(egui::pos2(26.0, 80.0), egui::pos2(650.0, 385.0));
        let mut short_width = 0.0;
        for title in [
            "Short".to_string(),
            "Very long update information ".repeat(12),
        ] {
            app.update_panel = Some(crate::updates::Panel::message(title.clone()));
            let mut output = egui::FullOutput::default();
            for _ in 0..3 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .expect("root")
                    .native_pixels_per_point = Some(density);
                output = ctx.run_ui(input, |ui| {
                    chrome::set_modal_bounds(ui.ctx(), media);
                    app.draw_update_panel(ui.ctx(), &mut vec![]);
                });
            }
            let area = ctx.memory(|m| m.area_rect("update-status")).expect("area");
            assert!(
                media.contains_rect(area)
                    && (area.right() - 642.).abs() < 1.
                    && (area.bottom() - 377.).abs() < 1.,
                "{area:?}"
            );
            if title == "Short" {
                short_width = area.width();
                assert!(short_width < 150.);
            } else {
                assert!(area.width() > short_width && area.width() <= media.width());
            }
            let heading = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == title.trim() => {
                        let inset = 1.0 + 2.0 * chrome::PADDING as f32;
                        assert!(
                            (t.pos.x - area.left() - inset).abs() < 1.5,
                            "heading at {:?} in {area:?}",
                            t.pos
                        );
                        Some(&t.galley)
                    }
                    _ => None,
                })
                .expect("painted heading");
            assert!(
                area.height() <= chrome::ROW_HEIGHT + 2.0 * chrome::PADDING as f32 + 3.0,
                "restart result has no footer: {area:?}"
            );
            assert_eq!(heading.rows.len(), 1);
            assert_eq!(heading.elided, title.len() > 20);
            assert_eq!(heading.job.sections[0].format.font_id.size, chrome::TEXT_LG);
        }
    }
}
