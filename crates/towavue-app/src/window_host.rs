use super::*;
#[cfg(test)]
mod startup_compat_tests;
#[cfg(test)]
mod startup_recovery_tests;
#[cfg(test)]
mod startup_tests;

#[path = "window_drop.rs"]
mod dropping;

#[cfg(test)]
#[path = "window_host_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "window_redraw_tests.rs"]
mod redraw_tests;

#[cfg(test)]
#[path = "window_graphics_tests.rs"]
mod graphics_tests;

#[cfg(test)]
#[path = "window_transfer_tests.rs"]
mod transfer_tests;

#[cfg(test)]
#[path = "resume/host_tests.rs"]
mod resume_tests;

#[cfg(test)]
#[path = "window_open_tests.rs"]
mod opening_tests;

#[cfg(test)]
#[path = "window_launch_tests.rs"]
mod launch_tests;

mod file_operations;
mod idle_graphics;
#[cfg(test)]
mod preference_tests;

#[cfg(feature = "presentation-verification")]
#[path = "seek_verification.rs"]
mod seek_verification;
#[cfg(feature = "presentation-verification")]
pub(crate) use seek_verification::run as verify_reference_seek;
mod language;
mod placement;
pub(crate) mod session;
mod source_save;
mod updates;

// Never reused, even after the native HWND or a window-local session ID is reused.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct WindowKey(u64);

#[derive(Clone, Copy)]
pub(crate) struct GraphicsRecoveryRequest {
    pub position: MediaTime,
    pub state: PlaybackState,
    pub retry: bool,
}

pub(crate) enum Event {
    StartupGraphics,
    Launch(towavue_runtime_windows::LaunchRequest),
    SessionPrepared(u64, std::io::Result<session::Bundle>),
    Update(u64, towavue_runtime_windows::update::UpdateEvent),
    ViewPreferenceFailed(std::io::Error),
    PlaybackVolumePreferenceFailed(std::io::Error),
    LanguageSaved(Result<localization::Language, towavue_runtime_windows::LanguagePreferenceError>),
    Window(WindowKey, AppEvent),
    Accessibility(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Event {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Accessibility(event)
    }
}

type WindowApplication = Application<Box<dyn Fn(AppEvent) + Send + Sync>>;

#[cfg(test)]
type CapturedEvents = Arc<std::sync::Mutex<Option<VecDeque<Event>>>>;

pub(crate) struct WindowHost {
    updates: updates::Updates,
    language: language::State,
    file_operation: Option<file_operations::Transaction>,
    source_save: Option<source_save::Publication>,
    delete_confirmation_suppressed: bool,
    delete_preference_path: Option<PathBuf>,
    windows: BTreeMap<WindowKey, WindowApplication>,
    startup_device: Option<Arc<towavue_runtime_windows::StartupDevice>>,
    startup_started: bool,
    guide_pending: Option<(WindowKey, PathBuf)>,
    proxy: Option<EventLoopProxy<Event>>,
    next_key: u64,
    last_active_window: Option<WindowKey>,
    window_placement: Option<towavue_runtime_windows::WindowPlacementPreferences>,
    pending_launches: Vec<towavue_runtime_windows::LaunchRequest>,
    preview_cache: PreviewCache,
    reference_registry: reference::Registry,
    audio_mode_defaults: Arc<std::sync::Mutex<audio_playback::Modes>>,
    last_playback_volume: Arc<std::sync::Mutex<playback_volume::PlaybackVolume>>,
    playback_volume_preferences: Option<Arc<towavue_runtime_windows::PlaybackVolumePreferences>>,
    view_preferences: Option<Arc<towavue_runtime_windows::ViewPreferences>>,
    filmstrip_defaults: Arc<std::sync::Mutex<filmstrip::Settings>>,
    timeline_height_defaults: Arc<std::sync::Mutex<[f32; 2]>>,
    video_export_quality: Arc<std::sync::Mutex<towavue_runtime_windows::VideoExportQuality>>,
    idle_graphics: Option<idle_graphics::IdleGraphics>,
    tab_cursor_owner: Option<WindowKey>,
    drag_cursor: Option<towavue_runtime_windows::TabDragCursor>,
    #[cfg(test)]
    captured_events: CapturedEvents,
}

impl WindowHost {
    pub(crate) fn new(
        initial_path: Option<PathBuf>,
        proxy: Option<EventLoopProxy<Event>>,
    ) -> Result<Self, Box<dyn Error>> {
        let delete_preference_path = crate::file_operations::preferences::path();
        let delete_confirmation_suppressed = delete_preference_path
            .as_deref()
            .is_some_and(crate::file_operations::preferences::suppressed);
        let (volume, playback_volume_preferences) =
            playback_volume::open_preferences(proxy.clone());
        let language = language::State::open(proxy.clone());
        let view_preferences = view_preferences::open(proxy.clone());
        let timeline_height_defaults = Arc::new(std::sync::Mutex::new(
            view_preferences.as_ref().map_or([96.0; 2], |store| {
                use towavue_runtime_windows::ViewPreference as Key;
                [
                    f32::from(store.value(Key::TimelineHeight)),
                    f32::from(store.value(Key::AnimationTimelineHeight)),
                ]
            }),
        ));
        let mut host = Self {
            language,
            updates: updates::Updates::default(),
            delete_confirmation_suppressed,
            delete_preference_path,
            file_operation: None,
            source_save: None,
            windows: BTreeMap::new(),
            startup_device: None,
            startup_started: false,
            guide_pending: None,
            last_active_window: None,
            window_placement: placement::open(),
            proxy,
            next_key: 1,
            pending_launches: Vec::new(),
            preview_cache: PreviewCache::local()?,
            reference_registry: Default::default(),
            audio_mode_defaults: Arc::default(),
            last_playback_volume: Arc::new(std::sync::Mutex::new(volume)),
            playback_volume_preferences,
            view_preferences,
            filmstrip_defaults: Default::default(),
            timeline_height_defaults,
            video_export_quality: Arc::default(),
            idle_graphics: None,
            tab_cursor_owner: None,
            drag_cursor: None,
            #[cfg(test)]
            captured_events: Arc::default(),
        };
        let key = host.add_application(initial_path)?;
        host.restore_initial_placement(key);
        Ok(host)
    }

