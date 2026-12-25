use super::*;
use towavue_runtime_windows::{PlaybackError, PlaybackOpener, PlaybackProbe, VideoResume};

pub(super) struct Probed {
    path: PathBuf,
    generation: u64,
    revision: u64,
    tab: Option<TabId>,
    resume: Option<VideoResume>,
    result: Result<PlaybackProbe, PlaybackError>,
}

impl<N> Application<N>
where
    N: Fn(AppEvent) + Send + Sync + 'static,
{
    pub(super) fn leave_playback(&mut self) {
        let session = self.session.take();
        if let Some(opener) = &self.playback_opener {
            opener.leave(session);
        }
    }

    pub(super) fn open_playback_path(&mut self, path: PathBuf, resume: Option<VideoResume>) {
        if !self.document_source_available(self.displayed_tab) {
            self.fail_text(localization::Text::RecoverBeforePlayback);
            return;
        }
        let input = self.media_input(&path);
        let tab = self.displayed_tab;
        let selection = self.audio_selection_for(tab, &path);
        let video = self.video_selection_for(tab, &path);
        let output = self.edit_state().audio_output;
        // Only hosted windows can deliver the completion to the event loop.
        // Image-only windows do not need a playback worker.
        if self.event_loop_proxy.is_some() && self.playback_opener.is_none() {
            match PlaybackOpener::new() {
                Ok(worker) => self.playback_opener = Some(worker),
                Err(error) => {
                    let error = PlaybackError::Thread(error);
                    self.fail_with_message(error.to_string(), error.message(self.language()));
                    return;
                }
            }
        }
        let Some(worker) = &self.playback_opener else {
            self.start_playback(
                path,
                resume,
                PlaybackProbe::read(input, selection, output, video, None),
            );
            return;
        };
        self.state = PlaybackState::Loading;
        let generation = self.media_generation;
        let revision = self.resume_revision;
        let notify = Arc::clone(&self.notify);
        worker.probe(input, selection, output, video, move |result| {
            notify(AppEvent::PlaybackProbed(Box::new(Probed {
                path,
                generation,
                revision,
                tab,
                resume,
                result,
            })));
        });
        self.refresh_title();
        self.request_redraw();
    }

    pub(super) fn accept_playback_probe(&mut self, probe: Probed) {
        // Cancellation cannot retract an event already sent before navigation.
        if self.media_generation == probe.generation
            && self.resume_revision == probe.revision
            && self.displayed_tab == probe.tab
            && self.path.as_ref() == Some(&probe.path)
            && self.state == PlaybackState::Loading
            && self.session.is_none()
        {
            self.start_playback(probe.path, probe.resume, probe.result);
        }
    }

    fn start_playback(
        &mut self,
        path: PathBuf,
        resume: Option<VideoResume>,
        result: Result<PlaybackProbe, PlaybackError>,
    ) {
        if !self.document_source_available(self.displayed_tab) {
            self.fail_text(localization::Text::RecoverBeforePlayback);
            return;
        }
        if let Err(error) = self.finish_startup_graphics(true) {
            self.fail_with_message(error.to_string(), error.message(self.language()));
            return;
        }
        let Some(renderer) = self.renderer.as_ref() else {
            self.fail_text(localization::Text::RendererUnavailable);
            return;
        };
        let graphics_device = renderer.graphics_device();
        let notify = Arc::clone(&self.notify);
        let media_generation = self.media_generation;
        self.playback_origin = self.window_key.map(|key| (key, media_generation));
        // Navigation keeps ThumbnailView visible; prime the new session paused so
        // neither audio nor the playback clock advances behind the browser.
        let restart = self
            .displayed_tab
            .and_then(|id| self.restart_positions.remove(&id));
        let resume = resume.filter(|_| {
            !self
                .displayed_tab
                .is_some_and(|id| self.source_backings.contains_key(&id))
        });
        let edit = self.edit_state();
        let range = edit.playback_range();
        let mut paused = self.thumbnail_view_open || restart.is_some_and(|(_, playing)| !playing);
        // Restarts carry edited time. Disk history carries source time. Just as
        // for a seek, clamp to the known end and pause outside the preview.
        let initial = self.history_timeline().ok().and_then(|plan| {
            let target = restart.map(|(time, _)| time).or_else(|| {
                let position = resume.as_ref()?.position;
                (position.is_some() || plan.is_some()).then(|| {
                    timeline_edit::remap_position(
                        None,
                        plan.as_ref(),
                        media_time(position.unwrap_or_default()),
                    )
                })
            })?;
            let end = plan
                .as_ref()
                .map(towavue_core::EditTimeline::duration)
                .or_else(|| {
                    self.media_duration
                        .filter(|duration| !duration.is_zero())
                        .map(media_time)
                });
            let target = end
                .map_or(target, |end| target.min(end))
                .max(MediaTime::ZERO);
            let outside = plan.is_none() && !range.contains(target);
            paused |= end == Some(target) || outside;
            if end == Some(MediaTime::ZERO) {
                self.set_status(
                    localization::Text::EmptyTimelinePreview
                        .in_language(self.language())
                        .into(),
                );
            } else if outside {
                self.set_status(
                    localization::Text::OutsideTrimPreview
                        .in_language(self.language())
                        .into(),
                );
            }
            Some((target, plan))
        });
        match result.and_then(|probe| {
            PlaybackSession::start_prepared(
                probe,
                graphics_device,
                edit.volume * self.playback_volume(),
                self.preview_rate(),
                range,
                paused,
                initial,
                move |event| notify(AppEvent::Playback(media_generation, event)),
            )
        }) {
            Ok(session) => {
                if let Some(id) = self.displayed_tab {
                    self.audio_track_opened(id, &path);
                    self.source_versions
                        .entry(id)
                        .or_insert_with(|| session.source().cloned());
                }
                self.generation = session.generation();
                self.audio_drained = !session.has_audio();
                self.session = Some(session);
                self.state = if paused {
                    PlaybackState::Paused
                } else {
                    PlaybackState::Playing
                };
            }
            Err(error) => self.fail_with_message(error.to_string(), error.message(self.language())),
        }
        if matches!(self.state, PlaybackState::Playing | PlaybackState::Paused)
            && let Some(resume) = resume
        {
            self.install_resume(resume);
        }
        if self.media_duration.is_none() {
            self.load_duration(path.clone());
        }
        if self.timeline_open {
            self.load_waveform();
        }
        self.refresh_title();
        self.request_redraw();
    }
}
