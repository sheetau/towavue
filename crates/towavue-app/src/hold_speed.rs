use crate::*;

pub(crate) mod keyboard;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Begin(u64),
    End(u64),
    Progress(u64, u8),
    Commit(u64),
}

pub(super) struct Held {
    token: u64,
    media: u64,
    rate: f32,
    progress: u8,
    pub(super) was_paused: bool,
}

#[derive(Clone, Copy)]
struct Press {
    id: egui::Id,
    token: u64,
    origin: egui::Pos2,
    start: f64,
    active: bool,
    progress: u8,
}

#[derive(Clone, Default)]
struct Input {
    press: Option<Press>,
    sequence: u64,
    claimed: Option<u64>,
    processed: Option<u64>,
    suppress: Option<egui::Id>,
    consumed: Option<(egui::Id, u64)>,
    clicked: Option<(egui::Id, u64)>,
}

fn input_id() -> egui::Id {
    egui::Id::new("temporary-speed-hold")
}

pub(super) fn pending_press_origin(response: &egui::Response) -> Option<egui::Pos2> {
    response
        .ctx
        .data(|data| data.get_temp::<Input>(input_id()))?
        .press
        .filter(|press| press.id == response.id && !press.active)
        .map(|press| press.origin)
}

fn cancel_input(context: &egui::Context) -> bool {
    context.data_mut(|data| {
        let input = data.get_temp_mut_or_default::<Input>(input_id());
        let press = input.press.take();
        if let Some(press) = press {
            input.suppress = Some(press.id);
        }
        press.is_some()
    })
}

// One owner per press, including discarded egui passes. A cancelled/held press
// cannot become a normal Play click when its eventual release arrives.
const LATCH_DISTANCE: f32 = 60.0;

fn update(response: &egui::Response, enabled: bool, allow_latch: bool) -> (Option<Action>, bool) {
    let context = &response.ctx;
    let (events, now, down, position, focused, modifiers) = context.input(|input| {
        (
            input.events.clone(),
            input.time,
            input.pointer.primary_down(),
            input.pointer.interact_pos(),
            input.focused,
            input.modifiers,
        )
    });
    let frame = context.cumulative_frame_nr();
    let mut input = context
        .data(|data| data.get_temp::<Input>(input_id()))
        .unwrap_or_default();
    let mut action = None;
    let mut first_event = 0;
    if input.claimed != Some(frame)
        && enabled
        && focused
        && response.enabled()
        && !egui::Popup::is_any_open(context)
        && let Some((index, origin, modifiers)) =
            events
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, event)| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers,
                    } => Some((index, *pos, *modifiers)),
                    _ => None,
                })
        && modifiers.is_none()
        && response.interact_rect.contains(origin)
        && context.layer_id_at(origin) == Some(response.layer_id)
    {
        if let Some(press) = input.press.filter(|press| press.active) {
            action = Some(Action::End(press.token));
        }
        first_event = index + 1;
        input.sequence = input.sequence.wrapping_add(1);
        input.press = Some(Press {
            id: response.id,
            token: input.sequence,
            origin,
            start: now,
            active: false,
            progress: 0,
        });
        input.claimed = Some(frame);
        input.suppress = None;
    }
    if input.processed != Some(frame)
        && let Some(mut press) = input.press.filter(|press| press.id == response.id)
    {
        input.processed = Some(frame);
        let distance = context.options(|options| options.input_options.max_click_dist);
        let events = &events[first_event..];
        let release = events.iter().find_map(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } => Some(*pos),
            _ => None,
        });
        let released = release.is_some();
        let progress = release.or(position).map_or(0, |pos| {
            (((pos.y - press.origin.y) / LATCH_DISTANCE).clamp(0.0, 1.0) * 100.0).floor() as u8
        });
        let latch = press.active && allow_latch;
        let moved = events.iter().any(|event| match event {
            egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } => {
                pos.distance(press.origin) > distance
            }
            _ => false,
        }) || position.is_none_or(|pos| pos.distance(press.origin) > distance);
        let interrupted = !enabled
            || !response.enabled()
            || !focused
            || !modifiers.is_none()
            || egui::Popup::is_any_open(context)
            || events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::PointerGone
                        | egui::Event::WindowFocused(false)
                        | egui::Event::Key { pressed: true, .. }
                        | egui::Event::PointerButton {
                            button: egui::PointerButton::Secondary,
                            pressed: true,
                            ..
                        }
                )
            });
        if (moved && !latch) || interrupted || !down || released {
            if press.active {
                action = Some(if latch && released && !interrupted && progress == 100 {
                    Action::Commit(press.token)
                } else {
                    Action::End(press.token)
                });
            }
            if press.active || moved || interrupted {
                input.suppress = Some(press.id);
                input.consumed = Some((press.id, frame));
            } else if released {
                input.clicked = Some((press.id, frame));
            }
            input.press = None;
        } else if latch && progress != press.progress {
            press.progress = progress;
            input.press = Some(press);
            action = Some(Action::Progress(press.token, progress));
        } else if !press.active {
            let remaining = (0.4 - (now - press.start)).max(0.0);
            if remaining == 0.0 {
                press.active = true;
                input.press = Some(press);
                action = Some(Action::Begin(press.token));
            } else {
                context.request_repaint_after(Duration::from_secs_f64(remaining));
            }
        }
    }
    if input.suppress == Some(response.id) && !down {
        input.consumed = Some((response.id, frame));
        input.suppress = None;
    }
    let consumed = input.consumed == Some((response.id, frame))
        || input.suppress == Some(response.id)
        || input
            .press
            .is_some_and(|press| press.id == response.id && press.active);
    context.data_mut(|data| data.insert_temp(input_id(), input));
    (action, consumed)
}

