use super::*;
use crate::file_operations::{Completed, Failure};
use towavue_runtime_windows::{
    FileOperationAction, FileOperationOutcome, FileOperationSource, VideoResumeSource,
};

pub(super) struct Transaction {
    owner: WindowKey,
    place: Option<crate::file_operations::DragPlace>,
    serial: u64,
    source: PathBuf,
    action: Option<(FileOperationSource, FileOperationAction)>,
    suppress_confirmation: bool,
    expected: FileOperationSource,
    waiting_since: Option<Instant>,
    retain_copy: bool,
}

impl WindowHost {
    pub(super) fn start_pending_file_operation(&mut self) {
        let display_language = self.language.settings.display;
        if self.file_operation.is_some() || self.source_save.is_some() {
            return;
        }
        let Some(owner) = self
            .windows
            .iter()
            .find_map(|(key, app)| app.file_operations.ready.is_some().then_some(*key))
        else {
            return;
        };
        let current = self.windows[&owner].file_relocation_is_current();
        let blocked = self.windows.iter().any(|(key, app)| {
            app.active_export.is_some()
                || (*key != owner && app.modal_input_blocked())
                || app.image_loading
                || app.image_edit_pending
                || app.state == PlaybackState::Loading
        });
        if current
            && blocked
            && self.windows[&owner].file_operations.continuation
            && self.windows.iter().all(|(key, app)| {
                app.active_export.is_none() && (*key == owner || !app.modal_input_blocked())
            })
        {
            // A preceding move can restart readers. Wait for their normal
            // completion event instead of losing the rest of the selection.
            return;
        }
        if !current || blocked {
            let app = self.windows.get_mut(&owner).expect("request owner");
            app.file_operations.clear_request();
            app.set_status(
                localization::Text::FileChangeBusy
                    .in_language(display_language)
                    .into(),
            );
            return;
        }
        let app = self.windows.get_mut(&owner).expect("request owner");
        let serial = app
            .file_operations
            .pending
            .as_ref()
            .expect("request")
            .serial;
        let (source, action) = app.file_operations.ready.take().expect("ready request");
        if !app.file_operations.continuation
            && !app.file_operations.remaining.is_empty()
            && matches!(
                action,
                FileOperationAction::MoveToFolder(_) | FileOperationAction::CopyToFolder(_)
            )
        {
            let files = std::iter::once(&source)
                .chain(&app.file_operations.remaining)
                .cloned()
                .collect();
            app.file_operations.batch =
                Some(towavue_runtime_windows::FileOperationBatch::new(files));
        }
        app.file_operations.batch_action =
            (!app.file_operations.remaining.is_empty()).then(|| action.clone());
        let deleting = matches!(action, FileOperationAction::Recycle);
        let path = source.path().to_owned();
        let dirty = self.windows.values().any(|app| {
            app.reference_at(&path).is_some_and(|id| app.tab_dirty(id))
                || app.tabs.tabs().iter().any(|tab| {
                    tab.target.current_path() == Some(path.as_ref())
                        && app.edits.get(&tab.id).is_some_and(EditHistory::is_dirty)
                })
        });
        let place = self
            .windows
            .get_mut(&owner)
            .and_then(|app| app.file_operations.pending.as_mut())
            .and_then(|request| request.place.take());
        self.file_operation = Some(Transaction {
            place,
            owner,
            serial,
            source: path.clone(),
            expected: source.clone(),
            waiting_since: None,
            retain_copy: false,
            action: Some((source, action)),
            suppress_confirmation: false,
        });
        // Lock every hosted owner while the prompt is open: its dirty summary and
        // source identity must remain valid until the accepted mutation starts.
        for app in self.windows.values_mut() {
            app.file_operations.locked = true;
            app.cancel_hold_speed();
            app.cancel_view_drag();
            app.cancel_frame_steps();
            app.cancel_shortcut_prefix();
            app.request_redraw();
        }
        if deleting && (!self.delete_confirmation_suppressed || dirty) {
            let app = &self.windows[&owner];
            let Some(window) = app.window.clone() else {
                self.cancel_file_operation(
                    crate::localization::Text::DeleteDialogOwnerUnavailable
                        .in_language(app.language())
                        .into(),
                );
                return;
            };
            let notify = Arc::clone(&app.notify);
            let language = app.language();
            if let Err(error) = towavue_runtime_windows::confirm_file_delete(
                language,
                window,
                path,
                dirty,
                move |result| {
                    notify(AppEvent::FileDeleteConfirmed(
                        serial,
                        result.map_err(|error| error.message(language)),
                    ));
                },
            ) {
                self.cancel_file_operation(error.message(language));
            }
        } else {
            self.run_file_operation();
        }
    }

