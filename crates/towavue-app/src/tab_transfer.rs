use super::*;

#[cfg(test)]
#[path = "tab_transfer_tests.rs"]
pub(crate) mod tests;

#[derive(Clone)]
pub(super) struct DetachRequest {
    pub tab: TabId,
    path: Option<PathBuf>,
    instance: Option<u64>,
}

pub(super) enum TabTransfer {
    Gallery(String, Option<MediaKind>, Option<PathBuf>, bool),
    KeyboardSettings(keyboard_settings::KeyboardSettings),
    Reference(Box<reference::Board>, Option<thumbnail_header::View>),
    Media(Box<MediaTabTransfer>),
}

pub(super) struct MediaTabTransfer {
    target: towavue_core::TabTarget,
    media: MediaTransfer,
    edits: Option<EditHistory>,
    source_version: Option<Option<towavue_runtime_windows::FileOperationSource>>,
    saved_source_options: Option<(ExportOptions, Option<towavue_core::VideoTrackId>)>,
    restart_position: Option<(MediaTime, bool)>,
    restart_view: Option<window_host::session::View>,
    source_backing: Option<towavue_runtime_windows::RetainedSource>,
    deleted_source: Option<source_backing::DeletedSource>,
    export_path: Option<PathBuf>,
    audio_options: Option<AudioExportOptions>,
    audio_tracks: Option<audio_export::TrackChoice>,
    metadata_options: Option<MetadataExportOptions>,
    audio_modes: Option<audio_playback::Modes>,
    audio_queue: Option<audio_playback::AudioTab>,
    playback_volume: Option<playback_volume::PlaybackVolume>,
    filmstrip: Option<filmstrip::Settings>,
    timeline_heights: Option<[f32; 2]>,
    preview_rate: Option<f32>,
    audio_preview: Option<audio_preview::Choice>,
    video_choice: Option<video_tracks::Choice>,
    subtitles: Option<subtitles::Choice>,
    focus: Option<egui::Id>,
    browser: Option<thumbnail_header::View>,
    history: Option<path_history::History>,
    timeline: Option<egui::containers::panel::PanelState>,
}

enum MediaTransfer {
    Unopened,
    Playback(Box<playback_tab::RetainedPlaybackTab>),
    Image(Box<RetainedImageTab>),
}

pub(super) struct ImageStage {
    image: Option<ImagePresentation>,
    pages: Vec<Result<ImagePresentation, String>>,
    previews: BTreeMap<PathBuf, ImagePreviewPresentation>,
}

