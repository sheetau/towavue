use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};

use thiserror::Error;
use towavue_core::{
    AudioTrackCatalog, AudioTrackId, AudioTrackSelection, EditTimeline, MediaTime,
    PlaybackGeneration, PlaybackRange, TimeRange,
};

#[path = "playback_timeline.rs"]
pub(crate) mod timeline;

#[path = "playback_audio_mix.rs"]
mod audio_mix;

#[cfg(test)]
#[path = "playback_audio_track_tests.rs"]
mod audio_track_tests;

#[cfg(test)]
#[path = "retained_surface_tests.rs"]
mod retained_surface_tests;

use crate::audio::{AudioOutput, AudioOutputError, AudioOutputEvent, AudioOutputSender};
use crate::decode::{
    self, AudioFormat, DecodeOutput, DecodeStream, HardwareVideoFrame, ParallelRuntimeDecodeOutput,
    ParallelSoftwareDecodeOutput, RuntimeDecodeOutput, VideoFrame,
};
use crate::{AdapterLuid, FrameRenderer, GraphicsDevice, RenderError};

#[path = "playback_scrub.rs"]
mod scrub;

const VIDEO_QUEUE_CAPACITY: usize = 2;

#[derive(Default)]
struct DecodeCompletion(AtomicU8);

impl DecodeCompletion {
    const VIDEO: u8 = 1;
    const AUDIO: u8 = 2;

    fn finish(&self, stream: u8) -> bool {
        let previous = self.0.fetch_or(stream, Ordering::AcqRel);
        previous != 3 && previous | stream == 3
    }

    fn restart_video(&self) {
        self.0.fetch_and(!Self::VIDEO, Ordering::AcqRel);
    }

