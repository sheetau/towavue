use super::*;
use towavue_core::{EditTimeline, PlaybackRange};

#[cfg(test)]
#[path = "timeline_panel_tests.rs"]
mod panel_tests;

pub(super) fn resizing_panel(context: &egui::Context, panel: egui::Id) -> bool {
    // egui 0.35's Panel keeps the pre-drag size until its resize handle releases.
    // Its handle ID is internal; the rendered resize regression guards this dependency.
    context.dragged_id() == Some(panel.with("__resize"))
}

pub(super) fn cancel_panel_resize(context: &egui::Context, panel: egui::Id) -> bool {
    if !context
        .read_response(panel.with("__resize"))
        .is_some_and(|response| response.dragged() || response.drag_stopped())
    {
        return false;
    }
    context.stop_dragging();
    context.data_mut(|data| data.insert_temp(panel.with("cancel-resize"), true));
    true
}

pub(super) fn panel_resize_enabled(ui: &egui::Ui, panel: egui::Id) -> bool {
    let enabled = ui.is_enabled() && !egui::Popup::is_any_open(ui.ctx());
    let interrupted = ui.input(|input| {
        input
            .events
            .iter()
            .take_while(|event| {
                !matches!(
                    event,
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    }
                )
            })
            .any(|event| {
                matches!(
                    event,
                    egui::Event::WindowFocused(false)
                        | egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed: true,
                            ..
                        }
                )
            })
    });
    if !enabled || interrupted {
        cancel_panel_resize(ui.ctx(), panel);
    }
    // stop_dragging also reports drag_stopped. Suppress Panel's release calculation
    // for this pass so cancellation cannot persist the pointer's final height.
    let cancelled = ui.ctx().data_mut(|data| {
        data.remove_temp::<bool>(panel.with("cancel-resize"))
            .unwrap_or(false)
    });
    if cancelled || interrupted {
        // stop_dragging can look like a release in later layout passes too.
        // Keep cancellation effective for the entire frame, not just this pass.
        let frame = ui.ctx().cumulative_frame_nr();
        ui.ctx().data_mut(|data| {
            data.insert_temp(panel.with("cancel-resize-frame"), frame);
        });
    }
    if enabled
        && !cancelled
        && !interrupted
        && context_resize_not_cancelled(ui.ctx(), panel)
        && let Some(response) = ui.ctx().read_response(panel.with("__resize"))
    {
        tab_focus::observe_pointer_control(&response, "timeline-resize");
        // A resize handle has no click action. Claim the press immediately so
        // egui's click-versus-drag threshold cannot interrupt its feedback.
        if response.is_pointer_button_down_on() && ui.input(|input| input.pointer.primary_down()) {
            ui.ctx().set_dragged_id(response.id);
        }
    }
    enabled && !cancelled && context_resize_not_cancelled(ui.ctx(), panel)
}