    fn cancel_file_operation(&mut self, message: String) {
        let Some(pending) = self.file_operation.take() else {
            return;
        };
        for app in self.windows.values_mut() {
            if pending.waiting_since.is_some() {
                app.thaw_source_save(&pending.source);
            }
            app.file_operations.locked = false;
            app.finish_folder_load();
            app.finish_audio_folder_loads();
            app.request_redraw();
        }
        if let Some(app) = self.windows.get_mut(&pending.owner) {
            app.file_operations.clear_request();
            app.set_status(message);
        }
    }

    pub(super) fn finish_delete_confirmation(
        &mut self,
        owner: WindowKey,
        serial: u64,
        result: Result<towavue_runtime_windows::DeleteConfirmation, String>,
    ) {
        let display_language = self.language.settings.display;
        let Some(pending) = self.file_operation.as_mut().filter(|pending| {
            pending.owner == owner
                && pending.serial == serial
                && matches!(pending.action, Some((_, FileOperationAction::Recycle)))
        }) else {
            return;
        };
        match result {
            Ok(choice) if choice.confirmed => {
                pending.suppress_confirmation = choice.dont_ask_again;
                self.run_file_operation();
            }
            Ok(_) => self.cancel_file_operation(
                localization::Text::FileDeleteCancelled
                    .in_language(display_language)
                    .into(),
            ),
            Err(error) => self.cancel_file_operation(error),
        }
    }

    fn run_file_operation(&mut self) {
        let display_language = self.language.settings.display;
        let pending = self.file_operation.as_ref().expect("accepted transaction");
        if pending.waiting_since.is_some() || pending.action.is_none() {
            return;
        }
        let deleting = matches!(pending.action, Some((_, FileOperationAction::Recycle)));
        if !deleting {
            self.launch_file_operation();
            return;
        }
        let path = pending.source.clone();
        let mut retain_copy = false;
        for app in self.windows.values() {
            for tab in app
                .tabs
                .tabs()
                .iter()
                .filter(|tab| tab.target.current_path() == Some(path.as_ref()))
            {
                if app.source_backings.contains_key(&tab.id) {
                    continue;
                }
                let version = app.source_versions.get(&tab.id);
                let loaded = (app.displayed_tab == Some(tab.id)
                    && (app.image.is_some() || app.session.is_some()))
                    || app
                        .retained_images
                        .get(&tab.id)
                        .is_some_and(|saved| saved.image.is_some())
                    || app
                        .retained_playback
                        .get(&tab.id)
                        .is_some_and(|saved| saved.session.is_some());
                if version.is_some_and(|version| version.as_ref() != Some(&pending.expected))
                    || (version.is_none() && loaded)
                {
                    self.cancel_file_operation(
                        localization::Text::DeleteSourceVersionChanged
                            .in_language(display_language)
                            .into(),
                    );
                    return;
                }
                retain_copy = true;
            }
        }
        let pending = self.file_operation.as_mut().expect("accepted transaction");
        pending.retain_copy = retain_copy;
        pending.waiting_since = Some(Instant::now());
        for app in self.windows.values_mut() {
            app.quiesce_source_save(&path);
        }
        self.advance_file_operation();
    }

    pub(super) fn advance_file_operation(&mut self) {
        let display_language = self.language.settings.display;
        let Some(pending) = self.file_operation.as_ref() else {
            return;
        };
        let Some(waiting_since) = pending.waiting_since else {
            return;
        };
        if pending.action.is_none() {
            return;
        }
        if !self.windows.values().all(|app| app.source_readers_idle()) {
            if waiting_since.elapsed() >= Duration::from_secs(10) {
                self.cancel_file_operation(
                    localization::Text::DeleteReaderDidNotStop
                        .in_language(display_language)
                        .into(),
                );
            }
            return;
        }
        self.launch_file_operation();
    }

