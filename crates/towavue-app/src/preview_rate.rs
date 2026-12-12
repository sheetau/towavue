use crate::*;

pub(super) const STEP: f32 = 0.25;
const MAX: f32 = 4.0;

#[derive(Clone, Default)]
struct Wheel {
    owner: Option<(TabId, u64)>,
    frame: Option<u64>,
    fraction: f32,
}

impl Wheel {
    fn adjust(&mut self, owner: (TabId, u64), frame: u64, mut rate: f32, deltas: &[f32]) -> f32 {
        if self.owner != Some(owner) {
            *self = Self {
                owner: Some(owner),
                ..Default::default()
            };
        }
        // A discarded layout pass can deliver the same native events again.
        if self.frame == Some(frame) {
            return rate;
        }
        self.frame = Some(frame);
        for &delta in deltas {
            if !delta.is_finite() || delta == 0.0 {
                continue;
            }
            let steps = self.fraction + delta;
            rate = (rate + steps.trunc() * STEP).clamp(STEP, MAX);
            self.fraction = steps.fract();
            if (rate == MAX && self.fraction > 0.0) || (rate == STEP && self.fraction < 0.0) {
                self.fraction = 0.0;
            }
        }
        rate
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn preview_rate_for(&self, id: TabId) -> f32 {
        self.preview_rates.get(&id).copied().unwrap_or_else(|| {
            // Retain interpretation of existing legacy rate edits. All current
            // rate controls write transport state; new speed edits use Stretch.
            self.edits
                .get(&id)
                .map_or(1.0, |history| history.state().rate)
        })
    }

    pub(super) fn preview_rate(&self) -> f32 {
        self.tabs
            .active()
            .map_or(1.0, |tab| self.preview_rate_for(tab.id))
    }

    pub(super) fn status_rate_input(&self, response: &egui::Response, actions: &mut Vec<UiAction>) {
        let Some(tab) = self.tabs.active_id() else {
            return;
        };
        let owner = (tab, self.media_generation);
        let before = self.preview_rate();
        let context = &response.ctx;
        let key = egui::Id::new("status-rate-wheel");
        let rate = if response.clicked() {
            context.data_mut(|data| data.remove::<Wheel>(key));
            if before >= MAX {
                STEP
            } else {
                ((before / STEP).floor() + 1.0) * STEP
            }
        } else if self.status_wheel_available(context) {
            let deltas = wheel_input::volume_deltas(context, std::slice::from_ref(response), None);
            if deltas.is_empty() {
                return;
            }
            let frame = context.cumulative_frame_nr();
            context.data_mut(|data| {
                data.get_temp_mut_or_default::<Wheel>(key)
                    .adjust(owner, frame, before, &deltas)
            })
        } else {
            return;
        };
        if rate != before {
            actions.push(UiAction::PreviewRate(tab, owner.1, rate));
        }
    }

    pub(super) fn set_preview_rate(&mut self, rate: f32) {
        if !rate.is_finite()
            || !matches!(self.media_kind, Some(MediaKind::Audio | MediaKind::Video))
        {
            return;
        }
        let Some(id) = self.tabs.active().map(|tab| tab.id) else {
            return;
        };
        self.cancel_hold_speed();
        let rate = rate.clamp(STEP, MAX);
        if rate == self.preview_rate() {
            return;
        }
        let ended = self.state == PlaybackState::Ended;
        let paused = self.state != PlaybackState::Playing;
        if self.session.is_some() && !self.set_temporary_rate(rate, paused) {
            return;
        }
        if ended {
            self.state = PlaybackState::Ended;
        }
        self.preview_rates.insert(id, rate);
        self.set_status(towavue_core::localization::formatted::preview_rate(
            self.language(),
            rate,
        ));
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests;
