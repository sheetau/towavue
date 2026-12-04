use crate::*;
use towavue_runtime_windows::{
    FileOperationSource, MediaInput, PreparedSaveAs, SaveAsEvent, SaveAsJob, SaveAsRequest,
    SaveAsTarget, SavedAsSource,
};

pub(super) struct Pending {
    pub serial: u64,
    pub input: MediaInput,
    pub loaded_version: Option<FileOperationSource>,
    pub selected: SaveAsTarget,
    pub prepared: Option<PreparedSaveAs>,
}

pub(super) struct Picker {
    serial: u64,
    suggested: String,
    request: towavue_runtime_windows::ExportDialogRequest,
    stage: PickerStage,
}

enum PickerStage {
    Preparing,
    Editing,
    Checking,
    Replace(SaveAsTarget),
}

impl Picker {
    pub(super) fn pending(&self) -> Option<u64> {
        matches!(self.stage, PickerStage::Preparing | PickerStage::Checking).then_some(self.serial)
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn begin_save_picker(
        &mut self,
        suggested: String,
        request: towavue_runtime_windows::ExportDialogRequest,
    ) -> Result<(), DialogError> {
        self.source_save.serial = self.source_save.serial.wrapping_add(1);
        let serial = self.source_save.serial;
        let notify = Arc::clone(&self.notify);
        towavue_runtime_windows::prepare_save_picker(request.clone(), move |result| {
            notify(AppEvent::SavePickerReady(serial, result))
        })?;
        self.save_picker = Some(Picker {
            serial,
            suggested,
            request,
            stage: PickerStage::Preparing,
        });
        Ok(())
    }

    pub(super) fn save_picker_ready(
        &mut self,
        serial: u64,
        result: Result<towavue_runtime_windows::SavePickerFormats, DialogError>,
    ) {
        let untitled = self.current_document_untitled();
        let Some(picker) = self.save_picker.as_mut().filter(|picker| {
            picker.serial == serial && matches!(picker.stage, PickerStage::Preparing)
        }) else {
            return;
        };
        match result {
            Ok(formats) => {
                let folder = if untitled {
                    PathBuf::new()
                } else {
                    std::path::absolute(picker.request.input.logical_path())
                        .ok()
                        .and_then(|p| p.parent().map(Path::to_owned))
                        .unwrap_or_default()
                };
                self.palette.open_save(&picker.suggested, &folder, formats);
                self.palette_open = true;
                picker.stage = PickerStage::Editing;
                self.request_redraw();
            }
            Err(error) => self.close_save_picker(Err(error)),
        }
    }

    pub(super) fn draw_save_picker(
        &mut self,
        context: &egui::Context,
        top: f32,
        actions: &mut Vec<UiAction>,
    ) {
        let Some(picker) = &self.save_picker else {
            return;
        };
        match &picker.stage {
            PickerStage::Editing => self.draw_command_palette(context, top, actions),
            PickerStage::Preparing | PickerStage::Checking => {
                if context
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    self.close_save_picker(Ok(None));
                }
            }
            PickerStage::Replace(target) => {
                use localization::Text;
                let language = self.language();
                let yes = Text::SavePickerReplaceAction.in_language(language);
                let cancel = Text::Cancel.in_language(language);
                let mut replace = false;
                let mut back = false;
                let modal = chrome::modal(context, "save-picker-replace".into(), false).show(
                    context,
                    |ui| {
                        chrome::modal_body(
                            ui,
                            Text::SavePickerReplace.in_language(language),
                            &[yes, cancel],
                            |ui| {
                                ui.label(target.path().display().to_string());
                            },
                        );
                        let buttons = chrome::modal_actions(ui, &[(yes, true), (cancel, true)]);
                        replace = buttons[0].clicked();
                        back = buttons[1].clicked();
                    },
                );
                if replace {
                    let target = target.clone();
                    self.close_save_picker(Ok(Some(target)));
                } else if back || modal.should_close() {
                    self.save_picker.as_mut().expect("open picker").stage = PickerStage::Editing;
                    context.request_repaint();
                }
            }
        }
    }