pub(super) fn show_panel<R>(
    root: &mut egui::Ui,
    panel: egui::Id,
    preferred_height: &mut f32,
    enabled: bool,
    margin: egui::Margin,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let original = root.style().clone();
    // Keep the cap on the layout grid so Panel's final clamp cannot shift its
    // separator away from the already laid-out content by a rounding fraction.
    let maximum = (root.available_height() * 0.3).floor();
    if !enabled {
        cancel_panel_resize(root.ctx(), panel);
    }
    let resizable = enabled && panel_resize_enabled(root, panel);
    // Keep Panel's resize handle. Paint its feedback in the reserved border band.
    root.visuals_mut().widgets.active.fg_stroke = egui::Stroke::NONE;
    root.visuals_mut().widgets.hovered.fg_stroke = egui::Stroke::NONE;
    let anchor_id = panel.with("resize-anchor");
    let response = root.ctx().read_response(panel.with("__resize"));
    let live = resizable
        && response
            .as_ref()
            .is_some_and(|r| r.dragged() || r.drag_stopped());
    let mut builder = egui::Panel::bottom(panel)
        .show_separator_line(false)
        .exact_size(preferred_height.clamp(64.0_f32.min(maximum), maximum))
        .resizable(resizable);
    if live {
        if let Some(pointer) = response.and_then(|r| r.interact_pointer_pos()) {
            let origin = root
                .input(|input| input.pointer.press_origin())
                .unwrap_or(pointer);
            let initial = egui::containers::panel::PanelState::load(root.ctx(), panel)
                .map_or(*preferred_height, |state| state.outer_rect.height());
            let (start, height) = root.ctx().data_mut(|data| {
                *data.get_temp_mut_or_insert_with(anchor_id, || (origin.y, initial))
            });
            // Preserve the grab offset, including a press anywhere in the handle.
            // A fixed range prevents Panel's absolute-pointer resize from snapping.
            builder = builder
                .exact_size((height + start - pointer.y).clamp(64.0_f32.min(maximum), maximum));
        }
    } else {
        root.ctx()
            .data_mut(|data| data.remove::<(f32, f32)>(anchor_id));
    }
    let result = builder
        .frame(
            egui::Frame::NONE
                .fill(chrome::BACKGROUND)
                .inner_margin(margin),
        )
        .show(root, |ui| {
            ui.set_style(original.clone());
            if !enabled {
                let opacity = ui.opacity();
                ui.disable();
                ui.set_opacity(opacity);
            }
            content(ui)
        });
    root.set_style(original);
    // The fixed live size is an implementation detail, not a one-way resize limit.
    let handle = panel.with("__resize");
    let response = root.ctx().read_response(handle).filter(|_| resizable);
    let hovered = response.as_ref().is_some_and(egui::Response::hovered);
    let dragging = response.as_ref().is_some_and(egui::Response::dragged);
    let opacity = chrome::resize_highlight(root.ctx(), handle, hovered, dragging);
    if hovered || dragging {
        let height = result.response.rect.height();
        root.ctx()
            .set_cursor_icon(if height <= 64.0_f32.min(maximum) {
                egui::CursorIcon::ResizeNorth
            } else if height >= maximum {
                egui::CursorIcon::ResizeSouth
            } else {
                egui::CursorIcon::ResizeVertical
            });
    }
    if live && !root.input(|input| input.pointer.primary_down()) {
        *preferred_height = result.response.rect.height().max(64.0);
    }
    if !enabled {
        root.painter()
            .rect_filled(result.response.rect, 0.0, Color32::from_black_alpha(128));
    }
    chrome::paint_lower_border(
        root,
        result.response.rect,
        egui::Stroke::new(1.0 / root.ctx().pixels_per_point(), chrome::BORDER),
    );
    if resizable && opacity > 0. {
        chrome::paint_lower_border(
            root,
            result.response.rect,
            egui::Stroke::new(
                chrome::RESIZE_LINE,
                chrome::FOREGROUND.gamma_multiply(opacity),
            ),
        );
    }
    result
}

