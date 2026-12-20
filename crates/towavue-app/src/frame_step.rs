use crate::localization;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use towavue_core::{MediaKind, MediaTime, PlaybackGeneration, PlaybackState, TabId};
use towavue_runtime_windows::{FrameStepCache, LatestTask};

use crate::{AppEvent, Application};

#[cfg(test)]
#[path = "audio_step_tests.rs"]
mod audio_tests;
#[cfg(test)]
mod tests;

pub(super) struct FrameSteps {
    worker: LatestTask,
    // Only the existing worker locks this scalar cache; UI cancellation never waits.
    cache: Arc<Mutex<FrameStepCache>>,
    serial: u64,
    pending: Option<Request>,
    queued: VecDeque<bool>,
    // Resolved PTS may precede presentation during rapid, ordered input.
    cursor: Option<MediaTime>,
}

#[derive(Clone, Copy)]
struct Request {
    serial: u64,
    tab: TabId,
    media: u64,
    generation: PlaybackGeneration,
    forward: bool,
}

impl FrameSteps {
    pub fn is_idle(&self) -> bool {
        self.worker.is_idle()
    }

    pub(super) fn position(&self) -> Option<MediaTime> {
        self.cursor
    }

    pub(super) fn holds_frame(&self) -> bool {
        self.cursor.is_some()
    }

