use super::*;

// Logical points keep pointer tracking and momentum independent of display density.
const MIN_SPEED: f32 = 120.0;
const MAX_SPEED: f32 = 4_000.0;
const MAX_ACCUMULATED_SPEED: f32 = 12_000.0;
const REPEAT_WINDOW: f64 = 0.3;
const DECELERATION: f32 = 4_000.0;

#[derive(Clone, PartialEq)]
struct Scope {
    folder: PathBuf,
    generation: u64,
    current: Option<PathBuf>,
    rect: Rect,
    density: f32,
}

#[derive(Clone, Copy)]
struct Held {
    point: egui::Pos2,
    time: f64,
    edge_velocity: Option<(f64, f32)>,
}

impl Held {
    // egui clears velocity history on PointerGone. Bridge that gap for an
    // owned swipe only, using the same 100 ms history window as the pointer.
    fn sample(
        &mut self,
        point: egui::Pos2,
        axis: usize,
        time: f64,
        measured: f32,
        departed: bool,
    ) -> f32 {
        let delta = point[axis] - self.point[axis];
        let elapsed = time - self.time;
        self.point = point;
        self.time = time;
        if self.edge_velocity.is_none() && !departed {
            return measured;
        }
        if measured != 0.0 || self.edge_velocity.is_none() {
            self.edge_velocity = Some((time, measured));
        }
        if measured == 0.0 && delta != 0.0 && elapsed > 0.0 && elapsed <= 0.1 {
            self.edge_velocity = Some((time, delta / elapsed as f32));
        }
        self.edge_velocity
            .filter(|(at, _)| time - at <= 0.1)
            .map_or(0.0, |(_, speed)| speed)
    }
}

// Store signed scroll travel, not pointer velocity. Fit the deceleration to
// the available distance at release, rather than cutting off a fast coast
// at the edge. Short tails still get several frames of visible easing.
#[derive(Clone, Copy)]
struct Coast {
    start: f64,
    initial: f32,
    distance: f32,
    duration: f32,
}

impl Coast {
    fn new(start: f64, initial: f32, speed: f32, maximum: f32) -> Self {
        let duration = speed.abs() / DECELERATION;
        let mut coast = Self {
            start,
            initial,
            distance: -0.5 * speed * duration,
            duration,
        };
        if maximum.is_finite() {
            coast.limit(if speed > 0. {
                initial
            } else {
                maximum - initial
            });
        }
        coast
    }

    fn limit(&mut self, available: f32) {
        if available < self.distance.abs() {
            self.distance = available.max(0.).copysign(self.distance);
            self.duration = (2. * self.distance.abs() / DECELERATION).sqrt().max(0.12);
        }
    }

    fn progress(self, now: f64) -> f32 {
        ((now - self.start) as f32 / self.duration).clamp(0., 1.)
    }

    fn position(self, progress: f32) -> f32 {
        self.initial + self.distance * (progress * (2. - progress))
    }

    fn pointer_speed(self, now: f64) -> f32 {
        -2. * self.distance / self.duration * (1. - self.progress(now))
    }
}

#[derive(Clone, Default)]
pub(crate) struct State {
    scope: Option<Scope>,
    last_frame: Option<u64>,
    press_origin: Option<egui::Pos2>,
    pub(crate) exclusions: Vec<Rect>,
    pointer: Option<Held>,
    coast: Option<Coast>,
    carry: Option<(f64, f32)>,
}

// Keep the palette's press away from all underlying scroll surfaces,
// including discarded passes after the palette closed. Gallery controls
// must stay enabled for accessibility and ordinary outside clicks.
pub(crate) fn block_for_frame(context: &egui::Context) {
    let frame = context.cumulative_frame_nr();
    context.data_mut(|data| data.insert_temp(egui::Id::new("palette-swipe-block"), frame));
}

// Card presses also brake inertia, even when the card owns drag-and-drop.
// Keep that decision through button-up and any discarded layout passes.
#[derive(Clone, Copy)]
struct CardPress {
    time: f64,
    braking: bool,
}

pub(crate) fn clicked(response: &egui::Response) -> bool {
    if !response.clicked() {
        return false;
    }
    let ctx = &response.ctx;
    if !ctx.input(|i| i.pointer.primary_released()) {
        return true;
    }
    let press = ctx.data(|d| d.get_temp::<CardPress>(egui::Id::new("swipe-card-press")));
    press.is_none_or(|p| !p.braking && ctx.input(|i| i.time - p.time <= 0.22))
}

