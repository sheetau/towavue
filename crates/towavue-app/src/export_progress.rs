use crate::localization::{self, Language, Text};
use crate::*;
use towavue_core::localization::formatted;

const LOADING_DELAY: Duration = Duration::from_millis(200);

pub(super) enum GestureHint {
    Text(String),
    Reading(reading_input::ReadingHint),
}

impl GestureHint {
    fn append_to(&self, job: &mut egui::text::LayoutJob, size: f32) {
        match self {
            Self::Text(text) => fonts::append_reading_hint(job, text, size, chrome::FOREGROUND),
            Self::Reading(hint) => hint.append_to(job, size),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LoadingOwner {
    PasteFiles,
    Media(Option<TabId>, u64),
    ImageEdit(Option<TabId>, u64),
    Folder(u64),
    Search(u64),
    SavePicker(u64),
    ReferenceSave,
    Restart(u64),
}

#[derive(Default)]
pub(super) struct LoadingProgress {
    owner: Option<LoadingOwner>,
    started: f64,
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn export_gesture_hint(&self) -> Option<GestureHint> {
        if !status_bar::DRAG_SLIDERS && self.reading_drag.is_some() {
            Some(self.reading_adjustment_hint().map_or_else(
                || GestureHint::Text(self.reading_status()),
                GestureHint::Reading,
            ))
        } else if self.held_speed.is_some()
            || (!status_bar::DRAG_SLIDERS && self.track_drag.is_some())
        {
            self.status_notice().map(GestureHint::Text)
        } else {
            None
        }
    }

    pub(super) fn folder_notice_delay(&self, now: Instant) -> Option<Duration> {
        if !matches!(self.pending_folder, Some((_, FolderIntent::Refresh(_)))) {
            return None;
        }
        LOADING_DELAY
            .checked_sub(now.saturating_duration_since(self.folder_refresh_started))
            .filter(|remaining| !remaining.is_zero())
    }

    pub(super) fn folder_order_notice(&self) -> Option<&'static str> {
        (matches!(self.pending_folder, Some((_, FolderIntent::Refresh(_))))
            && self.folder_notice_delay(Instant::now()).is_none())
        .then(|| Text::LoadingFolderOrderNotice.in_language(self.language()))
    }

    pub(super) fn sync_taskbar_progress(&mut self) {
        let progress = taskbar_progress(self.active_export.as_ref());
        if let Some(taskbar) = &mut self.native_taskbar
            && let Err(error) = taskbar.set_progress(progress)
        {
            towavue_runtime_windows::diagnostic!("Could not update taskbar progress: {error}");
        }
    }

    pub(super) fn draw_toolbar_progress(&mut self, ui: &egui::Ui, toolbar: Option<egui::Rect>) {
        let loading = self.toolbar_loading(ui.ctx());
        let export = self.active_export.as_mut();
        if let Some(panel) = toolbar {
            draw(ui, panel, export, loading);
        } else if loading.is_some() || export.is_some() {
            draw_edge(ui, export, loading);
        }
    }

    pub(super) fn toolbar_loading(
        &mut self,
        context: &egui::Context,
    ) -> Option<(&'static str, f64)> {
        let language = localization::language(context);
        let label = if (self.media_kind == Some(MediaKind::Image) && self.image_loading)
            || (self.reference_active() && self.reference.loading())
        {
            Some(Text::LoadingImages.in_language(language))
        } else if matches!(self.media_kind, Some(MediaKind::Audio | MediaKind::Video))
            && self.state == PlaybackState::Loading
        {
            Some(Text::LoadingMedia.in_language(language))
        } else {
            None
        };
        let pending = self
            .original_files
            .loading()
            .then(|| {
                (
                    LoadingOwner::PasteFiles,
                    Text::PastingFiles.in_language(language),
                )
            })
            .or_else(|| {
                label.map(|label| {
                    (
                        LoadingOwner::Media(self.tabs.active_id(), self.media_generation),
                        label,
                    )
                })
            })
            .or_else(|| {
                self.image_edit_pending.then(|| {
                    (
                        LoadingOwner::ImageEdit(self.tabs.active_id(), self.image_edit_generation),
                        self.image_edit_loading_text().in_language(language),
                    )
                })
            })
            .or_else(|| {
                self.pending_folder
                    .as_ref()
                    .and_then(|(generation, intent)| match intent {
                        FolderIntent::Open
                        | FolderIntent::GalleryPin(_)
                        | FolderIntent::OpenReplacing(_, _, _)
                        | FolderIntent::Related(_, _)
                        | FolderIntent::History(_)
                        | FolderIntent::Window(_, _)
                        | FolderIntent::Background(_, _) => Some((
                            LoadingOwner::Folder(*generation),
                            Text::OpeningFolder.in_language(language),
                        )),
                        FolderIntent::Refresh(_) => None,
                    })
            })
            .or_else(|| {
                self.save_picker.as_ref()?.pending().map(|serial| {
                    (
                        LoadingOwner::SavePicker(serial),
                        Text::CommandExportAs.in_language(language),
                    )
                })
            })
            .or_else(|| {
                use towavue_runtime_windows::FileSearchScope;
                if !self.palette_open {
                    return None;
                }
                self.file_search.pending().map(|(revision, scope)| {
                    let label = match scope {
                        FileSearchScope::Everything | FileSearchScope::EverythingSubtitles => {
                            Text::SearchingEverything
                        }
                        FileSearchScope::CurrentEntries | FileSearchScope::CurrentFolders => {
                            Text::SearchingCurrentFolder
                        }
                        FileSearchScope::RecursiveEntries | FileSearchScope::RecursiveFolders => {
                            Text::SearchingSubfolders
                        }
                    };
                    (LoadingOwner::Search(revision), label.in_language(language))
                })
            });
        let progress = &mut self.loading_progress;
        let pending = self
            .update_close
            .as_ref()
            .filter(|close| {
                close.approved.is_some()
                    || close.purpose == crate::updates::ClosePurpose::LanguageRestart
            })
            .map(|close| {
                (
                    LoadingOwner::Restart(close.token),
                    Text::LanguageRestartPreparing.in_language(language),
                )
            })
            .or_else(|| {
                self.reference_save
                    .as_ref()
                    .map(|_| {
                        (
                            LoadingOwner::ReferenceSave,
                            Text::Saving.in_language(language),
                        )
                    })
                    .or(pending)
                    .filter(|_| self.active_export.is_none())
            });
        let Some((owner, label)) = pending else {
            progress.owner = None;
            return None;
        };
        let now = context.input(|input| input.time);
        if progress.owner != Some(owner) {
            progress.owner = Some(owner);
            progress.started = now;
        }
        // Do not flash a completed cached navigation, inherit another tab's
        // animation, or pretend an unknown amount of decode work is a percentage.
        let elapsed = (now - progress.started).max(0.0);
        let delay = LOADING_DELAY.as_secs_f64();
        if elapsed < delay {
            context.request_repaint_after(Duration::from_secs_f64(delay - elapsed));
            None
        } else {
            Some((label, elapsed - delay))
        }
    }
}

fn taskbar_progress(export: Option<&ActiveExport>) -> towavue_runtime_windows::TaskbarProgress {
    use towavue_runtime_windows::TaskbarProgress;
    let Some(export) = export else {
        return TaskbarProgress::Hidden;
    };
    if !export.job.cancellable() || export.cancelling {
        return TaskbarProgress::Indeterminate;
    }
    export
        .progress
        .fraction(export.encoded, export.analyzing_audio)
        .map_or(TaskbarProgress::Indeterminate, |fraction| {
            TaskbarProgress::Fraction((fraction * 1000.0).round() as u16)
        })
}

#[cfg(test)]
mod taskbar_tests {
    use super::*;
    use towavue_runtime_windows::{ExportOutcome, TaskbarProgress};

    #[test]
    fn taskbar_progress_tracks_export_phases_and_clears_without_drawing() {
        let Some(root) = crate::tests::isolated_test_root(
            "export_progress::taskbar_tests::taskbar_progress_tracks_export_phases_and_clears_without_drawing",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let path = root.join("not-written.mp4");
        let tab = app.tabs.open_new(path.clone(), MediaKind::Video);
        assert_eq!(taskbar_progress(None), TaskbarProgress::Hidden);
        for outcome in [
            Ok(ExportOutcome {
                used_hardware_encoder: false,
            }),
            Err(ExportError::Cancelled),
            Err(ExportError::Failed("fixture failure".into())),
        ] {
            let request = ExportRequest {
                source: path.clone(),
                target: path.clone(),
                kind: MediaKind::Video,
                operations: Vec::new(),
                hardware_encode: false,
                video_track: None,
            };
            let options = ExportOptions::default();
            app.active_export = Some(ActiveExport {
                progress: ExportProgress::new(&request, &options, Some(Duration::from_secs(100))),
                // Same-source validation rejects this job without reading/writing media.
                job: ExportJob::start(request.clone(), |_| {})
                    .expect("fixture worker")
                    .into(),
                tab,
                request,
                options,
                encoded: Duration::ZERO,
                analyzing_audio: false,
                cancelling: false,
                continuation: None,
            });
            app.handle_app_event(AppEvent::Export(ExportEvent::Progress(
                Duration::from_secs(25),
            )));
            assert_eq!(
                taskbar_progress(app.active_export.as_ref()),
                TaskbarProgress::Fraction(250)
            );
            let other = app.tabs.open_new(root.join("other.png"), MediaKind::Image);
            assert_ne!(other, tab);
            assert_eq!(
                taskbar_progress(app.active_export.as_ref()),
                TaskbarProgress::Fraction(250)
            );
            app.active_export
                .as_mut()
                .expect("export")
                .progress
                .normalized = true;
            app.handle_app_event(AppEvent::Export(ExportEvent::AnalyzingAudio(
                Duration::from_secs(50),
            )));
            assert_eq!(
                taskbar_progress(app.active_export.as_ref()),
                TaskbarProgress::Fraction(250)
            );
            app.handle_app_event(AppEvent::Export(ExportEvent::Progress(
                Duration::from_secs(50),
            )));
            assert_eq!(
                taskbar_progress(app.active_export.as_ref()),
                TaskbarProgress::Fraction(750)
            );
            app.handle_app_event(AppEvent::Export(ExportEvent::Progress(
                Duration::from_secs(500),
            )));
            assert_eq!(
                taskbar_progress(app.active_export.as_ref()),
                TaskbarProgress::Fraction(990)
            );
            app.active_export.as_mut().expect("export").cancelling = true;
            app.handle_app_event(AppEvent::Export(ExportEvent::Progress(Duration::ZERO)));
            assert_eq!(
                taskbar_progress(app.active_export.as_ref()),
                TaskbarProgress::Indeterminate
            );
            app.handle_app_event(AppEvent::Export(ExportEvent::Finished(outcome)));
            assert_eq!(
                taskbar_progress(app.active_export.as_ref()),
                TaskbarProgress::Hidden
            );
            app.handle_app_event(AppEvent::TaskbarReady);
            assert!(
                app.ui_context.is_none(),
                "no render or UI initialization required"
            );
        }
        assert!(!path.exists());
    }

    #[test]
    fn taskbar_fraction_uses_edited_duration_and_unknown_work_is_indeterminate() {
        let mut request = ExportRequest {
            source: "source.mp4".into(),
            target: "target.mp4".into(),
            kind: MediaKind::Video,
            operations: vec![EditOperation::SetRate(2.0)],
            hardware_encode: false,
            video_track: None,
        };
        let options = ExportOptions::default();
        let progress = ExportProgress::new(&request, &options, Some(Duration::from_secs(100)));
        assert_eq!(progress.fraction(Duration::from_secs(25), false), Some(0.5));
        assert_eq!(progress.fraction(Duration::from_secs(25), true), None);
        for duration in [None, Some(Duration::ZERO)] {
            assert_eq!(
                ExportProgress::new(&request, &options, duration).fraction(Duration::ZERO, false),
                None
            );
        }
        request.kind = MediaKind::Image;
        assert_eq!(
            ExportProgress::new(&request, &options, Some(Duration::from_secs(100)))
                .fraction(Duration::ZERO, false),
            None
        );
    }
}

pub(super) struct ExportProgress {
    started: Instant,
    duration: Option<Duration>,
    normalized: bool,
    verifies_loudness: bool,
    counts_audio_samples: bool,
    animation_start: Option<f64>,
    stopped_at: Option<f64>,
}

impl ExportProgress {
    pub(super) fn new(
        request: &ExportRequest,
        options: &ExportOptions,
        source_duration: Option<Duration>,
    ) -> Self {
        let duration = source_duration
            .filter(|duration| request.kind != MediaKind::Image && !duration.is_zero())
            .and_then(|duration| {
                towavue_core::EditTimeline::from_operations(
                    media_time(duration),
                    &request.operations,
                )
            })
            .and_then(|timeline| {
                Duration::try_from_secs_f64(
                    timeline.duration().as_seconds_f64()
                        / f64::from(
                            towavue_core::EditState::from_operations(&request.operations).rate,
                        ),
                )
                .ok()
            })
            .filter(|duration| !duration.is_zero());
        Self {
            started: Instant::now(),
            duration,
            normalized: options.audio.normalization.is_enabled(),
            verifies_loudness: matches!(
                options.audio.normalization,
                towavue_runtime_windows::AudioNormalization::Loudness(_)
            ),
            counts_audio_samples: request.kind != MediaKind::Image
                && towavue_core::EditState::from_operations(&request.operations).rate != 1.0
                && !request
                    .operations
                    .iter()
                    .any(|operation| matches!(operation, EditOperation::Timeline(_))),
            animation_start: None,
            stopped_at: None,
        }
    }

    fn fraction(&self, time: Duration, analyzing: bool) -> Option<f32> {
        // No output timestamp yet: source probing, preroll and encoder startup
        // have no measurable fraction, even when the output duration is known.
        // Loudness may re-encode after measuring the compressed candidate; the
        // number of passes is unknown until its constraints are met.
        if self.verifies_loudness || time.is_zero() {
            return None;
        }
        // Counting precedes tempo; normalization, if enabled, then restarts on the
        // final output time axis. Do not present both passes as one percentage.
        if analyzing && self.counts_audio_samples {
            return None;
        }
        self.duration.map(|duration| {
            let phase = (time.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0);
            let fraction = if self.normalized {
                (phase + if analyzing { 0.0 } else { 1.0 }) * 0.5
            } else {
                phase
            };
            fraction.min(0.99) as f32
        })
    }
}

fn preparation_label(language: Language, analyzing: bool) -> &'static str {
    if analyzing {
        Text::PreparingAudioAnalysis.in_language(language)
    } else {
        Text::PreparingOutput.in_language(language)
    }
}

/// The separate nonmodal area keeps Cancel usable while a save continuation
/// disables the main UI. Other dialogs still disable it and native modal layers
/// retain their normal input priority.
pub(super) fn show_status(
    context: &egui::Context,
    rect: egui::Rect,
    parent: Option<egui::LayerId>,
    export: &ActiveExport,
    gesture: Option<GestureHint>,
    enabled: bool,
    actions: &mut Vec<UiAction>,
) {
    let language = localization::language(context);
    let heading = match (export.job.is_save(), export.continuation.is_some()) {
        (true, true) => Text::SavingBeforeContinuing,
        (false, true) => Text::ExportingBeforeContinuing,
        (true, false) => Text::Saving,
        (false, false) => Text::Exporting,
    }
    .in_language(language);
    let mut parts = vec![heading.into(), status(language, export, Instant::now())];
    if export.options.audio != AudioExportOptions::default() {
        parts.push(audio_export::summary(export.options.audio, language));
    }
    if !export.options.metadata.is_empty() {
        parts.push(
            Text::MetadataVerifiedBeforeReplacing
                .in_language(language)
                .into(),
        );
    }
    let mut message = egui::text::LayoutJob::default();
    let mut tooltip = fonts::reading_hint(
        &format!("{}\n", export.request.target.display()),
        14.0,
        chrome::FOREGROUND,
    );
    if let Some(gesture) = gesture {
        gesture.append_to(&mut message, chrome::TEXT_MD);
        fonts::append_reading_hint(&mut message, " · ", chrome::TEXT_MD, chrome::FOREGROUND);
        gesture.append_to(&mut tooltip, 14.0);
        fonts::append_reading_hint(&mut tooltip, "\n", 14.0, chrome::FOREGROUND);
    }
    fonts::append_reading_hint(
        &mut message,
        &parts.join(" · "),
        chrome::TEXT_MD,
        chrome::FOREGROUND,
    );
    fonts::append_reading_hint(&mut tooltip, &parts.join("\n"), 14.0, chrome::FOREGROUND);
    if !export.cancelling && export.encoded.is_zero() {
        context.request_repaint_after(Duration::from_secs(1));
    }
    let area = egui::Area::new("export-status".into());
    if let Some(parent) = parent {
        context.set_sublayer(parent, area.layer());
    }
    area.order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .movable(false)
        .constrain(false)
        .enabled(enabled)
        .show(context, |ui| {
            ui.set_width(rect.width());
            ui.set_height(rect.height());
            ui.set_clip_rect(rect.intersect(context.content_rect()));
            ui.interact(
                rect,
                ui.id().with("padding"),
                egui::Sense::CLICK | egui::Sense::DRAG,
            );
            status_bar::notice_row(ui, |ui| {
                let label = if export.job.is_save() {
                    Text::CancelSave.in_language(language)
                } else {
                    Text::CancelExport.in_language(language)
                };
                let cancel = ui
                    .add_enabled_ui(!export.cancelling && export.job.cancellable(), |ui| {
                        chrome::status_button(
                            ui,
                            chrome::status_text_button_size(ui, Text::Cancel.in_language(language)),
                            egui::Button::new("")
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::NONE),
                        )
                    })
                    .inner;
                ui.painter()
                    .rect_filled(cancel.rect, chrome::RADIUS_XS, chrome::BORDER);
                chrome::filled_button_border(ui, &cancel, 2);
                ui.painter().text(
                    cancel.rect.center(),
                    egui::Align2::CENTER_CENTER,
                    Text::Cancel.in_language(language),
                    egui::FontId::proportional(crate::chrome::TEXT_MD),
                    ui.style().interact(&cancel).text_color(),
                );
                cancel.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, cancel.enabled(), label)
                });
                let cancel = cancel
                    .help_text(label)
                    .disabled_help_text(if export.cancelling {
                        Text::CancellationRequested.in_language(language)
                    } else {
                        Text::PublishingFile.in_language(language)
                    });
                if cancel.clicked() {
                    actions.push(UiAction::CancelExport);
                }
                ui.add(
                    egui::Label::new(message.clone())
                        .truncate()
                        .show_tooltip_when_elided(false),
                )
                .help_ui_above(|ui| {
                    ui.label(tooltip.clone());
                });
            });
        });
}