    fn add_application(
        &mut self,
        initial_path: Option<PathBuf>,
    ) -> Result<WindowKey, Box<dyn Error>> {
        let key = WindowKey(self.next_key);
        self.next_key = self
            .next_key
            .checked_add(1)
            .expect("window identity exhausted");
        let proxy = self.proxy.clone();
        #[cfg(test)]
        let captured_events = self.captured_events.clone();
        let notify: Box<dyn Fn(AppEvent) + Send + Sync> = Box::new(move |event| {
            #[cfg(test)]
            if matches!(
                event,
                AppEvent::Language(_)
                    | AppEvent::RestartLanguage(_)
                    | AppEvent::VideoExportQualityChanged
                    | AppEvent::Update(_)
                    | AppEvent::PlaybackProbed(_)
                    | AppEvent::VideoResume(_)
                    | AppEvent::FolderReady
                    | AppEvent::FileOperationSource(..)
                    | AppEvent::FileOperationFinished(..)
                    | AppEvent::SourceSave(..)
                    | AppEvent::SourceSavePublished(..)
                    | AppEvent::SaveAs(..)
                    | AppEvent::SaveAsPublished(..)
                    | AppEvent::NativeSaveFolder(..)
                    | AppEvent::SavePickerReady(..)
                    | AppEvent::SavePickerChecked(..)
                    | AppEvent::SavePickerConfirmed(..)
                    | AppEvent::FileDeleteConfirmed(..)
            ) && let Some(queue) = captured_events.lock().expect("test events").as_mut()
            {
                queue.push_back(Event::Window(key, event));
                return;
            }
            if let Some(proxy) = &proxy {
                let _ = proxy.send_event(Event::Window(key, event));
            }
        });
        let mut app =
            Application::new_with_preview_cache(initial_path, notify, self.preview_cache.clone())?;
        app.reference_registry = self.reference_registry.clone();
        app.language_settings = self.language.settings;
        app.audio_modes.defaults = Arc::clone(&self.audio_mode_defaults);
        app.last_playback_volume = Arc::clone(&self.last_playback_volume);
        app.playback_volume_preferences = self.playback_volume_preferences.clone();
        app.video_export_quality = Arc::clone(&self.video_export_quality);
        app.restore_view_preferences(self.view_preferences.clone());
        if self.windows.is_empty() && self.view_preferences.is_some() {
            self.filmstrip_defaults = Arc::clone(&app.filmstrip.defaults);
        }
        app.filmstrip.defaults = Arc::clone(&self.filmstrip_defaults);
        app.timeline_heights.defaults = Arc::clone(&self.timeline_height_defaults);
        app.event_loop_proxy = self.proxy.clone();
        app.window_key = Some(key);
        app.hosted_graphics = true;
        app.startup_device = self.startup_device.clone();
        self.windows.insert(key, app);
        Ok(key)
    }

