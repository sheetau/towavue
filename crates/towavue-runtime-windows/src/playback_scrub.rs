//! A paused transport owns its current frame and the next playback frames.
//! Once a drag leaves that window, follow its latest position on a separate
//! video-only input. There is no audio clock, transport seek or request queue.
use super::*;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

struct Window {
    target: i64,
    reverse: bool,
    frames: VecDeque<PresentationFrame>,
    // The app passes only a timestamp between layout and drawing. The matching
    // surface cannot be evicted until the next layout chooses another frame.
    pinned: Option<MediaTime>,
}

struct Shared {
    window: Mutex<Window>,
    wake: Condvar,
    stop: AtomicBool,
    step: i64,
}

pub(super) struct Feed {
    shared: Arc<Shared>,
    worker: JoinHandle<()>,
}

impl Feed {
    fn start(session: &PlaybackSession, target: MediaTime, step: i64) -> Option<Self> {
        let source = session.source.clone()?;
        let owner = session.input_owner.clone()?;
        let track = session.video_track;
        let device = session.graphics_device.clone();
        let timeline = session.timeline.clone();
        let end = session.range_end();
        let generation = session.video_generation;
        let notify = session.notify.clone();
        let shared = Arc::new(Shared {
            window: Mutex::new(Window {
                target: target.as_nanoseconds(),
                reverse: session.current_video_time().is_some_and(|t| target < t),
                frames: VecDeque::new(),
                pinned: None,
            }),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            step,
        });
        let state = shared.clone();
        let worker = thread::Builder::new()
            .name("towavue-scrub".into())
            .spawn(move || {
                // Hold the retained original through decoder teardown. A file
                // replaced since playback opened must never supply new pixels.
                let stopped = || state.stop.load(Ordering::Relaxed);
                // Quick gestures often finish within a single display interval.
                // Let those retire without opening another demuxer or codec.
                let guard = state.window.lock().expect("scrub window");
                drop(
                    state
                        .wake
                        .wait_timeout_while(guard, Duration::from_millis(24), |_| !stopped())
                        .expect("scrub start"),
                );
                if stopped() || source.path() != owner.path() {
                    return;
                }
                let Ok(lease) = source.verify_for_copy() else {
                    return;
                };
                let Ok(mut input) =
                    decode::ParallelInput::open_tracked_video_track(owner.path(), track, &stopped)
                else {
                    return;
                };
                drop(lease);
                let ready = || notify(PlaybackEvent::VideoReady(generation));
                let mut next = Instant::now();
                while !stopped() {
                    // Coalesce fast jumps and reverse refills. Forward movement
                    // normally stays in the same decode call for the whole drag.
                    let mut window = state.window.lock().expect("scrub window");
                    while !stopped() && Instant::now() < next {
                        window = state
                            .wake
                            .wait_timeout(window, next.saturating_duration_since(Instant::now()))
                            .expect("scrub throttle")
                            .0;
                    }
                    if stopped() {
                        break;
                    }
                    let target = window.target;
                    let reverse = window.reverse;
                    drop(window);
                    next = Instant::now() + Duration::from_millis(65);
                    let lead = if reverse {
                        (step * 9).min(300_000_000)
                    } else {
                        step / 2
                    };
                    let start = MediaTime::from_nanoseconds(target.saturating_sub(lead).max(0));
                    let mut publish = |frame: PresentationFrame| {
                        // A turn back to forward movement can reuse this same
                        // pass. Only retain copies within its reverse prefix.
                        let history = reverse
                            && frame.presentation_time().as_nanoseconds()
                                <= target.saturating_add(step);
                        state.publish(frame, &device, history, &ready)
                    };
                    let result = if let Some(plan) = &timeline {
                        let mut result = Ok(());
                        for segment in timeline::segments(plan, start, true, end) {
                            result = decode_frames(
                                &mut input,
                                &device,
                                segment.source_target(start),
                                Some(segment.source_end()),
                                &stopped,
                                |_| {},
                                |mut frame| {
                                    if let Some(pts) =
                                        segment.edited_time(frame.presentation_time())
                                    {
                                        frame.set_time(pts);
                                        publish(frame)
                                    } else {
                                        true
                                    }
                                },
                            );
                            if result.is_err() || stopped() {
                                break;
                            }
                        }
                        result
                    } else {
                        decode_frames(
                            &mut input,
                            &device,
                            start,
                            end,
                            &stopped,
                            |_| {},
                            &mut publish,
                        )
                    };
                    if stopped() {
                        break;
                    }
                    // An interrupted pass follows the newest request. At EOF
                    // or on failure, avoid retrying the same position in a loop.
                    if !matches!(result, Err(decode::DecodeError::ConsumerClosed))
                        || state.window.lock().expect("scrub window").target == target
                    {
                        ready();
                        let guard = state.window.lock().expect("scrub window");
                        drop(
                            state
                                .wake
                                .wait_while(guard, |w| !stopped() && w.target == target)
                                .expect("scrub end"),
                        );
                    }
                }
            })
            .ok()?;
        Some(Self { shared, worker })
    }

    pub(super) fn stop(self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // Synchronize with the predicate before waking a parked decoder.
        drop(self.shared.window.lock().expect("scrub window"));
        self.shared.wake.notify_one();
        let _ = self.worker.join();
    }

