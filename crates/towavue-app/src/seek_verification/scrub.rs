//! Count actual native preview selections during continuous compact drags.
//! This probe never waits for refinement between pointer moves.
use super::*;

const LEG: usize = 120;
const RELEASE: usize = 2 * LEG + 1;

#[derive(Default)]
pub(super) struct Probe {
    frame: usize,
    generation: Option<PlaybackGeneration>,
    ready: [usize; 2],
    changes: [usize; 2],
    previous: Option<MediaTime>,
    finished: bool,
}

impl Probe {
    pub(super) fn complete(&self) -> bool {
        self.finished
    }

    pub(super) fn before_frame(&mut self, app: &mut App) {
        if self.frame > RELEASE {
            return;
        }
        let screen = app.ui_context.as_ref().expect("context").content_rect();
        let duration = app.playback_duration().expect("duration").as_secs_f64();
        let distance = (2.0 / duration).min(0.4);
        let progress = self.frame.min(2 * LEG);
        let fraction = 0.35 + distance * progress.min(2 * LEG - progress) as f64 / LEG as f64;
        let pos = egui::pos2(
            screen.left() + 6.5 + (screen.width() - 13.) * fraction as f32,
            screen.bottom() - chrome::STATUS_HEIGHT,
        );
        self.generation.get_or_insert(app.generation);
        let input = app.ui_state.as_mut().expect("UI state").egui_input_mut();
        input.focused = true;
        input.events.push(egui::Event::PointerMoved(pos));
        if matches!(self.frame, 0 | RELEASE) {
            input.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: self.frame == 0,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }

    pub(super) fn after_frame(&mut self, app: &App) {
        let generation = self.generation.expect("press");
        if self.frame < RELEASE {
            assert_eq!(app.generation, generation, "no transport seek while held");
            if self.frame > 0 {
                let leg = usize::from(self.frame > LEG);
                if let Some(time) = app.video_scrub.as_ref().and_then(|s| s.ready) {
                    assert!(app.video_rect.is_some(), "native draw target");
                    self.ready[leg] += 1;
                    self.changes[leg] += usize::from(self.previous != Some(time));
                    self.previous = Some(time);
                }
            }
        } else {
            assert_eq!(app.generation, generation.next(), "one release seek");
            let session = app.session.as_ref().expect("session");
            if !session.video_refresh_pending() && app.pending_seek_started.is_none() {
                verify_decode_path(session);
                eprintln!(
                    "APP_SCRUB_CHECKS frames_per_leg={LEG} native={:?} transitions={:?} release=true",
                    self.ready, self.changes
                );
                assert!(
                    self.changes.iter().all(|count| *count > 1),
                    "moving native frames in both directions"
                );
                self.finished = true;
            }
        }
        self.frame += 1;
    }
}