    fn add_transfer_application(&mut self) -> Result<WindowKey, Box<dyn Error>> {
        let key = self.add_application(None)?;
        let app = self.windows.get_mut(&key).expect("new window");
        // This hidden destination will receive media or a transferred Gallery.
        // Do not manufacture an additional start tab while staging the handoff.
        app.tabs
            .take_gallery(app.tabs.gallery().expect("initial Gallery"));
        Ok(key)
    }

    pub(crate) fn prepare_guide(&mut self) {
        let Some(root) = std::env::var_os("APPDATA").filter(|root| !root.is_empty()) else {
            return;
        };
        let Ok(executable) = std::env::current_exe() else {
            return;
        };
        let marker = crate::guide::marker(Path::new(&root), &executable);
        if matches!(marker.try_exists(), Ok(false))
            && let Some(&key) = self.windows.keys().next()
        {
            self.guide_pending = Some((key, marker));
        }
    }

    fn show_pending_guide(&mut self) {
        let Some((key, _)) = &self.guide_pending else {
            return;
        };
        let Some(app) = self.windows.get_mut(key) else {
            self.guide_pending = None;
            return;
        };
        if app.exit_requested || app.path.is_some() || app.tabs.active_id() != app.tabs.gallery() {
            self.guide_pending = None;
        } else if !self.updates.startup
            && app.renderer.is_some()
            && app
                .window
                .as_ref()
                .is_some_and(|w| w.is_visible() == Some(true))
            && !app.modal_input_blocked()
            && !app.palette_open
            && let Some((_, marker)) = self.guide_pending.take()
        {
            app.open_guide(Some(marker));
        }
    }

    fn start_pending(&mut self, event_loop: &ActiveEventLoop, visible: bool) {
        if self.updates.startup {
            return;
        }
        let mut device = self
            .windows
            .values()
            .find_map(|app| app.renderer.as_ref().map(FrameRenderer::graphics_device));
        if !self.startup_started && device.is_none() {
            self.startup_started = true;
            let proxy = self.proxy.clone();
            let job = Arc::new(towavue_runtime_windows::StartupDevice::spawn(move || {
                if let Some(proxy) = &proxy {
                    let _ = proxy.send_event(Event::StartupGraphics);
                }
            }));
            for app in self.windows.values_mut().filter(|app| !app.exit_requested) {
                app.startup_device = Some(Arc::clone(&job));
            }
            self.startup_device = Some(job);
        }
        if self
            .windows
            .values()
            .all(|app| app.startup_device.is_none())
        {
            self.startup_device = None;
        }
        let mut foreground = None;
        for app in self
            .windows
            .values_mut()
            .filter(|app| app.window.is_none() && !app.exit_requested)
        {
            match app.start_on_device(event_loop, device.clone(), visible) {
                Ok(()) => {
                    device = app.renderer.as_ref().map(FrameRenderer::graphics_device);
                    if visible {
                        if foreground.is_none() {
                            foreground = app.window.clone();
                        }
                        app.render_ready_launch_image();
                    }
                }
                Err(error) => {
                    towavue_runtime_windows::diagnostic!(
                        "towavue: could not create window: {error}"
                    );
                    app.exit_requested = true;
                }
            }
        }
        // Showing a previously hidden HWND may leave it inactive. A restored
        // batch puts the last active document first. Request focus only once,
        // after all siblings have been shown, never on later event-loop wakes.
        if let Some(window) = foreground {
            let _ = towavue_runtime_windows::activate_window(window.as_ref());
        }
    }

    fn native_window(&mut self, id: WindowId) -> Option<&mut WindowApplication> {
        self.windows.values_mut().find(|app| {
            !app.exit_requested && app.window.as_ref().is_some_and(|window| window.id() == id)
        })
    }