impl State {
    pub(crate) fn stop_at_edge(&mut self) {
        self.coast = None;
        self.carry = None;
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn update(
        &mut self,
        response: &egui::Response,
        snapshot: &FolderSnapshot,
        current: Option<&Path>,
        offset: &mut f32,
        maximum: f32,
        recenter: bool,
    ) {
        let scope = Scope {
            folder: snapshot.folder_path.clone(),
            // Scrolling belongs to the viewport, not the asynchronous Shell listing.
            // Card transfers retain their separate generation-checked ownership.
            generation: 0,
            current: current.map(Path::to_owned),
            rect: response.rect,
            density: response.ctx.pixels_per_point(),
        };
        self.update_axis(response, scope, 0, offset, maximum, recenter);
    }

    pub(crate) fn strip_delta(
        &mut self,
        response: &egui::Response,
        identity: egui::Id,
        axis: usize,
        reset: bool,
    ) -> f32 {
        let scope = Scope {
            folder: PathBuf::new(),
            generation: identity.value(),
            current: None,
            rect: response.rect,
            density: response.ctx.pixels_per_point(),
        };
        // A variable-pitch strip stores its position relative to the center
        // card. Keep inertia relative too when a decoded card changes size.
        let mut offset = 0.0;
        self.update_axis(response, scope, axis, &mut offset, f32::INFINITY, reset);
        if let Some(coast) = &mut self.coast {
            coast.initial -= offset;
        }
        offset
    }

    // A strip only knows the remaining variable-pitch distance after applying
    // the final held delta. Resolve it once, before the first coast step.
    pub(crate) fn limit_strip_coast(&mut self, ctx: &Context, available: impl FnOnce(f32) -> f32) {
        if let Some(coast) = &mut self.coast
            && coast.start == ctx.input(|i| i.time)
        {
            coast.limit(available(coast.distance));
        }
    }

    pub(crate) fn update_vertical(
        &mut self,
        response: &egui::Response,
        identity: egui::Id,
        offset: &mut f32,
        maximum: f32,
        reset: bool,
    ) {
        let scope = Scope {
            folder: PathBuf::new(),
            generation: identity.value(),
            current: None,
            rect: response.rect,
            density: response.ctx.pixels_per_point(),
        };
        self.update_axis(response, scope, 1, offset, maximum, reset);
    }

    fn update_axis(
        &mut self,
        response: &egui::Response,
        scope: Scope,
        axis: usize,
        offset: &mut f32,
        maximum: f32,
        recenter: bool,
    ) {
        let minimum = if maximum.is_infinite() {
            f32::NEG_INFINITY
        } else {
            0.0
        };
        let context = &response.ctx;
        let frame = context.cumulative_frame_nr();
        if self.last_frame == Some(frame) {
            return;
        }
        if response.enabled()
            && context.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| response.interact_rect.contains(p))
            })
        {
            let press = CardPress {
                time: context.input(|i| i.time),
                braking: self.coast.is_some(),
            };
            context.data_mut(|d| d.insert_temp(egui::Id::new("swipe-card-press"), press));
        }
        let interrupted = context
            .data(|data| data.get_temp::<u64>(egui::Id::new("palette-swipe-block")) == Some(frame))
            || crate::cursor::pointer_gestures_cancelled(context)
            || context.input(|input| {
                !input.focused
                    || input.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::WindowFocused(false)
                                | egui::Event::Key { pressed: true, .. }
                                | egui::Event::MouseWheel { .. }
                        )
                    })
            });
        let changed = self.scope.as_ref() != Some(&scope)
            || self.last_frame.is_some_and(|last| frame > last + 1);
        self.scope = Some(scope);
        self.last_frame = Some(frame);
        if changed || !response.enabled() || recenter || interrupted {
            self.pointer = None;
            self.coast = None;
            self.carry = None;
            self.press_origin = None;
            return;
        }
        let (pointer, events, time) =
            context.input(|input| (input.pointer.clone(), input.events.clone(), input.time));
        let (press, release) =
            crate::view_drag_button_positions(response, egui::PointerButton::Primary);
        // A palette can disappear before button-up. Only accept a drag after
        // this viewport saw its own press, never a later global press_origin
        // or drag-stopped response from another layer.
        if pointer.primary_pressed() {
            self.press_origin = press.filter(|p| !self.exclusions.iter().any(|r| r.contains(*p)));
        }
        let origin = self.press_origin;
        if !pointer.primary_down() {
            self.press_origin = None;
        }
        // A press brakes immediately. Only a new background swipe may reuse the
        // remaining speed, and only if it releases promptly in the same direction.
        if pointer.any_pressed() {
            self.carry = self.coast.take().and_then(|coast| {
                let remaining = coast.pointer_speed(time);
                (press.is_some() && origin.is_some() && remaining.abs() >= MIN_SPEED)
                    .then_some((time, remaining))
            });
        }
        // egui may not retain a drag owner when a complete gesture arrives in
        // one frame. Use the last presented hit regions, never borrow a card
        // or scrollbar press just because the release lies over empty space.
        let batched = press
            .zip(release)
            .is_some_and(|(start, end)| start.distance_sq(end) > 36.0);
        let owns_drag = origin.is_some()
            && (response.dragged_by(egui::PointerButton::Primary)
                || response.drag_stopped_by(egui::PointerButton::Primary)
                || batched
                || self.pointer.is_some());
        let starts_here = self.pointer.is_none() && press.is_some();
        if owns_drag && self.pointer.is_none() {
            self.pointer = origin.map(|point| Held {
                point,
                time,
                edge_velocity: None,
            });
        }
        if owns_drag && let Some(mut held) = self.pointer {
            let mut previous = held.point;
            let mut released = false;
            let mut started = !starts_here;
            for event in &events {
                if let egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } = event
                {
                    started = true;
                    previous = *pos;
                    continue;
                }
                if !started {
                    continue;
                }
                let (point, release) = match event {
                    egui::Event::PointerMoved(point) => (*point, false),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    } => (*pos, true),
                    _ => continue,
                };
                *offset = (*offset - (point[axis] - previous[axis])).clamp(minimum, maximum);
                previous = point;
                if release {
                    released = true;
                    break;
                }
            }
            let speed = held.sample(
                previous,
                axis,
                time,
                pointer.velocity()[axis],
                events.contains(&egui::Event::PointerGone),
            );
            if released {
                let velocity = self.release_speed(time, speed);
                self.coast = (velocity.abs() >= MIN_SPEED)
                    .then(|| Coast::new(time, *offset, velocity, maximum));
            }
            self.pointer = (pointer.primary_down() && !released).then_some(held);
            if response.dragged() {
                context.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        } else if !pointer.primary_down() {
            self.pointer = None;
            self.carry = None;
        }
        if let Some(coast) = self.coast {
            let progress = coast.progress(time);
            *offset = coast.position(progress).clamp(minimum, maximum);
            if progress >= 1.
                || coast.distance == 0.
                || (*offset <= minimum && coast.distance < 0.)
                || (*offset >= maximum && coast.distance > 0.)
            {
                self.coast = None;
            } else {
                context.request_repaint();
            }
        }
    }

    fn release_speed(&mut self, time: f64, velocity: f32) -> f32 {
        let velocity = velocity.clamp(-MAX_SPEED, MAX_SPEED);
        let carry = self.carry.take();
        if velocity.abs() < MIN_SPEED {
            return 0.0;
        }
        let extra = carry.map_or(0.0, |(pressed, speed)| {
            if (0.0..=REPEAT_WINDOW).contains(&(time - pressed))
                && speed.signum() == velocity.signum()
            {
                remaining_speed(speed, time - pressed)
            } else {
                0.0
            }
        });
        (velocity + extra).clamp(-MAX_ACCUMULATED_SPEED, MAX_ACCUMULATED_SPEED)
    }
}