    pub(super) fn with_frame<R>(
        &self,
        time: MediaTime,
        draw: impl FnOnce(&PresentationFrame) -> R,
    ) -> Option<R> {
        let window = self.shared.window.lock().expect("scrub window");
        window
            .frames
            .iter()
            .find(|f| f.presentation_time() == time)
            .map(draw)
    }
}

impl Shared {
    fn publish(
        &self,
        mut frame: PresentationFrame,
        device: &GraphicsDevice,
        reverse: bool,
        ready: &impl Fn(),
    ) -> bool {
        let pts = frame.presentation_time().as_nanoseconds();
        // Keep the forward path zero-copy. Reverse motion needs a small run
        // of preceding frames. Release decoder pool references before storing
        // that run, bounding storage by both frame count and estimated bytes.
        let capacity = if reverse {
            let bytes = match &mut frame {
                PresentationFrame::Hardware(f) => {
                    if f.retain_surface(device).is_err() {
                        return false;
                    }
                    u64::from(f.width) * u64::from(f.height) * 4
                }
                PresentationFrame::Software(f) => f.rgba.len() as u64,
            };
            (48 * 1024 * 1024 / bytes.max(1)).clamp(2, 12) as usize
        } else {
            3
        };
        let mut window = self.window.lock().expect("scrub window");
        while window.frames.len() >= capacity {
            let index = usize::from(
                window
                    .frames
                    .front()
                    .is_some_and(|f| Some(f.presentation_time()) == window.pinned),
            );
            let retired = window.frames.remove(index).expect("unpinned frame");
            // Native surface release must not hold up pointer updates.
            drop(window);
            drop(retired);
            window = self.window.lock().expect("scrub window");
        }
        window.frames.push_back(frame);
        let reached = pts >= window.target;
        drop(window);
        if reached {
            ready();
        }
        let mut window = self.window.lock().expect("scrub window");
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
            let delta = window.target.saturating_sub(pts);
            if delta > 400_000_000 {
                return false;
            }
            if delta > 0 {
                return true;
            }
            if delta < -(self.step / 2)
                && !window.frames.iter().any(|f| {
                    f.presentation_time()
                        .as_nanoseconds()
                        .abs_diff(window.target)
                        <= (self.step / 2) as u64
                })
            {
                return false;
            }
            window = self.wake.wait(window).expect("scrub demand");
        }
    }
}

impl PlaybackSession {
    // Called only when a seek is about to discard both queues. Move the
    // selected surface before stopping the feed, without copying its pixels.
    pub(super) fn take_scrub_preview(&mut self) -> Option<PresentationFrame> {
        let time = self.scrub_selection.take()?;
        if self.current_video_time()? == time {
            return None;
        }
        let matches = |q: &QueuedVideoFrame| {
            q.frame.presentation_time() == time && self.matches_current_geometry(&q.frame)
        };
        if self.pending_video.as_ref().is_some_and(matches) {
            return self.pending_video.take().map(|q| q.frame);
        }
        if let Some(index) = self.scrub_ahead.iter().position(matches) {
            return self.scrub_ahead.remove(index).map(|q| q.frame);
        }
        let mut window = self
            .scrub_feed
            .as_ref()?
            .shared
            .window
            .lock()
            .expect("scrub window");
        let index = window
            .frames
            .iter()
            .position(|f| f.presentation_time() == time)?;
        window.frames.remove(index)
    }

    pub fn end_scrub_preview(&mut self) {
        self.scrub_selection = None;
        if let Some(feed) = self.scrub_feed.take() {
            feed.stop();
        }
    }

    /// Prefer already decoded playback pixels. A single lazy feed follows
    /// requests outside that small window without consuming the playback FIFO.
    pub fn scrub_preview_time(&mut self, target: MediaTime) -> Option<MediaTime> {
        self.scrub_selection = self.select_scrub_preview(target);
        self.scrub_selection
    }

    fn select_scrub_preview(&mut self, target: MediaTime) -> Option<MediaTime> {
        if !self.paused || self.video_refresh_pending || self.current_video.is_none() {
            return None;
        }
        let ready = self.ready_scrub_time(target);
        let step = (1e9 / self.source_video_frame_rate.unwrap_or(30.0)).clamp(1., 1e9) as i64;
        let distance = |t: MediaTime| t.as_nanoseconds().abs_diff(target.as_nanoseconds());
        if self.scrub_feed.is_none() && ready.is_none_or(|t| distance(t) > (step / 2) as u64) {
            self.scrub_feed = Feed::start(self, target, step);
        }
        let Some(feed) = &self.scrub_feed else {
            return ready;
        };
        let mut window = feed.shared.window.lock().expect("scrub window");
        let request = target.as_nanoseconds();
        if request != window.target {
            window.reverse = request < window.target;
            window.target = request;
            feed.shared.wake.notify_one();
        }
        let tolerance = (step * 2).clamp(40_000_000, 150_000_000) as u64;
        window.pinned = window
            .frames
            .iter()
            .filter(|frame| self.matches_current_geometry(frame))
            .map(PresentationFrame::presentation_time)
            .min_by_key(|t| distance(*t))
            .filter(|&t| {
                distance(t) <= tolerance && ready.is_none_or(|r| distance(t) < distance(r))
            });
        window.pinned.or(ready)
    }
}
