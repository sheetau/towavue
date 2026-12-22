use crate::*;
use towavue_runtime_windows::VideoFrameSnapshot;

enum Snapshot {
    Video(VideoFrameSnapshot),
    Icon(Arc<DecodedImage>, usize),
}

pub(super) struct PendingFrameExport {
    tab: TabId,
    generation: u64,
    frame: Snapshot,
    input: towavue_runtime_windows::MediaInput,
    operations: Vec<EditOperation>,
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn capture_frame_export(&self) -> Option<PendingFrameExport> {
        if self.media_kind != Some(MediaKind::Video)
            || self.active_export.is_some()
            || self.modal_input_blocked()
        {
            return None;
        }
        let tab = self.tabs.active()?;
        let frame = self.session.as_ref()?.current_video_snapshot()?;
        let input = self.media_input_for(Some(tab.id), tab.target.current_path()?);
        if input.path() != frame.source_path() {
            return None;
        }
        Some(PendingFrameExport {
            tab: tab.id,
            generation: self.media_generation,
            frame: Snapshot::Video(frame),
            input,
            operations: self
                .edits
                .get(&tab.id)
                .map(|history| history.operations().to_vec())
                .unwrap_or_default(),
        })
    }

    fn capture_icon_entry(&self) -> Option<(String, PendingFrameExport)> {
        if self.image_loading
            || self.image_handoff.is_some()
            || self.image_error.is_some()
            || self.active_export.is_some()
            || self.modal_input_blocked()
        {
            return None;
        }
        let tab = self.tabs.active()?;
        let input = self.document_input(tab.id)?;
        let image = self
            .image
            .as_ref()
            .filter(|image| image.decoded.is_icon())?;
        let stem = input
            .logical_path()
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let (width, height) = image.dimensions();
        let suggested_name = format!("{stem}-{width}x{height}-{}.png", image.frame_index + 1);
        let intent = PendingFrameExport {
            tab: tab.id,
            generation: self.media_generation,
            frame: Snapshot::Icon(Arc::clone(&image.decoded), image.frame_index),
            input,
            operations: Vec::new(),
        };
        Some((suggested_name, intent))
    }

    pub(super) fn export_icon_entry(&mut self) -> bool {
        let Some((suggested_name, intent)) = self.capture_icon_entry() else {
            return false;
        };
        self.begin_dialog(
            FileDialogKind::SaveFrame {
                suggested_name,
                icon: true,
            },
            DialogIntent::ExportFrame(intent),
        )
    }

    pub(super) fn export_current_frame(&mut self) {
        let display_language = self.language();
        let Some(intent) = self.capture_frame_export() else {
            self.set_status(
                localization::Text::FrameExportUnavailable
                    .in_language(display_language)
                    .into(),
            );
            return;
        };
        let Snapshot::Video(frame) = &intent.frame else {
            unreachable!("video capture")
        };
        let stem = intent
            .input
            .logical_path()
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let suggested_name = format!(
            "{stem}-frame-{}ns.png",
            frame.source_time().as_nanoseconds()
        );
        self.begin_dialog(
            FileDialogKind::SaveFrame {
                suggested_name,
                icon: false,
            },
            DialogIntent::ExportFrame(intent),
        );
    }
}

impl PendingFrameExport {
    pub(super) fn copy_video(
        self,
        selection: Option<UnitRect>,
        notify: impl FnOnce(Result<(u32, u32), towavue_runtime_windows::ClipboardImageError>)
        + Send
        + 'static,
    ) -> std::io::Result<towavue_runtime_windows::ImageCopyJob> {
        let Snapshot::Video(snapshot) = self.frame else {
            unreachable!("video capture")
        };
        towavue_runtime_windows::ImageCopyJob::start_video(
            snapshot,
            self.operations,
            selection,
            move |result| {
                // Keep temporary media alive if the source tab closes mid-copy.
                drop(self.input);
                notify(result);
            },
        )
    }

    pub(super) fn finish<N: Fn(AppEvent) + Send + Sync + 'static>(
        self,
        app: &mut Application<N>,
        result: Result<Option<PathBuf>, DialogError>,
    ) {
        let display_language = app.language();
        let target = match result {
            Ok(Some(target)) => target,
            Ok(None) => return,
            Err(error) => {
                app.set_status(error.message(app.language()));
                return;
            }
        };
        let kind = match &self.frame {
            Snapshot::Video(_) => MediaKind::Video,
            Snapshot::Icon(decoded, index) => {
                if !app.image.as_ref().is_some_and(|image| {
                    Arc::ptr_eq(&image.decoded, decoded) && image.frame_index == *index
                }) {
                    app.set_status(
                        localization::Text::FrameExportSourceChanged
                            .in_language(display_language)
                            .into(),
                    );
                    return;
                }
                MediaKind::Image
            }
        };
        if self.generation != app.media_generation
            || app.active_export.is_some()
            || !app.tabs.active().is_some_and(|tab| {
                tab.id == self.tab
                    && tab.target.current_path() == Some(self.input.logical_path())
                    && tab
                        .target
                        .current_path()
                        .is_some_and(|path| app.media_input_for(Some(tab.id), path) == self.input)
            })
        {
            app.set_status(
                localization::Text::FrameExportSourceChanged
                    .in_language(display_language)
                    .into(),
            );
            return;
        }
        let request = ExportRequest {
            source: self.input.logical_path().to_owned(),
            target: target.clone(),
            kind,
            operations: self.operations,
            hardware_encode: false,
            video_track: None,
        };
        let notify = Arc::clone(&app.notify);
        let send = move |event| notify(AppEvent::Export(event));
        let job = match self.frame {
            Snapshot::Video(frame) => ExportJob::start_video_frame_input(
                frame,
                self.input,
                target,
                request.operations.clone(),
                send,
            ),
            Snapshot::Icon(image, index) => {
                ExportJob::start_icon_frame(image, index, self.input, target, send)
            }
        };
        match job {
            Ok(job) => {
                let options = ExportOptions {
                    output: if kind == MediaKind::Video {
                        ExportOutput::VideoFrame
                    } else {
                        ExportOutput::Media
                    },
                    ..Default::default()
                };
                app.active_export = Some(ActiveExport {
                    progress: export_progress::ExportProgress::new(&request, &options, None),
                    job: job.into(),
                    tab: self.tab,
                    request,
                    options,
                    encoded: Duration::ZERO,
                    analyzing_audio: false,
                    cancelling: false,
                    continuation: None,
                });
                app.refresh_title();
                app.request_redraw();
            }
            Err(error) => {
                app.export_error = Some(error.to_string());
                app.request_redraw();
            }
        }
    }
}

#[cfg(test)]
mod tests;