pub(super) fn status(language: Language, export: &ActiveExport, now: Instant) -> String {
    if !export.job.cancellable() {
        return Text::PublishingFile.with_ellipsis(language);
    }
    if export.cancelling {
        if export.job.is_save() {
            Text::CancellingSave.in_language(language).to_owned()
        } else {
            Text::ExportCancellingPhase.with_ellipsis(language)
        }
    } else if export.encoded.is_zero() {
        formatted::preparation_elapsed(
            language,
            preparation_label(language, export.analyzing_audio),
            &format_time(media_time(
                now.saturating_duration_since(export.progress.started),
            )),
        )
    } else {
        format!(
            "{} {}",
            if export.analyzing_audio {
                Text::AnalyzingAudio.in_language(language)
            } else {
                Text::Encoded.in_language(language)
            },
            format_time(media_time(export.encoded))
        )
    }
}

pub(super) fn draw(
    ui: &egui::Ui,
    panel: egui::Rect,
    export: Option<&mut ActiveExport>,
    loading: Option<(&'static str, f64)>,
) {
    let density = ui.ctx().pixels_per_point();
    let bottom = (panel.bottom() * density).round() / density;
    let track = egui::Rect::from_min_max(
        egui::pos2(panel.left(), bottom - 1.0 / density),
        egui::pos2(panel.right(), bottom),
    );
    ui.painter().hline(
        track.x_range(),
        track.center().y,
        egui::Stroke::new(1.0 / density, chrome::BORDER),
    );
    draw_activity(ui, ui.painter(), track, export, loading);
}

fn draw_edge(
    ui: &egui::Ui,
    export: Option<&mut ActiveExport>,
    loading: Option<(&'static str, f64)>,
) {
    // A painter alone adds neither layout space nor a hit target over the media.
    let ctx = ui.ctx();
    let screen = ctx.content_rect();
    let track = screen.with_max_y(screen.top() + 1.0 / ctx.pixels_per_point());
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        "edge-loading-progress".into(),
    ));
    draw_activity(ui, &painter, track, export, loading);
}