    fn launch_file_operation(&mut self) {
        let pending = self.file_operation.as_mut().expect("accepted transaction");
        let Some((source, action)) = pending.action.take() else {
            return;
        };
        let owner = pending.owner;
        let serial = pending.serial;
        let path = pending.source.clone();
        let frozen = pending.waiting_since.is_some();
        let retain_copy = pending.retain_copy;
        let preference = pending
            .suppress_confirmation
            .then(|| self.delete_preference_path.clone());
        let notify = Arc::clone(&self.windows[&owner].notify);
        if !frozen {
            for app in self.windows.values_mut() {
                app.quiesce_file_relocation(&path);
            }
        }
        let result = if matches!(action, FileOperationAction::Recycle) {
            let complete = move |result: Result<
                towavue_runtime_windows::FileRecycleReport,
                towavue_runtime_windows::FileOperationError,
            >| {
                let result = result
                    .map(|recycle| {
                        let preference_warning = preference.and_then(|path| {
                            path.ok_or_else(|| {
                                std::io::Error::other(
                                    towavue_runtime_windows::RecoveryDetail::from(
                                        localization::Text::AppDataUnavailable,
                                    ),
                                )
                            })
                            .and_then(|path| {
                                crate::file_operations::preferences::save_suppressed(&path)
                            })
                            .err()
                            .map(Arc::new)
                        });
                        Completed {
                            outcome: FileOperationOutcome::Recycled,
                            versions: None,
                            resume: None,
                            recycle: Some(Box::new(recycle)),
                            preference_warning,
                        }
                    })
                    .map_err(Failure::Operation);
                notify(AppEvent::FileOperationFinished(serial, result));
            };
            towavue_runtime_windows::start_recycling(
                source,
                retain_copy,
                self.windows[&owner].media_order,
                complete,
            )
        } else {
            let original = source.clone();
            let complete = move |result: Result<
                FileOperationOutcome,
                towavue_runtime_windows::FileOperationError,
            >| {
                let result = result
                    .map(|outcome| {
                        let resume = match &outcome {
                            FileOperationOutcome::Moved(path) => {
                                VideoResumeSource::capture(path).ok()
                            }
                            _ => None,
                        };
                        let source = match &outcome {
                            FileOperationOutcome::Moved(path) => original.after_move(path).ok(),
                            _ => None,
                        };
                        Completed {
                            versions: Some(Box::new(crate::file_operations::RelocatedVersions {
                                original,
                                current: source,
                            })),
                            outcome,
                            resume,
                            recycle: None,
                            preference_warning: None,
                        }
                    })
                    .map_err(Failure::Operation);
                notify(AppEvent::FileOperationFinished(serial, result));
            };
            let app = &self.windows[&owner];
            if let Some(batch) = &app.file_operations.batch {
                let open = self
                    .windows
                    .values()
                    .flat_map(|app| {
                        app.tabs
                            .tabs()
                            .iter()
                            .filter_map(|tab| tab.target.current_path().map(Path::to_owned))
                    })
                    .collect();
                batch.start(
                    source,
                    action,
                    app.window.clone(),
                    app.language(),
                    open,
                    complete,
                )
            } else {
                towavue_runtime_windows::start_file_operation(source, action, complete)
            }
        };
        if let Err(error) = result {
            self.finish_host_file_operation(owner, serial, Err(Failure::Start(error)));
        }
    }