    fn open_pending_launches(&mut self, event_loop: &ActiveEventLoop, visible: bool) {
        let display_language = self.language.settings.display;
        if self
            .pending_launches
            .iter()
            .any(|request| request.path.is_some())
        {
            self.guide_pending = None;
            for app in self.windows.values_mut().filter(|app| app.guide.is_some()) {
                app.guide_action(crate::guide::Action::Interrupted);
            }
        }
        if self.updates.startup
            || self.update_committing()
            || self.file_operation.is_some()
            || self.source_save.is_some()
        {
            return;
        }
        let local: Vec<_> = self
            .windows
            .iter_mut()
            .flat_map(|(key, app)| {
                std::mem::take(&mut app.pending_window_launches)
                    .into_iter()
                    .map(|path| (*key, Some(path), Vec::new()))
                    .chain(
                        std::mem::take(&mut app.pending_selection_windows)
                            .into_iter()
                            .map(|paths| (*key, None, paths)),
                    )
            })
            .collect();
        for (source, path, selection) in local {
            let result =
                self.open_launched_window_with(path, visible, display_language, |app, device| {
                    app.initial_history_immediate = false;
                    app.start_on_device(event_loop, device, false)
                        .map_err(|error| {
                            localization::window_start_error(error.as_ref(), display_language)
                        })?;
                    if !selection.is_empty() {
                        app.open_selection_tabs(selection, false);
                    }
                    Ok(())
                });
            if let Err(error) = result
                && let Some(app) = self.windows.get_mut(&source)
            {
                app.set_status(towavue_core::localization::formatted::new_window_failed(
                    display_language,
                    &error.to_string(),
                ));
            }
        }
        for request in std::mem::take(&mut self.pending_launches) {
            let result = if !request.new_window
                && self.windows.values().any(|app| !app.exit_requested)
                && !request.path.as_ref().is_some_and(|path| path.is_dir())
            {
                self.open_launched_tab(request.path.clone(), visible)
            } else {
                self.open_launched_window_with(
                    request.path.clone(),
                    visible,
                    localization::Language::English,
                    |app, device| {
                        app.start_on_device(event_loop, device, false)
                            .map_err(|error| error.to_string())
                    },
                )
            };
            if let Err(error) = &result {
                towavue_runtime_windows::diagnostic!(
                    "towavue: could not open launched window: {error}"
                );
            }
            request.acknowledge(result.is_ok());
        }
    }

    fn open_launched_tab(
        &mut self,
        path: Option<PathBuf>,
        visible: bool,
    ) -> Result<WindowKey, String> {
        let path = path
            .map(|path| canonical_shell_path(&path).map_err(|error| error.to_string()))
            .transpose()?;
        let reusable = path.as_deref().and_then(|path| {
            self.windows
                .iter()
                .filter(|(_, app)| !app.exit_requested && !app.modal_input_blocked())
                .filter(|(_, app)| app.reusable_external_tab(path).is_some())
                .min_by_key(|(key, _)| (Some(**key) != self.last_active_window, **key))
                .map(|(key, _)| *key)
        });
        let key = reusable
            .or(self
                .last_active_window
                .filter(|key| self.windows.get(key).is_some_and(|app| !app.exit_requested))
                .or_else(|| {
                    self.windows
                        .iter()
                        .rev()
                        .find(|(_, app)| !app.exit_requested)
                        .map(|(key, _)| *key)
                }))
            .ok_or("No open window can accept the file")?;
        let app = self.windows.get_mut(&key).expect("selected window");
        if app.modal_input_blocked() || app.pending_guard.is_some() {
            // A modal owns the document and its continuation. Acknowledge the
            // launch after presenting that owner, without replacing its media.
            if visible && let Some(window) = &app.window {
                window.set_minimized(false);
                towavue_runtime_windows::alert_modal_window(window.as_ref());
            }
            return Ok(key);
        }
        if let Some(path) = path {
            if MediaKind::from_path(&path).is_none() && !reference::is_reference(&path) {
                return Err(format!("Unsupported media: {}", path.display()));
            }
            if !app.reuse_external_tab(&path) {
                app.open_external(path, true);
            }
            app.request_redraw();
        }
        if visible && let Some(window) = &app.window {
            window.set_minimized(false);
            let _ = towavue_runtime_windows::activate_window(window.as_ref());
        }
        Ok(key)
    }

    fn open_launched_window_with(
        &mut self,
        path: Option<PathBuf>,
        visible: bool,
        error_language: localization::Language,
        start: impl FnOnce(
            &mut WindowApplication,
            Option<towavue_runtime_windows::GraphicsDevice>,
        ) -> Result<(), String>,
    ) -> Result<WindowKey, String> {
        let device = self
            .windows
            .values()
            .find_map(|app| app.renderer.as_ref().map(FrameRenderer::graphics_device));
        let key = self
            .add_application(path)
            .map_err(|error| localization::window_start_error(error.as_ref(), error_language))?;
        let app = self.windows.get_mut(&key).expect("new window");
        if let Err(error) = start(app, device) {
            let mut app = self.windows.remove(&key).expect("new window");
            if let Some(renderer) = app.renderer.take() {
                renderer.release_surface();
            }
            return Err(error);
        }
        let window = app.window.as_ref().expect("started window");
        #[cfg(feature = "presentation-verification")]
        let show_started = Instant::now();
        window.set_visible(visible);
        #[cfg(feature = "presentation-verification")]
        let shown = Instant::now();
        if visible {
            let _ = towavue_runtime_windows::activate_window(window.as_ref());
        }
        #[cfg(feature = "presentation-verification")]
        {
            app.image_launch_activation =
                Some((shown.duration_since(show_started), shown.elapsed()));
        }
        if visible {
            app.render_ready_launch_image();
        }
        Ok(key)
    }