fn context_resize_not_cancelled(context: &egui::Context, panel: egui::Id) -> bool {
    context.data(|data| data.get_temp::<u64>(panel.with("cancel-resize-frame")))
        != Some(context.cumulative_frame_nr())
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn set_time_selection(&mut self, selection: Option<towavue_core::TimeRange>) {
        if self.time_selection != selection {
            let position = self.current_position();
            let previous = self.playback_selection;
            self.time_selection = selection;
            self.playback_selection = selection.filter(|range| {
                self.playback_duration()
                    .is_some_and(|duration| range.end() <= media_time(duration))
                    && (previous.is_some()
                        || (self.state == PlaybackState::Playing
                            && position >= range.start()
                            && position < range.end()))
            });
            if self.playback_selection != previous {
                let target = self.playback_selection.map_or(position, |range| {
                    let repeat = match self.media_kind {
                        Some(MediaKind::Video) => self.video_repeat,
                        Some(MediaKind::Audio) => self.audio_mode().0.repeats_selection(),
                        _ => false,
                    };
                    if self.state == PlaybackState::Playing && repeat && position >= range.end() {
                        range.start()
                    } else {
                        position.max(range.start()).min(range.end())
                    }
                });
                self.seek_to(target);
            }
        }
        self.request_redraw();
    }

    pub(super) fn play_time_selection(&mut self) {
        let Some(range) = self.time_selection else {
            return;
        };
        if self.session.is_none()
            || matches!(self.state, PlaybackState::Loading | PlaybackState::Faulted)
            || !self
                .playback_duration()
                .is_some_and(|duration| range.end() <= media_time(duration))
        {
            return;
        }
        self.playback_selection = Some(range);
        self.seek_to(range.start());
        if matches!(self.state, PlaybackState::Paused | PlaybackState::Ended) {
            self.toggle_pause();
        }
    }

    pub(super) fn set_time_selection_endpoint(&mut self, start: bool) {
        let Some(duration) = self.playback_duration().map(media_time) else {
            return;
        };
        let position = self.current_position().min(duration);
        let (a, b) = if start {
            (
                position,
                self.time_selection.map_or(duration, |range| range.end()),
            )
        } else {
            (
                self.time_selection
                    .map_or(MediaTime::ZERO, |range| range.start()),
                position,
            )
        };
        if let Some(range) = towavue_core::TimeRange::new(a, b) {
            self.set_time_selection(Some(range));
        }
    }
    pub(super) fn history_timeline(&self) -> Result<Option<EditTimeline>, localization::Text> {
        let history = self.tabs.active().and_then(|tab| self.edits.get(&tab.id));
        let Some(history) = history.filter(|history| {
            history
                .operations()
                .iter()
                .any(|op| matches!(op, EditOperation::Timeline(_)))
        }) else {
            return Ok(None);
        };
        let duration = self
            .media_duration
            .ok_or(localization::Text::WaitForTimelineDuration)?;
        history
            .timeline(media_time(duration))
            .map(Some)
            .ok_or(localization::Text::InvalidTimelineHistory)
    }

    pub(super) fn prepare_timeline_edit(&mut self, operation: EditOperation) -> bool {
        let display_language = self.language();
        let (Some(tab), Some(kind), Some(duration)) =
            (self.tabs.active(), self.media_kind, self.media_duration)
        else {
            self.set_status(
                localization::Text::WaitForTimelineDuration
                    .in_language(display_language)
                    .into(),
            );
            return false;
        };
        let mut candidate = self.edits.get(&tab.id).cloned().unwrap_or_default();
        if !candidate.push(operation, kind) || candidate.timeline(media_time(duration)).is_none() {
            self.set_status(
                localization::Text::InvalidTimelineEdit
                    .in_language(display_language)
                    .into(),
            );
            return false;
        }
        true
    }

    pub(super) fn playback_duration(&self) -> Option<Duration> {
        self.session
            .as_ref()
            .and_then(PlaybackSession::timeline)
            .map(|plan| Duration::from_nanos(plan.duration().as_nanoseconds() as u64))
            .or(self.media_duration)
    }

    pub(super) fn playback_range(&self) -> PlaybackRange {
        if let Some(range) = self.playback_selection {
            return PlaybackRange {
                start: range.start(),
                end: Some(range.end()),
            };
        }
        self.session
            .as_ref()
            .filter(|session| session.timeline().is_some())
            .map_or_else(
                || self.edit_state().playback_range(),
                PlaybackSession::range,
            )
    }

    pub(super) fn sync_playback_edits(&mut self) {
        let state = self.edit_state();
        let plan = match self.history_timeline() {
            Ok(plan) => plan,
            Err(error) => {
                self.set_status(error.in_language(self.language()).into());
                return;
            }
        };
        let position = self.current_position();
        let volume = state.volume * self.playback_volume();
        let rate = self.preview_rate();
        let Some(session) = &mut self.session else {
            return;
        };
        session.set_volume(volume);
        let changed = session.timeline() != plan.as_ref();
        let target = if changed {
            remap_position(session.timeline(), plan.as_ref(), position)
        } else {
            position
        };
        let range_changed = plan.is_none()
            && self.playback_selection.is_none()
            && session.range() != state.playback_range();
        if changed
            || range_changed
            || session.rate() != rate
            || session.audio_output() != &state.audio_output
        {
            if changed {
                self.time_selection = None;
                self.playback_selection = None;
                self.thumbnail_worker.clear();
                self.thumbnail_loading = None;
                self.hover_thumbnail = None;
                self.failed_thumbnails.clear();
                self.tab_preview.clear();
            }
            self.seek_to(target);
        }
    }
}

// Preserve source identity through edits; a removed position lands at the next surviving join.
pub(super) fn remap_position(
    old: Option<&EditTimeline>,
    new: Option<&EditTimeline>,
    position: MediaTime,
) -> MediaTime {
    let source = old.map_or(Some(position), |plan| plan.source_time(position));
    let Some(source) = source else {
        return MediaTime::ZERO;
    };
    let Some(plan) = new else {
        return source;
    };
    if let Some(edited) = plan.edited_time(source) {
        return edited;
    }
    let mut offset = 0;
    for span in plan.spans() {
        if span.source().start() >= source {
            return MediaTime::from_nanoseconds(offset);
        }
        offset += span.duration().as_nanoseconds();
    }
    plan.duration()
}

