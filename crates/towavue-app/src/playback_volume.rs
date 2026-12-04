use super::*;

mod tab_wheel;

#[derive(Clone, Copy)]
pub(super) struct PlaybackVolume {
    level: f32,
    unmuted: f32,
}

impl Default for PlaybackVolume {
    fn default() -> Self {
        Self {
            level: 0.5,
            unmuted: 0.5,
        }
    }
}

pub(super) fn open_preferences(
    proxy: Option<winit::event_loop::EventLoopProxy<window_host::Event>>,
) -> (
    PlaybackVolume,
    Option<Arc<towavue_runtime_windows::PlaybackVolumePreferences>>,
) {
    let Some(root) = std::env::var_os("APPDATA") else {
        return (PlaybackVolume::default(), None);
    };
    let path = PathBuf::from(root)
        .join("towavue")
        .join("playback-volume.conf");
    match towavue_runtime_windows::PlaybackVolumePreferences::open(path, move |error| {
        towavue_runtime_windows::diagnostic!("towavue: could not save playback volume: {error}");
        if let Some(proxy) = &proxy {
            let _ = proxy.send_event(window_host::Event::PlaybackVolumePreferenceFailed(error));
        }
    }) {
        Ok(preferences) => {
            let (level, unmuted) = preferences.initial();
            (
                PlaybackVolume { level, unmuted },
                Some(Arc::new(preferences)),
            )
        }
        Err(error) => {
            towavue_runtime_windows::diagnostic!(
                "towavue: could not load playback volume: {error}"
            );
            (PlaybackVolume::default(), None)
        }
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    fn remember_playback_volume(&mut self, volume: PlaybackVolume) {
        let display_language = self.language();
        *self
            .last_playback_volume
            .lock()
            .expect("last listening volume") = volume;
        if let Some(preferences) = &self.playback_volume_preferences
            && let Err(error) = preferences.remember(volume.level, volume.unmuted)
        {
            self.set_status(
                towavue_core::localization::formatted::playback_volume_save_failed(
                    display_language,
                    &towavue_runtime_windows::io_error_message(&error, display_language),
                ),
            );
        }
    }

    pub(super) fn playback_volume_for(&self, tab: TabId) -> f32 {
        self.playback_volumes
            .get(&tab)
            .copied()
            .unwrap_or_default()
            .level
    }

    pub(super) fn seed_playback_volume(&mut self, id: TabId) {
        if self.tabs.tabs().iter().any(|tab| {
            tab.id == id && matches!(tab.target.media_kind(), MediaKind::Audio | MediaKind::Video)
        }) {
            // Capture at creation, including unopened background tabs. Activation
            // and transfer preserve this snapshot, not another tab's later change.
            self.playback_volumes.entry(id).or_insert_with(|| {
                *self
                    .last_playback_volume
                    .lock()
                    .expect("last listening volume")
            });
        }
    }

    pub(super) fn playback_adjustment_base(&self, id: TabId) -> f32 {
        let volume = self.playback_volumes.get(&id).copied().unwrap_or_default();
        if volume.level == 0.0 {
            volume.unmuted
        } else {
            volume.level
        }
    }

    pub(super) fn active_playback_adjustment_base(&self) -> f32 {
        self.tabs
            .active_id()
            .map_or(0.5, |id| self.playback_adjustment_base(id))
    }

    pub(super) fn stepped_playback_volume(&self, volume: f32, delta: f32) -> f32 {
        let next = (volume + delta * f32::from(self.volume_step_percent) / 100.0)
            .clamp(0.0, towavue_core::MAX_PLAYBACK_VOLUME);
        // Remove accumulated float residue at mute/full scale while preserving
        // fractional wheel steps to 0.0001 percentage points.
        (next * 1_000_000.0).round() / 1_000_000.0
    }

    pub(super) fn tab_audio_indicator(&self, tab: &towavue_core::Tab) -> Option<bool> {
        let id = tab.id;
        let (state, drained, session) = if self.tabs.active().is_some_and(|tab| tab.id == id) {
            if self.path.as_deref() != tab.target.current_path() {
                return None;
            }
            (self.state, self.audio_drained, self.session.as_ref())
        } else {
            let saved = self.retained_playback.get(&id)?;
            if Some(saved.path.as_path()) != tab.target.current_path() {
                return None;
            }
            (saved.state, saved.audio_drained, saved.session.as_ref())
        };
        (state == PlaybackState::Playing
            && !drained
            && session.is_some_and(PlaybackSession::has_audio))
        .then(|| {
            self.playback_volumes
                .get(&id)
                .is_some_and(|volume| volume.level == 0.0)
        })
    }

    pub(super) fn playback_volume(&self) -> f32 {
        self.tabs
            .active()
            .and_then(|tab| self.playback_volumes.get(&tab.id))
            .copied()
            .unwrap_or_default()
            .level
    }

    /// Context menus also control paused or unopened media without activating it.
    /// A known silent video is ineligible; unknown media retains its initial gain
    /// until decoding discovers the streams. Never apply it to a different source.
    pub(super) fn tab_mute_state(&self, id: TabId) -> Option<bool> {
        let tab = self.tabs.tabs().iter().find(|tab| tab.id == id)?;
        if !matches!(tab.target.media_kind(), MediaKind::Audio | MediaKind::Video) {
            return None;
        }
        let session = if self.tabs.active().is_some_and(|tab| tab.id == id) {
            (self.path.as_deref() == tab.target.current_path())
                .then_some(self.session.as_ref())
                .flatten()
        } else {
            self.retained_playback
                .get(&id)
                .filter(|saved| Some(saved.path.as_path()) == tab.target.current_path())
                .and_then(|saved| saved.session.as_ref())
        };
        if session.is_some_and(|session| !session.has_audio()) {
            return None;
        }
        Some(
            self.playback_volumes
                .get(&id)
                .copied()
                .unwrap_or_default()
                .level
                == 0.0,
        )
    }

    pub(super) fn toggle_tab_mute(&mut self, id: TabId) {
        if self.tab_mute_state(id).is_none() {
            return;
        }
        self.seed_playback_volume(id);
        let path = self
            .tabs
            .tabs()
            .iter()
            .find(|tab| tab.id == id)
            .expect("eligible media tab")
            .target
            .current_path()
            .expect("audio/video tab")
            .to_owned();
        if self.tabs.active().is_some_and(|tab| tab.id == id) && self.path.as_ref() == Some(&path) {
            self.toggle_playback_mute();
            return;
        }
        let volume = self.playback_volumes.entry(id).or_default();
        volume.level = if volume.level == 0.0 {
            volume.unmuted
        } else {
            0.0
        };
        let volume = *volume;
        self.remember_playback_volume(volume);
        let gain = self
            .edits
            .get(&id)
            .map(EditHistory::state)
            .unwrap_or_default()
            .volume;
        if let Some(session) = self
            .retained_playback
            .get_mut(&id)
            .filter(|saved| saved.path == path)
            .and_then(|saved| saved.session.as_mut())
        {
            session.set_volume(gain * volume.level);
        }
        self.request_redraw();
    }

    pub(super) fn set_playback_volume(&mut self, level: f32) {
        if !level.is_finite()
            || !matches!(self.media_kind, Some(MediaKind::Audio | MediaKind::Video))
        {
            return;
        }
        let Some(id) = self.tabs.active().map(|tab| tab.id) else {
            return;
        };
        let level = level.clamp(0.0, towavue_core::MAX_PLAYBACK_VOLUME);
        if level == self.playback_volume() {
            return;
        }
        let volume = self.playback_volumes.entry(id).or_default();
        volume.level = level;
        if level > 0.0 {
            volume.unmuted = level;
        }
        let volume = *volume;
        self.remember_playback_volume(volume);
        // Existing saved gain remains independent; changing the listening level
        // never re-decodes the timeline, modifies history, or changes export.
        let gain = self.edit_state().volume * level;
        if let Some(session) = &mut self.session {
            session.set_volume(gain);
        }
        let now = Instant::now();
        self.volume_hud.changed(id, self.media_generation, now);
        self.request_redraw();
    }

    pub(super) fn toggle_playback_mute(&mut self) {
        let volume = self
            .tabs
            .active()
            .and_then(|tab| self.playback_volumes.get(&tab.id))
            .copied()
            .unwrap_or_default();
        self.set_playback_volume(if volume.level == 0.0 {
            volume.unmuted
        } else {
            0.0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muted_adjustments_restore_once_and_preserve_background_ownership() {
        let Some(root) = crate::tests::isolated_test_root(
            "playback_volume::tests::muted_adjustments_restore_once_and_preserve_background_ownership",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let path = root.join("audio.wav");
        let id = app.tabs.open_new(path.clone(), MediaKind::Audio);
        app.path = Some(path.clone());
        app.media_kind = Some(MediaKind::Audio);
        for (command, expected) in [(CommandId::VolumeUp, 0.62), (CommandId::VolumeDown, 0.58)] {
            app.set_playback_volume(0.6);
            app.toggle_playback_mute();
            app.dispatch(command);
            assert_eq!(app.playback_volume(), expected);
        }
        app.set_playback_volume(0.6);
        app.toggle_playback_mute();
        app.tab_volume_wheel(id, &path, &[]);
        assert_eq!(app.playback_volume(), 0.0);
        app.tab_volume_wheel(id, &path, &[-1000.0, 1.0]);
        assert_eq!(
            app.playback_volume(),
            0.02,
            "restore once, not after the zero crossing"
        );
        app.set_playback_volume(0.6);
        app.toggle_playback_mute();
        let image = root.join("image.png");
        let active = app.tabs.open_new(image.clone(), MediaKind::Image);
        app.path = Some(image);
        app.media_kind = Some(MediaKind::Image);
        app.tab_volume_wheel(id, &path, &[-1.0]);
        assert_eq!(app.playback_volume_for(id), 0.58);
        assert_eq!(app.tabs.active_id(), Some(active));
        assert!(app.retained_playback.is_empty());
        assert!(app.edits.is_empty());
    }

    #[test]
    fn explicit_choices_are_idempotent_and_leave_listening_and_edits_unchanged() {
        let Some(root) = crate::tests::isolated_test_root(
            "playback_volume::tests::explicit_choices_are_idempotent_and_leave_listening_and_edits_unchanged",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let path = root.join("audio.wav");
        app.tabs.open_new(path.clone(), MediaKind::Audio);
        app.path = Some(path);
        app.media_kind = Some(MediaKind::Audio);
        app.set_playback_volume(0.37);
        let history = app.edits.clone();
        for (command, step) in [
            (CommandId::VolumeStepTen, 10),
            (CommandId::VolumeStepTwo, 2),
            (CommandId::VolumeStepFive, 5),
        ] {
            for _ in 0..2 {
                app.dispatch(command);
                assert_eq!(app.volume_step_percent, step);
                assert_eq!(app.playback_volume(), 0.37);
                assert_eq!(app.edits, history);
            }
        }
        for (command, mode) in [
            (CommandId::AudioRepeatOne, towavue_core::RepeatMode::One),
            (CommandId::AudioRepeatAll, towavue_core::RepeatMode::All),
            (CommandId::AudioRepeatOff, towavue_core::RepeatMode::Off),
        ] {
            for _ in 0..2 {
                app.dispatch(command);
                assert_eq!(app.audio_mode(), (mode, false));
                assert_eq!(app.playback_volume(), 0.37);
                assert_eq!(app.edits, history);
            }
        }
        app.dispatch(CommandId::FolderNavigationStop);
        assert!(
            app.folder_navigation_loop,
            "image/video preference is unavailable on audio"
        );
    }

    #[test]
    fn volume_steps_cycle_and_match_keys_wheel_and_exact_limits_without_edits() {
        let Some(root) = crate::tests::isolated_test_root(
            "playback_volume::tests::volume_steps_cycle_and_match_keys_wheel_and_exact_limits_without_edits",
        ) else {
            return;
        };
        for kind in [MediaKind::Audio, MediaKind::Video] {
            let mut app = Application::new(None, |_| {}).expect("app");
            let tab = app.tabs.open_new(root.join("media"), kind);
            app.path = Some(root.join("media"));
            app.media_kind = Some(kind);
            for percent in [2, 5, 10, 2] {
                assert_eq!(app.volume_step_percent, percent);
                let step = f32::from(percent) / 100.0;
                app.set_playback_volume(0.5);
                app.dispatch(CommandId::VolumeUp);
                assert!((app.playback_volume() - (0.5 + step)).abs() < 0.000001);
                app.dispatch(CommandId::VolumeDown);
                assert_eq!(app.playback_volume(), 0.5);
                app.set_playback_volume(1.0);
                for _ in 0..100 / percent {
                    app.dispatch(CommandId::VolumeDown);
                }
                assert_eq!(app.playback_volume(), 0.0, "must reach mute at {percent}%");
                for _ in 0..200 / u16::from(percent) {
                    app.dispatch(CommandId::VolumeUp);
                }
                assert_eq!(app.playback_volume(), 1.0);
                app.dispatch(CommandId::VolumeUp);
                app.dispatch(CommandId::ToggleMute);
                assert_eq!(app.playback_volume(), 0.0);
                app.dispatch(CommandId::ToggleMute);
                assert_eq!(app.playback_volume(), 1.0);

                let context = crate::fonts::test_context();
                let point = egui::pos2(80.0, 80.0);
                app.playlist.scroll_rect = (kind == MediaKind::Audio).then_some(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0)),
                );
                let frame = |app: &Application<_>, deltas: Vec<(egui::MouseWheelUnit, f32)>| {
                    let mut actions = Vec::new();
                    let mut events = vec![egui::Event::PointerMoved(point)];
                    events.extend(deltas.into_iter().map(|(unit, delta)| {
                        egui::Event::MouseWheel {
                            unit,
                            delta: egui::vec2(0.0, delta),
                            phase: egui::TouchPhase::Move,
                            modifiers: if kind == MediaKind::Audio {
                                egui::Modifiers::CTRL
                            } else {
                                egui::Modifiers::NONE
                            },
                        }
                    }));
                    let _ = context.run_ui(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let target = ui.allocate_rect(
                                egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(200.0, 200.0),
                                ),
                                egui::Sense::hover(),
                            );
                            wheel_input::begin_frame(ui.ctx());
                            app.volume_wheel(ui.ctx(), &[target], &mut actions);
                        },
                    );
                    actions
                };
                frame(&app, vec![]);
                frame(&app, vec![]);
                app.set_playback_volume(0.5);
                for (unit, delta, expected) in [
                    (egui::MouseWheelUnit::Line, 1.0, 0.5 + step),
                    (egui::MouseWheelUnit::Page, -2.0, 0.5 - step * 2.0),
                    (egui::MouseWheelUnit::Point, 5.0, 0.5 + step / 10.0),
                ] {
                    let actions = frame(&app, vec![(unit, delta)]);
                    assert!(matches!(actions.as_slice(), [UiAction::Volume(id, level)]
                        if *id == tab && (*level - expected).abs() < 0.000001));
                    assert!(frame(&app, vec![]).is_empty(), "no delayed wheel tail");
                }
                for (deltas, expected) in [([1000.0, -1.0], 1.0 - step), ([-1000.0, 1.0], step)] {
                    let actions = frame(
                        &app,
                        deltas
                            .map(|delta| (egui::MouseWheelUnit::Line, delta))
                            .to_vec(),
                    );
                    assert!(matches!(actions.as_slice(), [UiAction::Volume(id, level)]
                        if *id == tab && (*level - expected).abs() < 0.000001));
                }
                assert_eq!(app.edit_state().volume, 1.0);
                assert!(!app.command_context().has_unsaved_edits);
                let before = app.playback_volume();
                app.dispatch(CommandId::CycleVolumeStep);
                assert_eq!(
                    app.playback_volume(),
                    before,
                    "choosing a step does not change volume"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires D3D11 and a live shared WASAPI endpoint; generated silence only"]
    fn native_playback_volume_survives_reprime_tab_switch_and_device_recovery() {
        use winit::platform::windows::EventLoopBuilderExtWindows;

        let Some(root) = crate::tests::isolated_test_root(
            "playback_volume::tests::native_playback_volume_survives_reprime_tab_switch_and_device_recovery",
        ) else {
            return;
        };
        let path = root.join("silence.wav");
        let ffmpeg =
            PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("FFmpeg")).join("bin/ffmpeg.exe");
        assert!(
            crate::tests::hidden_command(ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "anullsrc=r=48000:cl=stereo",
                    "-t",
                    "10",
                    "-c:a",
                    "pcm_s16le"
                ])
                .arg(&path)
                .status()
                .expect("silent fixture")
                .success()
        );
        let next = root.join("next.wav");
        std::fs::copy(&path, &next).expect("next file");

        fn check<N: Fn(AppEvent) + Send + Sync + 'static>(app: &Application<N>, level: f32) {
            let session = app.session.as_ref().expect("live audio session");
            assert_eq!(session.verification_volume(), (level, Some(level)));
            assert_eq!(app.playback_volume(), level);
            assert_eq!(session.rate(), app.preview_rate());
            let tab = app.tabs.active().expect("active tab");
            assert_eq!(app.tab_audio_indicator(tab), Some(level == 0.0));
            assert!(app.playback_error.is_none(), "{:?}", app.playback_error);
        }

        fn tab_frame<N: Fn(AppEvent) + Send + Sync + 'static>(
            app: &mut Application<N>,
            context: &egui::Context,
            events: Vec<egui::Event>,
        ) -> (egui::FullOutput, Vec<UiAction>) {
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 576.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    crate::tab_focus::begin(context, app.tabs.active().map(|tab| tab.id), true);
                    app.draw_top_bar(ui, &mut actions);
                    let value = ui.interact(
                        egui::Rect::from_min_size(egui::pos2(20.0, 200.0), egui::vec2(100.0, 20.0)),
                        egui::Id::new("tab-audio-numeric-focus"),
                        egui::Sense::focusable_noninteractive(),
                    );
                    assert_eq!(
                        crate::seekbar::value_input(
                            &value,
                            "Playback position (seconds)",
                            25.0,
                            0.0..=100.0,
                            5.0,
                            true,
                        ),
                        None,
                        "tab audio input must not edit the numeric control"
                    );
                    crate::tab_focus::finish(context, false, true);
                },
            );
            (output, actions)
        }

        struct Trial {
            path: PathBuf,
            next: PathBuf,
            completed: bool,
        }
        impl ApplicationHandler for Trial {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                let window = Arc::new(
                    event_loop
                        .create_window(
                            Window::default_attributes()
                                .with_visible(false)
                                .with_inner_size(LogicalSize::new(320, 240)),
                        )
                        .expect("hidden window"),
                );
                let renderer = FrameRenderer::new(&window).expect("D3D11 renderer");
                let mut app = Application::new(None, |_| {}).expect("app");
                app.window = Some(window);
                app.renderer = Some(renderer);
                app.ui_context = Some(fonts::test_context());
                let first = app.tabs.open_new(self.path.clone(), MediaKind::Audio);
                app.playback_volumes.insert(
                    first,
                    PlaybackVolume {
                        level: 0.3,
                        unmuted: 0.3,
                    },
                );
                app.load_path(self.path.clone(), MediaKind::Audio);
                app.media_duration = Some(Duration::from_secs(10));
                check(&app, 0.3);
                for state in [
                    PlaybackState::Paused,
                    PlaybackState::Ended,
                    PlaybackState::Faulted,
                ] {
                    let old = std::mem::replace(&mut app.state, state);
                    assert_eq!(
                        app.tab_audio_indicator(app.tabs.active().expect("tab")),
                        None
                    );
                    app.state = old;
                }
                app.audio_drained = true;
                assert_eq!(
                    app.tab_audio_indicator(app.tabs.active().expect("tab")),
                    None
                );
                app.audio_drained = false;
                let session = app.session.take();
                assert_eq!(
                    app.tab_audio_indicator(app.tabs.active().expect("tab")),
                    None
                );
                app.session = session;
                let generation = app.generation;
                app.handle_ui_action(UiAction::Volume(first, 2.0));
                check(&app, 1.0);
                assert_eq!(
                    app.generation, generation,
                    "volume does not restart decoding"
                );
                app.dispatch(CommandId::ToggleMute);
                check(&app, 0.0);
                app.push_edit(EditOperation::SetRate(1.25));
                check(&app, 0.0);
                assert_ne!(app.generation, generation, "exercise a real rate re-prime");
                app.dispatch(CommandId::Undo);
                check(&app, 0.0);
                let range = towavue_core::TimeRange::new(
                    MediaTime::ZERO,
                    media_time(Duration::from_secs(1)),
                )
                .expect("gain range");
                app.push_edit(EditOperation::Timeline(
                    towavue_core::TimelineEdit::SetVolume(range, 0.5),
                ));
                check(&app, 0.0);
                assert!(app.session.as_ref().expect("session").timeline().is_some());
                app.dispatch(CommandId::ToggleMute);
                check(&app, 1.0);
                app.push_edit(EditOperation::SetVolume(2.0));
                assert_eq!(app.playback_volume(), 1.0);
                assert_eq!(
                    app.session
                        .as_ref()
                        .expect("combined output")
                        .verification_volume(),
                    (2.0, Some(2.0))
                );
                app.dispatch(CommandId::Undo);
                check(&app, 1.0);
                let history = app.edits[&first].clone();
                app.set_preview_rate(1.5);
                app.seek_to(media_time(Duration::from_millis(400)));
                check(&app, 1.0);
                assert_eq!(app.edits[&first], history);
                assert_eq!(app.session.as_ref().expect("preview session").rate(), 1.5);

                let second = app.tabs.open_new(self.path.clone(), MediaKind::Audio);
                app.playback_volumes.insert(
                    second,
                    PlaybackVolume {
                        level: 0.8,
                        unmuted: 0.8,
                    },
                );
                app.load_path(self.path.clone(), MediaKind::Audio);
                app.media_duration = Some(Duration::from_secs(10));
                check(&app, 0.8);
                assert_eq!(
                    app.preview_rate(),
                    1.0,
                    "new tab defaults to normal preview speed"
                );
                app.set_preview_rate(2.5);
                let preview = app
                    .preview_transport(first, &self.path)
                    .expect("background preview");
                let before_seek = app.retained_playback[&first]
                    .session
                    .as_ref()
                    .expect("session")
                    .generation();
                app.handle_preview_seek(
                    first,
                    preview.instance,
                    &self.path,
                    media_time(Duration::from_millis(500)),
                );
                let saved = app.retained_playback[&first]
                    .session
                    .as_ref()
                    .expect("background seek");
                assert_ne!(saved.generation(), before_seek);
                assert_eq!(saved.rate(), 1.5);
                assert_eq!(app.edits[&first], history);
                app.dispatch(CommandId::ToggleMute);
                check(&app, 0.0);
                assert_eq!(
                    app.retained_playback[&first]
                        .session
                        .as_ref()
                        .expect("background audio")
                        .verification_volume(),
                    (1.0, Some(1.0))
                );
                let first_tab = app
                    .tabs
                    .tabs()
                    .iter()
                    .find(|tab| tab.id == first)
                    .expect("background tab");
                assert_eq!(app.tab_audio_indicator(first_tab), Some(false));
                app.retained_playback
                    .get_mut(&first)
                    .expect("background")
                    .state = PlaybackState::Paused;
                assert_eq!(app.tab_audio_indicator(first_tab), None);
                let active_before_mute = app.tabs.active_id();
                let history_before_mute = app.edits.clone();
                for (muted, expected) in [(true, 0.0), (false, 1.0)] {
                    app.dispatch_tab_command(first, CommandId::ToggleMute);
                    assert_eq!(app.tab_mute_state(first), Some(muted));
                    let saved = &app.retained_playback[&first];
                    assert_eq!(saved.state, PlaybackState::Paused);
                    assert_eq!(
                        saved
                            .session
                            .as_ref()
                            .expect("paused audio")
                            .verification_volume(),
                        (expected, Some(expected))
                    );
                    assert_eq!(app.tabs.active_id(), active_before_mute);
                    assert_eq!(app.edits, history_before_mute);
                    check(&app, 0.0);
                }
                let background_path = app.retained_playback[&first].path.clone();
                let generation = app.retained_playback[&first]
                    .session
                    .as_ref()
                    .expect("session")
                    .generation();
                for (delta, expected) in [(-1.0, 0.98), (1.0, 1.0)] {
                    app.tab_volume_wheel(first, &background_path, &[delta]);
                    let saved = &app.retained_playback[&first];
                    let session = saved.session.as_ref().expect("background audio");
                    assert_eq!(session.verification_volume(), (expected, Some(expected)));
                    assert_eq!(
                        session.generation(),
                        generation,
                        "wheel must not reprime playback"
                    );
                    assert_eq!(saved.state, PlaybackState::Paused);
                    assert_eq!(app.tabs.active_id(), active_before_mute);
                    assert_eq!(app.edits, history_before_mute);
                    check(&app, 0.0);
                }
                app.retained_playback
                    .get_mut(&first)
                    .expect("background")
                    .state = PlaybackState::Playing;
                let context = app.ui_context.clone().expect("context");
                context.enable_accesskit();
                for _ in 0..3 {
                    let mut actions = Vec::new();
                    let output = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(960.0, 576.0),
                            )),
                            ..Default::default()
                        },
                        |ui| app.draw_top_bar(ui, &mut actions),
                    );
                    assert!(actions.is_empty());
                    let tree = output
                        .platform_output
                        .accesskit_update
                        .expect("tab accessibility");
                    for description in ["Playing audio", "Playing audio — Muted"] {
                        let nodes: Vec<_> = tree
                            .nodes
                            .iter()
                            .filter(|(_, node)| node.description() == Some(description))
                            .collect();
                        assert_eq!(nodes.len(), 1);
                        assert_eq!(
                            nodes[0].1.label(),
                            Some("silence.wav"),
                            "icons do not pollute the accessible filename"
                        );
                    }
                }
                for density in [1.0, 1.25, 2.0] {
                    context.set_pixels_per_point(density);
                    for _ in 0..3 {
                        tab_frame(&mut app, &context, vec![]);
                    }
                    let histories = app.edits.clone();
                    let generation = app.generation;
                    for (id, label, expected) in [
                        (first, "Mute tab: silence.wav", 0.0),
                        (second, "Unmute tab: silence.wav", 0.8),
                    ] {
                        let (output, _) = tab_frame(&mut app, &context, vec![]);
                        let tree = output.platform_output.accesskit_update.expect("tree");
                        let (node_id, node) = tree
                            .nodes
                            .iter()
                            .find(|(_, node)| node.label() == Some(label))
                            .expect("audio button");
                        let bounds = node.bounds().expect("bounds");
                        let icon = output
                            .shapes
                            .iter()
                            .filter_map(|shape| {
                                crate::fluent::painted(
                                    &context,
                                    &shape.shape,
                                    if expected == 0.0 {
                                        crate::fluent::Kind::Speaker
                                    } else {
                                        crate::fluent::Kind::SpeakerMute
                                    },
                                )
                            })
                            .map(egui::Mesh::calc_bounds)
                            .find(|rect| {
                                rect.center().x >= bounds.x0 as f32
                                    && rect.center().x < bounds.x1 as f32
                            })
                            .expect("audio icon in its own hit region");
                        let title_left = output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Text(text)
                                    if (text.galley.text() == "silence.wav"
                                        || text.galley.text().ends_with('%'))
                                        && text.pos.x >= bounds.x1 as f32 =>
                                {
                                    Some(text.pos.x)
                                }
                                _ => None,
                            })
                            .min_by(f32::total_cmp)
                            .expect("following tab title");
                        assert!(
                            ((icon.left() - bounds.x0 as f32) - (title_left - icon.right())).abs()
                                <= 1.0 / density,
                            "tab audio icon must have equal leading and trailing spacing"
                        );
                        let point = egui::pos2(
                            ((bounds.x0 + bounds.x1) / 2.0) as f32,
                            ((bounds.y0 + bounds.y1) / 2.0) as f32,
                        );
                        let button = |pos, pressed| egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        };
                        // Dragging out of this control must not become a tab move or activation.
                        crate::tab_focus::adopt(
                            &context,
                            second,
                            egui::Id::new("active prior control"),
                        );
                        let background_role = egui::Id::new("background prior control");
                        crate::tab_focus::adopt(&context, first, background_role);
                        let value_id = egui::Id::new("tab-audio-numeric-focus");
                        context.memory_mut(|memory| memory.request_focus(value_id));
                        tab_frame(&mut app, &context, vec![egui::Event::PointerMoved(point)]);
                        assert!(context.memory(|memory| memory.has_focus(value_id)));
                        tab_frame(
                            &mut app,
                            &context,
                            vec![egui::Event::PointerMoved(point), button(point, true)],
                        );
                        assert_eq!(
                            context.memory(|memory| memory.focused()),
                            None,
                            "tab audio press must release numeric focus before later registration"
                        );
                        let outside = point + egui::vec2(60.0, 80.0);
                        let (_, actions) =
                            tab_frame(&mut app, &context, vec![egui::Event::PointerMoved(outside)]);
                        assert!(actions.is_empty());
                        assert!(
                            crate::tab_drag::active_pointer(
                                &context,
                                (Some(second), app.media_generation, app.graphics_epoch)
                            )
                            .is_none()
                        );
                        let (_, actions) =
                            tab_frame(&mut app, &context, vec![button(outside, false)]);
                        assert!(actions.is_empty());
                        assert_eq!(
                            context.memory(|memory| memory.focused()),
                            None,
                            "tab audio drag release must not retain keyboard focus"
                        );
                        assert_eq!(
                            crate::tab_focus::take(&context, second),
                            None,
                            "release the active media's saved role"
                        );
                        assert_eq!(
                            crate::tab_focus::take(&context, first),
                            Some(background_role),
                            "do not change the background tab's saved role"
                        );
                        let (output, actions) =
                            tab_frame(&mut app, &context, vec![egui::Event::PointerMoved(point)]);
                        assert!(actions.is_empty());
                        assert_eq!(
                            output.platform_output.cursor_icon,
                            egui::CursorIcon::PointingHand
                        );
                        let (_, actions) = tab_frame(&mut app, &context, vec![button(point, true)]);
                        assert!(actions.is_empty(), "toggle waits for release");
                        let (_, actions) =
                            tab_frame(&mut app, &context, vec![button(point, false)]);
                        assert_eq!(
                            context.memory(|memory| memory.focused()),
                            None,
                            "tab audio click must return keyboard input to the active media"
                        );
                        assert!(
                            matches!(actions.as_slice(), [UiAction::ToggleTabMute(tab)] if *tab == id)
                        );
                        for action in actions {
                            app.handle_ui_action(action);
                        }
                        assert_eq!(app.playback_volumes[&id].level, expected);
                        let session = if id == first {
                            app.retained_playback[&id].session.as_ref()
                        } else {
                            app.session.as_ref()
                        }
                        .expect("session");
                        assert_eq!(session.verification_volume(), (expected, Some(expected)));
                        tab_frame(
                            &mut app,
                            &context,
                            vec![egui::Event::AccessKitActionRequest(
                                egui::accesskit::ActionRequest {
                                    action: egui::accesskit::Action::Focus,
                                    target_tree: egui::accesskit::TreeId::ROOT,
                                    target_node: *node_id,
                                    data: None,
                                },
                            )],
                        );
                        let focused = context
                            .memory(|memory| memory.focused())
                            .expect("explicit audio-button focus");
                        let (_, actions) = tab_frame(
                            &mut app,
                            &context,
                            vec![egui::Event::AccessKitActionRequest(
                                egui::accesskit::ActionRequest {
                                    action: egui::accesskit::Action::Click,
                                    target_tree: egui::accesskit::TreeId::ROOT,
                                    target_node: *node_id,
                                    data: None,
                                },
                            )],
                        );
                        assert!(
                            matches!(actions.as_slice(), [UiAction::ToggleTabMute(tab)] if *tab == id)
                        );
                        assert_eq!(
                            context.memory(|memory| memory.focused()),
                            Some(focused),
                            "explicit accessibility activation retains focus"
                        );
                        for action in actions {
                            app.handle_ui_action(action);
                        }
                        assert_eq!(
                            app.playback_volumes[&id].level,
                            if id == first { 1.0 } else { 0.0 }
                        );
                        assert_eq!(app.tabs.active().expect("active").id, second);
                        assert_eq!(app.edits, histories);
                        assert_eq!(app.generation, generation);
                        assert!(
                            crate::tab_drag::active_pointer(
                                &context,
                                (Some(second), app.media_generation, app.graphics_epoch)
                            )
                            .is_none()
                        );
                    }
                }
                let saved = &app.retained_playback[&first];
                let instance = saved.instance;
                let generation = saved.session.as_ref().expect("background").generation();
                app.handle_background_playback(
                    instance,
                    PlaybackEvent::Failed(generation, "Injected background failure".into()),
                );
                assert_eq!(app.retained_playback[&first].state, PlaybackState::Faulted);
                let first_tab = app
                    .tabs
                    .tabs()
                    .iter()
                    .find(|tab| tab.id == first)
                    .expect("tab");
                assert_eq!(app.tab_audio_indicator(first_tab), None);
                app.retained_playback
                    .get_mut(&first)
                    .expect("background")
                    .restart();
                assert_eq!(app.tab_audio_indicator(first_tab), Some(false));
                // The injected fault is not part of the subsequent recovery trial.
                app.retained_playback
                    .get_mut(&first)
                    .expect("background")
                    .error = None;
                app.activate_tab(first);
                check(&app, 1.0);
                assert_eq!(app.edits[&first], history);
                let epoch = app.graphics_epoch;
                let position = app.current_position();
                app.recover_graphics_device(position);
                assert!(app.graphics_epoch > epoch);
                check(&app, 1.0);
                assert_eq!(app.preview_rate(), 1.5);
                assert_eq!(
                    app.retained_playback[&second]
                        .session
                        .as_ref()
                        .expect("recovered speed")
                        .rate(),
                    2.5
                );
                assert_eq!(
                    app.retained_playback[&second]
                        .session
                        .as_ref()
                        .expect("recovered background audio")
                        .verification_volume(),
                    (0.0, Some(0.0))
                );
                assert_eq!(app.edits[&first], history);

                app.tabs
                    .get_mut(first)
                    .expect("tab")
                    .target
                    .set_current_path(self.next.clone(), MediaKind::Audio);
                app.load_path(self.next.clone(), MediaKind::Audio);
                check(&app, 1.0);
                app.dispatch(CommandId::ToggleMute);
                check(&app, 0.0);
                app.dispatch(CommandId::ToggleMute);
                check(&app, 1.0);
                let moved_window = Arc::new(
                    event_loop
                        .create_window(
                            Window::default_attributes()
                                .with_visible(false)
                                .with_inner_size(LogicalSize::new(320, 240)),
                        )
                        .expect("destination window"),
                );
                let renderer = FrameRenderer::with_graphics_device(
                    &moved_window,
                    app.renderer.as_ref().expect("renderer").graphics_device(),
                )
                .expect("shared-device destination");
                let mut destination = Application::new(None, |_| {}).expect("destination");
                destination.window = Some(moved_window);
                destination.renderer = Some(renderer);
                destination.ui_context = Some(fonts::test_context());
                app.dispatch(CommandId::ToggleMute);
                check(&app, 0.0);
                let generation = app.session.as_ref().expect("moving session").generation();
                let request = app
                    .tab_detach_request(first)
                    .expect("live transfer request");
                let packet = app.take_tab_transfer(&request, None);
                let moved = destination.accept_tab_transfer(packet, 0);
                assert_eq!(destination.preview_rate(), 1.5);
                assert!(!app.preview_rates.contains_key(&first));
                assert_eq!(
                    destination
                        .session
                        .as_ref()
                        .expect("moved session")
                        .generation(),
                    generation
                );
                destination.seek_to(media_time(Duration::from_millis(300)));
                assert_eq!(
                    destination.session.as_ref().expect("moved seek").rate(),
                    1.5
                );
                let generation = destination
                    .session
                    .as_ref()
                    .expect("moved seek")
                    .generation();
                check(&destination, 0.0);
                assert_eq!(
                    destination
                        .session
                        .as_ref()
                        .expect("moved session")
                        .generation(),
                    generation
                );
                destination.dispatch(CommandId::ToggleMute);
                check(&destination, 1.0);
                assert!(!app.playback_volumes.contains_key(&first));
                destination.remove_tab(moved, false);
                assert!(destination.session.is_none());
                assert!(destination.playback_volumes.is_empty());
                assert!(destination.preview_rates.is_empty());
                check(&app, 0.0);
                app.dispatch(CommandId::ToggleMute);
                check(&app, 0.8);
                self.completed = true;
                event_loop.exit();
            }

            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        }
        let mut trial = Trial {
            path,
            next,
            completed: false,
        };
        let mut event_loop = EventLoop::builder();
        event_loop.with_any_thread(true);
        event_loop
            .build()
            .expect("event loop")
            .run_app(&mut trial)
            .expect("native trial");
        assert!(
            trial.completed,
            "native volume path must execute, not silently skip"
        );
        eprintln!(
            "PASS native volume commands: initial/live/retained/re-primed/recovered WASAPI mixer levels; generated silence, no physical input or acoustic measurement"
        );
    }

    #[test]
    fn playback_volume_commands_do_not_change_export_history() {
        let Some(root) = crate::tests::isolated_test_root(
            "playback_volume::tests::playback_volume_commands_do_not_change_export_history",
        ) else {
            return;
        };
        for kind in [MediaKind::Audio, MediaKind::Video] {
            let mut app = Application::new(None, |_| {}).expect("app");
            let source = root.join(if kind == MediaKind::Audio {
                "audio.wav"
            } else {
                "video.mp4"
            });
            let tab = app.tabs.open_new(source.clone(), kind);
            app.path = Some(source.clone());
            app.media_kind = Some(kind);
            app.state = PlaybackState::Paused;
            app.media_duration = Some(Duration::from_secs(2));
            app.set_playback_volume(1.99);
            app.dispatch(CommandId::VolumeUp);
            assert_eq!(app.playback_volume(), 1.0);
            app.dispatch(CommandId::VolumeUp);
            assert_eq!(app.playback_volume(), 1.0);
            app.toggle_playback_mute();
            app.toggle_playback_mute();
            assert_eq!(app.playback_volume(), 1.0);
            app.handle_ui_action(UiAction::Volume(tab, 0.4));
            assert_eq!(
                app.edit_state().volume,
                1.0,
                "wheel must not change export gain"
            );
            assert!(!app.command_context().has_unsaved_edits);
            app.dispatch(CommandId::VolumeUp);
            app.dispatch(CommandId::VolumeDown);
            app.dispatch(CommandId::ToggleMute);
            assert_eq!(app.edit_state().volume, 1.0, "mute must not mute export");
            assert!(!app.command_context().has_unsaved_edits);
            assert_eq!(app.playback_volume(), 0.0);
            let selection =
                towavue_core::TimeRange::new(MediaTime::ZERO, media_time(Duration::from_secs(1)))
                    .expect("range");
            app.push_edit(EditOperation::Timeline(
                towavue_core::TimelineEdit::SetVolume(selection, 2.0),
            ));
            let history = app.edits[&tab].clone();
            app.dispatch(CommandId::VolumeUp);
            app.dispatch(CommandId::ToggleMute);
            assert_eq!(app.edits[&tab], history, "saved gain remains independent");
            // Save as preparation remains unpublished when the request-capture
            // slot is dropped. Audio-only still rejects its source as destination.
            for output in [ExportOutput::Media, ExportOutput::AudioOnly] {
                if output == ExportOutput::Media {
                    assert!(app.start_test_save_as(source.with_file_name("unpublished.mp4"), None));
                } else {
                    assert!(app.start_export(
                        tab,
                        source.clone(),
                        kind,
                        source.clone(),
                        None,
                        output
                    ));
                }
                app.set_playback_volume(2.0);
                app.toggle_playback_mute();
                let export = app.active_export.as_ref().expect("export request");
                assert_eq!(export.request.operations, history.operations());
                assert_eq!(
                    export.options,
                    ExportOptions {
                        output,
                        ..ExportOptions::default()
                    }
                );
                app.active_export.take();
                app.source_save.save_as.take();
            }
        }
    }
}