    pub(super) fn submit_save_picker(&mut self, folder: PathBuf) {
        let language = self.language();
        let (Some(picker), Some(form)) = (&mut self.save_picker, &self.palette.save) else {
            return;
        };
        if !matches!(picker.stage, PickerStage::Editing) {
            return;
        }
        let serial = picker.serial;
        let notify = Arc::clone(&self.notify);
        match towavue_runtime_windows::check_save_picker_target(
            language,
            folder,
            form.name.clone(),
            form.extension.clone(),
            move |result| notify(AppEvent::SavePickerChecked(serial, result)),
        ) {
            Ok(()) => picker.stage = PickerStage::Checking,
            Err(error) => self.set_status(error.message(language)),
        }
        self.request_redraw();
    }

    pub(super) fn save_picker_checked(
        &mut self,
        serial: u64,
        result: Result<SaveAsTarget, DialogError>,
    ) {
        let Some(picker) = self.save_picker.as_mut().filter(|picker| {
            picker.serial == serial && matches!(picker.stage, PickerStage::Checking)
        }) else {
            return;
        };
        match result {
            Ok(target @ SaveAsTarget::Existing(_)) => picker.stage = PickerStage::Replace(target),
            Ok(target) => self.close_save_picker(Ok(Some(target))),
            Err(error) => {
                picker.stage = PickerStage::Editing;
                self.set_status(error.message(self.language()));
            }
        }
        self.request_redraw();
    }

    pub(super) fn close_save_picker(&mut self, result: Result<Option<SaveAsTarget>, DialogError>) {
        self.save_picker = None;
        self.palette.save = None;
        self.cancel_command_overlay();
        self.finish_save_as_dialog(result);
    }

    pub(super) fn native_save_picker(
        &self,
        window: Arc<winit::window::Window>,
        suggested: String,
        request: towavue_runtime_windows::ExportDialogRequest,
    ) -> Result<(), DialogError> {
        let notify = Arc::clone(&self.notify);
        let (suggested, location) = self.palette.native_save_hint().unwrap_or((suggested, None));
        let location = location.or_else(|| {
            (!self.current_document_untitled()).then(|| request.input.logical_path().to_owned())
        });
        towavue_runtime_windows::pick_save_as(
            self.language(),
            window,
            suggested,
            location,
            request,
            move |result| notify(AppEvent::SaveAsDialogFinished(result)),
        )
    }

    pub(super) fn browse_save_picker(&mut self) {
        let (Some(window), Some(picker)) = (self.window.clone(), self.save_picker.as_ref()) else {
            return;
        };
        match self.native_save_picker(window, picker.suggested.clone(), picker.request.clone()) {
            Ok(()) => {
                self.save_picker = None;
                self.palette.save = None;
                self.cancel_command_overlay();
            }
            Err(error) => self.set_status(error.message(self.language())),
        }
    }