fn draw_activity(
    ui: &egui::Ui,
    painter: &egui::Painter,
    track: egui::Rect,
    export: Option<&mut ActiveExport>,
    loading: Option<(&'static str, f64)>,
) {
    let language = localization::language(ui.ctx());
    if let Some((label, elapsed)) = loading {
        let (start, end) = indeterminate_span(elapsed);
        paint_span(painter, track, start, end);
        ui.ctx().request_repaint_after(Duration::from_millis(60));
        accessibility(
            ui,
            track,
            "toolbar-media-loading",
            Text::LoadingProgress.in_language(language),
            label,
            None,
        );
        return;
    }
    let Some(export) = export else {
        return;
    };
    let progress = &mut export.progress;
    let fraction = progress.fraction(export.encoded, export.analyzing_audio);
    let (start, end) = if let Some(fraction) = fraction {
        (0.0, fraction)
    } else {
        let now = ui.input(|input| input.time);
        let started = *progress.animation_start.get_or_insert(now);
        let elapsed = (now - started).max(0.0);
        let elapsed = if export.cancelling {
            *progress.stopped_at.get_or_insert(elapsed)
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(60));
            elapsed
        };
        indeterminate_span(elapsed)
    };
    paint_span(painter, track, start, end);
    accessibility(
        ui,
        track,
        "toolbar-export-progress",
        Text::ExportProgress.in_language(language),
        if export.cancelling {
            Text::ExportCancellingPhase.in_language(language)
        } else if export.encoded.is_zero() {
            preparation_label(language, export.analyzing_audio)
        } else if progress.verifies_loudness {
            if export.analyzing_audio {
                Text::AnalyzingVerifyingAudio.in_language(language)
            } else {
                Text::EncodingLoudnessTargets.in_language(language)
            }
        } else if export.analyzing_audio {
            Text::AnalyzingAudioEstimated.in_language(language)
        } else {
            Text::EncodingEstimated.in_language(language)
        },
        fraction,
    );
}

