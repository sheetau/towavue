use super::*;
use towavue_runtime_windows::SavedWindowPlacement;

/// Keep the original windows alive until the helper commits. A failed save or
/// handoff can return the live edits without relying on a partial journal.
#[derive(Default)]
pub(super) struct PausedWindows {
    windows: Vec<PausedWindow>,
    pub(super) placement: Option<SavedWindowPlacement>,
}

struct PausedWindow {
    key: WindowKey,
    id: WindowId,
    active: Option<u64>,
    retained: Vec<(TabId, u64)>,
}

impl PausedWindows {
    pub(super) fn pause(host: &mut WindowHost) -> Self {
        let placement = host.visible_placement(|_| true);
        let mut windows = Vec::new();
        for (&key, app) in &mut host.windows {
            let Some(window) = app.window.as_ref() else {
                continue;
            };
            // Snapshot::capture has already recorded the playback intent.
            let active = set_paused(&mut app.session, &mut app.clock, &mut app.state, true)
                .then_some(app.media_generation);
            let retained = app
                .retained_playback
                .iter_mut()
                .filter_map(|(&tab, media)| {
                    set_paused(&mut media.session, &mut media.clock, &mut media.state, true)
                        .then_some((tab, media.instance))
                })
                .collect();
            windows.push(PausedWindow {
                key,
                id: window.id(),
                active,
                retained,
            });
        }
        Self { windows, placement }
    }

    pub(super) fn restore(self, host: &mut WindowHost) {
        for paused in self.windows {
            let Some(app) = host.windows.get_mut(&paused.key) else {
                continue;
            };
            let Some(window) = app
                .window
                .as_ref()
                .filter(|w| w.id() == paused.id && !app.exit_requested)
            else {
                continue;
            };
            if paused.active == Some(app.media_generation) {
                set_paused(&mut app.session, &mut app.clock, &mut app.state, false);
            }
            for (tab, instance) in paused.retained {
                if let Some(media) = app.retained_playback.get_mut(&tab)
                    && media.instance == instance
                {
                    set_paused(
                        &mut media.session,
                        &mut media.clock,
                        &mut media.state,
                        false,
                    );
                }
            }
            window.request_redraw();
        }
    }
}

// A normal play command can start a selection or seek. Only suspend the
// current transport here, and never resume a tab that was paused by its owner.
fn set_paused(
    session: &mut Option<PlaybackSession>,
    clock: &mut Option<PlaybackClock>,
    state: &mut PlaybackState,
    paused: bool,
) -> bool {
    let (from, to) = if paused {
        (PlaybackState::Playing, PlaybackState::Paused)
    } else {
        (PlaybackState::Paused, PlaybackState::Playing)
    };
    if *state != from
        || !session
            .as_mut()
            .is_some_and(|s| s.set_paused(paused).is_ok())
    {
        return false;
    }
    if let Some(clock) = clock {
        clock.set_paused(paused);
    }
    *state = to;
    true
}