    pub(super) fn start_save_as(
        &mut self,
        id: TabId,
        source: PathBuf,
        kind: MediaKind,
        selected: SaveAsTarget,
        continuation: Option<GuardedAction>,
    ) -> bool {
        if self.active_export.is_some() || !self.document_source_available(Some(id)) {
            return false;
        }
        if !self.tabs.tabs().iter().any(|tab| {
            tab.id == id
                && self
                    .document_input(id)
                    .is_some_and(|input| input.logical_path() == source)
        }) {
            return false;
        }
        if selected.path() == source {
            // This is still the same document. Source Save uses its loaded
            // version rather than authorizing external replacement via a picker.
            return self.tabs.active().is_some_and(|tab| tab.id == id)
                && self.save_source(continuation);
        }
        let request = ExportRequest {
            source: source.clone(),
            target: selected.path().to_owned(),
            kind,
            operations: self
                .edits
                .get(&id)
                .map_or_else(Vec::new, |history| history.operations().to_vec()),
            hardware_encode: self.prefer_hardware_encode,
            video_track: self.video_selection(),
        };
        let options = ExportOptions {
            audio_tracks: self.audio_retention_for(id, &source),
            output: ExportOutput::Media,
            video_quality: self.effective_video_export_quality(kind, ExportOutput::Media),
            audio: self
                .audio_export_settings
                .get(&id)
                .copied()
                .unwrap_or_default(),
            metadata: self
                .metadata_export_settings
                .get(&id)
                .cloned()
                .unwrap_or_default(),
        };
        let input = self.media_input_for(Some(id), &source);
        let loaded_version = self
            .source_versions
            .get(&id)
            .and_then(Option::as_ref)
            .cloned();
        self.source_save.serial = self.source_save.serial.wrapping_add(1);
        let serial = self.source_save.serial;
        let notify = Arc::clone(&self.notify);
        let job = SaveAsJob::start(
            SaveAsRequest {
                input: input.clone(),
                source_version: loaded_version.clone(),
                target: selected.clone(),
                export: request.clone(),
                options: options.clone(),
            },
            move |event| notify(AppEvent::SaveAs(serial, event)),
        );
        match job {
            Ok(job) => {
                self.source_save.save_as = Some(Pending {
                    serial,
                    input,
                    loaded_version,
                    selected,
                    prepared: None,
                });
                self.active_export = Some(ActiveExport {
                    job: source_save::Task::SaveAs(job),
                    tab: id,
                    progress: export_progress::ExportProgress::new(
                        &request,
                        &options,
                        self.media_duration,
                    ),
                    analyzing_audio: options.audio.normalization.is_enabled(),
                    request,
                    options,
                    encoded: Duration::ZERO,
                    cancelling: false,
                    continuation,
                });
                self.refresh_title();
                self.request_redraw();
                true
            }
            Err(error) => {
                self.export_error = Some(error.to_string());
                self.pending_guard = continuation;
                self.request_redraw();
                false
            }
        }
    }

    pub(super) fn save_as_is_current(&self) -> bool {
        let (Some(pending), Some(export)) = (&self.source_save.save_as, &self.active_export) else {
            return false;
        };
        self.tabs.tabs().iter().any(|tab| {
            tab.id == export.tab
                && self
                    .document_input(tab.id)
                    .is_some_and(|input| input.logical_path() == export.request.source)
        }) && export.request.target == pending.selected.path()
            && self.media_input_for(Some(export.tab), &export.request.source) == pending.input
            && self
                .source_versions
                .get(&export.tab)
                .and_then(Option::as_ref)
                == pending.loaded_version.as_ref()
    }

    pub(super) fn handle_save_as(&mut self, serial: u64, event: SaveAsEvent) {
        let language = self.language();
        if self
            .source_save
            .save_as
            .as_ref()
            .is_none_or(|pending| pending.serial != serial)
        {
            return;
        }
        match event {
            SaveAsEvent::Progress(time) => self.handle_export_event(ExportEvent::Progress(time)),
            SaveAsEvent::AnalyzingAudio(time) => {
                self.handle_export_event(ExportEvent::AnalyzingAudio(time))
            }
            SaveAsEvent::Prepared(result) => match result {
                Ok(prepared)
                    if self.save_as_is_current()
                        && self
                            .active_export
                            .as_ref()
                            .is_some_and(|export| !export.cancelling) =>
                {
                    self.source_save
                        .save_as
                        .as_mut()
                        .expect("Save as owner")
                        .prepared = Some(prepared);
                }
                Ok(_) => {
                    self.finish_source_save(Err(localization::Text::SaveAsCancelledBeforePublish
                        .in_language(language)
                        .into()))
                }
                Err(error) => self.finish_source_save(Err(error.message(language))),
            },
        }
        self.request_redraw();
    }

    pub(super) fn install_save_as_peers(&mut self, target: &Path, saved: &SavedAsSource) {
        let ids: Vec<_> = self
            .tabs
            .tabs()
            .iter()
            .filter(|tab| tab.target.current_path() == Some(target))
            .map(|tab| tab.id)
            .collect();
        for id in ids {
            if let Some(queue) = self.audio_queues.get_mut(&id) {
                queue.refresh_after_save();
            }
            if !self.source_versions.contains_key(&id) {
                self.retained_playback.remove(&id);
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) =
                self.source_backings.entry(id)
            {
                if let Some(replaced) = saved.replaced_source() {
                    entry.insert(replaced.retained_source());
                } else {
                    // The host rejects loaded unbacked owners of a missing
                    // target. Never invent an original from the newly saved file.
                    continue;
                }
            }
            self.source_versions
                .insert(id, Some(saved.current_source().clone()));
            self.restore_recreated_selection(id);
            if let Some(queue) = self.audio_queues.get_mut(&id) {
                queue.clear_deleted_source();
            }
            self.edits.entry(id).or_default().invalidate_saved_source();
            if self.displayed_tab == Some(id) {
                self.resume_owner = None;
                self.resume_open = None;
            }
            if let Some(retained) = self.retained_playback.get_mut(&id) {
                retained.resume = None;
            }
        }
        self.refresh_folder_snapshot_from_disk();
        self.status_file_details.invalidate();
        self.refresh_title();
    }