impl ImagePresentation {
    fn rebind(&self, context: &egui::Context, path: Option<&Path>) -> Result<Self, String> {
        let limit = context.input(|input| input.max_texture_side);
        if self
            .decoded
            .frames
            .iter()
            .any(|frame| frame.width as usize > limit || frame.height as usize > limit)
        {
            return Err(ImagePresentationError::TextureLimit(limit)
                .message(localization::language(context)));
        }
        let sampling = self.sampling.get();
        Ok(Self {
            animation_transport: self
                .animation_transport
                .as_ref()
                .map(image_animation::Transport::without_thumbnails),
            decoded: Arc::clone(&self.decoded),
            texture: context.load_texture(
                format!(
                    "image:{}",
                    path.map(display_name)
                        .unwrap_or_else(|| image_paste::DEFAULT_NAME.into())
                ),
                color_image(&self.decoded.frames[self.frame_index]),
                sampling,
            ),
            frame_index: self.frame_index,
            next_frame_at: self.next_frame_at,
            plays_left: self.plays_left,
            sampling: std::rc::Rc::new(std::cell::Cell::new(sampling)),
            held_edit_view: self.held_edit_view,
        })
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn validate_transfer_window(&self) -> Result<(), String> {
        if self.exit_requested || self.modal_input_blocked() {
            return Err(localization::Text::TransferCloseDialog
                .in_language(self.language())
                .into());
        }
        if (self.renderer.is_none() && (self.startup_surface.is_none() || self.startup_failed))
            || self.ui_context.is_none()
            || self.graphics_recovery_request.is_some()
        {
            return Err(localization::Text::TransferWaitGraphics
                .in_language(self.language())
                .into());
        }
        Ok(())
    }

    pub(super) fn tab_detach_request(&self, id: TabId) -> Result<DetachRequest, String> {
        self.validate_transfer_window()?;
        self.capture_tab_transfer(id)
    }

    fn capture_tab_transfer(&self, id: TabId) -> Result<DetachRequest, String> {
        if self.tabs.is_reference(id) {
            let board = self
                .board(id)
                .ok_or(localization::Text::TransferTabClosed.in_language(self.language()))?;
            let revision = board
                .transfer_revision()
                .filter(|_| self.reference_save.is_none())
                .ok_or(localization::Text::TransferWaitReference.in_language(self.language()))?;
            return Ok(DetachRequest {
                tab: id,
                path: board.path.clone(),
                instance: Some(revision),
            });
        }
        if self.tabs.is_utility(id) {
            return Ok(DetachRequest {
                tab: id,
                path: None,
                instance: None,
            });
        }
        let tab = self
            .tabs
            .tabs()
            .iter()
            .find(|tab| tab.id == id)
            .ok_or(localization::Text::TransferTabClosed.in_language(self.language()))?;
        if self
            .active_export
            .as_ref()
            .is_some_and(|export| export.tab == id)
        {
            return Err(localization::Text::TransferWaitExport
                .in_language(self.language())
                .into());
        }
        let path = tab.target.current_path();
        let instance = if self.displayed_tab == Some(id) && self.path.as_deref() == path {
            Some(self.media_generation)
        } else if self.displayed_tab != Some(id)
            && !self.retained_images.contains_key(&id)
            && !self.retained_playback.contains_key(&id)
        {
            // A background-opened tab owns its path and settings before any decoder
            // or retained view exists. Moving it must not activate the source first.
            None
        } else if tab.target.media_kind() == MediaKind::Image {
            Some(
                self.retained_images
                    .get(&id)
                    .filter(|saved| saved.path.as_deref() == path)
                    .ok_or(
                        localization::Text::TransferImageUnavailable.in_language(self.language()),
                    )?
                    .instance,
            )
        } else {
            Some(
                self.retained_playback
                    .get(&id)
                    .filter(|saved| Some(saved.path.as_path()) == path)
                    .ok_or(
                        localization::Text::TransferPlaybackUnavailable
                            .in_language(self.language()),
                    )?
                    .instance,
            )
        };
        Ok(DetachRequest {
            tab: id,
            path: path.map(Path::to_owned),
            instance,
        })
    }

    pub(super) fn validate_tab_transfer(&self, request: &DetachRequest) -> Result<(), String> {
        let current = self.tab_detach_request(request.tab)?;
        if current.path != request.path || current.instance != request.instance {
            return Err(localization::Text::TransferTabChanged
                .in_language(self.language())
                .into());
        }
        Ok(())
    }

    pub(super) fn prepare_image_transfer(
        &self,
        id: TabId,
        context: &egui::Context,
    ) -> Result<Option<ImageStage>, String> {
        if self.tabs.is_utility(id) {
            return Ok(None);
        }
        let tab = self
            .tabs
            .tabs()
            .iter()
            .find(|tab| tab.id == id)
            .expect("validated tab");
        if tab.target.media_kind() != MediaKind::Image {
            return Ok(None);
        }
        let path = tab.target.current_path();
        let (image, pages, previews) = if self.displayed_tab == Some(id) {
            (&self.image, &self.reading_pages, &self.image_previews)
        } else {
            let Some(saved) = self.retained_images.get(&id) else {
                return Ok(None);
            };
            (&saved.image, &saved.reading_pages, &saved.previews)
        };
        let image = image
            .as_ref()
            .map(|image| image.rebind(context, path))
            .transpose()?;
        let pages = pages
            .iter()
            .map(|page| match page {
                Ok(image) => image.rebind(context, path).map(Ok),
                Err(error) => Ok(Err(error.clone())),
            })
            .collect::<Result<Vec<_>, String>>()?;
        let limit = context.input(|input| input.max_texture_side);
        let previews = previews
            .iter()
            .map(|(path, preview)| {
                if preview.pixels.size.iter().any(|side| *side > limit) {
                    return Err(localization::Text::TransferPreviewLimit
                        .in_language(self.language())
                        .to_owned());
                }
                let pixels = Arc::clone(&preview.pixels);
                Ok((
                    path.clone(),
                    ImagePreviewPresentation {
                        texture: crate::image_color::load_thumbnail(
                            context,
                            format!("loading-preview:{}", path.display()),
                            Arc::clone(&pixels),
                            Some(MediaKind::Image),
                        ),
                        pixels,
                        source_size: preview.source_size,
                    },
                ))
            })
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        Ok(Some(ImageStage {
            image,
            pages,
            previews,
        }))
    }

    pub(super) fn take_tab_transfer(
        &mut self,
        request: &DetachRequest,
        stage: Option<ImageStage>,
    ) -> TabTransfer {
        let id = request.tab;
        if self.tabs.is_reference(id) {
            let (board, browser) = self.take_reference_tab(id, true);
            let mut board = board.expect("validated Reference transfer");
            board.leave_window();
            return TabTransfer::Reference(Box::new(board), browser);
        }
        if self.tabs.keyboard_settings() == Some(id) {
            let mut state = std::mem::take(&mut self.keyboard_settings);
            state.cancel_capture();
            state.edit = None;
            self.remove_tab(id, false);
            return TabTransfer::KeyboardSettings(state);
        }
        if self.tabs.gallery() == Some(id) {
            let query = std::mem::take(&mut self.gallery_search);
            let filter = self.gallery_filter.take();
            let guide = self.gallery_guide;
            self.remove_tab(id, false);
            return TabTransfer::Gallery(query, filter, self.gallery_folder.path.clone(), guide);
        }
        let target = self
            .tabs
            .tabs()
            .iter()
            .find(|tab| tab.id == id)
            .expect("validated tab")
            .target
            .clone();
        let media = if request.instance.is_none() {
            MediaTransfer::Unopened
        } else if target.media_kind() == MediaKind::Image {
            let mut saved = if self.displayed_tab == Some(id) {
                self.take_image_tab_state()
            } else {
                self.retained_images.remove(&id).expect("validated image")
            };
            let stage = stage.expect("prepared image textures");
            saved.image = stage.image;
            saved.reading_pages = stage.pages;
            saved.previews = stage.previews;
            MediaTransfer::Image(Box::new(saved))
        } else {
            let mut playback = if self.displayed_tab == Some(id) {
                self.cancel_hold_speed();
                self.cancel_frame_steps();
                self.take_playback_tab_state()
            } else {
                self.retained_playback
                    .remove(&id)
                    .expect("validated playback")
            };
            // egui texture and widget IDs belong to the source context, unlike the
            // runtime frame, which remains on the host's shared D3D11 device.
            playback.waveform = None;
            playback.playlist.detach_context();
            self.duration_workers.remove(&playback.instance);
            MediaTransfer::Playback(Box::new(playback))
        };
        let focus = self
            .ui_context
            .as_ref()
            .and_then(|context| tab_focus::take(context, id));
        let timeline = self.ui_context.as_ref().and_then(|context| {
            context.data_mut(|data| {
                data.get_persisted::<egui::containers::panel::PanelState>(egui::Id::new((
                    "timeline", id,
                )))
            })
        });
        let transfer = MediaTabTransfer {
            browser: self
                .thumbnail_header
                .remove_tab(id, self.ui_context.as_ref()),
            history: self.path_history.remove(&id),
            target,
            media,
            edits: self.edits.remove(&id),
            source_version: self.source_versions.remove(&id),
            saved_source_options: self.saved_source_options.remove(&id),
            restart_position: self.restart_positions.remove(&id),
            restart_view: self.restart_views.remove(&id),
            source_backing: self.source_backings.remove(&id),
            deleted_source: self.deleted_sources.remove(&id),
            export_path: self.export_paths.remove(&id),
            audio_options: self.audio_export_settings.remove(&id),
            audio_tracks: self.audio_export_tracks.remove(&id),
            metadata_options: self.metadata_export_settings.remove(&id),
            audio_modes: self.audio_modes.tabs.remove(&id),
            audio_queue: self.audio_queues.remove(&id),
            playback_volume: self.playback_volumes.remove(&id),
            filmstrip: self.filmstrip.tabs.remove(&id),
            timeline_heights: self.timeline_heights.tabs.remove(&id),
            preview_rate: self.preview_rates.remove(&id),
            audio_preview: self.audio_preview_choices.remove(&id),
            video_choice: self.video_choices.remove(&id),
            subtitles: self.subtitles.take_choice(id),
            focus,
            timeline,
        };
        self.remove_tab(id, false);
        TabTransfer::Media(Box::new(transfer))
    }

    pub(super) fn accept_tab_transfer(&mut self, transfer: TabTransfer, gap: usize) -> TabId {
        let mut transfer = match transfer {
            TabTransfer::Media(transfer) => transfer,
            TabTransfer::Reference(board, browser) => {
                let id = self.tabs.open_reference();
                self.tabs.reorder(id, gap);
                self.parked_references.insert(id, *board);
                if let Some(browser) = browser {
                    self.thumbnail_header.adopt_tab(id, browser);
                }
                self.activate_new_reference();
                return id;
            }
            TabTransfer::KeyboardSettings(state) => {
                self.dispatch(CommandId::OpenKeyboardSettings);
                self.keyboard_settings = state;
                let id = self
                    .tabs
                    .keyboard_settings()
                    .expect("opened keyboard settings");
                self.tabs.reorder(id, gap);
                return id;
            }
            TabTransfer::Gallery(query, filter, folder, guide) => {
                self.gallery_guide = guide;
                self.set_gallery_folder(folder);
                self.gallery_search = query;
                self.gallery_filter = filter;
                self.dispatch(CommandId::OpenGallery);
                let id = self.tabs.gallery().expect("opened Gallery");
                self.tabs.reorder(id, gap);
                return id;
            }
        };
        let path = transfer.target.current_path().map(Path::to_owned);
        let kind = transfer.target.media_kind();
        let id = self.tabs.open_target(transfer.target);
        self.tabs.reorder(id, gap);
        // Reserve an identity without changing the still-displayed tab's instance;
        // load_path must retain that tab under its existing worker identity.
        self.media_sequence = self
            .media_sequence
            .max(self.media_generation)
            .wrapping_add(1);
        let old_instance = match &mut transfer.media {
            MediaTransfer::Unopened => 0,
            MediaTransfer::Playback(saved) => {
                let old = saved.instance;
                saved.instance = self.media_sequence;
                saved.graphics_epoch = self.graphics_epoch;
                old
            }
            MediaTransfer::Image(saved) => {
                let old = saved.instance;
                saved.instance = self.media_sequence;
                saved.graphics_epoch = self.graphics_epoch;
                old
            }
        };
        if let Some(options) = transfer.saved_source_options {
            self.saved_source_options.insert(id, options);
        }
        if let Some(cursor) = transfer.restart_position {
            self.restart_positions.insert(id, cursor);
        }
        if let Some(view) = transfer.restart_view {
            self.restart_views.insert(id, view);
        }
        if let Some(backing) = transfer.source_backing {
            self.source_backings.insert(id, backing);
        }
        if let Some(deleted) = transfer.deleted_source {
            self.deleted_sources.insert(id, deleted);
        }
        if let Some(version) = transfer.source_version {
            self.source_versions.insert(id, version);
        }
        if let Some(edits) = transfer.edits {
            self.edits.insert(id, edits);
        }
        if let Some(history) = transfer.history {
            self.path_history.insert(id, history);
        }
        if let Some(browser) = transfer.browser {
            self.thumbnail_header.adopt_tab(id, browser);
        }
        if let Some(path) = transfer.export_path {
            self.export_paths.insert(id, path);
        }
        if let Some(options) = transfer.audio_options {
            self.audio_export_settings.insert(id, options);
        }
        if let Some(choice) = transfer.audio_tracks {
            self.audio_export_tracks.insert(id, choice);
        }
        if let Some(options) = transfer.metadata_options {
            self.metadata_export_settings.insert(id, options);
        }
        if let Some(choice) = transfer.video_choice {
            self.video_choices.insert(id, choice);
        }
        if let Some(choice) = transfer.audio_preview {
            self.audio_preview_choices.insert(id, choice);
        }
        if let Some(choice) = transfer.subtitles {
            self.subtitles.choices.insert(id, choice);
        }
        if let Some(rate) = transfer.preview_rate {
            self.preview_rates.insert(id, rate);
        }
        if let Some(settings) = transfer.filmstrip {
            self.filmstrip.tabs.insert(id, settings);
        }
        if let Some(heights) = transfer.timeline_heights {
            self.timeline_heights.tabs.insert(id, heights);
        }
        if let Some(volume) = transfer.playback_volume {
            self.playback_volumes.insert(id, volume);
        }
        if let Some(modes) = transfer.audio_modes {
            self.audio_modes.tabs.insert(id, modes);
        }
        if let Some(mut queue) = transfer.audio_queue {
            let notify = Arc::clone(&self.notify);
            queue.transfer(old_instance, self.media_sequence, move || {
                notify(AppEvent::FolderReady)
            });
            self.audio_queues.insert(id, queue);
        }
        match transfer.media {
            MediaTransfer::Unopened => {}
            MediaTransfer::Playback(saved) => {
                self.retained_playback.insert(id, *saved);
            }
            MediaTransfer::Image(saved) => {
                self.retained_images.insert(id, *saved);
            }
        }
        self.load_document(path, kind, true);
        if let Some(context) = &self.ui_context {
            if let Some(focus) = transfer.focus {
                tab_focus::adopt(context, id, focus);
            }
            if let Some(timeline) = transfer.timeline {
                context.data_mut(|data| {
                    data.insert_persisted(egui::Id::new(("timeline", id)), timeline)
                });
            }
        }
        id
    }
}