fn indeterminate_span(elapsed: f64) -> (f32, f32) {
    // Move the entire segment through the edges, clipping its entering/leaving
    // portions instead of resetting a full-width segment inside the toolbar.
    let end = ((elapsed.max(0.0) / 1.6).fract() * 1.25) as f32;
    ((end - 0.25).max(0.0), end.min(1.0))
}

fn paint_span(painter: &egui::Painter, track: egui::Rect, start: f32, end: f32) {
    painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(egui::lerp(track.x_range(), start), track.top()),
            egui::pos2(egui::lerp(track.x_range(), end), track.bottom()),
        ),
        0.0,
        chrome::FOREGROUND,
    );
}

pub(crate) fn accessibility(
    ui: &egui::Ui,
    track: egui::Rect,
    id: &'static str,
    label: &str,
    value: &str,
    fraction: Option<f32>,
) {
    ui.ctx().accesskit_node_builder(egui::Id::new(id), |node| {
        node.set_role(egui::accesskit::Role::ProgressIndicator);
        node.set_label(label);
        node.set_value(value);
        node.set_bounds(egui::accesskit::Rect::new(
            track.left().into(),
            track.top().into(),
            track.right().into(),
            track.bottom().into(),
        ));
        if let Some(fraction) = fraction {
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(100.0);
            node.set_numeric_value(f64::from(fraction) * 100.0);
        }
    });
}

#[cfg(test)]
pub(crate) mod tests;