pub(super) fn waveform_regions(
    rect: egui::Rect,
    source_duration: Duration,
    plan: Option<&EditTimeline>,
    master_volume: f32,
    preview: Option<(towavue_core::TimeRange, f32)>,
) -> Vec<(egui::Rect, egui::Rect)> {
    let source_seconds = source_duration.as_secs_f64();
    let duration = plan.map_or(source_seconds, |plan| plan.duration().as_seconds_f64());
    if source_seconds <= 0.0 || duration <= 0.0 {
        return Vec::new();
    }
    let preview = preview.map(|(range, factor)| {
        (
            range,
            factor.min(
                plan.and_then(|plan| plan.volume_scale_limit(range))
                    .unwrap_or(towavue_core::MAX_VOLUME),
            ),
        )
    });
    let mut regions = Vec::new();
    let mut append = |start: f64, end: f64, source_start: f64, source_end: f64, saved_gain: f32| {
        // Split only display geometry at preview boundaries. No timeline clone,
        // PCM decode, waveform rasterization or texture update is needed.
        let mut cuts = [start, start, end, end];
        if let Some((range, _)) = preview {
            cuts[1] = range.start().as_seconds_f64().clamp(start, end);
            cuts[2] = range.end().as_seconds_f64().clamp(start, end);
        }
        cuts.sort_by(f64::total_cmp);
        for pair in cuts.windows(2).filter(|pair| pair[0] < pair[1]) {
            let gain = f64::from(master_volume)
                * f64::from(saved_gain)
                * preview
                    .filter(|(range, _)| {
                        pair[0] >= range.start().as_seconds_f64()
                            && pair[1] <= range.end().as_seconds_f64()
                    })
                    .map_or(1.0, |(_, factor)| f64::from(factor));
            if gain <= 0.0 {
                continue;
            }
            let destination = egui::Rect::from_center_size(
                egui::pos2(
                    rect.left() + rect.width() * ((pair[0] + pair[1]) / (2.0 * duration)) as f32,
                    rect.center().y,
                ),
                egui::vec2(
                    rect.width() * ((pair[1] - pair[0]) / duration) as f32,
                    rect.height() * gain.min(1.0) as f32,
                ),
            );
            let source_at = |time| {
                (source_start + (source_end - source_start) * ((time - start) / (end - start)))
                    / source_seconds
            };
            let uv = egui::Rect::from_min_max(
                egui::pos2(
                    source_at(pair[0]) as f32,
                    (0.5 - 0.5 / gain.max(1.0)) as f32,
                ),
                egui::pos2(
                    source_at(pair[1]) as f32,
                    (0.5 + 0.5 / gain.max(1.0)) as f32,
                ),
            );
            regions.push((destination, uv));
        }
    };
    if let Some(plan) = plan {
        let mut offset = 0.0;
        for span in plan.spans() {
            let start = offset;
            offset += span.duration().as_seconds_f64();
            append(
                start,
                offset,
                span.source().start().as_seconds_f64(),
                span.source().end().as_seconds_f64(),
                span.volume(),
            );
        }
    } else {
        append(0.0, source_seconds, 0.0, source_seconds, 1.0);
    }
    regions
}

#[cfg(test)]
#[path = "timeline_edit_tests.rs"]
mod tests;

/// Paint-only stretch on the press snapshot's time axis. Reuse the coarse
/// waveform texture while dragging; no decode, rasterization or history change.
pub(super) fn stretch_waveform_regions(
    regions: Vec<(egui::Rect, egui::Rect)>,
    rect: egui::Rect,
    duration: MediaTime,
    preview: Option<(towavue_core::TimeRange, MediaTime)>,
) -> Vec<(egui::Rect, egui::Rect)> {
    let Some((range, length)) = preview.filter(|(range, length)| {
        *length > MediaTime::ZERO && range.end() <= duration && duration > MediaTime::ZERO
    }) else {
        return regions;
    };
    let at = |time: MediaTime| {
        rect.left() + rect.width() * (time.as_seconds_f64() / duration.as_seconds_f64()) as f32
    };
    let left = at(range.start());
    let right = at(range.end());
    let scale = (length.as_seconds_f64() / range.duration().as_seconds_f64()) as f32;
    let shift = (right - left) * (scale - 1.0);
    let remap = |x: f32| {
        if x <= left {
            x
        } else if x >= right {
            x + shift
        } else {
            left + (x - left) * scale
        }
    };
    let mut output = Vec::with_capacity(regions.len());
    for (destination, uv) in regions {
        if destination.width() <= 0.0 {
            continue;
        }
        let mut cuts = [
            destination.left(),
            left.clamp(destination.left(), destination.right()),
            right.clamp(destination.left(), destination.right()),
            destination.right(),
        ];
        cuts.sort_by(f32::total_cmp);
        for pair in cuts.windows(2).filter(|pair| pair[0] < pair[1]) {
            let u = |x| egui::lerp(uv.x_range(), (x - destination.left()) / destination.width());
            output.push((
                egui::Rect::from_min_max(
                    egui::pos2(remap(pair[0]), destination.top()),
                    egui::pos2(remap(pair[1]), destination.bottom()),
                ),
                egui::Rect::from_min_max(
                    egui::pos2(u(pair[0]), uv.top()),
                    egui::pos2(u(pair[1]), uv.bottom()),
                ),
            ));
        }
    }
    output
}