    fn finished(&self) -> bool {
        self.0.load(Ordering::Acquire) == 3
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlaybackEvent {
    VideoReady(PlaybackGeneration),
    AudioReady(PlaybackGeneration),
    DecodePathSelected(PlaybackGeneration, DecodePath),
    DecodeFinished(PlaybackGeneration),
    DeviceRemoved(PlaybackGeneration, String),
    VideoFailed(PlaybackGeneration, crate::PlaybackFailure),
    Failed(PlaybackGeneration, crate::PlaybackFailure),
}

impl PlaybackEvent {
    pub fn generation(&self) -> PlaybackGeneration {
        match self {
            Self::VideoReady(generation)
            | Self::AudioReady(generation)
            | Self::DecodePathSelected(generation, _)
            | Self::DecodeFinished(generation)
            | Self::DeviceRemoved(generation, _)
            | Self::VideoFailed(generation, _)
            | Self::Failed(generation, _) => *generation,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodePath {
    D3d11va,
    Software,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlaybackMetrics {
    pub adapter_luid: AdapterLuid,
    pub hardware_frame_count: u64,
    pub cpu_transfer_count: u64,
    pub presented_frame_count: u64,
    pub dropped_frame_count: u64,
}

struct SharedMetrics {
    hardware_frame_count: AtomicU64,
    cpu_transfer_count: AtomicU64,
    presented_frame_count: AtomicU64,
    dropped_frame_count: AtomicU64,
}

impl SharedMetrics {
    fn reset(&self) {
        self.hardware_frame_count.store(0, Ordering::Relaxed);
        self.cpu_transfer_count.store(0, Ordering::Relaxed);
        self.presented_frame_count.store(0, Ordering::Relaxed);
        self.dropped_frame_count.store(0, Ordering::Relaxed);
    }
}

enum PresentationFrame {
    Software(VideoFrame),
    Hardware(HardwareVideoFrame),
}

struct QueuedVideoFrame {
    frame: PresentationFrame,
    source_time: MediaTime,
    source: Option<Arc<crate::export::frame::FrameSource>>,
}

impl PresentationFrame {
    fn set_time(&mut self, time: MediaTime) {
        match self {
            Self::Software(f) => f.presentation_time = time,
            Self::Hardware(f) => f.presentation_time = time,
        }
    }

    fn presentation_time(&self) -> MediaTime {
        match self {
            Self::Software(frame) => frame.presentation_time,
            Self::Hardware(frame) => frame.presentation_time,
        }
    }
}

#[derive(Debug, Error)]
pub enum PlaybackError {
    #[error("the playback selection exceeds the edited timeline")]
    InvalidSelection,
    #[error("media probing failed: {0}")]
    Probe(#[from] decode::DecodeError),
    #[error("audio output failed: {0}")]
    Audio(#[from] AudioOutputError),
    #[error("the decode thread could not start: {0}")]
    Thread(#[from] std::io::Error),
}

pub struct PlaybackSession {
    path: PathBuf,
    source: Option<crate::FileOperationSource>,
    graphics_device: GraphicsDevice,
    notify: Arc<dyn Fn(PlaybackEvent) + Send + Sync>,
    audio_format: Option<AudioFormat>,
    audio_tracks: AudioTrackCatalog,
    video_tracks: towavue_core::VideoTrackCatalog,
    video_track: Option<towavue_core::VideoTrackId>,
    subtitle_tracks: Vec<towavue_core::SubtitleTrack>,
    audio_selection: AudioTrackSelection,
    audio_output: towavue_core::AudioTrackOutput,
    source_video_frame_rate: Option<f64>,
    source_video_grid_rate: Option<f64>,
    source_video_grid_origin: MediaTime,
    video_rx: Option<Receiver<QueuedVideoFrame>>,
    pending_video: Option<QueuedVideoFrame>,
    // Peeking during a paused scrub moves at most one channel's worth of
    // ready frames here. Normal playback consumes them in the original order.
    scrub_ahead: VecDeque<QueuedVideoFrame>,
    scrub_feed: Option<scrub::Feed>,
    scrub_selection: Option<MediaTime>,
    // Presentation only. Never replace the transport frame used for export.
    scrub_hold: Option<PresentationFrame>,
    current_video: Option<PresentationFrame>,
    // Updated together in advance_pending; retaining the current pixels keeps this
    // original PTS even when their presentation time has been retimed by edits.
    current_video_source_time: MediaTime,
    current_video_source: Option<Arc<crate::export::frame::FrameSource>>,
    current_video_unpresented: bool,
    video_refresh_pending: bool,
    retained_video_position: Option<MediaTime>,
    recovery_frame: Option<(MediaTime, MediaTime)>,
    audio: Option<AudioOutput>,
    video_thread: Option<JoinHandle<Option<decode::ParallelInput>>>,
    video_input: Option<decode::ParallelInput>,
    audio_thread: Option<JoinHandle<Option<decode::PlaybackAudioInput>>>,
    audio_input: Option<decode::PlaybackAudioInput>,
    decode_cancel: Arc<AtomicBool>,
    video_cancel: Arc<AtomicBool>,
    completion: Arc<DecodeCompletion>,
    video_visible: bool,
    video_target: MediaTime,
    adapter_luid: AdapterLuid,
    metrics: Arc<SharedMetrics>,
    generation: PlaybackGeneration,
    video_generation: PlaybackGeneration,
    target: MediaTime,
    paused: bool,
    volume: f32,
    rate: f32,
    range: PlaybackRange,
    timeline: Option<Arc<EditTimeline>>,
    #[cfg(any(test, feature = "presentation-verification"))]
    seek_stage_ms: [f64; 5],
    // Drop after reusable decoder inputs and every other reader. Cleanup of the
    // final retained source must not race native reader handle destruction.
    input_owner: Option<crate::MediaInput>,
}

/// Serializes teardown and the next probe. Replacing a pending request must
/// never discard its cleanup on the caller or join under the mailbox lock.
pub struct PlaybackOpener {
    worker: crate::LatestTask,
    retiring: Arc<std::sync::Mutex<Vec<PlaybackSession>>>,
}

impl PlaybackOpener {
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            worker: crate::LatestTask::new("towavue-playback-open")?,
            retiring: Default::default(),
        })
    }

    pub fn leave(&self, session: Option<PlaybackSession>) {
        self.worker.clear();
        if let Some(mut session) = session {
            session.stop_producers();
            if let Some(audio) = &session.audio {
                audio.request_shutdown();
            }
            self.retiring
                .lock()
                .expect("retiring sessions")
                .push(session);
        }
        if !self.retiring.lock().expect("retiring sessions").is_empty() {
            self.submit(|_| {});
        }
    }

    fn submit(&self, task: impl FnOnce(crate::Cancellation) + Send + 'static) {
        let retiring = Arc::clone(&self.retiring);
        self.worker.submit(move |cancel| {
            let sessions = std::mem::take(&mut *retiring.lock().expect("retiring sessions"));
            drop(sessions);
            if !cancel.is_cancelled() {
                task(cancel);
            }
        });
    }

    pub fn probe(
        &self,
        input: crate::MediaInput,
        selection: AudioTrackSelection,
        audio_output: towavue_core::AudioTrackOutput,
        video_track: Option<towavue_core::VideoTrackId>,
        notify: impl FnOnce(Result<PlaybackProbe, PlaybackError>) + Send + 'static,
    ) {
        self.submit(move |cancel| {
            let result = PlaybackProbe::read(
                input,
                selection,
                audio_output,
                video_track,
                Some(cancel.clone()),
            );
            if !cancel.is_cancelled() {
                notify(result);
            }
        });
    }

    pub fn is_idle(&self) -> bool {
        self.worker.is_idle() && self.retiring.lock().expect("retiring sessions").is_empty()
    }
}

impl Drop for PlaybackOpener {
    fn drop(&mut self) {
        // Join before the renderer goes away. Pending sessions drop here too.
        self.worker.close_and_join();
    }
}

/// No live FFmpeg readers or graphics resources cross the probe boundary.
pub struct PlaybackProbe {
    input: crate::MediaInput,
    source: Option<crate::FileOperationSource>,
    formats: decode::PlaybackFormats,
    selection: AudioTrackSelection,
    audio_output: towavue_core::AudioTrackOutput,
    video_track: Option<towavue_core::VideoTrackId>,
}

impl PlaybackProbe {
    pub fn read(
        input: crate::MediaInput,
        selection: AudioTrackSelection,
        audio_output: towavue_core::AudioTrackOutput,
        video_track: Option<towavue_core::VideoTrackId>,
        cancellation: Option<crate::Cancellation>,
    ) -> Result<Self, PlaybackError> {
        let path = input.path();
        // Capture before probing/starting decoders, never at Save time. Viewing
        // unsupported file identities (e.g. symlinks) remains available.
        let source = crate::FileOperationSource::capture(path).ok();
        let selected = match selection {
            AudioTrackSelection::Track(track) => Some(track),
            AudioTrackSelection::Default | AudioTrackSelection::All => None,
        };
        let formats = decode::probe_playback_formats_cancellable(
            path,
            selected,
            video_track,
            cancellation,
            Some((selection, &audio_output)),
        )?;
        Ok(Self {
            input,
            source,
            formats,
            selection,
            audio_output,
            video_track,
        })
    }
}

impl PlaybackSession {
    /// Keep the original file alive through all decoder restarts and session teardown.
    pub fn open_input(
        input: crate::MediaInput,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        paused: bool,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        Self::open_input_with_audio(
            input,
            graphics_device,
            volume,
            rate,
            range,
            paused,
            AudioTrackSelection::Default,
            Default::default(),
            notify,
        )
    }

    /// Select audio before starting either feed, including retained-tab reopen.
    #[allow(clippy::too_many_arguments)]
    pub fn open_input_with_audio(
        input: crate::MediaInput,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        paused: bool,
        selection: AudioTrackSelection,
        audio_output: towavue_core::AudioTrackOutput,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        Self::open_input_with_tracks(
            input,
            graphics_device,
            volume,
            rate,
            range,
            paused,
            selection,
            audio_output,
            None,
            notify,
        )
    }

    /// Select the source's timed video and audio before starting either feed.
    #[allow(clippy::too_many_arguments)]
    pub fn open_input_with_tracks(
        input: crate::MediaInput,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        paused: bool,
        selection: AudioTrackSelection,
        audio_output: towavue_core::AudioTrackOutput,
        video_track: Option<towavue_core::VideoTrackId>,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        let probe = PlaybackProbe::read(input, selection, audio_output, video_track, None)?;
        Self::start_prepared(
            probe,
            graphics_device,
            volume,
            rate,
            range,
            paused,
            None,
            notify,
        )
    }

    pub fn resume_after_file_operation_input(
        &mut self,
        input: crate::MediaInput,
        position: MediaTime,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        let result = self.resume_after_file_operation(input.path(), position);
        self.input_owner = Some(input);
        result
    }

    /// Detached version of the source opened by this document. Consumers must
    /// retain it across reopens; recapturing later would authorize external edits.
    pub fn source(&self) -> Option<&crate::FileOperationSource> {
        self.source.as_ref()
    }

    pub fn open(
        path: &Path,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        Self::open_with_pause(path, graphics_device, volume, rate, range, false, notify)
    }

    /// Prime bounded video/audio queues without starting transport. Pause is sent
    /// before either decoder starts, so no decoded audio can race the pause.
    pub fn open_paused(
        path: &Path,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        Self::open_with_pause(path, graphics_device, volume, rate, range, true, notify)
    }

    fn open_with_pause(
        path: &Path,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        paused: bool,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        Self::open_with_audio(
            path,
            graphics_device,
            volume,
            rate,
            range,
            paused,
            AudioTrackSelection::Default,
            Default::default(),
            notify,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_with_audio(
        path: &Path,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        paused: bool,
        selection: AudioTrackSelection,
        audio_output: towavue_core::AudioTrackOutput,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        Self::open_input_with_tracks(
            crate::MediaInput::new(path.to_owned()),
            graphics_device,
            volume,
            rate,
            range,
            paused,
            selection,
            audio_output,
            None,
            notify,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_prepared(
        probe: PlaybackProbe,
        graphics_device: GraphicsDevice,
        volume: f32,
        rate: f32,
        range: PlaybackRange,
        paused: bool,
        initial: Option<(MediaTime, Option<EditTimeline>)>,
        notify: impl Fn(PlaybackEvent) + Send + Sync + 'static,
    ) -> Result<Self, PlaybackError> {
        let PlaybackProbe {
            input,
            source,
            formats,
            selection,
            audio_output,
            video_track,
        } = probe;
        let path = input.path();
        let decode::PlaybackFormats {
            audio_format,
            source_video_frame_rate,
            source_video_grid_rate,
            source_video_grid_origin,
            audio_tracks,
            video_tracks,
            subtitle_tracks,
        } = formats;
        let adapter_luid = graphics_device.adapter_luid();
        let metrics = Arc::new(SharedMetrics {
            hardware_frame_count: AtomicU64::new(0),
            cpu_transfer_count: AtomicU64::new(0),
            presented_frame_count: AtomicU64::new(0),
            dropped_frame_count: AtomicU64::new(0),
        });
        let mut session = Self {
            path: path.to_owned(),
            source,
            input_owner: Some(input),
            graphics_device,
            notify: Arc::new(notify),
            audio_format,
            audio_tracks,
            video_tracks,
            video_track,
            subtitle_tracks,
            audio_selection: selection,
            audio_output,
            source_video_frame_rate,
            source_video_grid_rate,
            source_video_grid_origin,
            video_rx: None,
            pending_video: None,
            scrub_ahead: VecDeque::new(),
            scrub_feed: None,
            scrub_selection: None,
            scrub_hold: None,
            current_video: None,
            current_video_source_time: MediaTime::ZERO,
            current_video_source: None,
            current_video_unpresented: false,
            video_refresh_pending: true,
            retained_video_position: None,
            recovery_frame: None,
            audio: None,
            video_thread: None,
            video_input: None,
            audio_thread: None,
            audio_input: None,
            decode_cancel: Arc::new(AtomicBool::new(false)),
            video_cancel: Arc::new(AtomicBool::new(false)),
            completion: Arc::new(DecodeCompletion::default()),
            video_visible: true,
            video_target: range.start,
            adapter_luid,
            metrics,
            generation: PlaybackGeneration::INITIAL,
            video_generation: PlaybackGeneration::INITIAL,
            target: range.start,
            paused,
            volume,
            rate: rate.clamp(0.25, 4.0).max(0.25),
            range,
            timeline: None,
            #[cfg(any(test, feature = "presentation-verification"))]
            seek_stage_ms: [0.0; 5],
        };
        // A resume is the first pipeline. Starting at zero and immediately
        // seeking would join decoders still inside their first input open.
        match initial {
            Some((target, Some(plan))) => {
                session.seek_with_timeline(target, rate, plan, paused)?;
            }
            Some((target, None)) => {
                session.seek_with_edits(target, rate, range, paused)?;
            }
            None => session.start_pipeline()?,
        }
        if session
            .source
            .as_ref()
            .is_some_and(|source| source.verify().is_err())
        {
            session.source = None;
        }
        Ok(session)
    }

    pub fn generation(&self) -> PlaybackGeneration {
        self.generation
    }

    #[cfg(test)]
    pub(crate) fn seek_stage_ms(&self) -> [f64; 5] {
        self.seek_stage_ms
    }

    /// Synchronous seek stages for the explicit presentation probe, in milliseconds:
    /// output retirement, video join, audio join, output startup, producer startup.
    #[cfg(feature = "presentation-verification")]
    pub fn verification_seek_stages(&self) -> [f64; 5] {
        self.seek_stage_ms
    }

    /// Check this session's stream generation after the caller checks session identity.
    pub fn accepts_event(&self, event: &PlaybackEvent) -> bool {
        let generation = match event {
            PlaybackEvent::VideoReady(_)
            | PlaybackEvent::DecodePathSelected(..)
            | PlaybackEvent::DeviceRemoved(..)
            | PlaybackEvent::VideoFailed(..) => self.video_generation,
            _ => self.generation,
        };
        event.generation() == generation
    }

    pub fn seek(&mut self, target: MediaTime) -> Result<PlaybackGeneration, PlaybackError> {
        #[cfg(feature = "presentation-verification")]
        crate::record_burst(
            crate::BurstEvent::PlaybackSeekStage,
            self.generation.next().value(),
            Some(&self.path),
            [0, target.as_nanoseconds() as u64, 0],
        );
        // Keep the transport frame and any distinct displayed scrub preview
        // across a same-device re-prime until advance_pending.
        // Its owned AVFrame/texture or RGBA buffer remains valid while the worker stops;
        // do not copy pixels or treat this old frame as the new generation's seek result.
        let (held, preview) = if self
            .timeline
            .as_ref()
            .is_some_and(|plan| plan.spans().is_empty())
        {
            (None, None)
        } else {
            let preview = self.take_scrub_preview();
            (self.current_video.take(), preview)
        };
        let next_generation = self.generation.next();
        let next_target = self
            .timeline
            .as_ref()
            .map_or(target, |plan| {
                target
                    .min(self.range.end.unwrap_or(plan.duration()))
                    .max(self.range.start)
            })
            .max(MediaTime::ZERO);
        let reprime = self
            .timeline
            .as_ref()
            .is_none_or(|plan| !plan.spans().is_empty())
            .then_some((next_target, next_generation));
        self.stop_pipeline_for_seek(reprime);
        self.current_video = held;
        self.scrub_hold = preview;
        #[cfg(feature = "presentation-verification")]
        crate::record_burst(
            crate::BurstEvent::PlaybackSeekStage,
            self.generation.next().value(),
            Some(&self.path),
            [1, target.as_nanoseconds() as u64, 0],
        );
        self.generation = next_generation;
        self.target = next_target;
        self.metrics.reset();
        self.start_pipeline()?;
        #[cfg(feature = "presentation-verification")]
        crate::record_burst(
            crate::BurstEvent::PlaybackSeekStage,
            self.generation.value(),
            Some(&self.path),
            [2, self.target.as_nanoseconds() as u64, 0],
        );
        Ok(self.generation)
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    pub fn video_tracks(&self) -> &towavue_core::VideoTrackCatalog {
        &self.video_tracks
    }

    pub fn video_selection(&self) -> Option<towavue_core::VideoTrackId> {
        self.video_track
    }

    /// Prepare the caller's immediately following seek. Validate first, then
    /// discard the old picture; a previous track must never become a seek hold.
    /// The seek joins existing feeds before selecting a new worker-owned input.
    pub fn configure_video_track(
        &mut self,
        track: Option<towavue_core::VideoTrackId>,
    ) -> Result<(), PlaybackError> {
        if self.video_track == track {
            return Ok(());
        }
        let formats =
            decode::probe_playback_formats_with_video(&self.path, self.audio_track(), track)?;
        self.video_track = track;
        self.video_tracks = formats.video_tracks;
        self.source_video_frame_rate = formats.source_video_frame_rate;
        self.source_video_grid_rate = formats.source_video_grid_rate;
        self.source_video_grid_origin = formats.source_video_grid_origin;
        self.current_video = None;
        self.current_video_source = None;
        self.current_video_unpresented = false;
        self.recovery_frame = None;
        Ok(())
    }

    pub fn audio_tracks(&self) -> &AudioTrackCatalog {
        &self.audio_tracks
    }

    pub fn subtitle_tracks(&self) -> &[towavue_core::SubtitleTrack] {
        &self.subtitle_tracks
    }

    /// The explicit single-track choice, if any. Use audio_selection to distinguish
    /// all-track preview from the source's default selection.
    pub fn audio_track(&self) -> Option<AudioTrackId> {
        match self.audio_selection {
            AudioTrackSelection::Track(id) => Some(id),
            AudioTrackSelection::Default | AudioTrackSelection::All => None,
        }
    }

    pub fn audio_selection(&self) -> AudioTrackSelection {
        self.audio_selection
    }

    /// Validate before retiring the active pipeline; switching retains the edit
    /// plan, range, rate, volume and paused state and uses the ordinary seek owner.
    pub fn set_audio_track_at(
        &mut self,
        target: MediaTime,
        track: Option<AudioTrackId>,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        self.set_audio_selection_at(
            target,
            track.map_or(AudioTrackSelection::Default, AudioTrackSelection::Track),
        )
    }

    pub fn set_audio_selection_at(
        &mut self,
        target: MediaTime,
        selection: AudioTrackSelection,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        if self.audio_selection == selection {
            return Ok(self.generation);
        }
        let format = self.output_format(selection, &self.audio_output)?;
        self.audio_selection = selection;
        self.audio_format = format;
        self.seek(target)
    }

    pub fn audio_output(&self) -> &towavue_core::AudioTrackOutput {
        &self.audio_output
    }

    /// Prepare output inclusion for the caller's immediately following seek.
    /// The seek retires/reprimes the old WASAPI owner before starting new feeds.
    pub fn configure_audio_output(
        &mut self,
        output: towavue_core::AudioTrackOutput,
    ) -> Result<(), PlaybackError> {
        if self.audio_output != output {
            let format = self.output_format(self.audio_selection, &output)?;
            self.audio_format = format;
            self.audio_output = output;
        }
        Ok(())
    }

    fn output_format(
        &self,
        selection: AudioTrackSelection,
        output: &towavue_core::AudioTrackOutput,
    ) -> Result<Option<AudioFormat>, PlaybackError> {
        let track = match selection {
            AudioTrackSelection::Track(id) => Some(id),
            AudioTrackSelection::Default => self.audio_tracks.preferred,
            AudioTrackSelection::All => self
                .audio_tracks
                .tracks
                .iter()
                .find(|track| output.is_enabled(track.id))
                .map(|track| track.id),
        };
        if let Some(id) = track {
            // Validate explicit selection even if its output is disabled.
            let format = decode::probe_audio_track_format(&self.path, Some(id))?;
            Ok(output.is_enabled(id).then_some(format).flatten())
        } else {
            Ok(None)
        }
    }

    /// Change transport speed without replacing the edit plan or audition bounds.
    pub fn set_rate_at(
        &mut self,
        target: MediaTime,
        rate: f32,
        paused: bool,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        self.rate = rate.clamp(0.25, 4.0).max(0.25);
        self.paused = paused;
        self.seek(target)
    }

    pub fn range(&self) -> PlaybackRange {
        self.range
    }

    pub fn target(&self) -> MediaTime {
        self.target
    }

    pub fn range_end(&self) -> Option<MediaTime> {
        if let Some(plan) = &self.timeline {
            return Some(
                self.range
                    .end
                    .unwrap_or(plan.duration())
                    .min(plan.duration()),
            );
        }
        self.range
            .contains(self.target)
            .then_some(self.range.end)
            .flatten()
    }

    pub fn seek_with_edits(
        &mut self,
        target: MediaTime,
        rate: f32,
        range: PlaybackRange,
        pause: bool,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        self.timeline = None;
        self.rate = rate.clamp(0.25, 4.0).max(0.25);
        self.range = range;
        // Seek may require pausing, but resuming remains an explicit control.
        self.paused |= pause;
        self.seek(target)
    }

    pub fn timeline(&self) -> Option<&EditTimeline> {
        self.timeline.as_deref()
    }

    /// All positions and returned frame/audio timestamps use the edited axis while a plan is active.
    pub fn seek_with_timeline(
        &mut self,
        target: MediaTime,
        rate: f32,
        plan: EditTimeline,
        pause: bool,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        self.seek_with_timeline_selection(target, rate, plan, None, pause)
    }

    /// Limit playback without trimming the retained plan or changing its edited coordinates.
    pub fn seek_with_timeline_selection(
        &mut self,
        target: MediaTime,
        rate: f32,
        plan: EditTimeline,
        selection: Option<TimeRange>,
        pause: bool,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        if selection.is_some_and(|range| range.end() > plan.duration()) {
            return Err(PlaybackError::InvalidSelection);
        }
        self.rate = rate.clamp(0.25, 4.0).max(0.25);
        self.range = PlaybackRange {
            start: selection.map_or(MediaTime::ZERO, TimeRange::start),
            end: Some(selection.map_or(plan.duration(), TimeRange::end)),
        };
        self.timeline = Some(Arc::new(plan));
        self.paused |= pause;
        self.seek(target)
    }

    pub fn replace_graphics_device(
        &mut self,
        graphics_device: GraphicsDevice,
        target: MediaTime,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        let recovery_frame = self
            .recovery_frame
            .filter(|(position, _)| self.paused && *position == target);
        self.stop_pipeline();
        self.adapter_luid = graphics_device.adapter_luid();
        self.graphics_device = graphics_device;
        self.generation = self.generation.next();
        self.target = self
            .timeline
            .as_ref()
            .map_or(target, |plan| {
                target
                    .min(self.range.end.unwrap_or(plan.duration()))
                    .max(self.range.start)
            })
            .max(MediaTime::ZERO);
        self.metrics.reset();
        self.recovery_frame = recovery_frame.filter(|(position, _)| *position == self.target);
        self.start_pipeline()?;
        Ok(self.generation)
    }

    /// Quiesce the old device before its window surface is released.
    /// `position` is the current transport clock, not a new seek target.
    pub fn suspend_for_graphics_recovery(&mut self, position: MediaTime) {
        let recovery_frame = self.video_recovery_frame(position);
        self.stop_pipeline();
        self.recovery_frame = recovery_frame;
    }

    fn video_recovery_frame(&self, position: MediaTime) -> Option<(MediaTime, MediaTime)> {
        // Keep only timestamps, never a texture from a removed device. A paused
        // clock can lie between frames; seeking at the clock would advance a frame.
        self.recovery_frame
            .filter(|(saved, _)| *saved == position)
            .or_else(|| {
                // A displayed seek placeholder is not the new target's paused frame.
                // A hidden tab may still own an exact frame for its retained clock.
                (self.paused
                    && (!self.video_refresh_pending
                        || self.retained_video_position == Some(position)))
                .then(|| self.current_video_time().map(|frame| (position, frame)))
                .flatten()
            })
    }

    /// Release all file readers, including reusable video and audio demux inputs,
    /// before an accepted filesystem mutation. The device and transport settings stay.
    pub fn suspend_for_file_operation(&mut self, position: MediaTime) {
        let recovery_frame = self.video_recovery_frame(position);
        // Unlike device recovery, a file operation keeps the same healthy device.
        // The owned RGBA/AVFrame surface and detached source stamp hold no file
        // reader. Retain them across the joined producer shutdown for painting.
        let held = self.current_video.take();
        self.stop_pipeline();
        self.current_video = held;
        self.recovery_frame = recovery_frame;
        self.video_input = None;
        self.audio_input = None;
    }

    /// Resume the same content after a confirmed move, or the original path after
    /// failure. The caller preserves the transport clock and checks mutation identity.
    pub fn resume_after_file_operation(
        &mut self,
        path: &Path,
        position: MediaTime,
    ) -> Result<PlaybackGeneration, PlaybackError> {
        self.path = path.to_owned();
        self.video_input = None;
        self.audio_input = None;
        let held = self.current_video.take();
        let result = self.replace_graphics_device(self.graphics_device.clone(), position);
        self.current_video = held;
        result
    }

    fn start_pipeline(&mut self) -> Result<(), PlaybackError> {
        #[cfg(feature = "presentation-verification")]
        if std::env::var_os("TOWAVUE_SEEK_FAILURE_TRACE").is_some() {
            crate::diagnostic!(
                "SEEK_PIPELINE generation={} target_ns={} paused={} rate={} retained_audio={}",
                self.generation.value(),
                self.target.as_nanoseconds(),
                self.paused,
                self.rate,
                self.audio_input.is_some()
            );
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        let stage = std::time::Instant::now();
        if self
            .timeline
            .as_ref()
            .is_some_and(|plan| plan.spans().is_empty())
        {
            self.audio_input = None;
            self.completion = Arc::new(DecodeCompletion::default());
            self.completion.finish(DecodeCompletion::VIDEO);
            self.completion.finish(DecodeCompletion::AUDIO);
            self.video_refresh_pending = false;
            (self.notify)(PlaybackEvent::DecodeFinished(self.generation));
            return Ok(());
        }
        let audio = if let Some(audio) = self.audio.take() {
            Some(audio)
        } else {
            self.audio_format
                .map(|format| {
                    let notify = Arc::clone(&self.notify);
                    let generation = self.generation;
                    AudioOutput::start_queued_with_rates(
                        format,
                        self.target,
                        self.volume,
                        self.rate,
                        if self.timeline.is_some() {
                            1.0
                        } else {
                            self.rate
                        },
                        move || {
                            notify(PlaybackEvent::AudioReady(generation));
                        },
                    )
                })
                .transpose()?
        };
        if self.paused
            && let Some(audio) = &audio
        {
            audio.set_paused(true)?;
        }
        self.audio = audio;
        if self.audio.is_none() {
            self.audio_input = None;
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        {
            self.seek_stage_ms[3] = stage.elapsed().as_secs_f64() * 1000.0;
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        let stage = std::time::Instant::now();
        self.decode_cancel = Arc::new(AtomicBool::new(false));
        self.completion = Arc::new(DecodeCompletion::default());
        if self.audio.is_none() {
            self.completion.finish(DecodeCompletion::AUDIO);
        }
        let video_target = self.recovery_frame.map_or(self.target, |(_, frame)| frame);
        if self.video_visible
            && let Err(error) = self.start_video(video_target)
        {
            self.stop_pipeline();
            return Err(error);
        }
        if let Some(audio) = self.audio.as_ref().map(AudioOutput::sender) {
            let timeline = self.timeline.clone();
            let rate = self.rate;
            let format = self.audio_format.expect("started audio output");
            let selection = self.audio_selection;
            let tracks: Vec<_> = if selection == AudioTrackSelection::All {
                self.audio_tracks
                    .tracks
                    .iter()
                    .filter(|track| self.audio_output.is_enabled(track.id))
                    .map(|track| track.id)
                    .collect()
            } else {
                Vec::new()
            };
            let path = self.path.clone();
            let target = self.target;
            let end = self.range_end();
            let cancelled = Arc::clone(&self.decode_cancel);
            let completion = Arc::clone(&self.completion);
            let notify = Arc::clone(&self.notify);
            let generation = self.generation;
            let mut input = self.audio_input.take().filter(|input| {
                timeline.is_none()
                    && match selection {
                        AudioTrackSelection::Default => input.matches_track(None),
                        AudioTrackSelection::Track(track) => input.matches_track(Some(track)),
                        AudioTrackSelection::All => false,
                    }
            });
            match thread::Builder::new()
                .name("towavue-audio-feed".into())
                .spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let source = match selection {
                            AudioTrackSelection::Default => timeline::AudioSource::Track(None),
                            AudioTrackSelection::Track(track) => {
                                timeline::AudioSource::Track(Some(track))
                            }
                            AudioTrackSelection::All => timeline::AudioSource::All(&tracks),
                        };
                        if let Some(plan) = timeline {
                            timeline::decode_audio_source(
                                &path,
                                source,
                                &plan,
                                target,
                                end,
                                rate,
                                format,
                                decode::AudioSeekPolicy::Playback,
                                &cancelled,
                                |chunk| audio.push(chunk).is_ok(),
                            )?;
                            audio
                                .finish()
                                .map_err(|_| decode::DecodeError::ConsumerClosed)
                        } else if let timeline::AudioSource::Track(track) = source {
                            if input.is_none() {
                                input =
                                    Some(decode::PlaybackAudioInput::open(&path, track, &|| {
                                        cancelled.load(Ordering::Relaxed)
                                    })?);
                            }
                            run_audio_decode(
                                input.as_mut().expect("opened audio input"),
                                &audio,
                                target,
                                end,
                                rate,
                                &cancelled,
                            )
                        } else {
                            audio_mix::decode(
                                &path,
                                &tracks,
                                target,
                                end,
                                format,
                                if rate == 1.0 {
                                    decode::AudioSeekPolicy::Playback
                                } else {
                                    decode::AudioSeekPolicy::Exact
                                },
                                &|| cancelled.load(Ordering::Relaxed),
                                |chunk| audio.push(chunk).is_ok(),
                            )?;
                            audio
                                .finish()
                                .map_err(|_| decode::DecodeError::ConsumerClosed)
                        }
                    }))
                    .unwrap_or(Err(decode::DecodeError::WorkerPanicked));
                    if cancelled.load(Ordering::Relaxed) {
                        // Only an interrupted, otherwise valid feed hands its
                        // input back. Natural completion closes the file below;
                        // errors discard both the input and its probe proof.
                        return match result {
                            Ok(()) | Err(decode::DecodeError::ConsumerClosed) => input,
                            Err(_) => None,
                        };
                    }
                    let completed = result.is_ok();
                    match result {
                        Ok(()) if completion.finish(DecodeCompletion::AUDIO) => {
                            notify(PlaybackEvent::DecodeFinished(generation));
                        }
                        Ok(()) | Err(decode::DecodeError::ConsumerClosed) => {}
                        Err(error) => notify(PlaybackEvent::Failed(generation, error.into())),
                    }
                    if completed {
                        input.and_then(decode::PlaybackAudioInput::release_completed)
                    } else {
                        None
                    }
                }) {
                Ok(thread) => self.audio_thread = Some(thread),
                Err(error) => {
                    self.stop_pipeline();
                    return Err(error.into());
                }
            }
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        {
            self.seek_stage_ms[4] = stage.elapsed().as_secs_f64() * 1000.0;
        }
        Ok(())
    }

    fn start_video(&mut self, target: MediaTime) -> Result<(), PlaybackError> {
        let target = self
            .timeline
            .as_ref()
            .map_or(target, |plan| {
                target
                    .min(self.range.end.unwrap_or(plan.duration()))
                    .max(self.range.start)
            })
            .max(MediaTime::ZERO);
        self.video_target = target;
        self.completion.restart_video();
        let (video_tx, video_rx) = mpsc::sync_channel(VIDEO_QUEUE_CAPACITY);
        let path = self.path.clone();
        let graphics_device = self.graphics_device.clone();
        let notify = Arc::clone(&self.notify);
        let metrics = Arc::clone(&self.metrics);
        let generation = self.generation;
        let video_generation = self.video_generation;
        let end = self.range_end();
        self.video_cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&self.video_cancel);
        let completion = Arc::clone(&self.completion);
        let video_track = self.video_track;
        let mut input = self.video_input.take();
        let timeline = self.timeline.clone();
        let video_thread = thread::Builder::new()
            .name("towavue-video-feed".to_owned())
            .spawn(move || {
                let result = (|| {
                    if input
                        .as_ref()
                        .is_none_or(|input| !input.matches_video_track(video_track))
                    {
                        input = Some(decode::ParallelInput::open_tracked_video_track(
                            &path,
                            video_track,
                            &|| cancelled.load(Ordering::Relaxed),
                        )?);
                    }
                    if let Some(plan) = timeline {
                        for segment in timeline::segments(&plan, target, true, end) {
                            run_video_decode(
                                input.as_mut().expect("opened video input"),
                                &graphics_device,
                                &video_tx,
                                &metrics,
                                video_generation,
                                segment.source_target(target),
                                Some(segment.source_end()),
                                Some(segment),
                                &cancelled,
                                notify.as_ref(),
                            )?;
                        }
                        Ok(())
                    } else {
                        run_video_decode(
                            input.as_mut().expect("opened video input"),
                            &graphics_device,
                            &video_tx,
                            &metrics,
                            video_generation,
                            target,
                            end,
                            None,
                            &cancelled,
                            notify.as_ref(),
                        )
                    }
                })();
                if cancelled.load(Ordering::Relaxed) {
                    return input;
                }
                match result {
                    Ok(()) if completion.finish(DecodeCompletion::VIDEO) => {
                        notify(PlaybackEvent::DecodeFinished(generation));
                    }
                    Ok(()) | Err(decode::DecodeError::ConsumerClosed) => {}
                    Err(error) => match graphics_device.device_removed_reason() {
                        Some(reason) => {
                            notify(PlaybackEvent::DeviceRemoved(video_generation, reason))
                        }
                        None => notify(PlaybackEvent::VideoFailed(video_generation, error.into())),
                    },
                }
                input
            })?;
        self.video_rx = Some(video_rx);
        self.video_thread = Some(video_thread);
        self.recovery_frame = None;
        Ok(())
    }

    fn stop_producers(&mut self) {
        self.decode_cancel.store(true, Ordering::Relaxed);
        // Stop both producers before joining either side. Dropping the bounded
        // video receiver releases a blocked sender while WASAPI shuts down.
        self.video_cancel.store(true, Ordering::Relaxed);
        self.video_rx.take();
    }

    fn stop_pipeline(&mut self) {
        self.stop_pipeline_for_seek(None);
    }

    fn stop_pipeline_for_seek(&mut self, reprime: Option<(MediaTime, PlaybackGeneration)>) {
        #[cfg(any(test, feature = "presentation-verification"))]
        let stage = std::time::Instant::now();
        self.recovery_frame = None;
        self.stop_producers();
        // A live same-format seek can reset on the existing native owner.
        // The acknowledgement includes old receiver release before producer
        // join. Other stops and every rejected reset keep shutdown/recreate.
        let reused =
            reprime
                .zip(self.audio_format)
                .is_some_and(|((target, generation), format)| {
                    let notify = Arc::clone(&self.notify);
                    self.audio.as_mut().is_some_and(|audio| {
                        audio
                            .reprime(
                                format,
                                target,
                                self.volume,
                                self.rate,
                                if self.timeline.is_some() {
                                    1.0
                                } else {
                                    self.rate
                                },
                                self.paused,
                                move || notify(PlaybackEvent::AudioReady(generation)),
                            )
                            .is_ok()
                    })
                });
        if !reused {
            self.audio.take();
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        {
            self.seek_stage_ms[0] = stage.elapsed().as_secs_f64() * 1000.0;
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        let stage = std::time::Instant::now();
        self.stop_video(false);
        #[cfg(any(test, feature = "presentation-verification"))]
        {
            self.seek_stage_ms[1] = stage.elapsed().as_secs_f64() * 1000.0;
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        let stage = std::time::Instant::now();
        if let Some(thread) = self.audio_thread.take() {
            self.audio_input = thread.join().ok().flatten();
        }
        #[cfg(any(test, feature = "presentation-verification"))]
        {
            self.seek_stage_ms[2] = stage.elapsed().as_secs_f64() * 1000.0;
        }
    }

    fn stop_video(&mut self, retain_frame: bool) {
        self.video_generation = self.video_generation.next();
        self.video_cancel.store(true, Ordering::Relaxed);
        self.pending_video.take();
        self.scrub_ahead.clear();
        self.scrub_hold = None;
        self.end_scrub_preview();
        if !retain_frame {
            self.current_video.take();
            self.retained_video_position = None;
        }
        self.current_video_unpresented = false;
        self.video_refresh_pending = true;
        self.video_rx.take();
        if let Some(thread) = self.video_thread.take() {
            self.video_input = thread.join().ok().flatten();
        }
    }

    /// Suspend video decode while leaving the audio producer, output, and clock intact.
    /// On return, the caller supplies its current source position, including paused state.
    pub fn set_video_visible(
        &mut self,
        visible: bool,
        position: MediaTime,
    ) -> Result<(), PlaybackError> {
        if self
            .timeline
            .as_ref()
            .is_some_and(|plan| plan.spans().is_empty())
        {
            self.video_visible = visible;
            self.video_refresh_pending = false;
            return Ok(());
        }
        if self.video_visible == visible {
            return Ok(());
        }
        if !visible {
            if !self.video_refresh_pending && self.current_video.is_some() {
                self.retained_video_position = Some(position);
            } else if self.retained_video_position != Some(position) {
                self.retained_video_position = None;
            }
        }
        let target = if visible
            && self.paused
            && let Some((_, frame)) = self.recovery_frame.filter(|(saved, _)| *saved == position)
        {
            frame
        } else if visible && self.paused && self.retained_video_position == Some(position) {
            // Preserve the exact paused frame, even when its timestamp differs from the clock.
            self.current_video
                .as_ref()
                .map_or(position, PresentationFrame::presentation_time)
        } else {
            position
        };
        self.stop_video(true);
        if !visible
            && let Some(PresentationFrame::Hardware(frame)) = &mut self.current_video
            && let Err(error) = frame.retain_surface(&self.graphics_device)
        {
            crate::diagnostic!(
                "towavue: retaining original video surface after copy failure: {error}"
            );
        }
        self.completion.restart_video();
        self.video_visible = false;
        if visible {
            self.start_video(target.max(MediaTime::ZERO))?;
            self.video_visible = true;
        }
        Ok(())
    }

    /// DecodeFinished is a wake-up; visibility changes can invalidate an already queued one.
    pub fn decode_finished(&self) -> bool {
        self.completion.finished()
    }

    pub fn pending_video_time(&mut self) -> Option<MediaTime> {
        if self.pending_video.is_none() {
            self.pending_video = self
                .scrub_ahead
                .pop_front()
                .or_else(|| self.video_rx.as_ref()?.try_recv().ok());
        }
        self.pending_video
            .as_ref()
            .map(|queued| queued.frame.presentation_time())
    }

    /// Pick in edited presentation time. Never wait for decode, seek, or advance
    /// transport. The scalar result is valid only for this paused presentation.
    pub fn ready_scrub_time(&mut self, target: MediaTime) -> Option<MediaTime> {
        if !self.paused || self.video_refresh_pending {
            return None;
        }
        let current = self.current_video_time()?;
        if current == target {
            return Some(current);
        }
        if target > current
            && self.pending_video_time().is_some()
            && let Some(rx) = &self.video_rx
        {
            while self.scrub_ahead.len() < VIDEO_QUEUE_CAPACITY {
                let Ok(frame) = rx.try_recv() else { break };
                self.scrub_ahead.push_back(frame);
            }
        }
        let mut nearest = current;
        let mut distance = current.as_nanoseconds().abs_diff(target.as_nanoseconds());
        let mut previous = current;
        let mut interval = None;
        for queued in self.pending_video.iter().chain(&self.scrub_ahead) {
            let time = queued.frame.presentation_time();
            if !self.matches_current_geometry(&queued.frame) {
                continue;
            }
            let delta = time.as_nanoseconds().abs_diff(target.as_nanoseconds());
            if delta < distance {
                distance = delta;
                nearest = time;
            }
            if time > previous {
                interval = Some(time.as_nanoseconds().abs_diff(previous.as_nanoseconds()));
            }
            previous = time;
            if time >= target {
                break;
            }
        }
        // Use actual adjacent PTS spacing for VFR and stretched segments. Near
        // the ends without a pair, use the nominal rate. Never bridge long gaps.
        let step =
            interval.unwrap_or_else(|| (1e9 / self.source_video_frame_rate.unwrap_or(30.)) as u64);
        (distance <= step.saturating_mul(2).clamp(40_000_000, 150_000_000)).then_some(nearest)
    }

    fn matches_current_geometry(&self, frame: &PresentationFrame) -> bool {
        let (geometry, orientation) = match frame {
            PresentationFrame::Software(f) => ((f.width, f.height, f.pixel_aspect), f.orientation),
            PresentationFrame::Hardware(f) => ((f.width, f.height, f.pixel_aspect), f.orientation),
        };
        Some(geometry) == self.video_geometry() && Some(orientation) == self.video_orientation()
    }

    pub fn advance_pending(&mut self) -> bool {
        let Some(queued) = self.pending_video.take() else {
            return false;
        };
        #[cfg(feature = "presentation-verification")]
        crate::record_burst(
            crate::BurstEvent::VideoFrameAdvanced,
            self.generation.value(),
            Some(&self.path),
            [
                queued.frame.presentation_time().as_nanoseconds() as u64,
                self.target.as_nanoseconds() as u64,
                self.video_generation.value(),
            ],
        );
        self.scrub_hold = None;
        self.current_video = Some(queued.frame);
        self.current_video_source_time = queued.source_time;
        self.current_video_source = queued.source;
        self.current_video_unpresented = true;
        self.video_refresh_pending = false;
        true
    }

    /// A retained frame is drawable, but is not the result for the resumed position.
    pub fn video_refresh_pending(&self) -> bool {
        self.video_refresh_pending
    }

    pub fn current_video_time(&self) -> Option<MediaTime> {
        self.current_video
            .as_ref()
            .map(PresentationFrame::presentation_time)
    }

    /// Original-source PTS of the current pixels, not the playback clock or an
    /// inverse mapping of rounded edited time. A held seek preview keeps its PTS;
    /// consult video_refresh_pending when a caller requires the new seek result.
    pub fn current_source_video_time(&self) -> Option<MediaTime> {
        self.current_video
            .as_ref()
            .map(|_| self.current_video_source_time)
    }

    /// Capture the current pixels' source identity without IO or retaining native
    /// frames. A held seek preview retains its old identity, just like its PTS.
    /// Unverifiable sources remain playable but cannot be exported by timestamp.
    pub fn current_video_snapshot(&self) -> Option<crate::VideoFrameSnapshot> {
        Some(crate::VideoFrameSnapshot {
            time: self.current_source_video_time()?,
            source: Arc::clone(self.current_video_source.as_ref()?),
            track: self.video_track.or(self.video_tracks.preferred),
        })
    }

    /// Source stream metadata, independent of listening/playback speed or GPU
    /// presentation throughput. Uses the stream's reported average when available.
    pub fn source_video_frame_rate(&self) -> Option<f64> {
        self.source_video_frame_rate
    }

    /// Base timestamp grid reported by the source, distinct from average FPS.
    pub fn source_video_grid_rate(&self) -> Option<f64> {
        self.source_video_grid_rate
    }

    /// Video stream start on the same normalized time axis as decoded frame PTS.
    pub fn source_video_grid_origin(&self) -> MediaTime {
        self.source_video_grid_origin
    }

    pub fn video_geometry(&self) -> Option<(u32, u32, f32)> {
        Some(match self.current_video.as_ref()? {
            PresentationFrame::Software(frame) => (frame.width, frame.height, frame.pixel_aspect),
            PresentationFrame::Hardware(frame) => (frame.width, frame.height, frame.pixel_aspect),
        })
    }

    pub fn video_orientation(&self) -> Option<crate::VideoOrientation> {
        Some(match self.current_video.as_ref()? {
            PresentationFrame::Software(frame) => frame.orientation,
            PresentationFrame::Hardware(frame) => frame.orientation,
        })
    }

    pub fn draw_current(
        &mut self,
        renderer: &mut FrameRenderer,
        destination: egui::Rect,
        uv: [towavue_core::UnitPoint; 4],
    ) -> Result<bool, RenderError> {
        self.draw_current_plan(renderer, destination, uv, None)
    }

    /// Renders source orientation and ordered visual edits on the shared GPU device.
    /// `uv` is a display-only crop of the final raster, not a source-space transform.
    /// The caller fits `destination` using the edited dimensions and pixel aspect.
    pub fn draw_current_edited(
        &mut self,
        renderer: &mut FrameRenderer,
        destination: egui::Rect,
        uv: [towavue_core::UnitPoint; 4],
        operations: &[towavue_core::EditOperation],
    ) -> Result<bool, RenderError> {
        let Some((width, height, aspect)) = self.video_geometry() else {
            return Ok(false);
        };
        let plan = crate::renderer::raster::Plan::new(
            (width, height),
            aspect,
            self.video_orientation()
                .expect("current frame has orientation"),
            operations,
            renderer.max_texture_side(),
        )?;
        self.draw_current_plan(renderer, destination, uv, Some(&plan))
    }

    fn draw_current_plan(
        &mut self,
        renderer: &mut FrameRenderer,
        destination: egui::Rect,
        uv: [towavue_core::UnitPoint; 4],
        plan: Option<&crate::renderer::raster::Plan>,
    ) -> Result<bool, RenderError> {
        let Some(frame) = self.current_video.as_ref() else {
            return Ok(false);
        };
        Self::draw_frame(frame, renderer, destination, uv, plan)?;
        if self.current_video_unpresented {
            self.metrics
                .presented_frame_count
                .fetch_add(1, Ordering::Relaxed);
            self.current_video_unpresented = false;
        }
        Ok(true)
    }

    /// Draw a ready preview through the playback renderer without publishing
    /// its pixels as the current export frame or counting it as playback.
    pub fn draw_scrub_frame(
        &self,
        time: MediaTime,
        renderer: &mut FrameRenderer,
        destination: egui::Rect,
        uv: [towavue_core::UnitPoint; 4],
        operations: Option<&[towavue_core::EditOperation]>,
    ) -> Result<bool, RenderError> {
        if self.current_video.is_none() || (!self.paused && !self.video_refresh_pending) {
            return Ok(false);
        }
        let frame = if self.video_refresh_pending {
            self.scrub_hold
                .as_ref()
                .or(self.current_video.as_ref())
                .filter(|frame| frame.presentation_time() == time)
        } else {
            self.current_video
                .iter()
                .chain(
                    self.pending_video
                        .iter()
                        .chain(&self.scrub_ahead)
                        .map(|q| &q.frame),
                )
                .find(|f| f.presentation_time() == time && self.matches_current_geometry(f))
        };
        let plan = operations
            .map(|ops| {
                let (w, h, aspect) = self.video_geometry().expect("matching frame");
                crate::renderer::raster::Plan::new(
                    (w, h),
                    aspect,
                    self.video_orientation().expect("matching frame"),
                    ops,
                    renderer.max_texture_side(),
                )
            })
            .transpose()?;
        let mut draw = |frame: &PresentationFrame| {
            Self::draw_frame(frame, renderer, destination, uv, plan.as_ref()).map(|()| true)
        };
        if let Some(frame) = frame {
            return draw(frame);
        }
        self.scrub_feed
            .as_ref()
            .and_then(|feed| feed.with_frame(time, draw))
            .unwrap_or(Ok(false))
    }

    fn draw_frame(
        frame: &PresentationFrame,
        renderer: &mut FrameRenderer,
        destination: egui::Rect,
        uv: [towavue_core::UnitPoint; 4],
        plan: Option<&crate::renderer::raster::Plan>,
    ) -> Result<(), RenderError> {
        let result = match frame {
            PresentationFrame::Software(frame) => {
                renderer.draw_software(frame, destination, uv, plan)
            }
            PresentationFrame::Hardware(frame) => {
                renderer.draw_hardware(frame, destination, uv, plan)
            }
        };
        if let Err(error) = result {
            return match renderer.device_removed_reason() {
                Some(reason) => Err(RenderError::DeviceRemoved(reason)),
                None => Err(error),
            };
        }
        Ok(())
    }

    pub fn drop_video_before(&mut self, cutoff: MediaTime) -> u64 {
        let mut dropped = 0;
        while let Some(time) = self.pending_video_time() {
            // Show the first fresh seek/visibility result once, even if audio
            // advanced during preroll. Normal late dropping resumes on advance.
            if time >= cutoff || self.video_refresh_pending {
                break;
            }
            self.pending_video.take();
            dropped += 1;
        }
        self.metrics
            .dropped_frame_count
            .fetch_add(dropped, Ordering::Relaxed);
        dropped
    }

    pub fn try_audio_event(&self) -> Option<AudioOutputEvent> {
        self.audio.as_ref()?.try_event()
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    /// Request live low-to-high stereo band levels for a visible playlist row.
    /// The output worker stops analysis automatically when polling stops.
    pub fn audio_band_levels(&self) -> [f32; 4] {
        self.audio
            .as_ref()
            .map_or([0.; 4], AudioOutput::band_levels)
    }

    pub fn audio_position(&self) -> Option<MediaTime> {
        self.audio.as_ref().map(AudioOutput::position)
    }

    pub fn set_paused(&mut self, paused: bool) -> Result<(), AudioOutputError> {
        if let Some(audio) = &self.audio {
            audio.set_paused(paused)?;
        }
        self.paused = paused;
        if !paused {
            self.end_scrub_preview();
            self.recovery_frame = None;
        }
        Ok(())
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume;
        if let Some(audio) = &self.audio {
            audio.set_volume(volume);
        }
    }

    /// Verification-only requested level and live mixer command, not measured endpoint output.
    #[cfg(feature = "render-verification")]
    pub fn verification_volume(&self) -> (f32, Option<f32>) {
        (
            self.volume,
            self.audio.as_ref().map(AudioOutput::verification_volume),
        )
    }

    pub fn metrics(&self) -> PlaybackMetrics {
        PlaybackMetrics {
            adapter_luid: self.adapter_luid,
            hardware_frame_count: self.metrics.hardware_frame_count.load(Ordering::Relaxed),
            cpu_transfer_count: self.metrics.cpu_transfer_count.load(Ordering::Relaxed),
            presented_frame_count: self.metrics.presented_frame_count.load(Ordering::Relaxed),
            dropped_frame_count: self.metrics.dropped_frame_count.load(Ordering::Relaxed),
        }
    }
}

impl Drop for PlaybackSession {
    fn drop(&mut self) {
        self.stop_pipeline();
    }
}

#[allow(clippy::too_many_arguments)]
fn run_audio_decode(
    input: &mut decode::PlaybackAudioInput,
    audio: &AudioOutputSender,
    target: MediaTime,
    end: Option<MediaTime>,
    rate: f32,
    cancelled: &AtomicBool,
) -> Result<(), decode::DecodeError> {
    let cancelled = || cancelled.load(Ordering::Relaxed);
    let emit = |output| match output {
        ParallelSoftwareDecodeOutput::Item(DecodeOutput::Audio(chunk)) => audio.push(chunk).is_ok(),
        ParallelSoftwareDecodeOutput::AudioSkipped(start, end) => audio
            .skip(std::time::Duration::from_nanos(
                (end.as_nanoseconds() - start.as_nanoseconds()) as u64,
            ))
            .is_ok(),
        ParallelSoftwareDecodeOutput::AudioFinished => audio.finish().is_ok(),
        _ => unreachable!("audio-only decoder emitted video"),
    };
    input
        .decode(
            target,
            end,
            if rate == 1.0 {
                decode::AudioSeekPolicy::Playback
            } else {
                decode::AudioSeekPolicy::Exact
            },
            &cancelled,
            emit,
        )
        .map(|_| ())
}

#[allow(clippy::too_many_arguments)]
fn run_video_decode(
    input: &mut decode::ParallelInput,
    graphics_device: &GraphicsDevice,
    video_tx: &SyncSender<QueuedVideoFrame>,
    metrics: &SharedMetrics,
    generation: PlaybackGeneration,
    target: MediaTime,
    end: Option<MediaTime>,
    timeline: Option<timeline::Segment>,
    cancelled: &AtomicBool,
    notify: &(impl Fn(PlaybackEvent) + Sync + ?Sized),
) -> Result<(), decode::DecodeError> {
    let source = input.frame_source.clone();
    decode_frames(
        input,
        graphics_device,
        target,
        end,
        &|| cancelled.load(Ordering::Relaxed),
        |path| notify(PlaybackEvent::DecodePathSelected(generation, path)),
        |frame| {
            match &frame {
                PresentationFrame::Hardware(_) => &metrics.hardware_frame_count,
                PresentationFrame::Software(_) => &metrics.cpu_transfer_count,
            }
            .fetch_add(1, Ordering::Relaxed);
            send_video_frame(
                frame,
                video_tx,
                generation,
                cancelled,
                notify,
                timeline,
                source.clone(),
            )
        },
    )
}

// Playback and scrub previews must use the same device, fallback policy and
// verification overrides. Only playback publishes transport events and metrics.
fn decode_frames(
    input: &mut decode::ParallelInput,
    graphics_device: &GraphicsDevice,
    target: MediaTime,
    end: Option<MediaTime>,
    cancelled: &(dyn Fn() -> bool + Sync),
    path: impl Fn(DecodePath),
    mut emit: impl FnMut(PresentationFrame) -> bool,
) -> Result<(), decode::DecodeError> {
    let mut hardware_output_seen = false;
    #[cfg(not(feature = "presentation-verification"))]
    let force_software = false;
    #[cfg(feature = "presentation-verification")]
    let force_software = {
        static REQUESTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *REQUESTED.get_or_init(|| std::env::var_os("TOWAVUE_SEEK_SOFTWARE").is_some())
    };
    // The explicit probe bypasses only playback hardware decoding. The renderer,
    // shared device, auxiliary workers and ordinary software fallback stay intact.
    let hardware_result = if force_software {
        Err(decode::DecodeError::HardwareUnavailable(
            "explicit software playback verification".into(),
        ))
    } else {
        input.decode_hardware(graphics_device, target, end, cancelled, |output| {
            if !hardware_output_seen {
                hardware_output_seen = true;
                path(DecodePath::D3d11va);
            }
            match output {
                ParallelRuntimeDecodeOutput::VideoFinished => true,
                ParallelRuntimeDecodeOutput::Item(RuntimeDecodeOutput::Video(frame)) => {
                    emit(PresentationFrame::Hardware(frame))
                }
            }
        })
    };

    match hardware_result {
        _ if cancelled() => Err(decode::DecodeError::ConsumerClosed),
        Err(decode::DecodeError::HardwareUnavailable(_)) if !hardware_output_seen => {
            path(DecodePath::Software);
            input
                .decode_software(
                    target,
                    end,
                    Some(DecodeStream::Video),
                    cancelled,
                    |output| match output {
                        ParallelSoftwareDecodeOutput::VideoFinished => true,
                        ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)) => {
                            emit(PresentationFrame::Software(frame))
                        }
                        _ => unreachable!("video-only decoder emitted audio"),
                    },
                )
                .map(|_| ())
        }
        other => other.map(|_| ()),
    }
}

fn send_video_frame(
    mut frame: PresentationFrame,
    video_tx: &SyncSender<QueuedVideoFrame>,
    generation: PlaybackGeneration,
    cancelled: &AtomicBool,
    notify: &(impl Fn(PlaybackEvent) + ?Sized),
    timeline: Option<timeline::Segment>,
    source: Option<Arc<crate::export::frame::FrameSource>>,
) -> bool {
    let source_time = frame.presentation_time();
    if let Some(segment) = timeline {
        let Some(time) = segment.edited_time(frame.presentation_time()) else {
            return true;
        };
        frame.set_time(time);
    }
    // stop_video drops the receiver before joining this bounded producer.
    if cancelled.load(Ordering::Relaxed)
        || video_tx
            .send(QueuedVideoFrame {
                frame,
                source_time,
                source,
            })
            .is_err()
    {
        return false;
    }
    if !cancelled.load(Ordering::Relaxed) {
        notify(PlaybackEvent::VideoReady(generation));
    }
    true
}

#[cfg(test)]
#[path = "playback_timeline_tests.rs"]
mod timeline_tests;

#[cfg(test)]
#[path = "playback_timeline_audio_seek_tests.rs"]
mod timeline_audio_seek_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn blocked_playback_work_only_runs_the_latest_pending_open() {
        let worker = PlaybackOpener::new().expect("playback worker");
        let (started, running) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let deadline = Duration::from_secs(5);
        worker.submit(move |cancel| {
            started.send(()).expect("running");
            wait.recv_timeout(deadline).expect("release");
            assert!(cancel.is_cancelled());
        });
        running.recv_timeout(deadline).expect("started");
        for id in 1..=32 {
            worker.leave(None);
            let tx = tx.clone();
            worker.submit(move |_| tx.send(id).expect("completion"));
        }
        assert!(
            !worker.is_idle(),
            "file operations must wait for the reader"
        );
        release.send(()).expect("release");
        assert_eq!(events.recv_timeout(deadline).expect("latest"), 32);
        drop(worker);
        assert!(events.try_recv().is_err());
    }

    #[test]
    #[ignore = "requires an explicit read-only audio reference, D3D11 and WASAPI"]
    fn native_reference_audio_seeks_playing_and_paused_without_artwork_failures() {
        let path = PathBuf::from(
            std::env::var_os("TOWAVUE_SEEK_REFERENCE_SOURCE").expect("reference source"),
        );
        let device = GraphicsDevice::hardware_for_test().expect("windowless D3D11");
        for paused in [true, false] {
            let (sender, events) = mpsc::channel();
            let mut session = PlaybackSession::open_with_pause(
                &path,
                device.clone(),
                0.0,
                1.0,
                PlaybackRange::default(),
                paused,
                move |event| {
                    let _ = sender.send(event);
                },
            )
            .expect("muted reference session");
            for milliseconds in [30_000, 10_000, 0] {
                let target = MediaTime::from_nanoseconds(milliseconds * 1_000_000);
                session.set_paused(paused).expect("transport state");
                session.seek(target).expect("seek");
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut resumed = !paused;
                loop {
                    for event in events
                        .try_iter()
                        .filter(|event| session.accepts_event(event))
                    {
                        match event {
                            PlaybackEvent::Failed(_, failure)
                            | PlaybackEvent::VideoFailed(_, failure) => {
                                panic!("reference seek failed: {failure:?}")
                            }
                            PlaybackEvent::DeviceRemoved(_, failure) => {
                                panic!("reference device removed: {failure}")
                            }
                            _ => {}
                        }
                    }
                    if let Some(AudioOutputEvent::Failed(failure)) = session.try_audio_event() {
                        panic!("reference output failed: {failure:?}");
                    }
                    let video_finished =
                        session.completion.0.load(Ordering::Acquire) & DecodeCompletion::VIDEO != 0;
                    if video_finished && !resumed {
                        assert_eq!(
                            session.audio_position(),
                            Some(target),
                            "paused seek stays at target"
                        );
                        session.set_paused(false).expect("resume muted transport");
                        resumed = true;
                    }
                    if video_finished
                        && session.audio_position().is_some_and(|position| {
                            position > target.saturating_add(Duration::from_millis(50))
                        })
                    {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "PCM playback and video worker retirement"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
                assert!(session.has_audio());
                assert!(
                    session.pending_video_time().is_none(),
                    "album art never enters video queue"
                );
            }
        }
    }

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4")
    }

    fn wait_for_video(session: &mut PlaybackSession) -> MediaTime {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(time) = session.pending_video_time() {
                return time;
            }
            assert!(Instant::now() < deadline, "video frame deadline");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn loaded_source_version_is_not_recaptured_after_playback_reopen() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "towavue-playback-source-version-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&root).expect("exclusive fixture");
        let path = root.join("source.mp4");
        let output = crate::hidden_test_command(
            crate::media_tools::tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
        )
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=64x48:rate=4:duration=4",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "mpeg4",
        ])
        .arg(&path)
        .output()
        .expect("generate owned video");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let initial = crate::FileOperationSource::capture(&path).expect("initial version");
        let mut session = PlaybackSession::open_paused(
            &path,
            GraphicsDevice::warp_for_test().expect("WARP"),
            0.0,
            1.0,
            PlaybackRange::default(),
            |_| {},
        )
        .expect("paused video");
        assert_eq!(session.source(), Some(&initial));
        assert_eq!(wait_for_video(&mut session), MediaTime::ZERO);
        assert!(
            session.advance_pending(),
            "select the queued frame for presentation"
        );
        let geometry = session.video_geometry();
        let snapshot = session.current_video_snapshot().expect("presented frame");
        let next = wait_for_video(&mut session);
        assert_eq!(session.ready_scrub_time(next), Some(next));
        assert_eq!(
            session.ready_scrub_time(MediaTime::ZERO),
            Some(MediaTime::ZERO)
        );
        assert_eq!(
            session.ready_scrub_time(MediaTime::from_nanoseconds(268_000_000)),
            Some(next)
        );
        assert_eq!(
            session.ready_scrub_time(MediaTime::from_nanoseconds(2_000_000_000)),
            None
        );
        assert_eq!(session.pending_video_time(), Some(next));
        assert_eq!(session.current_video_time(), Some(MediaTime::ZERO));
        let generation = session.generation();
        for millis in [2000, 2250, 2500, 2750, 1500, 1250, 3250] {
            let target = MediaTime::from_nanoseconds(millis * 1_000_000);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
            while session.scrub_preview_time(target) != Some(target) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "software preview at {millis}"
                );
                thread::sleep(std::time::Duration::from_millis(3));
            }
            assert_eq!(session.current_video_time(), Some(MediaTime::ZERO));
            assert_eq!(session.pending_video_time(), Some(next));
            assert_eq!(session.generation(), generation);
        }
        // A rapid series of jumps may cancel a pass before its first output.
        // The final request must still wake the worker and converge.
        for millis in [500, 2750, 1000, 3000, 750, 1750] {
            session.scrub_preview_time(MediaTime::from_nanoseconds(millis * 1_000_000));
            thread::sleep(std::time::Duration::from_millis(2));
        }
        let last = MediaTime::from_nanoseconds(1_750_000_000);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while session.scrub_preview_time(last) != Some(last) {
            assert!(std::time::Instant::now() < deadline, "latest jump");
            thread::sleep(std::time::Duration::from_millis(3));
        }
        // Switch from the independent decoder back to the playback FIFO.
        assert_eq!(session.scrub_preview_time(next), Some(next));
        session.seek(MediaTime::ZERO).expect("release on original");
        assert_eq!(
            session
                .scrub_hold
                .as_ref()
                .map(PresentationFrame::presentation_time),
            Some(next)
        );
        assert_eq!(session.current_video_time(), Some(MediaTime::ZERO));
        assert!(session.scrub_feed.is_none());
        session.suspend_for_file_operation(MediaTime::ZERO);
        assert!(session.scrub_hold.is_none());
        assert_eq!(session.video_geometry(), geometry);
        let held = session.current_video_snapshot().expect("held frame");
        assert_eq!(held.source_time(), snapshot.source_time());
        assert!(Arc::ptr_eq(&held.source, &snapshot.source));
        let old = root.join("old.mp4");
        std::fs::rename(&path, &old).expect("external replacement removes old path");
        std::fs::copy(&old, &path).expect("new file with identical playable content");
        let replaced = crate::FileOperationSource::capture(&path).expect("new file identity");
        assert_ne!(initial, replaced);
        session
            .resume_after_file_operation(&path, MediaTime::ZERO)
            .expect("resume decoder");
        assert_eq!(
            session.video_geometry(),
            geometry,
            "keep pixels until replacement arrives"
        );
        assert_eq!(wait_for_video(&mut session), MediaTime::ZERO);
        assert_eq!(
            session.source(),
            Some(&initial),
            "decoder restart cannot authorize a newer original for existing edits"
        );
        assert!(matches!(
            initial.verify(),
            Err(crate::FileOperationError::SourceChanged)
        ));
        drop(session);
        std::fs::remove_file(&path).expect("remove owned replacement");
        std::fs::remove_file(&old).expect("remove owned original");
        std::fs::remove_dir(root).expect("remove empty owned directory");
    }

    #[test]
    fn completion_notifies_once_and_video_restart_invalidates_queued_completion() {
        for _ in 0..32 {
            let completion = DecodeCompletion::default();
            let notifications = AtomicU8::new(0);
            thread::scope(|scope| {
                for stream in [DecodeCompletion::AUDIO, DecodeCompletion::VIDEO] {
                    let completion = &completion;
                    let notifications = &notifications;
                    scope.spawn(move || {
                        if completion.finish(stream) {
                            notifications.fetch_add(1, Ordering::Relaxed);
                        }
                    });
                }
            });
            assert!(completion.finished());
            assert_eq!(notifications.load(Ordering::Relaxed), 1);
            completion.restart_video();
            assert!(!completion.finished());
            assert!(!completion.finish(DecodeCompletion::AUDIO));
            assert!(completion.finish(DecodeCompletion::VIDEO));
            assert!(completion.finished());
        }
    }

    #[test]
    fn hidden_video_releases_a_full_queue_and_resumes_at_the_requested_source_position() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("towavue-video-visibility-{unique}.mp4"));
        let output = crate::hidden_test_command(
            crate::media_tools::tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
        )
        .args(["-v", "error", "-i"])
        .arg(fixture())
        .args(["-map", "0:v:0", "-c", "copy", "-an"])
        .arg(&path)
        .output()
        .expect("video-only fixture");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let device = GraphicsDevice::warp_for_test().expect("Windows WARP device");
        let (sender, events) = mpsc::channel();
        let mut session = PlaybackSession::open(
            &path,
            device,
            0.0,
            1.0,
            PlaybackRange::default(),
            move |event| {
                let _ = sender.send(event);
            },
        )
        .expect("video session");
        let old_video_generation = session.video_generation;
        assert_eq!(wait_for_video(&mut session), MediaTime::ZERO);
        assert!(session.advance_pending());
        for (milliseconds, rate) in [(1000, 1.0), (500, 2.0), (1500, 0.5), (0, 1.0)] {
            let PresentationFrame::Software(previous) =
                session.current_video.as_ref().expect("frame")
            else {
                panic!("WARP software frame");
            };
            let identity = previous.rgba.as_ptr();
            let time = previous.presentation_time;
            let geometry = session.video_geometry();
            let target = MediaTime::from_nanoseconds(milliseconds * 1_000_000);
            session
                .set_rate_at(target, rate, false)
                .expect("seek/rate change");
            let PresentationFrame::Software(held) = session
                .current_video
                .as_ref()
                .expect("seek retains the displayed frame")
            else {
                panic!("WARP held frame");
            };
            assert_eq!(held.rgba.as_ptr(), identity, "hold without a pixel copy");
            assert_eq!(session.current_video_time(), Some(time));
            assert_eq!(session.video_geometry(), geometry);
            assert!(session.video_refresh_pending() && !session.current_video_unpresented);
            assert!(wait_for_video(&mut session) >= target);
            assert!(session.advance_pending());
            assert!(!session.video_refresh_pending());
        }
        let generation = session.generation();
        let Some(PresentationFrame::Software(first)) = &session.current_video else {
            panic!("WARP software frame");
        };
        let first_pixels = first.rgba.as_ptr();
        let geometry = session.video_geometry();
        assert!(!session.video_refresh_pending());
        let between_frames = MediaTime::from_nanoseconds(17_000_000);
        thread::sleep(Duration::from_millis(50));
        assert!(
            session.metrics().cpu_transfer_count <= 4,
            "bounded output queue"
        );
        session
            .set_video_visible(false, between_frames)
            .expect("hide");
        assert!(session.video_thread.is_none() && session.video_rx.is_none());
        assert!(
            session.video_input.is_some(),
            "joined worker returns its input"
        );
        // Any path reopen from this point would fail; the open input must suffice.
        session.path = path.with_extension("absent");
        assert!(!session.path.exists());
        assert!(session.pending_video_time().is_none());
        assert_eq!(session.video_geometry(), geometry);
        assert!(session.video_refresh_pending() && !session.current_video_unpresented);
        let hidden_count = session.metrics().cpu_transfer_count;
        thread::sleep(Duration::from_millis(50));
        assert_eq!(session.metrics().cpu_transfer_count, hidden_count);
        session.set_paused(true).expect("pause behind another tab");
        session
            .set_video_visible(true, between_frames)
            .expect("return to the same paused clock");
        let Some(PresentationFrame::Software(retained)) = &session.current_video else {
            panic!("retained frame");
        };
        assert_eq!(
            retained.rgba.as_ptr(),
            first_pixels,
            "no copy or blank on return"
        );
        session
            .set_video_visible(false, between_frames)
            .expect("hide before fresh frame");
        session
            .set_video_visible(true, between_frames)
            .expect("rapid paused return");
        assert_eq!(
            wait_for_video(&mut session),
            MediaTime::ZERO,
            "no one-frame step from a between-frame clock"
        );
        session.advance_pending();
        session
            .set_video_visible(false, between_frames)
            .expect("hide paused frame again");
        let target = MediaTime::from_nanoseconds(1_000_000_000);
        session.set_paused(true).expect("pause");
        session.set_video_visible(true, target).expect("show");
        let Some(PresentationFrame::Software(retained)) = &session.current_video else {
            panic!("retained frame");
        };
        assert_eq!(retained.presentation_time, MediaTime::ZERO);
        assert!(session.video_refresh_pending());
        assert_eq!(session.generation(), generation);
        assert!(!session.accepts_event(&PlaybackEvent::VideoReady(old_video_generation)));
        assert!(!session.accepts_event(&PlaybackEvent::VideoFailed(
            old_video_generation,
            "stale".into()
        )));
        assert!(session.accepts_event(&PlaybackEvent::VideoReady(session.video_generation)));
        assert!(session.accepts_event(&PlaybackEvent::AudioReady(generation)));
        assert!(session.paused && !session.decode_finished());
        assert!(wait_for_video(&mut session) >= target);
        let mut observed = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            while let Some(time) = session.pending_video_time() {
                session.advance_pending();
                let Some(PresentationFrame::Software(frame)) = &session.current_video else {
                    panic!("WARP must use the software fallback");
                };
                observed.push((time, frame.rgba.clone()));
            }
            if session.decode_finished() && session.pending_video_time().is_none() {
                break;
            }
            assert!(Instant::now() < deadline, "completion deadline");
            thread::sleep(Duration::from_millis(5));
        }
        let mut expected = Vec::new();
        decode::decode_file(&path, |output| {
            if let DecodeOutput::Video(frame) = output
                && frame.presentation_time >= target
            {
                expected.push((frame.presentation_time, frame.rgba));
            }
            true
        })
        .expect("reference decode");
        assert_eq!(observed, expected);
        assert!(!session.video_refresh_pending());
        assert!(events.try_iter().all(|event| !matches!(
            event,
            PlaybackEvent::Failed(..)
                | PlaybackEvent::VideoFailed(..)
                | PlaybackEvent::DeviceRemoved(..)
        )));
        session
            .set_video_visible(false, target)
            .expect("hide at EOF");
        assert!(
            !session.decode_finished(),
            "old queued EOF is no longer authoritative"
        );
        let next_generation = session.seek(target).expect("seek while hidden");
        assert_ne!(next_generation, generation);
        assert!(session.video_thread.is_none() && session.paused);
        session
            .set_video_visible(true, target)
            .expect("show after hidden seek");
        assert!(wait_for_video(&mut session) >= target);
        for target in [MediaTime::ZERO, target, MediaTime::ZERO] {
            session
                .set_video_visible(false, target)
                .expect("hide again");
            session
                .set_video_visible(true, target)
                .expect("resume open input");
            assert_eq!(wait_for_video(&mut session), target);
        }
        session
            .set_video_visible(false, MediaTime::ZERO)
            .expect("hide before recovery");
        session
            .replace_graphics_device(
                GraphicsDevice::warp_for_test().expect("replacement WARP device"),
                MediaTime::ZERO,
            )
            .expect("recover with retained input");
        assert!(session.video_thread.is_none());
        assert!(
            session.video_geometry().is_none(),
            "old device frame released"
        );
        session
            .set_video_visible(true, MediaTime::ZERO)
            .expect("return after recovery");
        assert_eq!(wait_for_video(&mut session), MediaTime::ZERO);
        session.advance_pending();
        let end = MediaTime::from_nanoseconds(3_000_000_000);
        session
            .set_video_visible(false, MediaTime::ZERO)
            .expect("hide first frame");
        session
            .set_video_visible(true, end)
            .expect("return after background EOF");
        assert!(wait_for_video(&mut session) < end);
        assert_eq!(
            session.drop_video_before(end),
            0,
            "retain terminal replacement despite old preview"
        );
        session.advance_pending();
        assert!(!session.video_refresh_pending());
        let Some(PresentationFrame::Software(terminal)) = &session.current_video else {
            panic!("terminal frame");
        };
        let last = expected.last().expect("reference terminal");
        assert_eq!(terminal.presentation_time, last.0);
        assert_eq!(terminal.rgba, last.1);
        let terminal_time = terminal.presentation_time;
        session
            .seek(MediaTime::ZERO)
            .expect("seek holds terminal preview");
        assert!(session.video_geometry().is_some() && session.video_refresh_pending());
        assert_eq!(session.current_video_time(), Some(terminal_time));
        assert_eq!(wait_for_video(&mut session), MediaTime::ZERO);
        assert_eq!(
            session.drop_video_before(end),
            0,
            "the first fresh seek frame must survive a late audio clock"
        );
        assert_eq!(session.pending_video_time(), Some(MediaTime::ZERO));
        assert!(session.advance_pending());
        assert!(!session.video_refresh_pending());
        assert!(wait_for_video(&mut session) < end);
        assert!(
            session.drop_video_before(end) > 0,
            "ordinary late-frame dropping resumes after the refresh"
        );
        drop(session);
        std::fs::remove_file(path).expect("remove owned video-only fixture");
    }

    #[test]
    fn paused_graphics_recovery_preserves_frame_and_distinct_transport_position() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("towavue-paused-recovery-{unique}.mp4"));
        let output = crate::hidden_test_command(
            crate::media_tools::tool_path("ffmpeg.exe").expect("FFmpeg"),
        )
        .args(["-v", "error", "-i"])
        .arg(fixture())
        .args(["-map", "0:v:0", "-c", "copy", "-an"])
        .arg(&path)
        .output()
        .expect("silent fixture");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for visible in [true, false] {
            let mut session = PlaybackSession::open(
                &path,
                GraphicsDevice::warp_for_test().expect("WARP"),
                0.0,
                1.0,
                PlaybackRange::default(),
                |_| {},
            )
            .expect("software session");
            session.set_paused(true).expect("pause");
            session
                .seek(MediaTime::from_nanoseconds(300_000_000))
                .expect("seek");
            let frame_time = wait_for_video(&mut session);
            session.advance_pending();
            let Some(PresentationFrame::Software(frame)) = session.current_video.as_ref() else {
                panic!("WARP uses software decode");
            };
            let expected = frame.rgba.clone();
            let position = frame_time.saturating_add(Duration::from_nanos(200));
            if !visible {
                session
                    .set_video_visible(false, position)
                    .expect("retain hidden frame");
            }
            session.suspend_for_graphics_recovery(position);
            assert!(session.current_video.is_none());
            session.suspend_for_graphics_recovery(position);
            session
                .replace_graphics_device(
                    GraphicsDevice::warp_for_test().expect("replacement WARP"),
                    position,
                )
                .expect("replace device");
            assert_eq!(session.target(), position);
            if !visible {
                assert!(session.video_thread.is_none());
                session
                    .set_video_visible(true, position)
                    .expect("return hidden tab");
            }
            assert_eq!(wait_for_video(&mut session), frame_time);
            session.advance_pending();
            let Some(PresentationFrame::Software(frame)) = session.current_video.as_ref() else {
                panic!("restored software frame");
            };
            assert_eq!(frame.rgba, expected);
            assert!(session.recovery_frame.is_none());
            // An intentional new seek must not reuse the old recovery frame.
            session.seek(position).expect("intentional seek");
            session.suspend_for_graphics_recovery(position);
            assert!(
                session.recovery_frame.is_none(),
                "held seek image is not the requested frame"
            );
            assert!(session.video_geometry().is_none());
            session
                .replace_graphics_device(
                    GraphicsDevice::warp_for_test().expect("device during pending seek"),
                    position,
                )
                .expect("recover a pending seek");
            assert!(wait_for_video(&mut session) > frame_time);
            session.advance_pending();
            session.suspend_for_graphics_recovery(position);
            let different = MediaTime::from_nanoseconds(1_000_000_000);
            session
                .replace_graphics_device(
                    GraphicsDevice::warp_for_test().expect("third WARP"),
                    different,
                )
                .expect("different recovery target");
            assert!(wait_for_video(&mut session) >= different);
            session.advance_pending();
            session.suspend_for_graphics_recovery(different);
            assert!(session.recovery_frame.is_some());
            session
                .set_paused(false)
                .expect("resume invalidates paused recovery frame");
            assert!(session.recovery_frame.is_none());
        }
        std::fs::remove_file(path).expect("remove owned recovery fixture");
    }

    #[test]
    #[ignore = "requires a live Windows shared-mode audio endpoint; owned fixture muted"]
    fn paused_open_keeps_the_audio_clock_still_until_explicit_play() {
        let device = GraphicsDevice::warp_for_test().expect("Windows WARP device");
        let mut session = PlaybackSession::open_paused(
            &fixture(),
            device,
            0.0,
            1.0,
            PlaybackRange::default(),
            |_| {},
        )
        .expect("paused session with shared audio endpoint");
        wait_for_video(&mut session);
        assert!(session.paused);
        assert!(session.has_audio());
        let target = session.target();
        let deadline = Instant::now() + Duration::from_millis(200);
        while Instant::now() < deadline {
            assert_eq!(
                session.audio_position(),
                Some(target),
                "no initial audio clock advance"
            );
            assert!(
                session.try_audio_event().is_none(),
                "no failure or premature drain"
            );
            thread::sleep(Duration::from_millis(2));
        }
        session.set_paused(false).expect("explicit Play");
        let deadline = Instant::now() + Duration::from_secs(5);
        while session.audio_position() == Some(target) {
            assert!(
                Instant::now() < deadline,
                "live endpoint must advance after Play"
            );
            assert!(session.try_audio_event().is_none());
            thread::sleep(Duration::from_millis(2));
        }
        assert!(session.audio_position().expect("source clock") > target);
        eprintln!("PASS paused-open audio clock stays at the anchor until explicit Play");
    }

    #[test]
    #[ignore = "requires a live Windows shared-mode audio endpoint; plays the owned fixture muted"]
    fn video_visibility_keeps_the_live_audio_workers_and_source_clock() {
        let device = GraphicsDevice::warp_for_test().expect("Windows WARP device");
        let mut session = match PlaybackSession::open(
            &fixture(),
            device,
            0.0,
            1.0,
            PlaybackRange::default(),
            |_| {},
        ) {
            Ok(session) => session,
            Err(PlaybackError::Audio(error)) => {
                eprintln!("SKIP: shared-mode audio endpoint unavailable: {error}");
                return;
            }
            Err(error) => panic!("session: {error}"),
        };
        wait_for_video(&mut session);
        let output_worker = session.audio.as_ref().expect("audio output").worker_id();
        let feed_worker = session
            .audio_thread
            .as_ref()
            .expect("audio feed")
            .thread()
            .id();
        let generation = session.generation();
        let before = session.audio_position().expect("source clock");
        session.set_video_visible(false, before).expect("hide");
        thread::sleep(Duration::from_millis(250));
        let hidden = session.audio_position().expect("hidden clock");
        assert!(hidden > before.saturating_add(Duration::from_millis(100)));
        session.set_paused(true).expect("pause hidden audio");
        thread::sleep(Duration::from_millis(50));
        let paused = session.audio_position().expect("paused clock");
        session
            .set_video_visible(true, paused)
            .expect("show paused video");
        assert!(wait_for_video(&mut session) >= paused);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(session.audio_position(), Some(paused));
        assert_eq!(
            session.audio.as_ref().expect("retained output").worker_id(),
            output_worker
        );
        assert_eq!(
            session
                .audio_thread
                .as_ref()
                .expect("retained audio feed")
                .thread()
                .id(),
            feed_worker
        );
        assert_eq!(session.generation(), generation);
        session.set_paused(false).expect("resume");
        session
            .set_video_visible(false, paused)
            .expect("hide again");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match session.try_audio_event() {
                Some(AudioOutputEvent::Drained) => break,
                Some(other) => panic!("unexpected audio event: {other:?}"),
                None => {}
            }
            assert!(
                Instant::now() < deadline,
                "audio must drain while video is hidden"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert!(session.audio_position().expect("drained audio clock") > paused);
        eprintln!(
            "PASS: hidden video stops; audio worker identities/paused clock remain and audio drains"
        );
    }

    #[test]
    fn recovery_events_retain_their_playback_generation() {
        let generation = PlaybackGeneration::INITIAL.next();

        assert_eq!(
            PlaybackEvent::AudioReady(generation).generation(),
            generation
        );
        assert_eq!(
            PlaybackEvent::DeviceRemoved(generation, "removed".to_owned()).generation(),
            generation
        );
        assert_eq!(
            PlaybackEvent::Failed(generation, "failed".into()).generation(),
            generation
        );
    }
}