    fn finish_transfer_startup(&mut self, key: WindowKey) -> Result<(), String> {
        let app = self.windows.get_mut(&key).expect("validated window");
        // Resolve the host's existing job before rebinding textures or moving
        // native playback ownership. No tab state has been extracted yet.
        app.finish_startup_graphics(true)
            .map_err(|error| error.message(app.language()))?;
        if app.renderer.is_none() {
            return Err(localization::Text::TransferWaitGraphics
                .in_language(app.language())
                .into());
        }
        Ok(())
    }

    fn move_tab(
        &mut self,
        source: WindowKey,
        destination: WindowKey,
        request: &tab_transfer::DetachRequest,
        gap: usize,
    ) -> Result<TabId, String> {
        if source == destination {
            return Err(localization::Text::TransferOtherWindow
                .in_language(self.language.settings.display)
                .into());
        }
        self.windows
            .get(&source)
            .ok_or(
                localization::Text::TransferSourceClosed
                    .in_language(self.language.settings.display),
            )?
            .validate_tab_transfer(request)?;
        let target = self.windows.get(&destination).ok_or(
            localization::Text::TransferDestinationClosed
                .in_language(self.language.settings.display),
        )?;
        target.validate_transfer_window()?;
        if gap > target.tabs.len() {
            return Err(localization::Text::TransferStripChanged
                .in_language(self.language.settings.display)
                .into());
        }
        self.finish_transfer_startup(source)?;
        self.finish_transfer_startup(destination)?;
        let stage = self.windows[&source].prepare_image_transfer(
            request.tab,
            self.windows[&destination]
                .ui_context
                .as_ref()
                .expect("validated context"),
        )?;
        // All fallible validation is complete before extracting any user state.
        let transfer = self
            .windows
            .get_mut(&source)
            .expect("validated source")
            .take_tab_transfer(request, stage);
        Ok(self
            .windows
            .get_mut(&destination)
            .expect("validated destination")
            .accept_tab_transfer(transfer, gap))
    }

    fn detach_tab(
        &mut self,
        event_loop: &ActiveEventLoop,
        source: WindowKey,
        request: &tab_transfer::DetachRequest,
        visible: bool,
        client_position: winit::dpi::PhysicalPosition<i32>,
        anchor: egui::Vec2,
    ) -> Result<WindowKey, String> {
        self.detach_tab_with(source, request, visible, |app, device| {
            app.start_on_device(event_loop, Some(device), false)
                .map_err(|error| {
                    localization::window_start_error(error.as_ref(), app.language())
                })?;
            app.position_window_at_drop(client_position, anchor)
        })
    }

    fn detach_tab_with(
        &mut self,
        source: WindowKey,
        request: &tab_transfer::DetachRequest,
        visible: bool,
        start: impl FnOnce(
            &mut WindowApplication,
            towavue_runtime_windows::GraphicsDevice,
        ) -> Result<(), String>,
    ) -> Result<WindowKey, String> {
        let app = self.windows.get(&source).ok_or(
            localization::Text::TransferSourceClosed.in_language(self.language.settings.display),
        )?;
        app.validate_tab_transfer(request)?;
        self.finish_transfer_startup(source)?;
        let device = self.windows[&source]
            .renderer
            .as_ref()
            .expect("validated renderer")
            .graphics_device();
        let destination = self.add_transfer_application().map_err(|error| {
            localization::window_start_error(error.as_ref(), self.language.settings.display)
        })?;
        // Keep the empty HWND hidden until both startup and transfer succeed.
        let started = start(
            self.windows.get_mut(&destination).expect("new window"),
            device,
        );
        let moved = started.and_then(|()| self.move_tab(source, destination, request, 0));
        match moved {
            Ok(_) => {
                let window = self.windows[&destination]
                    .window
                    .as_ref()
                    .expect("started window");
                window.set_visible(visible);
                if visible {
                    let _ = towavue_runtime_windows::activate_window(window.as_ref());
                }
                Ok(destination)
            }
            Err(error) => {
                let mut app = self.windows.remove(&destination).expect("new window");
                if let Some(renderer) = app.renderer.take() {
                    renderer.release_surface();
                }
                Err(error)
            }
        }
    }

