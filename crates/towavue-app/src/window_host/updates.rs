use super::*;
use crate::localization::Text;
use crate::updates::{Action, Close, ClosePurpose, Notice};
use towavue_core::release::ReleaseVersion;
use towavue_runtime_windows::update::{UpdateEvent, UpdatePhase, UpdateService};

const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Guards,
    SavingSession,
    Preparing,
    Committing,
    Exiting,
}

mod visibility;

struct Attempt {
    hidden: visibility::HiddenWindows,
    token: u64,
    step: Step,
    purpose: ClosePurpose,
}

#[derive(Default)]
pub(super) struct Updates {
    service: Option<UpdateService>,
    session: Option<session::Bundle>,
    preview: bool,
    restore_failed: bool,
    pub(super) worker_epoch: u64,
    shutdown_requested: bool,
    pub(super) startup: bool,
    enabled: bool,
    unavailable: Option<String>,
    checking: bool,
    manual: bool,
    manual_pending: bool,
    focus_check: bool,
    reminder: Option<Instant>,
    downloading: bool,
    next_check: Option<Instant>,
    notice: Option<Notice>,
    attempt: Option<Attempt>,
    next_token: u64,
    cancelling: Option<u64>,
    deferring: bool,
    restart_ready: bool,
    #[cfg(test)]
    headless_prompt: bool,
}

impl WindowHost {
    /// Called by main only after launch forwarding elects this process primary.
    /// Tests and evaluation tools constructing WindowHost do not start networking.
    pub(crate) fn start_updates(
        &mut self,
        initial_path: Option<PathBuf>,
    ) -> Result<(), Box<dyn Error>> {
        let result = std::env::var("TOWAVUE_UPDATE_RESULT").ok();
        if !self.updates.restore_failed {
            match result.as_deref() {
                Some("success") => self.update_status_text(Text::UpdateComplete),
                Some("failed") => self.update_status_text(Text::NativePreviousInstallFailed),
                _ => {}
            }
        }
        match std::env::var("TOWAVUE_UPDATE_PREVIEW").as_deref() {
            Ok("1" | "complete") => {
                self.updates.preview = true;
                self.updates.enabled = true;
                if result.is_none() {
                    self.check_updates(false);
                }
                Ok(())
            }
            _ => self.start_update_worker(initial_path, true),
        }
    }

    pub(crate) fn update_restore_failed(&mut self) {
        self.updates.restore_failed = true;
        self.update_status_text(Text::UpdateSessionFailure);
    }

    pub(crate) fn preview_restart(&self) -> Option<String> {
        self.updates
            .session
            .as_ref()
            .filter(|s| s.keep && self.updates.preview)
            .map(|s| s.token.clone())
    }