    pub(super) fn finish_host_file_operation(
        &mut self,
        owner: WindowKey,
        serial: u64,
        result: Result<Completed, Failure>,
    ) {
        let display_language = self.language.settings.display;
        if self.file_operation.as_ref().is_none_or(|pending| {
            pending.owner != owner || pending.serial != serial || pending.action.is_some()
        }) {
            return;
        }
        let pending = self.file_operation.take().expect("matching transaction");
        let gallery = self
            .windows
            .get(&owner)
            .and_then(|app| app.file_operations.pending.as_ref())
            .filter(|request| {
                !matches!(request.origin, crate::file_operations::Origin::Document(_))
            })
            .map(|request| request.kind);
        for app in self.windows.values_mut() {
            if let Ok(completed) = &result
                && let Some(recycle) = &completed.recycle
            {
                app.finish_file_recycling(&pending.expected, recycle);
            }
            if pending.waiting_since.is_some() {
                app.thaw_source_save(&pending.source);
            } else {
                app.finish_file_relocation(&pending.source, result.as_ref().ok());
            }
            if let Some(kind) = gallery
                && let Ok(completed) = &result
            {
                app.finish_gallery_operation(kind, &pending.source, &completed.outcome);
            }
        }
        if let Some(place) = pending.place
            && let Ok(Completed {
                outcome: FileOperationOutcome::Moved(moved),
                ..
            }) = &result
            && let Some(sender) = self.windows.get_mut(&place.sender.unwrap_or(owner))
        {
            sender.return_to_drag_place(place.tab, moved, place.next);
        }
        if let Some(app) = self.windows.get_mut(&owner) {
            if let Some(action) = app.file_operations.batch_action.take()
                && matches!(&result,Ok(completed) if matches!(completed.outcome,
                    FileOperationOutcome::Moved(_) | FileOperationOutcome::Copied(_) | FileOperationOutcome::Recycled | FileOperationOutcome::Skipped))
            {
                app.continue_file_selection(action);
            }
            if matches!(&result, Ok(completed) if completed.outcome==FileOperationOutcome::Skipped)
            {
                app.file_operations.skipped += 1;
            }
            let skipped = app.file_operations.skipped;
            let finished = app.file_operations.ready.is_none();
            if finished {
                app.file_operations.clear_request();
            }
            let report_skips = finished && skipped > 0 && result.is_ok();
            match result {
                Ok(Completed {
                    outcome: FileOperationOutcome::Skipped,
                    ..
                }) => {}
                Ok(Completed {
                    outcome: FileOperationOutcome::Copied(_),
                    ..
                }) => app.set_status(
                    localization::Text::PastedFiles
                        .in_language(display_language)
                        .into(),
                ),
                Ok(Completed {
                    outcome: FileOperationOutcome::Moved(path),
                    ..
                }) => {
                    if gallery.is_none()
                        && let Some(recent) = &app.recent_files
                    {
                        recent.remove(pending.source, towavue_runtime_windows::RecentKind::File);
                        recent.record(path.clone());
                    }
                    app.set_status(towavue_core::localization::formatted::moved_file(
                        display_language,
                        &path.display().to_string(),
                    ));
                }
                Ok(Completed {
                    outcome: FileOperationOutcome::CopiedButSourceRetained(path),
                    ..
                }) => app.set_status(
                    towavue_core::localization::formatted::copied_source_retained(
                        display_language,
                        &path.display().to_string(),
                    ),
                ),
                Ok(Completed {
                    outcome: FileOperationOutcome::Recycled,
                    preference_warning,
                    recycle,
                    ..
                }) => {
                    self.delete_confirmation_suppressed |= pending.suppress_confirmation;
                    if gallery.is_none()
                        && let Some(recent) = &app.recent_files
                    {
                        recent.remove(pending.source, towavue_runtime_windows::RecentKind::File);
                    }
                    let message = if recycle
                        .as_ref()
                        .is_some_and(|report| report.after.is_none())
                    {
                        localization::Text::RecycledFolderRefreshFailed
                            .in_language(display_language)
                    } else {
                        localization::Text::FileRecycled.in_language(display_language)
                    };
                    app.set_status(preference_warning.map_or_else(
                        || message.into(),
                        |error| {
                            towavue_core::localization::formatted::delete_preference_failed(
                                display_language,
                                message,
                                &towavue_runtime_windows::io_error_message(
                                    &error,
                                    display_language,
                                ),
                            )
                        },
                    ));
                }
                Err(error) => app.set_status(error.message(display_language)),
            }
            if report_skips {
                app.set_status(format!(
                    "{} {skipped}",
                    localization::Text::PasteSkipped.in_language(display_language)
                ));
            }
            app.request_redraw();
        }
    }
}

#[cfg(test)]
pub(super) mod tests;

#[cfg(test)]
mod recycle_tests;