    fn route_thumbnail_view_transfer(
        &mut self,
        key: WindowKey,
        events: &[WindowEvent],
        local: bool,
    ) -> bool {
        if let [WindowEvent::HoveredFile(path), ..] = events
            && local
            && let Some(origin) = self.windows.get(&key).and_then(|app| app.tabs.active_id())
            && let Some(receiver) = self.windows.iter().find_map(|(id, app)| {
                if *id == key {
                    return None;
                }
                app.owns_transfer(path).map(|t| t.receiver(*id, origin))
            })
            && let Some(app) = self.windows.get_mut(&key)
        {
            app.file_drop.transfer = Some(receiver);
        }
        // OLE can queue Drop until after DoDragDrop returns. Validate
        // the sender and per-drag lease again before accepting a write.
        if let [WindowEvent::DroppedFile(path), ..] = events
            && let Some(receiver) = self
                .windows
                .get(&key)
                .and_then(|app| app.file_drop.transfer.as_ref())
            && let Some(sender) = receiver.sender
            && !self
                .windows
                .get(&sender)
                .and_then(|app| app.owns_transfer(path))
                .is_some_and(|t| t.same_drag(receiver))
        {
            if let Some(app) = self.windows.get_mut(&key) {
                app.end_drop_hover();
                app.leave_transfer(true);
            }
            return false;
        }
        true
    }

    fn route(&mut self, event: Event) {
        let display_language = self.language.settings.display;
        match event {
            Event::Window(_, AppEvent::FocusReference(path)) => {
                for app in self.windows.values_mut() {
                    if let Some(id) = app.reference_at(&path) {
                        if !app.modal_input_blocked() {
                            app.activate_tab(id);
                        }
                        if let Some(window) = &app.window {
                            window.set_minimized(false);
                            let _ = towavue_runtime_windows::activate_window(window.as_ref());
                        }
                        break;
                    }
                }
            }
            Event::StartupGraphics => {
                for app in self.windows.values_mut().filter(|app| !app.exit_requested) {
                    app.request_redraw();
                }
            }
            Event::Launch(request) => {
                if self.update_committing() {
                    request.acknowledge(false);
                } else {
                    self.cancel_update(localization::Text::UpdateCancelledByLaunch);
                    self.updates.startup = false;
                    self.pending_launches.push(request);
                }
            }
            Event::SessionPrepared(token, result) => self.session_prepared(token, result),
            Event::Update(epoch, event) => {
                if epoch == self.updates.worker_epoch {
                    self.update_event(event);
                }
            }
            Event::Window(origin, AppEvent::Update(action)) => self.update_choice(origin, action),
            Event::Window(origin, AppEvent::Language(language)) => {
                self.select_language(origin, language)
            }
            Event::Window(origin, AppEvent::RestartLanguage(language)) => {
                self.begin_language_restart(origin, language)
            }
            Event::LanguageSaved(result) => self.finish_language_save(result),
            Event::ViewPreferenceFailed(error) => {
                if let Some(app) = self.windows.values_mut().find(|app| !app.exit_requested) {
                    app.set_status(
                        towavue_core::localization::formatted::view_preference_failed(
                            display_language,
                            &towavue_runtime_windows::io_error_message(&error, display_language),
                        ),
                    );
                    app.request_redraw();
                }
            }
            Event::PlaybackVolumePreferenceFailed(error) => {
                if let Some(app) = self.windows.values_mut().find(|app| !app.exit_requested) {
                    app.set_status(
                        towavue_core::localization::formatted::playback_volume_save_failed(
                            display_language,
                            &towavue_runtime_windows::io_error_message(&error, display_language),
                        ),
                    );
                    app.request_redraw();
                }
            }
            Event::Window(origin, AppEvent::Playback(instance, event)) => {
                if let Some((owner, instance)) = self.playback_owner((origin, instance)) {
                    self.windows
                        .get_mut(&owner)
                        .expect("live playback owner")
                        .handle_app_event(AppEvent::Playback(instance, event));
                }
            }
            Event::Window(_, AppEvent::VideoExportQualityChanged) => {
                for app in self.windows.values_mut().filter(|app| !app.exit_requested) {
                    app.handle_app_event(AppEvent::VideoExportQualityChanged);
                }
            }
            Event::Window(_, AppEvent::ShortcutsChanged(bindings)) => {
                for app in self.windows.values_mut().filter(|app| !app.exit_requested) {
                    app.handle_app_event(AppEvent::ShortcutsChanged(bindings.clone()));
                }
            }
            Event::Window(key, AppEvent::FileDeleteConfirmed(serial, result)) => {
                self.finish_delete_confirmation(key, serial, result)
            }
            Event::Window(key, AppEvent::FileOperationFinished(serial, result)) => {
                self.finish_host_file_operation(key, serial, result)
            }
            Event::Window(key, AppEvent::SaveAsPublished(serial, result)) => {
                self.finish_save_as_publication(key, serial, result)
            }
            Event::Window(key, AppEvent::SourceSavePublished(serial, result)) => {
                self.finish_source_publication(key, serial, result)
            }
            Event::Window(key, mut event) => {
                if matches!(event, AppEvent::FileDragFinished(_)) {
                    for app in self.windows.values_mut() {
                        if app
                            .file_drop
                            .transfer
                            .as_ref()
                            .is_some_and(|t| t.sender == Some(key))
                        {
                            app.end_drop_hover();
                            app.leave_transfer(true);
                        }
                    }
                }
                if let AppEvent::ShellFiles(
                    crate::original_files::Phase::Validate { protected, .. },
                    _,
                ) = &mut event
                {
                    for (other, app) in &self.windows {
                        if *other != key {
                            protected.extend(
                                app.tabs.tabs().iter().filter_map(|tab| {
                                    tab.target.current_path().map(Path::to_owned)
                                }),
                            );
                        }
                    }
                }
                if let Some(app) = self.windows.get_mut(&key).filter(|app| !app.exit_requested) {
                    app.handle_app_event(event);
                }
            }
            Event::Accessibility(event) => {
                if let Some(app) = self.native_window(event.window_id) {
                    app.handle_app_event(AppEvent::Accessibility(event));
                }
            }
        }
        self.clear_stale_update_guards();
        self.recover_pending_graphics();
    }