    fn preview_download(&self, version: ReleaseVersion) {
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        let epoch = self.updates.worker_epoch;
        std::thread::spawn(move || {
            for percent in 0..=100 {
                if proxy
                    .send_event(Event::Update(
                        epoch,
                        UpdateEvent::Downloading { version, percent },
                    ))
                    .is_err()
                {
                    return;
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            let _ = proxy.send_event(Event::Update(
                epoch,
                UpdateEvent::Ready {
                    version,
                    phase: UpdatePhase::Ready,
                    startup: false,
                },
            ));
        });
    }

    fn start_update_worker(
        &mut self,
        initial_path: Option<PathBuf>,
        fresh_primary: bool,
    ) -> Result<(), Box<dyn Error>> {
        let proxy = self
            .proxy
            .clone()
            .ok_or(towavue_runtime_windows::NativeUiError::Message(
                Text::UpdateEventProxyMissing,
            ))?;
        let version: ReleaseVersion = env!("CARGO_PKG_VERSION").parse()?;
        self.updates.worker_epoch = self
            .updates
            .worker_epoch
            .checked_add(1)
            .expect("update worker identity exhausted");
        let epoch = self.updates.worker_epoch;
        self.updates.service = Some(UpdateService::start(version, initial_path, move |event| {
            let _ = proxy.send_event(Event::Update(epoch, event));
        })?);
        self.updates.startup = fresh_primary;
        self.updates.shutdown_requested = false;
        self.updates.enabled = false;
        self.updates.unavailable = None;
        self.updates.checking = false;
        self.updates.downloading = false;
        self.updates.reminder = None;
        self.updates.manual = false;
        self.updates.manual_pending = false;
        self.updates.focus_check = false;
        self.updates.cancelling = None;
        self.updates.deferring = false;
        self.updates.notice = None;
        self.updates.next_check = None;
        Ok(())
    }

    fn update_status(&mut self, message: impl Into<String>) {
        self.show_update_panel(crate::updates::Panel::message(message.into()));
    }

    fn show_update_panel(&mut self, panel: crate::updates::Panel) {
        for app in self.windows.values_mut().filter(|app| !app.exit_requested) {
            app.update_panel = Some(panel.clone());
            app.request_redraw();
        }
    }

    fn update_status_text(&mut self, text: Text) {
        let message = text.in_language(self.language.settings.display);
        match text {
            Text::UpdateComplete => {
                self.show_update_panel(crate::updates::Panel::restart_result(format!(
                    "{message} {}",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            Text::NativePreviousInstallFailed | Text::UpdateSessionFailure => {
                self.show_update_panel(crate::updates::Panel::restart_result(message.to_owned()));
            }
            _ => self.update_status(message),
        }
    }

    pub(super) fn check_updates_on_focus(&mut self) {
        if self.updates.preview
            || self.updates.startup
            || self.updates.shutdown_requested
            || self.updates.checking
            || self.updates.notice.is_some()
            || self
                .updates
                .reminder
                .is_some_and(|until| Instant::now() < until)
        {
            return;
        }
        let periodic = self.updates.next_check;
        self.check_updates(false);
        self.updates.focus_check = self.updates.checking;
        if periodic.is_some() {
            self.updates.next_check = periodic;
        }
    }

    fn check_updates(&mut self, manual: bool) {
        if self.updates.downloading || self.updates.notice.is_some() {
            return;
        }
        // An automatic request may already have resolved "latest" or skipped a
        // deferred cache. Run one explicit check if it returns without a notice.
        if manual && (self.updates.startup || self.updates.checking) {
            self.updates.manual_pending = !self.updates.manual;
            self.update_status_text(Text::UpdateChecking);
            return;
        }
        if !self.updates.enabled {
            if manual {
                self.update_status(self.updates.unavailable.clone().unwrap_or_else(|| {
                    Text::UpdateInstalledOnly
                        .in_language(self.language.settings.display)
                        .into()
                }));
            }
            return;
        }
        if self.updates.checking
            || self.updates.attempt.is_some()
            || self.updates.cancelling.is_some()
            || self.updates.deferring
        {
            return;
        }
        self.updates.focus_check = false;
        self.updates.checking = true;
        self.updates.reminder = None;
        self.updates.manual = manual;
        self.updates.next_check = Some(Instant::now() + CHECK_INTERVAL);
        if manual {
            self.update_status_text(Text::UpdateChecking);
        }
        if let Some(service) = &self.updates.service {
            service.check(manual);
        } else if self.updates.preview {
            let mut version: ReleaseVersion =
                env!("CARGO_PKG_VERSION").parse().expect("package version");
            version.2 += 1;
            self.update_event(UpdateEvent::Available(version));
        }
    }

    pub(super) fn update_choice(&mut self, origin: WindowKey, action: Action) {
        if !self.windows.contains_key(&origin) {
            return;
        }
        match action {
            Action::Check => self.check_updates(true),
            Action::Cancel => self.cancel_update(Text::UpdateCancelled),
            Action::Download(_) | Action::RemindLater | Action::Install | Action::NextLaunch => {
                let Some(notice) = self.updates.notice else {
                    return;
                };
                if self.windows[&origin].update_notice != Some(notice)
                    || self.updates.attempt.is_some()
                    || self.updates.cancelling.is_some()
                    || self.updates.deferring
                {
                    return;
                }
                match (notice, action) {
                    (Notice::Available(version), Action::Download(requested))
                        if version == requested =>
                    {
                        self.updates.notice = None;
                        self.updates.downloading = true;
                        self.updates.checking = true;
                        self.windows.get_mut(&origin).expect("owner").update_notice = None;
                        self.update_event(UpdateEvent::Downloading {
                            version,
                            percent: 0,
                        });
                        if let Some(service) = &self.updates.service {
                            service.download(version);
                        } else if self.updates.preview {
                            self.preview_download(version);
                        }
                        return;
                    }
                    (Notice::Available(_), Action::RemindLater) => {
                        self.updates.notice = None;
                        let until = Instant::now() + CHECK_INTERVAL;
                        self.updates.next_check = Some(until);
                        self.updates.reminder = Some(until);
                    }
                    (Notice::Ready { .. }, Action::Install | Action::NextLaunch) => {}
                    _ => return,
                }
                for app in self.windows.values_mut() {
                    app.update_notice = None;
                    app.request_redraw();
                }
                if action == Action::NextLaunch {
                    self.updates.deferring = true;
                    if let Some(service) = &self.updates.service {
                        service.defer();
                    } else if self.updates.preview {
                        self.update_event(UpdateEvent::Deferred);
                    }
                } else if action == Action::Install {
                    self.begin_update(false);
                }
            }
        }
    }

    fn begin_update(&mut self, startup: bool) {
        self.begin_exit(startup, ClosePurpose::Update);
    }

    pub(super) fn begin_language_restart(
        &mut self,
        origin: WindowKey,
        language: localization::Language,
    ) {
        if self.language.settings.saving
            || self.language.settings.next != language
            || self.language.settings.display == language
            || self
                .windows
                .get(&origin)
                .is_none_or(|app| app.exit_requested)
            || self.updates.startup
            || self.updates.deferring
        {
            return;
        }
        self.begin_exit(false, ClosePurpose::LanguageRestart);
    }

    pub(crate) fn language_restart_ready(&self) -> Option<localization::Language> {
        // The new process reads its saved preference. Keep the old display
        // language only for a relaunch-failure prompt in this retiring process.
        self.updates
            .restart_ready
            .then_some(self.language.settings.display)
    }

    fn begin_exit(&mut self, startup: bool, purpose: ClosePurpose) {
        if !startup
            && self.windows.values().any(|app| {
                app.reference_save.is_some()
                    || app.reference.pending()
                    || app
                        .parked_references
                        .values()
                        .any(reference::Board::pending)
            })
        {
            if purpose == ClosePurpose::Update {
                self.updates.notice = None;
            }
            self.update_status_text(Text::ReferenceTemporary);
            return;
        }
        if self.updates.attempt.is_some() || self.updates.cancelling.is_some() {
            return;
        }
        if !startup
            && (self.file_operation.is_some()
                || self.source_save.is_some()
                || !self.pending_launches.is_empty()
                || self.windows.values().any(|app| !app.update_can_prompt()))
        {
            self.update_status_text(if purpose == ClosePurpose::LanguageRestart {
                Text::LanguageRestartBusy
            } else {
                Text::UpdateBusy
            });
            return;
        }
        let snapshot = if !startup
            && purpose == ClosePurpose::Update
            && (self.updates.service.is_some() || self.updates.preview)
        {
            let Ok(snapshot) = session::Snapshot::capture(self) else {
                self.updates.notice = None;
                self.update_status_text(Text::UpdateStartFailed);
                return;
            };
            Some(snapshot)
        } else {
            None
        };
        self.updates.next_token = self
            .updates
            .next_token
            .checked_add(1)
            .expect("update identity exhausted");
        let token = self.updates.next_token;
        self.updates.attempt = Some(Attempt {
            hidden: if snapshot.is_some() {
                visibility::HiddenWindows::hide(self)
            } else {
                Default::default()
            },
            token,
            step: if snapshot.is_some() {
                Step::SavingSession
            } else {
                Step::Guards
            },
            purpose,
        });
        if purpose == ClosePurpose::Update {
            self.updates.notice = None;
        }
        for app in self.windows.values_mut() {
            app.update_notice = None;
            app.update_close = Some(Close {
                token,
                purpose,
                approved: snapshot.is_some().then(|| app.edits.clone()),
                committing: false,
            });
            if snapshot.is_none() {
                app.request_guarded(GuardedAction::CoordinatedExit(token));
            }
            app.request_redraw();
        }
        if let Some(snapshot) = snapshot {
            let Some(proxy) = self.proxy.clone() else {
                self.cancel_update(Text::UpdateStartFailed);
                return;
            };
            if std::thread::Builder::new()
                .name("update-session".into())
                .spawn(move || {
                    let result = session::token().and_then(|key| snapshot.store(key));
                    let _ = proxy.send_event(Event::SessionPrepared(token, result));
                })
                .is_err()
            {
                self.cancel_update(Text::UpdateStartFailed);
            }
        }
        self.advance_update();
    }

    pub(super) fn session_prepared(
        &mut self,
        token: u64,
        result: std::io::Result<session::Bundle>,
    ) {
        let Some(attempt) = self
            .updates
            .attempt
            .as_mut()
            .filter(|a| a.token == token && a.step == Step::SavingSession)
        else {
            return;
        };
        if let Ok(bundle) = result {
            self.updates.session = Some(bundle);
            attempt.step = Step::Guards;
        } else {
            self.cancel_update(Text::UpdateStartFailed);
        }
        if self.updates.attempt.is_some() && !self.update_approvals_current(token) {
            self.cancel_update(Text::UpdateCancelledChanged);
        }
        self.advance_update();
    }

    fn update_approvals_current(&self, token: u64) -> bool {
        !self.windows.is_empty()
            && self.file_operation.is_none()
            && self.source_save.is_none()
            && self.pending_launches.is_empty()
            && self.windows.values().all(|app| {
                !app.exit_requested
                    && app.active_export.is_none()
                    && app.pending_dialog.is_none()
                    && app.native_prompt.is_none()
                    && !app.about_open
                    && app.guide.is_none()
                    && app.pending_guard.is_none()
                    && app.pending_window_launches.is_empty()
                    && app.pending_selection_windows.is_empty()
                    && app.update_close.as_ref().is_some_and(|close| {
                        close.token == token && close.approved.as_ref() == Some(&app.edits)
                    })
            })
    }

    pub(super) fn cancel_update(&mut self, reason: Text) {
        let Some(attempt) = self.updates.attempt.take() else {
            return;
        };
        if matches!(attempt.step, Step::Committing | Step::Exiting) {
            self.updates.attempt = Some(attempt);
            return;
        }
        if attempt.purpose == ClosePurpose::Update {
            if let Some(service) = &mut self.updates.service {
                if attempt.step != Step::SavingSession {
                    service.cancel_install(attempt.token);
                    self.updates.cancelling = Some(attempt.token);
                }
            } else if !self.updates.preview {
                self.updates.cancelling = Some(attempt.token);
            }
            self.updates.session = None;
        }
        self.updates.startup = false;
        for app in self.windows.values_mut() {
            if app
                .update_close
                .as_ref()
                .is_some_and(|close| close.token == attempt.token)
            {
                app.update_close = None;
                app.discarded_references.clear();
                if matches!(app.pending_guard, Some(GuardedAction::CoordinatedExit(_))) {
                    app.pending_guard = None;
                }
                // A user-approved save may finish; CoordinatedExit carries the old
                // token and cannot close or approve a later update attempt.
            }
        }
        attempt.hidden.restore(self);
        self.update_status_text(if attempt.purpose == ClosePurpose::LanguageRestart {
            Text::LanguageRestartCancelled
        } else {
            reason
        });
    }

    fn finish_update_check(&mut self) {
        for app in self.windows.values_mut() {
            app.update_panel = None;
            app.request_redraw();
        }
        self.updates.enabled = true;
        self.updates.focus_check = false;
        self.updates.manual_pending = false;
        self.updates.checking = false;
        self.updates.manual = false;
        self.updates.next_check = Some(Instant::now() + CHECK_INTERVAL);
        self.updates.downloading = false;
    }

    pub(super) fn update_event(&mut self, event: UpdateEvent) {
        match event {
            UpdateEvent::Downloading { version, percent } => {
                self.show_update_panel(crate::updates::Panel::Downloading(version, percent));
            }
            UpdateEvent::Disabled => {
                self.updates.startup = false;
                self.updates.enabled = false;
                self.updates.checking = false;
                self.updates.manual = false;
                self.updates.next_check = None;
                if std::mem::take(&mut self.updates.manual_pending) {
                    self.update_status_text(Text::UpdateInstalledOnly);
                }
            }
            UpdateEvent::Unavailable(message) => {
                self.updates.startup = false;
                self.updates.enabled = false;
                self.updates.checking = false;
                self.updates.manual = false;
                self.updates.next_check = None;
                self.updates.manual_pending = false;
                let message = towavue_core::localization::formatted::update_unavailable(
                    self.language.settings.display,
                    &message.message(self.language.settings.display),
                );
                self.updates.unavailable = Some(message.clone());
                self.update_status(message);
            }
            UpdateEvent::StartupComplete => {
                self.updates.startup = false;
                self.updates.enabled = true;
                let manual = std::mem::take(&mut self.updates.manual_pending);
                self.check_updates(manual);
            }
            UpdateEvent::InstallationInProgress => {
                self.updates.startup = false;
                self.updates.enabled = false;
                // A helper is holding this installation. Do not open another
                // executable instance while it waits to replace the old files.
                for app in self.windows.values_mut() {
                    app.exit_requested = true;
                }
            }
            UpdateEvent::Available(version) => {
                self.finish_update_check();
                self.updates.startup = false;
                self.updates.notice = Some(Notice::Available(version));
            }
            UpdateEvent::Ready { phase, startup, .. } => {
                self.finish_update_check();
                if startup && self.updates.startup && phase == UpdatePhase::NextLaunch {
                    self.begin_update(true);
                } else {
                    self.updates.startup = false;
                    self.updates.notice = Some(Notice::Ready {
                        failed: phase == UpdatePhase::Failed,
                    });
                }
            }
            UpdateEvent::Current => {
                self.updates.checking = false;
                self.updates.focus_check = false;
                if std::mem::take(&mut self.updates.manual_pending) {
                    self.check_updates(true);
                } else if self.updates.manual {
                    self.update_status_text(Text::UpdateCurrent);
                    self.updates.manual = false;
                }
            }
            UpdateEvent::Deferred => {
                self.updates.deferring = false;
                self.updates.notice = None;
                self.update_status_text(Text::UpdateDeferred);
            }
            UpdateEvent::HandoffReady(token) => {
                if self.updates.attempt.as_ref().is_some_and(|a| {
                    a.purpose == ClosePurpose::Update
                        && a.token == token
                        && a.step == Step::Preparing
                }) && self.update_approvals_current(token)
                {
                    self.updates.attempt.as_mut().expect("current attempt").step = Step::Committing;
                    for app in self.windows.values_mut() {
                        if let Some(close) = &mut app.update_close {
                            close.committing = true;
                        }
                        app.request_redraw();
                    }
                    if let Some(service) = &self.updates.service {
                        service.commit(token);
                    } else if self.updates.preview {
                        self.update_event(UpdateEvent::Committed(token));
                    }
                } else {
                    if self
                        .updates
                        .attempt
                        .as_ref()
                        .is_some_and(|a| a.purpose == ClosePurpose::Update && a.token == token)
                    {
                        self.cancel_update(Text::UpdateCancelledChanged);
                    }
                    if let Some(service) = &mut self.updates.service {
                        service.cancel_install(token);
                    }
                }
            }
            UpdateEvent::Committed(token) => {
                if let Some(attempt) = &mut self.updates.attempt
                    && attempt.purpose == ClosePurpose::Update
                    && attempt.token == token
                    && attempt.step == Step::Committing
                {
                    attempt.step = Step::Exiting;
                    if let (Some(store), Some(placement)) =
                        (&mut self.window_placement, attempt.hidden.placement)
                    {
                        store.remember(placement);
                    }
                    if let Some(session) = &mut self.updates.session {
                        session.keep = true;
                        self.updates.restart_ready = self.updates.preview;
                    }
                    self.updates.startup = false;
                    for app in self.windows.values_mut() {
                        app.exit_requested = true;
                    }
                }
            }
            UpdateEvent::Cancelled(token) => {
                if self.updates.cancelling == Some(token) {
                    self.updates.cancelling = None;
                }
            }
            UpdateEvent::Error {
                message,
                startup,
                operation,
            } => {
                if let Some(token) = operation {
                    if self.updates.cancelling == Some(token) {
                        self.updates.cancelling = None;
                    }
                    if self
                        .updates
                        .attempt
                        .as_ref()
                        .is_some_and(|a| a.purpose == ClosePurpose::Update && a.token == token)
                    {
                        // Commit failed before helper detachment; the worker has
                        // already dropped it. Restore the application as a unit.
                        self.updates.attempt.as_mut().expect("current attempt").step =
                            Step::Preparing;
                        self.cancel_update(Text::UpdateStartFailed);
                    }
                } else {
                    self.updates.checking = false;
                    self.updates.downloading = false;
                    self.updates.deferring = false;
                }
                if startup {
                    self.updates.startup = false;
                    self.updates.enabled = true;
                    self.updates.next_check = Some(Instant::now() + CHECK_INTERVAL);
                }
                self.updates.manual = false;
                let quiet = std::mem::take(&mut self.updates.focus_check);
                for app in self.windows.values_mut() {
                    if matches!(
                        app.update_panel,
                        Some(crate::updates::Panel::Downloading(..))
                    ) {
                        app.update_panel = None;
                        app.request_redraw();
                    }
                }
                if operation.is_none() && std::mem::take(&mut self.updates.manual_pending) {
                    self.check_updates(true);
                } else if !quiet || operation.is_some() {
                    self.update_status(towavue_core::localization::formatted::update_unavailable(
                        self.language.settings.display,
                        &message.message(self.language.settings.display),
                    ));
                }
            }
        }
        self.advance_update();
    }

    pub(super) fn advance_update(&mut self) {
        if let Some(attempt) = &self.updates.attempt {
            let token = attempt.token;
            let step = attempt.step;
            if matches!(step, Step::Committing | Step::Exiting) {
                return;
            }
            let invalid = self.windows.is_empty()
                || self.windows.values().any(|app| {
                    app.exit_requested
                        || app
                            .active_export
                            .as_ref()
                            .is_some_and(|export| export.cancelling)
                        || app.update_close.as_ref().is_none_or(|close| {
                            close.token != token
                                || close
                                    .approved
                                    .as_ref()
                                    .is_some_and(|edits| edits != &app.edits)
                                || close.approved.is_none()
                                    && app.pending_guard.is_none()
                                    && app.pending_dialog.is_none()
                                    && app.native_prompt.is_none()
                                    && !app.about_open
                                    && app.guide.is_none()
                                    && app.active_export.is_none()
                        })
                });
            if invalid {
                self.cancel_update(Text::UpdateCancelledSave);
            } else if step == Step::Guards && self.update_approvals_current(token) {
                if attempt.purpose == ClosePurpose::LanguageRestart {
                    self.updates.attempt.as_mut().expect("current attempt").step = Step::Exiting;
                    self.updates.restart_ready = true;
                    for app in self.windows.values_mut() {
                        app.update_close.as_mut().expect("approved exit").committing = true;
                        app.exit_requested = true;
                    }
                    return;
                }
                self.updates.attempt.as_mut().expect("current attempt").step = Step::Preparing;
                if let Some(service) = &mut self.updates.service {
                    service.prepare(
                        token,
                        self.updates.session.as_ref().map(|s| s.token.clone()),
                    );
                } else if self.updates.preview {
                    self.update_event(UpdateEvent::HandoffReady(token));
                }
            }
            return;
        }
        if self.updates.startup || self.updates.cancelling.is_some() || self.updates.deferring {
            return;
        }
        if let Some(notice) = self.updates.notice {
            #[cfg(not(test))]
            let headless_prompt = false;
            #[cfg(test)]
            let headless_prompt = self.updates.headless_prompt;
            let shown = self
                .windows
                .values()
                .any(|app| app.update_notice.is_some() && !app.exit_requested);
            if !shown
                && self.file_operation.is_none()
                && self.source_save.is_none()
                && let Some((_, app)) = self
                    .windows
                    .iter_mut()
                    .filter(|(_, app)| {
                        (app.window.is_some() || headless_prompt) && app.update_can_prompt()
                    })
                    .min_by_key(|(key, _)| (Some(**key) != self.last_active_window, **key))
            {
                app.update_notice = Some(notice);
                app.request_redraw();
            }
            return;
        }
        if self
            .updates
            .next_check
            .is_some_and(|next| Instant::now() >= next)
        {
            self.check_updates(false);
        }
    }

    pub(super) fn update_wait(&mut self) -> ControlFlow {
        if self.windows.is_empty() {
            if !self.updates.shutdown_requested
                && let Some(service) = &mut self.updates.service
            {
                service.shutdown();
                self.updates.shutdown_requested = true;
                self.updates.enabled = false;
                self.updates.checking = false;
                self.updates.next_check = None;
            }
            return exit_wait(self.update_worker_pending());
        }
        // Launch forwarding can reopen the host during final Shell/worker
        // retirement. Wait for the old worker, then resume checking without
        // treating this as a fresh primary launch or consuming NextLaunch.
        if self.updates.shutdown_requested {
            if self.update_worker_pending() {
                return ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(10));
            }
            self.updates.shutdown_requested = false;
            if let Err(error) = self.start_update_worker(None, false) {
                self.update_status(towavue_core::localization::formatted::update_unavailable(
                    self.language.settings.display,
                    &localization::window_start_error(
                        error.as_ref(),
                        self.language.settings.display,
                    ),
                ));
            }
        }
        if !self.updates.enabled
            || self.updates.notice.is_some()
            || self.updates.checking
            || self.updates.attempt.is_some()
            || self.updates.cancelling.is_some()
            || self.updates.deferring
        {
            ControlFlow::Wait
        } else {
            self.updates
                .next_check
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
        }
    }

    pub(super) fn clear_stale_update_guards(&mut self) {
        for app in self.windows.values_mut() {
            if matches!(app.pending_guard, Some(GuardedAction::CoordinatedExit(token)) if app.update_close.as_ref().is_none_or(|close| close.token != token))
            {
                app.pending_guard = None;
                app.request_redraw();
            }
        }
    }

    pub(super) fn update_worker_pending(&self) -> bool {
        self.updates
            .service
            .as_ref()
            .is_some_and(|service| !service.is_finished())
    }

    pub(super) fn update_committing(&self) -> bool {
        self.updates
            .attempt
            .as_ref()
            .is_some_and(|a| matches!(a.step, Step::Committing | Step::Exiting))
    }
}

#[cfg(test)]
mod tests;