    pub(super) fn new() -> std::io::Result<Self> {
        Ok(Self {
            worker: LatestTask::new("towavue-frame-step")?,
            cache: Arc::new(Mutex::new(FrameStepCache::default())),
            serial: 0,
            pending: None,
            queued: VecDeque::new(),
            cursor: None,
        })
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn step_audio(&mut self, forward: bool) {
        if self.media_kind != Some(MediaKind::Audio)
            || !matches!(
                self.state,
                PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Ended
            )
            || self.session.is_none()
            || self.modal_input_blocked()
        {
            return;
        }
        self.cancel_hold_speed();
        let position = self.current_position();
        let step = std::time::Duration::from_millis(10);
        let target = if forward {
            position.saturating_add(step)
        } else {
            position.saturating_sub(step)
        };
        if let Err(error) = self
            .session
            .as_mut()
            .expect("audio session")
            .set_paused(true)
        {
            self.fail_with_message(error.to_string(), error.message(self.language()));
            return;
        }
        if let Some(clock) = &mut self.clock {
            clock.set_paused(true);
        }
        self.state = PlaybackState::Paused;
        self.seek_from_command(target);
    }

    pub(super) fn cancel_frame_steps(&mut self) {
        self.frame_steps.worker.clear();
        self.frame_steps.serial = self.frame_steps.serial.wrapping_add(1);
        self.frame_steps.pending = None;
        self.frame_steps.queued.clear();
        self.frame_steps.cursor = None;
    }

    pub(super) fn step_video_frame(&mut self, forward: bool) {
        let display_language = self.language();
        if self.media_kind != Some(MediaKind::Video)
            || !matches!(
                self.state,
                PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Ended
            )
            || self.modal_input_blocked()
        {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if self.frame_steps.cursor.is_none() {
            if session.video_refresh_pending() || session.current_video_time().is_none() {
                self.set_status(
                    localization::Text::WaitForVideoFrame
                        .in_language(display_language)
                        .into(),
                );
                return;
            }
            self.frame_steps.cursor = session.current_video_time();
        }
        if self.frame_steps.queued.len() + usize::from(self.frame_steps.pending.is_some()) >= 32 {
            self.set_status(
                localization::Text::FrameStepQueueFull
                    .in_language(display_language)
                    .into(),
            );
            return;
        }
        if let Err(error) = session.set_paused(true) {
            self.fail_with_message(error.to_string(), error.message(self.language()));
            return;
        }
        if let Some(clock) = &mut self.clock {
            clock.set_paused(true);
        }
        self.state = PlaybackState::Paused;
        self.frame_steps.queued.push_back(forward);
        self.start_frame_step();
        self.refresh_title();
        self.request_redraw();
    }

    pub(super) fn repeat_video_frame(&mut self, forward: bool) {
        // A held key advances at the completed-frame rate, without accumulating
        // repeats that would keep moving after release. Discrete presses retain
        // their existing ordered queue and are never discarded by this gate.
        if self.frame_steps.pending.is_none()
            && self.frame_steps.queued.is_empty()
            && self.session.as_ref().is_some_and(|session| {
                !session.video_refresh_pending() && session.current_video_time().is_some()
            })
        {
            self.step_video_frame(forward);
        }
    }

    fn start_frame_step(&mut self) {
        let display_language = self.language();
        if self.frame_steps.pending.is_some() {
            return;
        }
        let Some(forward) = self.frame_steps.queued.pop_front() else {
            return;
        };
        let (Some(path), Some(tab), Some(base)) = (
            self.path.clone(),
            self.tabs.active().map(|tab| tab.id),
            self.frame_steps.cursor,
        ) else {
            self.cancel_frame_steps();
            return;
        };
        let plan = match self.history_timeline() {
            Ok(plan) => plan,
            Err(error) => {
                self.cancel_frame_steps();
                self.set_status(error.in_language(self.language()).into());
                return;
            }
        };
        self.frame_steps.serial = self.frame_steps.serial.wrapping_add(1);
        let serial = self.frame_steps.serial;
        self.frame_steps.pending = Some(Request {
            serial,
            tab,
            media: self.media_generation,
            generation: self.generation,
            forward,
        });
        // The sequential playback queue already proves the next distinct PTS.
        // Do not use a seek placeholder, a queued logical cursor, or duplicates.
        if forward
            && let Some(target) = self.session.as_mut().and_then(|session| {
                (!session.video_refresh_pending() && session.current_video_time() == Some(base))
                    .then(|| session.pending_video_time())
                    .flatten()
                    .filter(|target| *target > base)
            })
        {
            (self.notify)(AppEvent::FrameStep(serial, Ok(Some(target))));
            return;
        }
        let notify = Arc::clone(&self.notify);
        let cache = Arc::clone(&self.frame_steps.cache);
        let input = self.media_input_for(Some(tab), &path);
        let track = self.video_preview_track();
        self.frame_steps.worker.submit(move |cancellation| {
            let result = cache
                .lock()
                .expect("frame timestamp cache")
                .adjacent_for_track(input.path(), track, base, forward, plan.as_ref(), &|| {
                    cancellation.is_cancelled()
                })
                .map_err(|error| error.message(display_language));
            if !cancellation.is_cancelled() {
                notify(AppEvent::FrameStep(serial, result));
            }
        });
        self.set_status(
            if forward {
                localization::Text::FindingNextFrame.in_language(display_language)
            } else {
                localization::Text::FindingPreviousFrame.in_language(display_language)
            }
            .into(),
        );
    }

    pub(super) fn finish_frame_step(
        &mut self,
        serial: u64,
        result: Result<Option<MediaTime>, String>,
    ) {
        let display_language = self.language();
        let Some(request) = self
            .frame_steps
            .pending
            .filter(|request| request.serial == serial)
        else {
            return;
        };
        if self.tabs.active().map(|tab| tab.id) != Some(request.tab)
            || self.media_generation != request.media
            || self.generation != request.generation
            || self.state != PlaybackState::Paused
            || self.media_kind != Some(MediaKind::Video)
            || self.session.is_none()
            || self.modal_input_blocked()
            || self.palette_open
        {
            self.cancel_frame_steps();
            return;
        }
        self.frame_steps.pending = None;
        match result {
            Ok(Some(target)) => {
                let queued = std::mem::take(&mut self.frame_steps.queued);
                self.seek_from_command(target);
                if self.state != PlaybackState::Paused || self.generation == request.generation {
                    return;
                }
                self.frame_steps.cursor = Some(target);
                self.frame_steps.queued = queued;
            }
            Ok(None) => self.set_status(
                if request.forward {
                    localization::Text::NoNextFrame.in_language(display_language)
                } else {
                    localization::Text::NoPreviousFrame.in_language(display_language)
                }
                .into(),
            ),
            Err(error) => {
                self.cancel_frame_steps();
                self.set_status(towavue_core::localization::formatted::frame_step_failed(
                    display_language,
                    &error.to_string(),
                ));
                return;
            }
        }
        self.start_frame_step();
        self.request_redraw();
    }
}
