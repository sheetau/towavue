use std::cell::Cell;
use std::collections::VecDeque;
use std::os::windows::io::{AsRawHandle, BorrowedHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

use thiserror::Error;
use wasapi::{
    AudioClient, AudioClock, AudioRenderClient, DeviceEnumerator, DeviceEventCallbacks, Direction,
    EventCallbacks, Handle, Role, SampleType, StreamMode, WaveFormat,
};
use windows::Win32::Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED;

use crate::{AudioChunk, AudioFormat};
use towavue_core::MediaTime;

const AUDIO_CHANNEL_CAPACITY: usize = 32;
const CONTROL_POLL_INTERVAL: Duration = Duration::from_millis(20);
const EVENT_WAIT_MILLISECONDS: u32 = 20;
const BUFFERED_AUDIO_SECONDS: usize = 2;

mod control_wake;
mod meter;
mod position_clock;
use position_clock::PositionClock;
mod reprime;
use control_wake::ControlWake;

#[cfg(test)]
type StartupTestHook = Box<dyn FnOnce() -> Result<(), AudioOutputError> + Send>;
#[cfg(test)]
thread_local! {
    static STARTUP_TEST_HOOK: std::cell::RefCell<Option<StartupTestHook>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
#[path = "audio_startup_tests.rs"]
mod startup_tests;

/// Notifications produced by the event-driven audio thread.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AudioOutputEvent {
    Drained,
    EndpointChanged,
    Failed(crate::PlaybackFailure),
}

/// A failure while starting or controlling WASAPI output.
#[derive(Clone, Debug, Error)]
pub enum AudioOutputError {
    #[error("audio tempo processing failed: {0}")]
    Tempo(#[from] ffmpeg_next::Error),
    #[error("unsupported audio format: {0} Hz, {1} channels")]
    UnsupportedFormat(u32, u16),
    #[error("WASAPI output failed: {0}")]
    Wasapi(String),
    #[error("the audio output thread stopped")]
    Closed,
    #[error("the audio endpoint changed or became invalid")]
    EndpointChanged,
    #[error("WASAPI output failed: IAudioClock returned a zero frequency")]
    ZeroClockFrequency,
}

enum AudioMessage {
    Chunk(AudioChunk),
    Skip(Duration),
    End,
}

enum AudioControl {
    InitialAudioQueued,
    SetPaused(bool),
    Reprime(Box<AudioRun>),
    Shutdown,
}

/// One playback generation's queues, clock and notifications. Native WASAPI
/// interfaces stay on the existing owning thread when a run is replaced.
struct AudioRun {
    audio_rx: Receiver<AudioMessage>,
    media_anchor: MediaTime,
    rate: f32,
    tempo_rate: f32,
    paused: bool,
    position_clock: Arc<PositionClock>,
    meter: Arc<meter::Levels>,
    volume: Arc<AtomicU32>,
    drained: Arc<AtomicBool>,
    event_tx: mpsc::Sender<AudioOutputEvent>,
    ready_tx: SyncSender<Result<(), AudioOutputError>>,
    notify: Box<dyn Fn() + Send>,
}

/// Safe command handle for the runtime-owned event-driven WASAPI thread.
pub struct AudioOutput {
    format: AudioFormat,
    audio_tx: SyncSender<AudioMessage>,
    control_tx: mpsc::Sender<AudioControl>,
    control_wake: Arc<ControlWake>,
    initial_audio_queued: Arc<AtomicBool>,
    event_rx: Receiver<AudioOutputEvent>,
    position_clock: Arc<PositionClock>,
    paused_position: Cell<Option<MediaTime>>,
    meter: Arc<meter::Levels>,
    volume: Arc<AtomicU32>,
    drained: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// Cloneable producer for the bounded audio queue.
#[derive(Clone)]
pub(crate) struct AudioOutputSender {
    format: AudioFormat,
    audio_tx: SyncSender<AudioMessage>,
    control_tx: mpsc::Sender<AudioControl>,
    initial_audio_queued: Arc<AtomicBool>,
}

impl AudioOutputSender {
    pub(crate) fn push(&self, chunk: AudioChunk) -> Result<(), AudioOutputError> {
        if chunk.format != self.format {
            return Err(AudioOutputError::UnsupportedFormat(
                chunk.format.sample_rate,
                chunk.format.channels,
            ));
        }
        self.send(AudioMessage::Chunk(chunk))
    }

    pub(crate) fn skip(&self, duration: Duration) -> Result<(), AudioOutputError> {
        self.send(AudioMessage::Skip(duration))
    }

    pub(crate) fn finish(&self) -> Result<(), AudioOutputError> {
        self.send(AudioMessage::End)
    }

    fn send(&self, message: AudioMessage) -> Result<(), AudioOutputError> {
        self.audio_tx
            .send(message)
            .map_err(|_| AudioOutputError::Closed)?;
        // The bounded channel publishes PCM. This relaxed flag only coalesces
        // the initial wake across cloned producers, so steady playback does not
        // enqueue a control per packet. Paused/resumed output keeps its controls.
        if !self.initial_audio_queued.swap(true, Ordering::Relaxed) {
            #[cfg(feature = "presentation-verification")]
            crate::record_burst(crate::BurstEvent::AudioOutputStage, 0, None, [3, 0, 0]);
            let _ = self.control_tx.send(AudioControl::InitialAudioQueued);
        }
        Ok(())
    }
}

impl AudioOutput {
    #[cfg(test)]
    pub(crate) fn worker_id(&self) -> thread::ThreadId {
        self.thread
            .as_ref()
            .expect("live audio worker")
            .thread()
            .id()
    }

    pub fn start(format: AudioFormat) -> Result<Self, AudioOutputError> {
        Self::start_at(format, MediaTime::ZERO)
    }

    pub fn start_at(
        format: AudioFormat,
        media_anchor: MediaTime,
    ) -> Result<Self, AudioOutputError> {
        Self::start_with_settings(format, media_anchor, 1.0, 1.0, || {})
    }

    pub(crate) fn start_with_settings(
        format: AudioFormat,
        media_anchor: MediaTime,
        volume: f32,
        rate: f32,
        notify: impl Fn() + Send + 'static,
    ) -> Result<Self, AudioOutputError> {
        Self::start_with_rates(format, media_anchor, volume, rate, rate, notify)
    }

    pub(crate) fn start_with_rates(
        format: AudioFormat,
        media_anchor: MediaTime,
        volume: f32,
        rate: f32,
        tempo_rate: f32,
        notify: impl Fn() + Send + 'static,
    ) -> Result<Self, AudioOutputError> {
        Self::start_with_rates_mode(format, media_anchor, volume, rate, tempo_rate, notify, true)
    }

    /// Queue controls and bounded PCM while WASAPI initializes on its owning thread.
    /// Initialization failures use the same event/notification path as later failures.
    pub(crate) fn start_queued_with_rates(
        format: AudioFormat,
        media_anchor: MediaTime,
        volume: f32,
        rate: f32,
        tempo_rate: f32,
        notify: impl Fn() + Send + 'static,
    ) -> Result<Self, AudioOutputError> {
        Self::start_with_rates_mode(
            format,
            media_anchor,
            volume,
            rate,
            tempo_rate,
            notify,
            false,
        )
    }

    fn start_with_rates_mode(
        format: AudioFormat,
        media_anchor: MediaTime,
        volume: f32,
        rate: f32,
        tempo_rate: f32,
        notify: impl Fn() + Send + 'static,
        wait_ready: bool,
    ) -> Result<Self, AudioOutputError> {
        if format.sample_rate == 0 || format.channels != 2 {
            return Err(AudioOutputError::UnsupportedFormat(
                format.sample_rate,
                format.channels,
            ));
        }

        let (audio_tx, audio_rx) = mpsc::sync_channel(AUDIO_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let position_clock = Arc::new(PositionClock::new(media_anchor));
        let meter = Arc::new(meter::Levels::default());
        let volume = Arc::new(AtomicU32::new(normalized_volume(volume).to_bits()));
        let drained = Arc::new(AtomicBool::new(false));
        let control_wake = Arc::new(ControlWake::default());
        let thread_wake = Arc::clone(&control_wake);
        let mut run = AudioRun {
            audio_rx,
            media_anchor,
            rate,
            tempo_rate,
            paused: false,
            position_clock: Arc::clone(&position_clock),
            meter: Arc::clone(&meter),
            volume: Arc::clone(&volume),
            drained: Arc::clone(&drained),
            event_tx,
            ready_tx,
            notify: Box::new(notify),
        };
        #[cfg(test)]
        let startup_hook = STARTUP_TEST_HOOK.take();
        let thread = thread::Builder::new()
            .name("towavue-wasapi".to_owned())
            .spawn(move || {
                let initialization = wasapi::initialize_mta()
                    .ok()
                    .map_err(|error| AudioOutputError::Wasapi(error.to_string()));
                if let Err(error) = initialization {
                    let _ = run.ready_tx.send(Err(error.clone()));
                    let _ = run.event_tx.send(AudioOutputEvent::Failed(error.into()));
                    (run.notify)();
                    return;
                }

                let mut initialized = false;
                let result = run_audio_thread(
                    format,
                    &mut run,
                    &control_rx,
                    &thread_wake,
                    &mut initialized,
                    #[cfg(test)]
                    startup_hook,
                );
                wasapi::deinitialize();
                match result {
                    Ok(()) => {
                        // Publish normal completion before the retained control
                        // receiver closes, so a racing pause cannot report failure.
                        run.drained.store(true, Ordering::Release);
                        let _ = run.event_tx.send(AudioOutputEvent::Drained);
                    }
                    Err(AudioOutputError::EndpointChanged) if initialized => {
                        let _ = run.event_tx.send(AudioOutputEvent::EndpointChanged);
                    }
                    Err(error) => {
                        let _ = run.event_tx.send(AudioOutputEvent::Failed(error.into()));
                    }
                }
                (run.notify)();
            })
            .map_err(|error| AudioOutputError::Wasapi(error.to_string()))?;

        if wait_ready {
            match ready_rx.recv() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    let _ = thread.join();
                    return Err(error);
                }
                Err(_) => {
                    let _ = thread.join();
                    return Err(AudioOutputError::Closed);
                }
            }
        }
        Ok(Self {
            format,
            audio_tx,
            control_tx,
            control_wake,
            initial_audio_queued: Arc::new(AtomicBool::new(false)),
            event_rx,
            position_clock,
            paused_position: Cell::new(None),
            meter,
            volume,
            drained,
            thread: Some(thread),
        })
    }

    pub fn push(&self, chunk: AudioChunk) -> Result<(), AudioOutputError> {
        self.sender().push(chunk)
    }

    pub fn set_paused(&self, paused: bool) -> Result<(), AudioOutputError> {
        let result = self
            .control_tx
            .send(AudioControl::SetPaused(paused))
            .or_else(|_| {
                if self.drained.load(Ordering::Acquire) {
                    Ok(())
                } else {
                    Err(AudioOutputError::Closed)
                }
            });
        // Publish the command before waking the native wait. Before event
        // installation the worker will read this queue before its first wait.
        if result.is_ok() {
            // Command delivery is asynchronous, but callers enter the paused
            // state as soon as this method succeeds. Freeze the public cursor
            // now; the native owner's clock still follows actual Stop/Start.
            self.paused_position.set(paused.then(|| self.position()));
        }
        self.control_wake.signal();
        result
    }

    pub(crate) fn band_levels(&self) -> [f32; 4] {
        if self.drained.load(Ordering::Acquire) || self.paused_position.get().is_some() {
            return [0.; 4];
        }
        self.meter.read()
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume
            .store(normalized_volume(volume).to_bits(), Ordering::Relaxed);
    }

    #[cfg(feature = "render-verification")]
    pub(crate) fn verification_volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }

    pub fn finish(&self) -> Result<(), AudioOutputError> {
        self.sender().finish()
    }

    pub fn try_event(&self) -> Option<AudioOutputEvent> {
        self.event_rx.try_recv().ok()
    }

    pub fn position(&self) -> MediaTime {
        self.paused_position
            .get()
            .unwrap_or_else(|| self.position_clock.position())
    }

    pub(crate) fn sender(&self) -> AudioOutputSender {
        AudioOutputSender {
            format: self.format,
            audio_tx: self.audio_tx.clone(),
            control_tx: self.control_tx.clone(),
            initial_audio_queued: Arc::clone(&self.initial_audio_queued),
        }
    }
}

impl AudioOutput {
    pub(crate) fn request_shutdown(&self) {
        let _ = self.control_tx.send(AudioControl::Shutdown);
        self.control_wake.signal();
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        self.request_shutdown();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_audio_thread(
    format: AudioFormat,
    run: &mut AudioRun,
    control_rx: &Receiver<AudioControl>,
    control_wake: &ControlWake,
    initialized: &mut bool,
    #[cfg(test)] startup_hook: Option<StartupTestHook>,
) -> Result<(), AudioOutputError> {
    let (endpoint_tx, endpoint_rx) = mpsc::channel();
    #[cfg(feature = "presentation-verification")]
    crate::record_burst(
        crate::BurstEvent::AudioOutputStage,
        0,
        None,
        [1, run.media_anchor.as_nanoseconds() as u64, 0],
    );
    let setup = (|| {
        #[cfg(test)]
        if let Some(hook) = startup_hook {
            hook()?;
        }
        let enumerator = DeviceEnumerator::new().map_err(wasapi_error)?;
        let device = enumerator
            .get_default_device(&Direction::Render)
            .map_err(wasapi_error)?;
        let device_id = device.get_id().map_err(wasapi_error)?;
        let mut callbacks = DeviceEventCallbacks::new();
        let default_endpoint_tx = endpoint_tx.clone();
        callbacks.set_default_device_callback(move |direction, role, _| {
            if is_default_render_endpoint(direction, role) {
                let _ = default_endpoint_tx.send(());
            }
        });
        let removed_endpoint_tx = endpoint_tx.clone();
        callbacks.set_device_removed_callback(move |removed_id| {
            if is_current_endpoint(&device_id, &removed_id) {
                let _ = removed_endpoint_tx.send(());
            }
        });
        let registration = enumerator
            .register_notification_callback(callbacks)
            .map_err(wasapi_error)?;
        let mut client = device.get_iaudioclient().map_err(wasapi_error)?;
        let wave_format = WaveFormat::new(
            32,
            32,
            &SampleType::Float,
            format.sample_rate as usize,
            format.channels as usize,
            None,
        );
        let (default_period, _) = client.get_device_period().map_err(wasapi_error)?;
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: default_period,
        };
        client
            .initialize_client(&wave_format, &Direction::Render, &mode)
            .map_err(wasapi_error)?;
        let session = client.get_audiosessioncontrol().map_err(wasapi_error)?;
        let mut session_callbacks = EventCallbacks::new();
        session_callbacks.set_disconnected_callback(move |_| {
            let _ = endpoint_tx.send(());
        });
        let session_registration = session
            .register_session_notification(session_callbacks)
            .map_err(wasapi_error)?;
        let event = client.set_get_eventhandle().map_err(wasapi_error)?;
        // SAFETY: event owns a live WASAPI event throughout this borrow. The
        // wake helper duplicates it before sharing; it never retains the borrow.
        let borrowed = unsafe { BorrowedHandle::borrow_raw(event.as_raw_handle()) };
        if let Err(error) = control_wake.install(borrowed) {
            // Waking is optional: preserve the existing bounded wait on failure.
            crate::diagnostic!("Audio control event duplication unavailable: {error}");
        }
        let render_client = client.get_audiorenderclient().map_err(wasapi_error)?;
        let clock = client.get_audioclock().map_err(wasapi_error)?;
        Ok::<_, AudioOutputError>((
            client,
            event,
            render_client,
            clock,
            registration,
            session_registration,
        ))
    })();
    let (client, event, render_client, clock, _registration, _session_registration) = match setup {
        Ok(resources) => resources,
        Err(error) => {
            let _ = run.ready_tx.send(Err(error.clone()));
            return Err(error);
        }
    };
    let mut reset = false;
    loop {
        let prepare = (|| {
            if reset {
                #[cfg(feature = "presentation-verification")]
                crate::record_burst(
                    crate::BurstEvent::AudioOutputStage,
                    0,
                    None,
                    [1, run.media_anchor.as_nanoseconds() as u64, 1],
                );
                // The previous loop stopped the stream and released every
                // render buffer before returning. Reset flushes device PCM and
                // its clock; no interface changes its owning MTA thread.
                client.reset_stream().map_err(wasapi_error)?;
                if endpoint_rx.try_recv().is_ok() {
                    return Err(AudioOutputError::EndpointChanged);
                }
            }
            crate::tempo::AudioTempo::new(format.sample_rate, run.tempo_rate)
                .map_err(AudioOutputError::from)
        })();
        let tempo = match prepare {
            Ok(tempo) => tempo,
            Err(error) => {
                let _ = run.ready_tx.send(Err(error.clone()));
                return Err(error);
            }
        };
        *initialized = true;
        #[cfg(feature = "presentation-verification")]
        crate::record_burst(
            crate::BurstEvent::AudioOutputStage,
            0,
            None,
            [
                2,
                run.media_anchor.as_nanoseconds() as u64,
                u64::from(reset),
            ],
        );
        let _ = run.ready_tx.send(Ok(()));
        let next = render_audio_loop(
            format,
            &run.audio_rx,
            control_rx,
            &client,
            &render_client,
            &event,
            &clock,
            run.media_anchor,
            &run.position_clock,
            &endpoint_rx,
            &run.volume,
            &run.meter,
            run.rate,
            tempo,
            run.paused,
        )?;
        match next {
            Some(next) => {
                // Drop the old bounded receiver before acknowledging reset, so
                // blocked old producers retire before the session joins them.
                // Queues, atomics and notifications are generation-local.
                *run = *next;
                reset = true;
            }
            None => return Ok(()),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_audio_loop(
    format: AudioFormat,
    audio_rx: &Receiver<AudioMessage>,
    control_rx: &Receiver<AudioControl>,
    client: &AudioClient,
    render_client: &AudioRenderClient,
    event: &Handle,
    clock: &AudioClock,
    _media_anchor: MediaTime,
    position_clock: &PositionClock,
    endpoint_rx: &Receiver<()>,
    volume: &AtomicU32,
    meter: &meter::Levels,
    rate: f32,
    mut tempo: crate::tempo::AudioTempo,
    mut paused: bool,
) -> Result<Option<Box<AudioRun>>, AudioOutputError> {
    let bytes_per_frame = format.channels as usize * size_of::<f32>();
    let queue_limit = format.sample_rate as usize * bytes_per_frame * BUFFERED_AUDIO_SECONDS;
    let mut queue = VecDeque::new();
    let mut output = Vec::new();
    let mut gain = VolumeRamp::new(
        f32::from_bits(volume.load(Ordering::Relaxed)),
        format.sample_rate,
    );
    let mut analyzer = meter::Analyzer::new(format.sample_rate);
    let silent = crate::silent_verification();
    let mut submitted_frames = 0_u64;
    let mut input_ended = false;
    let mut running = false;
    let run_clock = position_clock.run(rate);
    let clock_frequency = clock.get_frequency().map_err(wasapi_error)?;
    if clock_frequency == 0 {
        return Err(AudioOutputError::ZeroClockFrequency);
    }
    let (clock_origin, _) = clock.get_position().map_err(wasapi_error)?;

    loop {
        if endpoint_rx.try_recv().is_ok() {
            return Err(AudioOutputError::EndpointChanged);
        }
        while let Ok(control) = control_rx.try_recv() {
            match control {
                AudioControl::InitialAudioQueued => {}
                AudioControl::SetPaused(value) => {
                    paused = value;
                    if paused && running {
                        client.stop_stream().map_err(wasapi_error)?;
                        run_clock.pause();
                        running = false;
                    }
                }
                AudioControl::Shutdown => {
                    if running {
                        client.stop_stream().map_err(wasapi_error)?;
                    }
                    return Err(AudioOutputError::Closed);
                }
                AudioControl::Reprime(next) => {
                    if running {
                        client.stop_stream().map_err(wasapi_error)?;
                    }
                    return Ok(Some(next));
                }
            }
        }

        while !input_ended && queue.len() < queue_limit {
            match audio_rx.try_recv() {
                Ok(AudioMessage::Chunk(chunk)) => tempo.push(&chunk.bytes, &mut queue)?,
                Ok(AudioMessage::Skip(duration)) => {
                    // Finish pre-gap tempo output before locating the discontinuity.
                    // No PCM for the damaged interval is submitted to WASAPI.
                    tempo.restart(&mut queue)?;
                    let boundary = submitted_frames + (queue.len() / bytes_per_frame) as u64;
                    run_clock.skip_at(
                        u128::from(boundary) * 1_000_000_000 / u128::from(format.sample_rate),
                        duration,
                    );
                }
                Ok(AudioMessage::End) | Err(TryRecvError::Disconnected) => {
                    tempo.finish(&mut queue)?;
                    input_ended = true;
                }
                Err(TryRecvError::Empty) => break,
            }
        }

        if !paused {
            let available = client
                .get_available_space_in_frames()
                .map_err(wasapi_error)? as usize;
            let queued_frames = queue.len() / bytes_per_frame;
            let write_frames = available.min(queued_frames);
            output.clear();
            output.extend(queue.drain(..write_frames * bytes_per_frame));
            // Meter the edited mix before the independent listening gain and mute.
            analyzer.observe(meter, &output);
            gain.apply(&mut output, f32::from_bits(volume.load(Ordering::Relaxed)));
            render_client
                .write_to_device(
                    write_frames,
                    &output,
                    silent.then(|| wasapi::BufferFlags {
                        silent: true,
                        ..wasapi::BufferFlags::none()
                    }),
                )
                .map_err(wasapi_error)?;
            submitted_frames = submitted_frames.saturating_add(write_frames as u64);

            if !running
                && (write_frames > 0 || client.get_current_padding().map_err(wasapi_error)? > 0)
            {
                client.start_stream().map_err(wasapi_error)?;
                #[cfg(feature = "presentation-verification")]
                crate::record_burst(
                    crate::BurstEvent::AudioOutputStage,
                    0,
                    None,
                    [4, _media_anchor.as_nanoseconds() as u64, 0],
                );
                run_clock.start();
                running = true;
            }

            if input_ended
                && queue.is_empty()
                && client.get_current_padding().map_err(wasapi_error)? == 0
            {
                if running {
                    client.stop_stream().map_err(wasapi_error)?;
                    run_clock.pause();
                }
                return Ok(None);
            }
        }

        if running {
            let _ = event.wait_for_event(EVENT_WAIT_MILLISECONDS);
            let (device_position, _) = clock.get_position().map_err(wasapi_error)?;
            let elapsed = device_position.saturating_sub(clock_origin) as u128 * 1_000_000_000u128
                / u128::from(clock_frequency);
            run_clock.publish_device(elapsed);
        } else {
            match control_rx.recv_timeout(CONTROL_POLL_INTERVAL) {
                Ok(AudioControl::InitialAudioQueued) => {}
                Ok(AudioControl::SetPaused(value)) => paused = value,
                Ok(AudioControl::Shutdown) => return Err(AudioOutputError::Closed),
                Ok(AudioControl::Reprime(next)) => return Ok(Some(next)),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(AudioOutputError::Closed);
                }
            }
        }
    }
}

fn normalized_volume(volume: f32) -> f32 {
    // The output combines independent legacy saved gain and listening level.
    // Local timeline gain has already been applied to the decoded samples.
    volume
        .clamp(0.0, towavue_core::MAX_VOLUME * towavue_core::MAX_VOLUME)
        .max(0.0)
}

struct VolumeRamp {
    current: f32,
    target: f32,
    remaining: u32,
    ramp_frames: u32,
}

impl VolumeRamp {
    fn new(volume: f32, sample_rate: u32) -> Self {
        Self {
            current: volume,
            target: volume,
            remaining: 0,
            ramp_frames: (sample_rate / 200).max(1),
        }
    }

    fn apply(&mut self, bytes: &mut [u8], target: f32) {
        if target != self.target {
            self.target = target;
            self.remaining = self.ramp_frames;
        }
        if self.current == 1.0 && self.remaining == 0 {
            return;
        }
        for frame in bytes.as_chunks_mut::<8>().0 {
            if self.remaining > 0 {
                self.current += (self.target - self.current) / self.remaining as f32;
                self.remaining -= 1;
                if self.remaining == 0 {
                    self.current = self.target;
                }
            }
            for sample in frame.as_chunks_mut::<4>().0 {
                let value = f32::from_le_bytes(*sample);
                let scaled = if self.current == 0.0 {
                    0.0
                } else {
                    value * self.current
                };
                sample.copy_from_slice(&scaled.to_le_bytes());
            }
        }
    }
}

fn wasapi_error(error: wasapi::WasapiError) -> AudioOutputError {
    if matches!(&error, wasapi::WasapiError::Windows(error) if error.code() == AUDCLNT_E_DEVICE_INVALIDATED)
    {
        return AudioOutputError::EndpointChanged;
    }
    AudioOutputError::Wasapi(error.to_string())
}

fn is_default_render_endpoint(direction: Direction, role: Role) -> bool {
    direction == Direction::Render && role == Role::Console
}

fn is_current_endpoint(current_id: &str, removed_id: &str) -> bool {
    current_id == removed_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidated_wasapi_device_uses_endpoint_recovery_without_hiding_other_errors() {
        use windows::Win32::Foundation::E_FAIL;
        use windows::Win32::Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED;

        let invalidated = wasapi::WasapiError::Windows(AUDCLNT_E_DEVICE_INVALIDATED.into());
        assert!(matches!(
            wasapi_error(invalidated),
            AudioOutputError::EndpointChanged
        ));
        for error in [
            wasapi::WasapiError::Windows(E_FAIL.into()),
            wasapi::WasapiError::UnsupportedFormat,
            wasapi::WasapiError::DeviceNotFound("test endpoint".into()),
        ] {
            let diagnostic = error.to_string();
            assert!(matches!(
                wasapi_error(error),
                AudioOutputError::Wasapi(message) if message == diagnostic
            ));
        }
    }

    #[test]
    fn closed_controls_are_valid_only_after_successful_audio_drain() {
        let (audio_tx, _) = mpsc::sync_channel(1);
        let (control_tx, control_rx) = mpsc::channel();
        let (_, event_rx) = mpsc::channel();
        let output = AudioOutput {
            format: AudioFormat {
                sample_rate: 48_000,
                channels: 2,
            },
            audio_tx,
            control_tx,
            control_wake: Arc::new(ControlWake::default()),
            event_rx,
            position_clock: Arc::new(PositionClock::new(MediaTime::from_nanoseconds(123))),
            paused_position: Cell::new(None),
            initial_audio_queued: Arc::new(AtomicBool::new(false)),
            meter: Default::default(),
            volume: Arc::new(AtomicU32::new(1.0_f32.to_bits())),
            drained: Arc::new(AtomicBool::new(false)),
            thread: None,
        };
        output
            .set_paused(true)
            .expect("live receiver accepts controls");
        assert!(matches!(
            control_rx.try_recv(),
            Ok(AudioControl::SetPaused(true))
        ));
        drop(control_rx);
        assert!(matches!(
            output.set_paused(true),
            Err(AudioOutputError::Closed)
        ));
        output.drained.store(true, Ordering::Release);
        output
            .set_paused(true)
            .expect("completed audio can be paused");
        output
            .set_paused(false)
            .expect("completed audio can be resumed");
        assert_eq!(output.position().as_nanoseconds(), 123);
    }

    #[test]
    #[ignore = "opens the default WASAPI render endpoint to verify controls after drain"]
    fn live_drain_keeps_pause_and_resume_valid() {
        let format = AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        };
        for (rate, frames) in [
            (1.0, 4800),
            (0.25, 4800),
            (4.0, 4800),
            (0.25, 48),
            (4.0, 48),
        ] {
            let (wake_tx, wake_rx) = mpsc::channel();
            let output = match AudioOutput::start_with_settings(
                format,
                MediaTime::ZERO,
                0.0,
                rate,
                move || {
                    let _ = wake_tx.send(());
                },
            ) {
                Ok(output) => output,
                Err(AudioOutputError::Wasapi(error)) => {
                    eprintln!("SKIP live drain: no usable default render endpoint: {error}");
                    return;
                }
                Err(error) => panic!("audio setup failed: {error}"),
            };
            output
                .push(AudioChunk {
                    format,
                    frames,
                    bytes: vec![0; frames * 8],
                    presentation_time: MediaTime::ZERO,
                })
                .expect("queue silence");
            output.finish().expect("finish audio");
            wake_rx
                .recv_timeout(Duration::from_secs(3))
                .expect("audio wakes its consumer without polling");
            let event = output.event_rx.try_recv().expect("result precedes wake");
            assert_eq!(event, AudioOutputEvent::Drained);
            let position = output.position();
            output
                .set_paused(true)
                .expect("pause video tail after audio drain");
            output
                .set_paused(false)
                .expect("resume video tail after audio drain");
            assert_eq!(output.position(), position);
            eprintln!("PASS live drain: frames={frames}, rate={rate}, muted default endpoint");
        }
    }

    #[test]
    #[ignore = "opens the default WASAPI render endpoint for real-time clock checks"]
    fn live_rate_clock_preserves_pause_and_scaled_progress() {
        let format = AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        };
        for rate in [0.25, 0.5, 2.0, 4.0] {
            let output =
                match AudioOutput::start_with_settings(format, MediaTime::ZERO, 0.0, rate, || {}) {
                    Ok(output) => output,
                    Err(AudioOutputError::Wasapi(error)) => {
                        eprintln!(
                            "SKIP live rate clock: no usable default render endpoint: {error}"
                        );
                        return;
                    }
                    Err(error) => panic!("live tempo setup failed: {error}"),
                };
            let sender = output.sender();
            let producer = thread::spawn(move || {
                for _ in 0..1000 {
                    let chunk = AudioChunk {
                        format,
                        frames: 4800,
                        bytes: vec![0; 4800 * 8],
                        presentation_time: MediaTime::ZERO,
                    };
                    if sender.push(chunk).is_err() {
                        return;
                    }
                }
            });
            thread::sleep(Duration::from_millis(500));
            let before = output.position().as_seconds_f64();
            let started = Instant::now();
            thread::sleep(Duration::from_millis(600));
            let elapsed = started.elapsed().as_secs_f64();
            let progress = output.position().as_seconds_f64() - before;
            eprintln!("rate={rate} source_progress={progress:.3} wall_elapsed={elapsed:.3}");
            assert!((progress - elapsed * f64::from(rate)).abs() < 0.15);
            output.set_paused(true).expect("pause");
            thread::sleep(Duration::from_millis(100));
            let paused = output.position();
            thread::sleep(Duration::from_millis(150));
            assert_eq!(output.position(), paused);
            output.set_paused(false).expect("resume");
            thread::sleep(Duration::from_millis(250));
            assert!(output.position() > paused);
            drop(output);
            producer.join().expect("producer exits on close");
        }
    }

    #[test]
    fn volume_ramp_preserves_stereo_and_reaches_exact_mute_across_buffers() {
        let samples = [0.5_f32, -0.25].repeat(4);
        let source = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect::<Vec<_>>();
        let mut gain = VolumeRamp::new(1.0, 800);
        let mut unity = source.clone();
        gain.apply(&mut unity, 1.0);
        assert_eq!(unity, source);
        let mut first = source[..16].to_vec();
        let mut second = source[16..].to_vec();
        gain.apply(&mut first, 0.0);
        gain.apply(&mut second, 0.0);
        let actual = first.iter().chain(&second).copied().collect::<Vec<_>>();
        let expected = [0.375_f32, -0.1875, 0.25, -0.125, 0.125, -0.0625, 0.0, 0.0];
        assert_eq!(
            actual,
            expected
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect::<Vec<_>>()
        );
        let mut muted = source.clone();
        gain.apply(&mut muted, 0.0);
        assert!(muted.iter().all(|byte| *byte == 0));
        let mut louder = source.clone();
        gain.apply(&mut louder, 2.0);
        assert_eq!(
            &louder[louder.len() - 8..],
            [1.0_f32, -0.5]
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            source,
            samples
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn initial_volume_is_applied_without_a_full_volume_startup() {
        let mut gain = VolumeRamp::new(0.0, 48_000);
        let mut output = [0.5_f32, -0.5]
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect::<Vec<_>>();
        gain.apply(&mut output, 0.0);
        assert_eq!(output, vec![0; 8]);
        assert_eq!(normalized_volume(f32::NAN), 0.0);
        assert_eq!(normalized_volume(-1.0), 0.0);
        assert_eq!(normalized_volume(3.0), 3.0);
        assert_eq!(normalized_volume(4.0), 4.0);
        assert_eq!(normalized_volume(9.0), 4.0);
        let mut gain = VolumeRamp::new(normalized_volume(4.0), 48_000);
        let mut samples = [0.01_f32, -0.01]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>();
        gain.apply(&mut samples, 4.0);
        for (sample, expected) in samples.as_chunks::<4>().0.iter().zip([0.04_f32, -0.04]) {
            assert!((f32::from_le_bytes(*sample) - expected).abs() < 0.000001);
        }
    }

    #[test]
    fn rejects_non_stereo_format_before_opening_device() {
        let error = AudioOutput::start(AudioFormat {
            sample_rate: 48_000,
            channels: 1,
        })
        .err()
        .expect("mono must be rejected");

        assert!(matches!(
            error,
            AudioOutputError::UnsupportedFormat(48_000, 1)
        ));
    }

    #[test]
    fn filters_endpoint_notifications_to_the_active_console_renderer() {
        assert!(is_default_render_endpoint(Direction::Render, Role::Console));
        assert!(!is_default_render_endpoint(
            Direction::Capture,
            Role::Console
        ));
        assert!(!is_default_render_endpoint(
            Direction::Render,
            Role::Multimedia
        ));
        assert!(is_current_endpoint("active", "active"));
        assert!(!is_current_endpoint("active", "other"));
    }
}