#[cfg(test)]
mod tests;

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    fn hold_enabled(&self) -> bool {
        matches!(self.media_kind, Some(MediaKind::Video | MediaKind::Audio))
            && matches!(self.state, PlaybackState::Playing | PlaybackState::Paused)
            && self.session.is_some()
            && !self.modal_input_blocked()
            && !self.palette_open
            && !self.thumbnail_view_open
            && self
                .playback_duration()
                .is_none_or(|duration| !duration.is_zero())
    }

    pub(super) fn hold_response(
        &self,
        response: &egui::Response,
        actions: &mut Vec<UiAction>,
    ) -> bool {
        self.hold_response_enabled(response, actions, self.hold_enabled())
    }

    fn hold_response_enabled(
        &self,
        response: &egui::Response,
        actions: &mut Vec<UiAction>,
        enabled: bool,
    ) -> bool {
        let (action, consumed) =
            update(response, enabled, self.media_kind == Some(MediaKind::Video));
        if let Some(action) = action {
            actions.push(UiAction::HoldSpeed(
                self.media_generation,
                self.generation,
                action,
            ));
        }
        consumed
    }

    pub(super) fn video_viewing_response(
        &self,
        response: &egui::Response,
        actions: &mut Vec<UiAction>,
    ) {
        let enabled = self.hold_enabled()
            || (self.state == PlaybackState::Ended
                && self.session.is_some()
                && self.view_input_allowed(&response.ctx));
        let held = self.hold_response_enabled(response, actions, enabled);
        let clicked = response.ctx.data(|data| {
            data.get_temp::<Input>(input_id()).is_some_and(|input| {
                input.clicked == Some((response.id, response.ctx.cumulative_frame_nr()))
            })
        });
        if response.clicked() && clicked && !held && self.view_input_allowed(&response.ctx) {
            actions.push(UiAction::Command(CommandId::TogglePause));
        }
        self.media_fullscreen_click(response, clicked && !held, actions);
        if self.view_input_allowed(&response.ctx)
            && !matches!(self.view_drag, Some(ViewDrag::Pan { .. }))
            && self.session.is_some()
            && matches!(
                self.state,
                PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Ended
            )
        {
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::PointingHand);
        }
    }

    pub(super) fn handle_hold_speed(
        &mut self,
        media: u64,
        generation: PlaybackGeneration,
        action: Action,
    ) {
        match action {
            Action::Begin(token) => {
                let held = self.ui_context.as_ref().is_some_and(|context| {
                    context.data(|data| {
                        data.get_temp::<Input>(input_id()).is_some_and(|input| {
                            input
                                .press
                                .is_some_and(|press| press.token == token && press.active)
                        })
                    })
                });
                if media != self.media_generation
                    || generation != self.generation
                    || !held
                    || !self.hold_enabled()
                    || self.held_speed.is_some()
                {
                    return;
                }
                self.begin_hold_speed(token);
            }
            Action::End(token) => {
                if self
                    .held_speed
                    .as_ref()
                    .is_some_and(|held| held.token == token && held.media == media)
                {
                    self.cancel_hold_speed();
                }
            }
            Action::Progress(token, progress) => {
                if self
                    .held_speed
                    .as_ref()
                    .is_some_and(|held| held.token == token && held.media == media)
                {
                    self.show_hold_progress(progress);
                }
            }
            Action::Commit(token) => {
                if self.media_kind == Some(MediaKind::Video)
                    && self.hold_enabled()
                    && self.held_speed.as_ref().is_some_and(|held| {
                        held.token == token && held.media == media && media == self.media_generation
                    })
                {
                    let held = self.held_speed.take().expect("validated hold");
                    if held.was_paused && self.state == PlaybackState::Playing {
                        self.toggle_pause();
                    }
                    self.set_preview_rate(if held.rate == 2.0 { 1.0 } else { 2.0 });
                    if held.rate == 2.0
                        && self.preview_rate() == 1.0
                        && self.state != PlaybackState::Faulted
                    {
                        self.status_message = None;
                    }
                } else {
                    self.handle_hold_speed(media, generation, Action::End(token));
                }
            }
        }
    }

    fn begin_hold_speed(&mut self, token: u64) {
        let display_language = self.language();
        self.cancel_frame_steps();
        let held = Held {
            token,
            media: self.media_generation,
            rate: self.playback_rate(),
            progress: 0,
            was_paused: self.state == PlaybackState::Paused,
        };
        self.held_speed = Some(held);
        if self.set_temporary_rate(2.0, false) {
            if self.media_kind == Some(MediaKind::Video) {
                self.show_hold_progress(0);
            } else {
                self.set_status(
                    localization::Text::HoldSpeedHint
                        .in_language(display_language)
                        .into(),
                );
            }
        }
    }

    fn hold_progress_message(&self, progress: u8) -> String {
        let language = self.language();
        let target = if self
            .held_speed
            .as_ref()
            .is_some_and(|held| held.rate == 2.0)
        {
            "1×"
        } else {
            "2×"
        };
        towavue_core::localization::formatted::hold_speed_progress(
            language,
            progress,
            target,
            if progress == 100 {
                localization::Text::HoldApplySuffix.in_language(language)
            } else {
                localization::Text::HoldDragSuffix.in_language(language)
            },
        )
    }

    fn show_hold_progress(&mut self, progress: u8) {
        let Some(held) = &mut self.held_speed else {
            return;
        };
        held.progress = progress.min(100);
        let message = self.hold_progress_message(progress.min(100));
        self.set_status(message);
    }

    pub(super) fn hold_progress_label(&self, text: &str) -> Option<egui::text::LayoutJob> {
        let held = self.held_speed.as_ref()?;
        if self.media_kind != Some(MediaKind::Video)
            || text != self.hold_progress_message(held.progress)
        {
            return None;
        }
        // Both catalog templates begin with the current numeric rate. Keep only
        // that rate bright until the owned gesture reaches its latch threshold.
        let suffix = text.strip_prefix("2×")?;
        let mut job = egui::text::LayoutJob::default();
        for (part, color) in [
            ("2×", chrome::FOREGROUND),
            (
                suffix,
                if held.progress == 100 {
                    chrome::FOREGROUND
                } else {
                    chrome::MUTED
                },
            ),
        ] {
            job.append(
                part,
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::proportional(crate::chrome::TEXT_MD),
                    color,
                    ..Default::default()
                },
            );
        }
        Some(job)
    }

    pub(super) fn cancel_hold_speed(&mut self) -> bool {
        let keyboard = self.space_hold.take().is_some();
        let input = self.ui_context.as_ref().is_some_and(cancel_input);
        let Some(held) = self.held_speed.take() else {
            return input || keyboard;
        };
        if held.media == self.media_generation
            && self.session.is_some()
            && !matches!(self.state, PlaybackState::Loading | PlaybackState::Faulted)
        {
            let ended = self.state == PlaybackState::Ended;
            if self.set_temporary_rate(held.rate, held.was_paused || ended) {
                if ended {
                    self.state = PlaybackState::Ended;
                }
                self.status_message = None;
                self.request_redraw();
            }
        }
        true
    }

    pub(super) fn set_temporary_rate(&mut self, rate: f32, paused: bool) -> bool {
        let position = self.current_position();
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        match session.set_rate_at(position, rate, paused) {
            Ok(generation) => {
                self.generation = generation;
                self.state = if paused {
                    PlaybackState::Paused
                } else {
                    PlaybackState::Playing
                };
                self.pending_time = None;
                let mut clock = PlaybackClock::new(session.target(), rate);
                clock.set_paused(paused);
                self.clock = Some(clock);
                self.decode_finished = false;
                self.audio_drained = !session.has_audio();
                self.metrics_recorded = false;
                self.pending_seek_started = None;
                self.refresh_title();
                self.request_redraw();
                true
            }
            Err(error) => {
                self.fail_with_message(error.to_string(), error.message(self.language()));
                false
            }
        }
    }
}