    fn playback_owner(&self, origin: (WindowKey, u64)) -> Option<(WindowKey, u64)> {
        // The session keeps its immutable callback origin through any number of
        // moves. Resolve against live owners, without forwarding chains or tombstones.
        self.windows
            .iter()
            .filter(|(_, app)| !app.exit_requested)
            .find_map(|(key, app)| {
                if app.playback_origin == Some(origin) {
                    Some((*key, app.media_generation))
                } else {
                    app.retained_playback
                        .values()
                        .find(|saved| saved.origin == Some(origin))
                        .map(|saved| (*key, saved.instance))
                }
            })
    }

    fn recover_pending_graphics(&mut self) {
        if self.file_operation.is_some() || self.source_save.is_some() {
            return;
        }
        self.recover_pending_graphics_with(|app, device| app.create_graphics_surface(device));
    }

    fn recover_pending_graphics_with(
        &mut self,
        mut create: impl FnMut(
            &WindowApplication,
            Option<towavue_runtime_windows::GraphicsDevice>,
        ) -> Result<FrameRenderer, localization::GraphicsRecoveryError>,
    ) {
        let requests: BTreeMap<_, _> = self
            .windows
            .iter_mut()
            .filter_map(|(key, app)| {
                app.graphics_recovery_request
                    .take()
                    .map(|request| (*key, request))
            })
            .collect();
        if requests.is_empty() {
            return;
        }
        let lost = requests
            .keys()
            .any(|key| self.windows[key].startup_surface.is_some())
            || requests.values().any(|request| !request.retry)
            || self
                .windows
                .values()
                .filter_map(|app| app.renderer.as_ref())
                .any(|renderer| renderer.device_removed_reason().is_some());
        let targets: BTreeMap<_, _> = self
            .windows
            .iter()
            .filter(|(key, app)| {
                !app.exit_requested
                    && app.window.is_some()
                    && (requests.contains_key(key)
                        || (lost && (app.renderer.is_some() || app.startup_surface.is_some())))
            })
            .map(|(key, app)| {
                (
                    *key,
                    requests
                        .get(key)
                        .copied()
                        .unwrap_or(GraphicsRecoveryRequest {
                            position: app.current_position(),
                            state: app.state,
                            retry: false,
                        }),
                )
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let mut device = if lost {
            None
        } else {
            self.windows
                .iter()
                .filter(|(key, app)| !targets.contains_key(key) && !app.exit_requested)
                .find_map(|(_, app)| app.renderer.as_ref().map(FrameRenderer::graphics_device))
        };
        if lost {
            self.startup_device = None;
        }
        // Quiesce every affected session before allocating any replacement surface.
        for key in targets.keys() {
            self.windows
                .get_mut(key)
                .expect("target window")
                .prepare_graphics_recovery();
        }
        let mut surfaces = BTreeMap::new();
        for key in targets.keys() {
            match create(&self.windows[key], device.clone()) {
                Ok(renderer) => {
                    device = Some(renderer.graphics_device());
                    surfaces.insert(*key, renderer);
                }
                Err(error) => {
                    // Never resume one window against a partially created device group.
                    for renderer in surfaces.into_values() {
                        renderer.release_surface();
                    }
                    for (key, point) in targets {
                        self.windows
                            .get_mut(&key)
                            .expect("target window")
                            .fail_graphics_recovery(point.position, point.state, error.clone());
                    }
                    return;
                }
            }
        }
        for (key, renderer) in surfaces {
            let point = targets[&key];
            self.windows
                .get_mut(&key)
                .expect("target window")
                .restore_graphics_surface(renderer, point.position, point.state);
        }
    }

    fn prepare_wait(&mut self) -> ControlFlow {
        self.show_language_notice();
        self.clear_stale_update_guards();
        self.advance_update();
        self.advance_source_save();
        self.start_pending_file_operation();
        self.advance_file_operation();
        self.recover_pending_graphics();
        self.remove_closed();
        let mut wait = self.update_wait();
        for app in self.windows.values_mut() {
            if let Some(store) = &self.view_preferences {
                app.sync_listing_orders(store);
            }
            wait = earliest_wait(wait, app.schedule());
            app.sync_file_drop_policy();
        }
        self.recover_pending_graphics();
        self.remove_closed();
        if self.windows.is_empty() {
            exit_wait(
                towavue_runtime_windows::shell_workers_pending() || self.update_worker_pending(),
            )
        } else {
            earliest_wait(wait, self.trim_idle_graphics(Instant::now()))
        }
    }

    fn remove_closed(&mut self) {
        self.remember_closed_placement();
        // Only the existing per-window close/save guard may approve this removal.
        // Release bound/deferred swap-chain references while the HWND is still owned.
        self.windows.retain(|_, app| {
            if app.exit_requested {
                // Hide after saving placement, while the caption subclass and the last
                // presented frame are still intact. Other owners may retain the HWND.
                if let Some(window) = &app.window {
                    window.set_visible(false);
                }
                if let Some(renderer) = app.renderer.take() {
                    renderer.release_surface();
                }
                false
            } else {
                true
            }
        });
    }
}

// Keep winit's main STA alive while detached Shell workers retire. Poll only
// during final shutdown, without blocking UI messages or unrelated windows.
fn exit_wait(shell_pending: bool) -> ControlFlow {
    if shell_pending {
        ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(10))
    } else {
        ControlFlow::Poll
    }
}

fn earliest_wait(first: ControlFlow, second: ControlFlow) -> ControlFlow {
    match (first, second) {
        (ControlFlow::Poll, _) | (_, ControlFlow::Poll) => ControlFlow::Poll,
        (ControlFlow::WaitUntil(a), ControlFlow::WaitUntil(b)) => ControlFlow::WaitUntil(a.min(b)),
        (ControlFlow::Wait, other) | (other, ControlFlow::Wait) => other,
    }
}

impl ApplicationHandler<Event> for WindowHost {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.start_pending(event_loop, true);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
        match event {
            Event::Window(key, drag @ AppEvent::NativeFileDrag(..)) => {
                let AppEvent::NativeFileDrag(events, _) = &drag else {
                    unreachable!()
                };
                if !self.route_thumbnail_view_transfer(
                    key,
                    events,
                    towavue_runtime_windows::FileDropTarget::local_drag_active(),
                ) {
                    return;
                }
                if let Some(app) = self.windows.get_mut(&key) {
                    app.user_event(event_loop, drag);
                }
            }
            other => self.route(other),
        }
        self.start_pending(event_loop, true);
        self.open_pending_launches(event_loop, true);
        self.update_tab_drops(event_loop, true);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::Focused(true)) {
            self.last_active_window = self.windows.iter().find_map(|(key, app)| {
                app.window
                    .as_ref()
                    .filter(|window| window.id() == window_id)
                    .map(|_| *key)
            });
            if self.last_active_window.is_some() {
                self.check_updates_on_focus();
            }
        }
        if let Some(app) = self.native_window(window_id) {
            app.window_event(event_loop, window_id, event);
        }
        self.recover_pending_graphics();
        self.update_tab_drops(event_loop, true);
    }

    fn device_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        // Each window cancels stale raw drag on focus loss and accepts motion only
        // while focused. Deliver to all so a nonfocused window also releases capture.
        for app in self.windows.values_mut().filter(|app| !app.exit_requested) {
            app.device_event(event_loop, id, event.clone());
        }
        self.recover_pending_graphics();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.start_pending(event_loop, true);
        self.open_pending_launches(event_loop, true);
        self.update_tab_drops(event_loop, true);
        self.show_pending_guide();
        event_loop.set_control_flow(self.prepare_wait());
        if self.windows.is_empty()
            && !towavue_runtime_windows::shell_workers_pending()
            && !self.update_worker_pending()
        {
            // A worker can finish between prepare_wait and this check. Windows
            // winit still waits once after AboutToWait, so clear any old deadline.
            event_loop.set_control_flow(ControlFlow::Poll);
            event_loop.exit();
        }
    }
}
