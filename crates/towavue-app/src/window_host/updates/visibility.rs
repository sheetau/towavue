use super::*;
use towavue_runtime_windows::SavedWindowPlacement;

/// Keep the original windows alive until the helper commits. A failed save or
/// handoff can return the live edits without relying on a partial journal.
#[derive(Default)]
pub(super) struct HiddenWindows {
    windows: Vec<HiddenWindow>,
    pub(super) placement: Option<SavedWindowPlacement>,
}

struct HiddenWindow {
    key: WindowKey,
    id: WindowId,
    active: Option<u64>,
    retained: Vec<(TabId, u64)>,
}

impl HiddenWindows {
    pub(super) fn hide(host: &mut WindowHost) -> Self {
        let placement = host.visible_placement(|_| true);
        let mut windows = Vec::new();
        for (&key, app) in &mut host.windows {
            let Some(window) = app.window.as_ref().filter(|w| w.is_visible() == Some(true)) else {
                continue;
            };
            window.set_visible(false);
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
            windows.push(HiddenWindow {
                key,
                id: window.id(),
                active,
                retained,
            });
        }
        windows.sort_by_key(|w| Some(w.key) == host.last_active_window);
        Self { windows, placement }
    }

    pub(super) fn restore(self, host: &mut WindowHost) {
        let mut foreground = None;
        for hidden in self.windows {
            let Some(app) = host.windows.get_mut(&hidden.key) else {
                continue;
            };
            let Some(window) = app
                .window
                .as_ref()
                .filter(|w| w.id() == hidden.id && !app.exit_requested)
            else {
                continue;
            };
            if hidden.active == Some(app.media_generation) {
                set_paused(&mut app.session, &mut app.clock, &mut app.state, false);
            }
            for (tab, instance) in hidden.retained {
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
            window.set_visible(true);
            window.request_redraw();
            // hide() sorted the active window last.
            foreground = Some(window.clone());
        }
        if let Some(window) = foreground {
            let _ = towavue_runtime_windows::activate_window(window.as_ref());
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