fn remaining_speed(speed: f32, elapsed: f64) -> f32 {
    speed.signum() * (speed.abs() - DECELERATION * elapsed.max(0.0) as f32).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_coasts_ease_to_both_edges_without_changing_unbounded_motion() {
        for (initial, speed, end) in [(0., -4000., 12.), (12., 4000., 0.)] {
            let bounded = Coast::new(0., initial, speed, 12.);
            let mut strip = Coast::new(0., initial, speed, f32::INFINITY);
            strip.limit(12.);
            for coast in [bounded, strip] {
                let at = |t| coast.position(coast.progress(t));
                assert_eq!(at(0.), initial);
                assert_eq!(at(0.15), end);
                let mut step = f32::INFINITY;
                for frame in 1..=7 {
                    let next = (at(frame as f64 / 60.) - at((frame - 1) as f64 / 60.)).abs();
                    assert!(next > 0. && next < step);
                    step = next;
                }
                assert_eq!(coast.pointer_speed(0.15), 0.);
            }
        }
        let free = Coast::new(0., 100., -2000., 5000.);
        assert_eq!(free.position(free.progress(0.25)), 475.);
        assert_eq!(free.pointer_speed(0.25), -1000.);
        assert_eq!(free.position(free.progress(1.)), 600.);
    }
}