    pub(super) fn adopt_save_as(&mut self, saved: &SavedAsSource) {
        let export = self.active_export.as_ref().expect("Save as owner");
        let id = export.tab;
        let request = export.request.clone();
        let options = export.options.clone();
        let source = &request.source;
        let target = saved.current_source().path();
        let tab = self.tabs.get_mut(id).expect("retained Save as tab");
        tab.target.set_current_path(target.to_owned(), request.kind);
        if let Some(choice) = self.video_choices.get_mut(&id) {
            choice.relocate(source, target);
        }
        if let Some(choice) = self.audio_preview_choices.get_mut(&id) {
            choice.relocate(source, target);
        }
        if let Some(choice) = self.subtitles.choices.get_mut(&id) {
            choice.relocate(source, target);
        }
        if let Some(choice) = self.audio_export_tracks.get_mut(&id) {
            choice.relocate(source, target);
        }
        self.source_backings.insert(id, saved.retained_source());
        self.source_versions
            .insert(id, Some(saved.current_source().clone()));
        self.deleted_sources.remove(&id);
        self.export_paths.remove(&id);
        let same_options = self.effective_video_export_quality(request.kind, options.output)
            == options.video_quality
            && self.audio_retention_for(id, target) == options.audio_tracks
            && self
                .audio_export_settings
                .get(&id)
                .copied()
                .unwrap_or_default()
                == options.audio
            && self
                .metadata_export_settings
                .get(&id)
                .cloned()
                .unwrap_or_default()
                == options.metadata;
        let history = self.edits.entry(id).or_default();
        if same_options {
            history.mark_exported(&request.operations);
        } else {
            history.invalidate_saved_source();
        }
        self.media_sequence = self
            .media_sequence
            .max(self.media_generation)
            .wrapping_add(1);
        let instance = self.media_sequence;
        self.viewed_media.begin(id, target);
        if let Some(retained) = self.retained_images.get_mut(&id) {
            self.duration_workers.remove(&retained.instance);
            retained.instance = instance;
            retained.path = Some(target.to_owned());
            retained.filmstrip_view.relocate(source, target);
            retained.folder_snapshot = None;
            retained.previews.clear();
            if let Some(focus) = &mut retained.reading_focus
                && focus.path == *source
            {
                focus.path = target.to_owned();
            }
        }
        if let Some(retained) = self.retained_playback.get_mut(&id) {
            self.duration_workers.remove(&retained.instance);
            retained.instance = instance;
            retained.path = target.to_owned();
            retained.filmstrip_view.relocate(source, target);
            retained.folder_snapshot = None;
            retained.resume = None;
        }
        if let Some(queue) = self.audio_queues.get_mut(&id) {
            queue.relocate(source, target);
            queue.clear_deleted_source();
            queue.refresh_after_save();
        }
        if self.displayed_tab == Some(id) {
            self.duration_workers.remove(&self.media_generation);
            self.media_generation = instance;
            self.path = Some(target.to_owned());
            self.resume_owner = None;
            self.resume_open = None;
            self.image_previews.clear();
            if let Some(focus) = &mut self.reading_focus
                && focus.path == *source
            {
                focus.path = target.to_owned();
            }
            self.filmstrip.preserve_after_file_operation(
                self.ui_context.as_ref(),
                source,
                Some(target),
            );
            self.folder_snapshot = None;
            self.refresh_folder_snapshot_from_disk();
            self.refresh_status_file_details();
        }
        self.tab_preview.clear();
        self.refresh_title();
        self.request_redraw();
    }
}
