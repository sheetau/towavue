use crate::localization::{self, Language, Text};
use egui::{Rect, Response, Ui};
use towavue_core::localization::formatted;
use towavue_core::{EditTimeline, MediaTime, TimeRange, TimelineEdit};

mod adjustment;
mod head_icon;
pub(super) use adjustment::stretch_limits;
#[cfg(test)]
mod presentation_tests;

pub(super) const LABEL_SIZE: f32 = crate::chrome::TEXT_SM;
pub(super) const LABEL_INSET: f32 = 24.0;

pub(super) fn focus_hint(context: &egui::Context) -> Option<String> {
    let (id, text) = context
        .data(|data| data.get_temp::<(egui::Id, String)>("time-selection-focus-hint".into()))?;
    (context.memory(|memory| memory.has_focus(id)) && !egui::Popup::is_any_open(context))
        .then_some(text)
}

fn describe_focus(response: &Response, enabled: bool, label: &str, value: f64, time: bool) {
    let language = localization::language(&response.ctx);
    if response.has_focus() {
        response.ctx.data_mut(|data| {
            let key = "time-selection-focus-hint".into();
            if enabled && response.enabled() {
                data.insert_temp(
                    key,
                    (
                        response.id,
                        if time {
                            formatted::time_focus(
                                language,
                                label.trim_end_matches(Text::SecondsSuffix.in_language(language)),
                                &crate::format_time_precise(MediaTime::from_nanoseconds(
                                    (value * 1e9) as i64,
                                )),
                            )
                        } else {
                            formatted::value_focus(language, label, value)
                        },
                    ),
                );
            } else {
                data.remove::<(egui::Id, String)>(key);
            }
        });
    }
}

#[derive(Clone, Copy)]
enum Gesture {
    Seek,
    Select,
    Resize(TimeRange, bool),
    Band(TimeRange, f32),
    Gain(TimeRange, f32),
    Stretch(TimeRange),
    Move(TimeRange),
    Context,
}

#[derive(Default)]
pub(super) struct Output {
    pub selection: Option<Option<TimeRange>>,
    pub display_position: MediaTime,
    pub display_selection: Option<TimeRange>,
    pub seek: Option<MediaTime>,
    pub scrub: Option<(MediaTime, bool)>,
    pub scrub_original_frame: bool,
    pub edit: Option<TimelineEdit>,
    pub gain_preview: Option<(TimeRange, f32)>,
    pub stretch_preview: Option<(TimeRange, MediaTime)>,
}

#[cfg(test)]
pub(super) fn show(
    ui: &Ui,
    response: &Response,
    duration: MediaTime,
    position: MediaTime,
    selection: Option<TimeRange>,
    plan: Option<&EditTimeline>,
    enabled: bool,
) -> Output {
    show_in_view(
        ui,
        response,
        duration,
        position,
        selection,
        plan,
        enabled,
        crate::timeline_view::Layout::plain(response.rect, duration),
    )
}

#[expect(clippy::too_many_arguments)]
pub(super) fn show_in_view(
    ui: &Ui,
    response: &Response,
    duration: MediaTime,
    position: MediaTime,
    selection: Option<TimeRange>,
    plan: Option<&EditTimeline>,
    enabled: bool,
    layout: crate::timeline_view::Layout,
) -> Output {
    let language = localization::language(ui.ctx());
    let rect = layout.waveform;
    let visible = rect;
    let seconds = duration.as_seconds_f64();
    let at = |x: f32| {
        layout.quantize(MediaTime::from_nanoseconds(
            ((layout.view.start + layout.view.span * f64::from(crate::seekbar::ratio(rect, x)))
                * 1e9)
                .round()
                .clamp(0.0, duration.as_nanoseconds() as f64) as i64,
        ))
    };
    let raw_at = |x: f32| {
        layout.view.start
            + layout.view.span
                * ((f64::from(x) - f64::from(rect.left())) / f64::from(rect.width().max(1.0)))
    };
    let x_at = |time: MediaTime| layout.view.x(rect, time.as_seconds_f64());
    let mut output = Output::default();
    let frame = ui.ctx().cumulative_frame_nr();
    let preview_id = response.id.with("cti-preview");
    let (mut head, mut preview) = ui.ctx().data(|data| {
        data.get_temp::<(u64, MediaTime, Option<TimeRange>)>(preview_id)
            .filter(|(painted, _, _)| *painted == frame)
            .map_or((position, selection), |(_, head, preview)| (head, preview))
    });
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    let gain_preview_id = response.id.with("gain-preview");
    let mut gain_preview = ui.ctx().data(|data| {
        data.get_temp::<(u64, (TimeRange, f32))>(gain_preview_id)
            .filter(|(painted, _)| enabled && *painted == frame)
            .map(|(_, preview)| preview)
    });
    let stretch_preview_id = response.id.with("stretch-preview");
    let mut stretch_preview = ui.ctx().data(|data| {
        data.get_temp::<(u64, (TimeRange, MediaTime))>(stretch_preview_id)
            .filter(|(painted, _)| enabled && *painted == frame)
            .map(|(_, preview)| preview)
    });
    let drag = if enabled {
        crate::timeline_input::selection_drag(response)
    } else {
        crate::timeline_input::cancel_control(response);
        Default::default()
    };
    let mode_id = response.id.with("time-selection-mode");
    let choose = |origin: egui::Pos2, modifiers: egui::Modifiers, secondary: bool| {
        let selected = selection
            .filter(|range| origin.x >= x_at(range.start()) && origin.x <= x_at(range.end()));
        if origin.y < visible.top() {
            return Gesture::Seek;
        }
        if secondary {
            return selected.map_or(Gesture::Context, Gesture::Move);
        }
        if modifiers.alt && !modifiers.ctrl && !modifiers.shift {
            return selected.map_or(Gesture::Select, Gesture::Stretch);
        }
        if playhead_contains(
            rect.with_min_y(layout.head_top()),
            cti_x(rect, x_at(position), pixel),
            origin,
        ) {
            return Gesture::Seek;
        }
        if !modifiers.any()
            && let Some(range) = selection
        {
            let left = (origin.x - x_at(range.start())).abs();
            let right = (origin.x - x_at(range.end())).abs();
            if left.min(right) <= 6.0 {
                return Gesture::Resize(range, left <= right);
            }
        }
        let gain = 1.0;
        if !modifiers.any()
            && (selection.is_none() || selected.is_some())
            && (origin.y - adjustment::gain_y(rect, gain)).abs() <= 4.0
            && let Some(range) = selection.or_else(|| TimeRange::new(MediaTime::ZERO, duration))
        {
            return Gesture::Band(range, gain);
        }
        Gesture::Select
    };
    let cursor = |mode| match mode {
        Gesture::Seek | Gesture::Resize(..) | Gesture::Stretch(_) => {
            egui::CursorIcon::ResizeHorizontal
        }
        Gesture::Band(..) | Gesture::Gain(..) => egui::CursorIcon::ResizeRow,
        Gesture::Select => egui::CursorIcon::Text,
        Gesture::Move(_) => egui::CursorIcon::Grabbing,
        Gesture::Context => egui::CursorIcon::Default,
    };
    if enabled
        && drag.origin.is_none()
        && let Some(pointer) = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|point| rect.contains(*point))
    {
        use crate::hover_help::HoverHelp;
        let help = match choose(pointer, egui::Modifiers::NONE, false) {
            Gesture::Seek => Some((
                playhead_rect(
                    rect.with_min_y(layout.head_top()),
                    cti_x(rect, x_at(position), pixel),
                ),
                "head",
                Text::TimelinePositionHelp.in_language(language),
            )),
            Gesture::Resize(range, start) => {
                let x = x_at(if start { range.start() } else { range.end() });
                Some((
                    Rect::from_x_y_ranges(x - 6.0..=x + 6.0, rect.y_range()),
                    if start { "start" } else { "end" },
                    if start {
                        Text::TimelineStartHelp.in_language(language)
                    } else {
                        Text::TimelineEndHelp.in_language(language)
                    },
                ))
            }
            Gesture::Band(range, gain) => {
                let y = adjustment::gain_y(rect, gain);
                Some((
                    Rect::from_x_y_ranges(
                        x_at(range.start())..=x_at(range.end()),
                        y - 4.0..=y + 4.0,
                    ),
                    "gain",
                    Text::TimelineGainHelp.in_language(language),
                ))
            }
            Gesture::Select
                if selection.is_some_and(|range| {
                    at(pointer.x) >= range.start() && at(pointer.x) <= range.end()
                }) =>
            {
                selection.map(|range| {
                    (
                        Rect::from_x_y_ranges(
                            x_at(range.start())..=x_at(range.end()),
                            rect.y_range(),
                        ),
                        "selection",
                        Text::TimelineSelectionHelp.in_language(language),
                    )
                })
            }
            _ => None,
        };
        if let Some((bounds, part, text)) = help {
            ui.interact(
                bounds.intersect(response.interact_rect),
                response.id.with(("part-help", part)),
                egui::Sense::hover(),
            )
            .help_text(text);
        }
    }
    if enabled
        && response.hovered()
        && let Some(pointer) = response.hover_pos()
    {
        ui.ctx().set_cursor_icon(cursor(choose(
            pointer,
            ui.input(|input| input.modifiers),
            false,
        )));
    }
    if let (Some(origin), Some(pointer)) = (drag.origin, drag.position) {
        if drag.started {
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    mode_id,
                    (
                        choose(origin, drag.modifiers, drag.secondary),
                        position,
                        raw_at(origin.x),
                    ),
                );
            });
        }
        let (mut mode, snap_head, origin_time) = ui.ctx().data_mut(|data| {
            *data.get_temp_mut_or_insert_with(mode_id, || {
                (
                    choose(origin, drag.modifiers, drag.secondary),
                    position,
                    raw_at(origin.x),
                )
            })
        });
        // A selection press may seek immediately. Keep the original CTI as the
        // magnet for this gesture, with a small screen-space radius and no latch.
        let snap_head = layout.quantize(snap_head.clamp(MediaTime::ZERO, duration));
        let origin_point = layout.quantize(MediaTime::from_nanoseconds(
            (origin_time * 1e9).round() as i64,
        ));
        let drag_delta = ((raw_at(pointer.x) - origin_time) * 1e9).round() as i64;
        let snap = |point, x: f32| {
            if (x - x_at(snap_head)).abs() <= 4.0 {
                snap_head
            } else {
                point
            }
        };
        let snap_selection = |point, x: f32| {
            if ui.input(|input| input.modifiers.shift)
                && let Some(range) = selection
            {
                let edge = [range.start(), range.end()]
                    .into_iter()
                    .min_by(|a, b| (x - x_at(*a)).abs().total_cmp(&(x - x_at(*b)).abs()))
                    .expect("two selection edges");
                if (x - x_at(edge)).abs() <= 5.0 {
                    return layout.quantize(edge);
                }
            }
            point
        };
        let mut began_selection = drag.started && matches!(mode, Gesture::Select);
        if let Gesture::Band(range, gain) = mode
            && let Some(direction) = drag.direction
        {
            mode = if direction.y.abs() > direction.x.abs() {
                Gesture::Gain(range, gain)
            } else {
                began_selection = true;
                Gesture::Select
            };
            ui.ctx()
                .data_mut(|data| data.insert_temp(mode_id, (mode, snap_head, origin_time)));
        }
        if matches!(
            mode,
            Gesture::Seek | Gesture::Select | Gesture::Resize(..) | Gesture::Move(_)
        ) {
            layout.suppress_hover(ui.ctx());
        }
        let cursor_mode = if matches!(mode, Gesture::Move(_)) && !drag.dragging {
            choose(origin, drag.modifiers, false)
        } else {
            mode
        };
        ui.ctx().set_cursor_icon(cursor(cursor_mode));
        if drag.dragging
            && let Gesture::Move(range) = mode
        {
            let mut delta = layout
                .quantize(MediaTime::from_nanoseconds(
                    range.start().as_nanoseconds().saturating_add(drag_delta),
                ))
                .as_nanoseconds()
                - range.start().as_nanoseconds();
            if ui.input(|input| input.modifiers.shift) {
                let edge = [range.start(), range.end()]
                    .into_iter()
                    .min_by(|a, b| {
                        (x_at(MediaTime::from_nanoseconds(a.as_nanoseconds() + delta))
                            - x_at(snap_head))
                        .abs()
                        .total_cmp(
                            &(x_at(MediaTime::from_nanoseconds(b.as_nanoseconds() + delta))
                                - x_at(snap_head))
                            .abs(),
                        )
                    })
                    .expect("two selection edges");
                if (x_at(MediaTime::from_nanoseconds(edge.as_nanoseconds() + delta))
                    - x_at(snap_head))
                .abs()
                    <= 5.0
                {
                    delta = snap_head.as_nanoseconds() - edge.as_nanoseconds();
                }
            }
            let delta = delta.clamp(
                -range.start().as_nanoseconds(),
                duration.as_nanoseconds() - range.end().as_nanoseconds(),
            );
            preview = TimeRange::new(
                layout.quantize(MediaTime::from_nanoseconds(
                    range.start().as_nanoseconds() + delta,
                )),
                layout.quantize(MediaTime::from_nanoseconds(
                    range.end().as_nanoseconds() + delta,
                )),
            );
            if drag.released && preview != selection {
                output.selection = Some(preview);
            }
        } else if drag.dragging && matches!(mode, Gesture::Gain(..) | Gesture::Stretch(_)) {
            let edit = match mode {
                Gesture::Gain(range, original) => {
                    let gain = adjustment::dragged_gain(rect, original, pointer.y - origin.y)
                        .clamp(0.0, adjustment::gain_limit(range, plan));
                    gain_preview = Some((range, gain));
                    TimelineEdit::ScaleVolume(range, gain)
                }
                Gesture::Stretch(range) => {
                    let limits = adjustment::stretch_limits(range, plan);
                    let seconds = (range.duration().as_seconds_f64()
                        + f64::from(pointer.x - origin.x) / f64::from(rect.width())
                            * layout.view.span)
                        .clamp(*limits.start(), *limits.end());
                    let length = crate::media_time(std::time::Duration::from_secs_f64(seconds));
                    preview = TimeRange::new(
                        range.start(),
                        MediaTime::from_nanoseconds(
                            range
                                .start()
                                .as_nanoseconds()
                                .saturating_add(length.as_nanoseconds()),
                        ),
                    );
                    stretch_preview = Some((range, length));
                    TimelineEdit::Stretch(range, length)
                }
                _ => unreachable!(),
            };
            if drag.released && adjustment::changes_plan(duration, plan, edit) {
                output.edit = Some(edit);
            }
        } else if drag.dragging
            && let Gesture::Resize(range, start) = mode
        {
            let endpoint = if start { range.start() } else { range.end() };
            let point = layout.quantize(MediaTime::from_nanoseconds(
                endpoint
                    .as_nanoseconds()
                    .saturating_add(drag_delta)
                    .clamp(0, duration.as_nanoseconds()),
            ));
            let point = snap(point, x_at(point));
            preview = if start {
                TimeRange::new(
                    layout.quantize(point.min(MediaTime::from_nanoseconds(
                        range.end().as_nanoseconds() - layout.frame_step(),
                    ))),
                    layout.quantize(range.end()),
                )
            } else {
                TimeRange::new(
                    layout.quantize(range.start()),
                    layout.quantize(point.max(MediaTime::from_nanoseconds(
                        range.start().as_nanoseconds() + layout.frame_step(),
                    ))),
                )
            };
            if drag.released && preview != selection {
                output.selection = Some(preview);
            }
        } else if drag.dragging && matches!(mode, Gesture::Select) {
            let a = snap(origin_point, x_at(origin_point));
            let b = snap(at(pointer.x), pointer.x);
            preview = TimeRange::new(a.min(b), a.max(b));
            head = a.min(b);
            if began_selection || (drag.released && head != a) {
                output.seek = Some(head);
            }
            if drag.released {
                output.selection = Some(preview);
            }
        } else if matches!(mode, Gesture::Seek | Gesture::Select | Gesture::Band(..)) {
            // An undecided gain-line press must not move even the painted CTI.
            // A completed click still seeks; a horizontal drag becomes selection.
            if !matches!(mode, Gesture::Band(..)) || drag.released {
                head = if matches!(mode, Gesture::Select) {
                    snap(origin_point, x_at(origin_point))
                } else if matches!(mode, Gesture::Seek) {
                    snap_selection(at(pointer.x), pointer.x)
                } else {
                    at(pointer.x)
                };
            }
            if began_selection || (drag.released && !matches!(mode, Gesture::Select)) {
                output.seek = Some(head);
            }
            if drag.released
                && !drag.dragging
                && selection.is_some()
                && !matches!(mode, Gesture::Seek)
            {
                output.selection = Some(None);
            }
        }
        if drag.dragging && matches!(mode, Gesture::Seek | Gesture::Select) {
            output.scrub = Some((head, drag.released));
            // Forward selection keeps the CTI at the press seek. Retain its native
            // frame, including when a reverse drag crosses back over the origin.
            output.scrub_original_frame =
                matches!(mode, Gesture::Select) && head == snap(origin_point, x_at(origin_point));
        }
        let ruler_time = match mode {
            Gesture::Resize(_, start) if drag.dragging => {
                preview.map(|range| if start { range.start() } else { range.end() })
            }
            Gesture::Select if drag.dragging => preview
                .filter(|_| at(pointer.x) != head)
                .map(|range| range.end()),
            _ => None,
        };
        let auto_scroll = drag.dragging
            && !drag.released
            && matches!(
                mode,
                Gesture::Seek | Gesture::Select | Gesture::Resize(..) | Gesture::Move(_)
            );
        layout.drag_feedback(ui.ctx(), auto_scroll, ruler_time);
        // A discarded UI pass must not paint the pre-gesture CTI/selection again.
        ui.ctx()
            .data_mut(|data| data.insert_temp(preview_id, (frame, head, preview)));
        if drag.released {
            ui.ctx()
                .data_mut(|data| data.remove::<(Gesture, MediaTime, f64)>(mode_id));
        }
    } else {
        layout.drag_feedback(ui.ctx(), false, None);
        ui.ctx()
            .data_mut(|data| data.remove::<(Gesture, MediaTime, f64)>(mode_id));
    }
    if let Some(value) = crate::seekbar::value_input(
        response,
        Text::PlaybackPositionSeconds.in_language(language),
        position.as_seconds_f64(),
        0.0..=seconds,
        5.0,
        enabled,
    ) {
        output.seek =
            Some(layout.quantize(crate::media_time(std::time::Duration::from_secs_f64(value))));
    }
    let painter = ui.painter().with_clip_rect(visible);
    if let Some(range) = preview {
        // The outline paints inside these bounds. Include each endpoint's CTI
        // pixel so the right side does not land one pixel before the stop position.
        let selected = Rect::from_x_y_ranges(
            (cti_x(rect, x_at(range.start()), pixel) - pixel * 0.5)
                ..=(cti_x(rect, x_at(range.end()), pixel) + pixel * 0.5),
            rect.y_range(),
        );
        let selected = selected.intersect(visible.expand2(egui::vec2(
            crate::chrome::RADIUS_XS as f32 + 2.0 * pixel,
            0.0,
        )));
        painter.rect(
            selected,
            crate::chrome::RADIUS_XS,
            crate::chrome::muted_color().gamma_multiply(0.25),
            egui::Stroke::new(
                pixel,
                crate::chrome::foreground_color().gamma_multiply(0.25),
            ),
            egui::StrokeKind::Inside,
        );
    }

    let held_gain = gain_preview.filter(|_| crate::timeline_input::is_active(ui.ctx()));
    adjustment::paint(&painter, rect, duration, held_gain, language, layout.view);
    if preview != selection
        && drag.dragging
        && gain_preview.is_none()
        && let Some(range) = preview
    {
        painter.text(
            rect.center_top() + egui::vec2(0.0, 2.0),
            egui::Align2::CENTER_TOP,
            formatted::timeline_length(language, &crate::format_time_precise(range.duration())),
            egui::FontId::proportional(LABEL_SIZE),
            crate::chrome::foreground_color(),
        );
    }
    let x = cti_x(rect, x_at(head), pixel);
    if x >= visible.left() && x <= visible.right() {
        let painter = ui.painter().with_clip_rect(layout.interaction());
        painter.vline(
            x,
            layout.head_top() + 10.0..=visible.bottom(),
            (pixel, crate::chrome::foreground_color()),
        );
        head_icon::paint(ui, &painter, egui::pos2(x - 4.5, layout.head_top()));
    }
    for start in [true, false] {
        // Report the displayed drag preview without committing it to the model.
        let selection = output.selection.unwrap_or(preview);
        let current = selection.map_or(if start { MediaTime::ZERO } else { duration }, |range| {
            if start { range.start() } else { range.end() }
        });
        let bounds = Rect::from_min_size(
            egui::pos2(
                if start {
                    visible.left()
                } else {
                    (visible.right() - 100.0).max(visible.left())
                },
                visible.bottom() - 20.0,
            ),
            egui::vec2(100.0_f32.min(visible.width()), 20.0),
        );
        let control = ui.interact(
            bounds,
            response.id.with(("selection-value", start)),
            egui::Sense::focusable_noninteractive(),
        );
        if selection.is_some() || control.has_focus() {
            painter.text(
                if start {
                    bounds.left_center() + egui::vec2(LABEL_INSET, 0.0)
                } else {
                    bounds.right_center() - egui::vec2(LABEL_INSET, 0.0)
                },
                if start {
                    egui::Align2::LEFT_CENTER
                } else {
                    egui::Align2::RIGHT_CENTER
                },
                format!(
                    "{} {}",
                    if start {
                        Text::TimelineIn.in_language(language)
                    } else {
                        Text::TimelineOut.in_language(language)
                    },
                    crate::format_time_precise(current)
                ),
                egui::FontId::proportional(LABEL_SIZE),
                crate::chrome::foreground_color(),
            );
        }
        let label = if start {
            Text::SelectionStartSeconds.in_language(language)
        } else {
            Text::SelectionEndSeconds.in_language(language)
        };
        // Stretch can preview an endpoint beyond the old timeline. Report it
        // without clamping, but do not edit a range the model does not own yet.
        let displayed_end = selection
            .map_or(duration, |range| range.end())
            .max(duration);
        let editable = enabled && displayed_end == duration;
        describe_focus(&control, editable, label, current.as_seconds_f64(), true);
        if let Some(value) = crate::seekbar::value_input(
            &control,
            label,
            current.as_seconds_f64(),
            0.0..=displayed_end.as_seconds_f64(),
            0.1,
            editable,
        ) {
            let value =
                layout.quantize(crate::media_time(std::time::Duration::from_secs_f64(value)));
            let candidate = if start {
                TimeRange::new(value, selection.map_or(duration, |range| range.end()))
            } else {
                TimeRange::new(
                    selection.map_or(MediaTime::ZERO, |range| range.start()),
                    value,
                )
            };
            if let Some(range) = candidate {
                output.selection = Some(Some(range));
            }
        }
    }
    if output.edit.is_none()
        && output.selection.is_none()
        && !crate::timeline_input::is_active(ui.ctx())
    {
        let mut controls = response.clone();
        controls.rect = visible;
        output.edit =
            adjustment::values(ui, &controls, duration, preview, plan, held_gain, enabled);
    }
    output.stretch_preview = stretch_preview.or(match output.edit {
        Some(TimelineEdit::Stretch(range, length)) => Some((range, length)),
        _ => None,
    });
    if let Some(preview) = output.stretch_preview {
        ui.ctx()
            .data_mut(|data| data.insert_temp(stretch_preview_id, (frame, preview)));
    }
    output.gain_preview = gain_preview.or(match output.edit {
        Some(TimelineEdit::ScaleVolume(range, gain)) => Some((range, gain)),
        _ => None,
    });
    if let Some(preview) = output.gain_preview {
        // Preserve release paint in discarded passes without repeating the edit.
        ui.ctx()
            .data_mut(|data| data.insert_temp(gain_preview_id, (frame, preview)));
    }
    output.display_position = head;
    output.display_selection = preview;
    output
}

pub(super) fn cti_x(rect: Rect, x: f32, pixel: f32) -> f32 {
    if x < rect.left() || x > rect.right() {
        return x;
    }
    let left =
        ((x / pixel).floor() * pixel).clamp(rect.left(), (rect.right() - pixel).max(rect.left()));
    left + pixel.min(rect.width()) * 0.5
}

fn playhead_points(top: f32, x: f32) -> [egui::Pos2; 6] {
    [
        egui::pos2(x - 4.5, top),
        egui::pos2(x + 4.5, top),
        egui::pos2(x + 4.5, top + 6.0),
        egui::pos2(x + 0.5, top + 10.0),
        egui::pos2(x - 0.5, top + 10.0),
        egui::pos2(x - 4.5, top + 6.0),
    ]
}

fn playhead_rect(rect: Rect, x: f32) -> Rect {
    Rect::from_points(&playhead_points(rect.top(), x)).intersect(rect)
}

fn playhead_contains(rect: Rect, x: f32, point: egui::Pos2) -> bool {
    playhead_rect(rect, x).contains(point)
        && (point.x - x).abs() <= 4.5 - (point.y - rect.top() - 6.0).max(0.0)
}

#[cfg(test)]
mod tests {
    fn cti_line(output: &egui::FullOutput) -> ([egui::Pos2; 2], egui::Stroke) {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { points, stroke }
                    if points[0].x == points[1].x
                        && stroke.color == crate::chrome::foreground_color() =>
                {
                    Some((*points, *stroke))
                }
                _ => None,
            })
            .expect("CTI line")
    }
    use super::*;
    #[test]
    fn secondary_selection_cursor_changes_only_after_dragging_starts() {
        for density in [1.0, 1.25, 2.0] {
            let context = egui::Context::default();
            context.set_pixels_per_point(density);
            let draw = |events| {
                context
                    .run_ui(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let response = ui.interact(
                                Rect::from_min_size(
                                    egui::pos2(20.0, 30.0),
                                    egui::vec2(400.0, 100.0),
                                ),
                                "secondary-cursor".into(),
                                egui::Sense::click_and_drag(),
                            );
                            show(
                                ui,
                                &response,
                                time(10.0),
                                time(0.0),
                                TimeRange::new(time(2.0), time(6.0)),
                                None,
                                true,
                            );
                        },
                    )
                    .platform_output
                    .cursor_icon
            };
            let point = egui::pos2(180.0, 70.0);
            let button = |pressed| egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![]);
            let hover = draw(vec![egui::Event::PointerMoved(point)]);
            assert_eq!(hover, egui::CursorIcon::Text);
            assert_eq!(draw(vec![button(true)]), hover);
            assert_eq!(
                draw(vec![egui::Event::PointerMoved(
                    point + egui::vec2(1.0, 0.0)
                )]),
                hover
            );
            assert_eq!(
                draw(vec![egui::Event::PointerMoved(
                    point + egui::vec2(30.0, 0.0)
                )]),
                egui::CursorIcon::Grabbing
            );
            assert_eq!(
                draw(vec![egui::Event::PointerMoved(egui::pos2(620.0, 70.0))]),
                egui::CursorIcon::Grabbing
            );
            draw(vec![button(false)]);
            assert_eq!(draw(vec![egui::Event::PointerMoved(point)]), hover);
        }
    }

    #[test]
    fn secondary_drag_moves_only_the_range_preserving_length_and_clamping_at_edges() {
        for density in [1.0, 1.25, 2.0] {
            for batched in [false, true] {
                for (origin, target, expected) in [
                    (180.0, 220.0, 3.0),
                    (100.0, -100.0, 0.0),
                    (260.0, 700.0, 6.0),
                ] {
                    let context = egui::Context::default();
                    context.set_pixels_per_point(density);
                    let selected = TimeRange::new(time(2.0), time(6.0));
                    frame(&context, vec![], true, selected);
                    let secondary = |x, pressed| egui::Event::PointerButton {
                        pos: egui::pos2(x, 70.0),
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    let press = vec![
                        egui::Event::PointerMoved(egui::pos2(origin, 70.0)),
                        secondary(origin, true),
                    ];
                    let release = vec![
                        egui::Event::PointerMoved(egui::pos2(target, 70.0)),
                        secondary(target, false),
                    ];
                    let events = if batched {
                        [press, release].concat()
                    } else {
                        assert!(frame(&context, press, true, selected).is_empty());
                        assert!(
                            frame(
                                &context,
                                vec![egui::Event::PointerMoved(egui::pos2(target, 70.0))],
                                true,
                                selected
                            )
                            .is_empty()
                        );
                        release
                    };
                    let result = frame(&context, events, true, selected);
                    assert_eq!(
                        result.len(),
                        1,
                        "one commit across discarded passes: {origin}->{target}, density={density}, batched={batched}"
                    );
                    assert_eq!(
                        result[0].selection,
                        Some(TimeRange::new(time(expected), time(expected + 4.0)))
                    );
                    assert!(result[0].seek.is_none() && result[0].edit.is_none());
                }
            }
        }
    }

    #[test]
    fn secondary_click_outside_drag_and_cancellation_do_not_seek_or_edit() {
        for cancel in [false, true] {
            let context = egui::Context::default();
            let selected = TimeRange::new(time(2.0), time(6.0));
            frame(&context, vec![], true, selected);
            for (origin, target) in [(180.0, 180.0), (380.0, 300.0)] {
                let secondary = |x, pressed| egui::Event::PointerButton {
                    pos: egui::pos2(x, 70.0),
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                assert!(frame(&context, vec![secondary(origin, true)], true, selected).is_empty());
                if cancel {
                    crate::timeline_input::cancel(&context);
                }
                assert!(
                    frame(
                        &context,
                        vec![
                            egui::Event::PointerMoved(egui::pos2(target, 70.0)),
                            secondary(target, false)
                        ],
                        true,
                        selected
                    )
                    .is_empty()
                );
            }
        }
    }

    #[test]
    fn selection_endpoints_and_cti_share_the_same_physical_pixel() {
        for density in [1.0, 1.25, 1.5, 2.0] {
            let context = egui::Context::default();
            let rect =
                Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0)) / density;
            for (start, end) in [
                (0.0, 10.0),
                (2.0, 6.0),
                (2.013, 6.007),
                (4.0, 4.001),
                (9.999, 10.0),
            ] {
                let selection = TimeRange::new(time(start), time(end)).expect("selected interval");
                for position in [selection.start(), selection.end()] {
                    let mut input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(500.0, 200.0),
                        )),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .expect("viewport")
                        .native_pixels_per_point = Some(density);
                    let output = context.run_ui(input, |ui| {
                        let response = ui.interact(
                            rect,
                            "selection-axis-test".into(),
                            egui::Sense::click_and_drag(),
                        );
                        let result = show(
                            ui,
                            &response,
                            time(10.0),
                            position,
                            Some(selection),
                            None,
                            true,
                        );
                        assert!(
                            result.seek.is_none()
                                && result.selection.is_none()
                                && result.edit.is_none()
                        );
                    });
                    assert_eq!(output.pixels_per_point, density);
                    let (points, stroke) = cti_line(&output);
                    let outline = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(shape) if shape.stroke != egui::Stroke::NONE => {
                                Some(shape)
                            }
                            _ => None,
                        })
                        .expect("selection outline");
                    let side = if position == selection.start() {
                        outline.rect.left() + stroke.width * 0.5
                    } else {
                        outline.rect.right() - stroke.width * 0.5
                    };
                    assert!((points[0].x - side).abs() * density < 0.001);
                    assert!((stroke.width * density - 1.0).abs() < 0.001);
                    assert!(rect.expand(0.001 / density).contains_rect(outline.rect));
                }
            }
        }
    }

    #[test]
    fn focused_time_values_do_not_add_rectangles_to_the_selection_outline() {
        let identity = egui::Id::new("time-focus-style");
        for density in [1.0, 1.25, 2.0] {
            for (target, label, value) in [
                (
                    identity.with(("selection-value", true)),
                    "Time selection start (seconds)",
                    2.0,
                ),
                (
                    identity.with(("selection-value", false)),
                    "Time selection end (seconds)",
                    6.0,
                ),
                (
                    identity.with(("timeline-adjustment-value", false)),
                    "Relative gain (dB)",
                    0.0,
                ),
                (
                    identity.with(("timeline-adjustment-value", true)),
                    "Selected duration (seconds)",
                    4.0,
                ),
            ] {
                let context = crate::fonts::test_context();
                context.enable_accesskit();
                context.set_pixels_per_point(density);
                context.memory_mut(|memory| memory.request_focus(target));
                let output = context.run_ui(Default::default(), |ui| {
                    let rect =
                        Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0));
                    let response = ui.interact(rect, identity, egui::Sense::click_and_drag());
                    let result = show(
                        ui,
                        &response,
                        time(10.0),
                        time(1.0),
                        TimeRange::new(time(2.0), time(6.0)),
                        None,
                        true,
                    );
                    assert!(
                        result.seek.is_none()
                            && result.selection.is_none()
                            && result.edit.is_none()
                    );
                });
                assert!(context.memory(|memory| memory.has_focus(target)));
                assert_eq!(
                    focus_hint(&context),
                    Some(if label.ends_with(" (seconds)") {
                        format!(
                            "{}: {} · Left/Right adjust",
                            label.trim_end_matches(" (seconds)"),
                            crate::format_time_precise(time(value))
                        )
                    } else {
                        format!("{label}: {value:.3} · Left/Right adjust")
                    })
                );
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                let node = &tree
                    .nodes
                    .iter()
                    .find(|(id, _)| *id == target.accesskit_id())
                    .expect("value control")
                    .1;
                assert_eq!(node.label(), Some(label));
                assert_eq!(node.numeric_value(), Some(value));
                assert!(node.supports_action(egui::accesskit::Action::SetValue));
                assert!(
                    output
                        .shapes
                        .iter()
                        .filter(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(rect) if rect.stroke != egui::Stroke::NONE))
                        .count()
                        == 1,
                    "no extra value-focus frame at density {density}"
                );
                assert_eq!(
                    output
                        .shapes
                        .iter()
                        .filter(|shape| matches!(shape.shape, egui::Shape::Callback(_)))
                        .count(),
                    0
                );
                let _ = context.run_ui(Default::default(), |ui| {
                    let response = ui.interact(
                        ui.max_rect(),
                        target,
                        egui::Sense::focusable_noninteractive(),
                    );
                    describe_focus(
                        &response,
                        false,
                        label,
                        value,
                        label.ends_with(" (seconds)"),
                    );
                    assert!(
                        focus_hint(&context).is_none(),
                        "disabled control has no hint"
                    );
                    describe_focus(&response, true, label, value, label.ends_with(" (seconds)"));
                    assert!(focus_hint(&context).is_some());
                    response.surrender_focus();
                    assert!(
                        focus_hint(&context).is_none(),
                        "do not retain stale focus text"
                    );
                });
            }
        }
    }

    fn time(seconds: f64) -> MediaTime {
        crate::media_time(std::time::Duration::from_secs_f64(seconds))
    }
    fn frame(
        context: &egui::Context,
        events: Vec<egui::Event>,
        enabled: bool,
        selection: Option<TimeRange>,
    ) -> Vec<Output> {
        frame_at(context, events, enabled, selection, time(0.0))
    }
    fn frame_at(
        context: &egui::Context,
        events: Vec<egui::Event>,
        enabled: bool,
        selection: Option<TimeRange>,
        position: MediaTime,
    ) -> Vec<Output> {
        let mut results = Vec::new();
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 200.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let rect = Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0));
                let response = ui.interact(
                    rect,
                    "time-selection-test".into(),
                    egui::Sense::click_and_drag(),
                );
                let result = show(
                    ui,
                    &response,
                    time(10.0),
                    position,
                    selection,
                    None,
                    enabled,
                );
                if result.seek.is_some() || result.selection.is_some() || result.edit.is_some() {
                    results.push(result);
                }
                if context.current_pass_index() == 0 {
                    context.request_discard("selection multiple passes");
                }
            },
        );
        results
    }
    fn button(x: f32, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: egui::pos2(x, 70.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
    #[test]
    fn horizontal_selection_and_head_seek_commit_once_in_batched_or_separate_frames() {
        for batched in [false, true] {
            for (start, end, seek, marker) in [
                (120.0, 320.0, false, false),
                (320.0, 120.0, false, false),
                (20.0, 220.0, false, false),
                (20.0, 220.0, true, true),
                (220.0, 220.0, true, false),
            ] {
                let context = egui::Context::default();
                frame(&context, vec![], true, None);
                let mut press = button(start, true);
                if marker && let egui::Event::PointerButton { pos, .. } = &mut press {
                    pos.y = 34.0;
                }
                let events = vec![
                    press,
                    egui::Event::PointerMoved(egui::pos2(end, 70.0)),
                    button(end, false),
                ];
                let mut results = Vec::new();
                if batched {
                    results.extend(frame(&context, events, true, None));
                } else {
                    for event in events {
                        results.extend(frame(&context, vec![event], true, None));
                    }
                }
                if seek {
                    assert_eq!(results.len(), 1);
                    assert_eq!(results[0].seek, Some(time(5.0)));
                    assert!(results[0].selection.is_none());
                } else {
                    assert_eq!(results.len(), if batched { 1 } else { 2 });
                    let seeks: Vec<_> = results.iter().filter_map(|result| result.seek).collect();
                    let start_time = time(f64::from((start - 20.0) / 40.0));
                    let left_time = time(f64::from((start.min(end) - 20.0) / 40.0));
                    assert_eq!(
                        seeks,
                        if !batched && start > end {
                            vec![start_time, left_time]
                        } else {
                            vec![left_time]
                        }
                    );
                    assert_eq!(
                        results.last().expect("selection commit").selection,
                        Some(TimeRange::new(
                            time(f64::from((start.min(end) - 20.0) / 40.0)),
                            time(f64::from((start.max(end) - 20.0) / 40.0))
                        ))
                    );
                }
                assert!(frame(&context, vec![], true, None).is_empty());
            }
        }
    }

    #[test]
    fn playhead_clicks_small_moves_and_drags_never_clear_the_selection() {
        let selected = TimeRange::new(time(2.5), time(7.5));
        for density in [1.0, 1.25, 2.0] {
            for batched in [false, true] {
                for delta in [0.0, 2.0, 200.0] {
                    let context = egui::Context::default();
                    context.set_pixels_per_point(density);
                    frame(&context, vec![], true, selected);
                    let event = |x, pressed| egui::Event::PointerButton {
                        pos: egui::pos2(x, 34.0),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    let events = vec![
                        event(20.0, true),
                        egui::Event::PointerMoved(egui::pos2(20.0 + delta, 34.0)),
                        event(20.0 + delta, false),
                    ];
                    let mut results = Vec::new();
                    if batched {
                        results.extend(frame(&context, events, true, selected));
                    } else {
                        for event in events {
                            results.extend(frame(&context, vec![event], true, selected));
                        }
                    }
                    assert_eq!(results.len(), 1);
                    assert!(
                        results[0].selection.is_none(),
                        "head input preserves selection: delta={delta}"
                    );
                    assert!(results[0].edit.is_none());
                    assert!(
                        (results[0].seek.expect("seek").as_seconds_f64() - f64::from(delta) / 40.0)
                            .abs()
                            < 0.000001
                    );
                }
            }
        }
    }

    #[test]
    fn selection_endpoints_snap_to_the_original_head_and_release_outside_the_radius() {
        for density in [1.0, 1.25, 2.0] {
            for batched in [false, true] {
                for (start, end, resize, left, right) in [
                    (223.0, 320.0, false, 5.0, 7.5),
                    (120.0, 217.0, false, 2.5, 5.0),
                    (320.0, 223.0, false, 5.0, 7.5),
                    (225.0, 320.0, false, 5.125, 7.5),
                    (120.0, 215.0, false, 2.5, 4.875),
                    (120.0, 230.0, false, 2.5, 5.25),
                    (120.0, 217.0, true, 5.0, 7.5),
                    (320.0, 223.0, true, 2.5, 5.0),
                ] {
                    let context = egui::Context::default();
                    context.set_pixels_per_point(density);
                    let selected = resize
                        .then(|| TimeRange::new(time(2.5), time(7.5)))
                        .flatten();
                    let mut position = time(5.0);
                    frame_at(&context, vec![], true, selected, position);
                    let events = vec![
                        button(start, true),
                        egui::Event::PointerMoved(egui::pos2(220.0, 70.0)),
                        egui::Event::PointerMoved(egui::pos2(end, 70.0)),
                        button(end, false),
                    ];
                    let groups = if batched {
                        vec![events]
                    } else {
                        events.into_iter().map(|event| vec![event]).collect()
                    };
                    let mut results = Vec::new();
                    for events in groups {
                        let output = frame_at(&context, events, true, selected, position);
                        // The app applies press-time seeks before later frames.
                        // Snapping must not chase that new playback position.
                        for seek in output.iter().filter_map(|result| result.seek) {
                            position = seek;
                        }
                        results.extend(output);
                    }
                    let selections: Vec<_> = results
                        .iter()
                        .filter_map(|result| result.selection)
                        .collect();
                    assert_eq!(selections.len(), 1);
                    let range = selections[0].expect("selected range");
                    for (actual, expected) in [(range.start(), left), (range.end(), right)] {
                        // Pointer ratios are f32; snapped endpoints must still
                        // use the exact stored timestamp, not its pixel inverse.
                        assert!(
                            (actual.as_seconds_f64() - expected).abs() < 0.000001,
                            "density={density} batched={batched} {start}->{end} resize={resize}"
                        );
                        if expected == 5.0 {
                            assert_eq!(actual, time(5.0));
                        }
                    }
                    assert!(results.iter().all(|result| result.edit.is_none()));
                    if resize {
                        assert!(results.iter().all(|result| result.seek.is_none()));
                    }
                }
            }
        }
    }
    #[test]
    fn selection_edges_resize_without_seeking_and_cancel_without_committing() {
        let selected = TimeRange::new(time(2.5), time(7.5));
        for batched in [false, true] {
            for (start, end, expected) in [
                (120.0, 80.0, TimeRange::new(time(1.5), time(7.5))),
                (320.0, 360.0, TimeRange::new(time(2.5), time(8.5))),
                (125.0, 85.0, TimeRange::new(time(1.5), time(7.5))),
                (120.0, -100.0, TimeRange::new(time(0.0), time(7.5))),
                (320.0, 600.0, TimeRange::new(time(2.5), time(10.0))),
                (
                    120.0,
                    400.0,
                    TimeRange::new(MediaTime::from_nanoseconds(7_499_999_999), time(7.5)),
                ),
                (
                    320.0,
                    40.0,
                    TimeRange::new(time(2.5), MediaTime::from_nanoseconds(2_500_000_001)),
                ),
            ] {
                let context = egui::Context::default();
                frame(&context, vec![], true, selected);
                let events = vec![
                    button(start, true),
                    egui::Event::PointerMoved(egui::pos2(end, 70.0)),
                    button(end, false),
                ];
                let results = if batched {
                    frame(&context, events, true, selected)
                } else {
                    let mut results = Vec::new();
                    for event in events {
                        results.extend(frame(&context, vec![event], true, selected));
                    }
                    results
                };
                assert_eq!(results.len(), 1);
                assert_eq!(results[0].selection, Some(expected));
                assert!(results[0].seek.is_none() && results[0].edit.is_none());
                assert!(frame(&context, vec![], true, expected).is_empty());
            }
        }
        for start in [120.0, 320.0] {
            for interruption in 0..4 {
                let context = egui::Context::default();
                frame(&context, vec![], true, selected);
                frame(
                    &context,
                    vec![
                        button(start, true),
                        egui::Event::PointerMoved(egui::pos2(220.0, 70.0)),
                    ],
                    true,
                    selected,
                );
                match interruption {
                    0 => {
                        crate::timeline_input::cancel(&context);
                    }
                    1 => {
                        frame(&context, vec![], false, selected);
                    }
                    2 => {
                        frame(
                            &context,
                            vec![egui::Event::WindowFocused(false)],
                            true,
                            selected,
                        );
                    }
                    _ => {
                        frame(
                            &context,
                            vec![egui::Event::Key {
                                key: egui::Key::Escape,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }],
                            true,
                            selected,
                        );
                    }
                }
                assert!(frame(&context, vec![button(220.0, false)], true, selected).is_empty());
            }
        }
    }

    #[test]
    fn timeline_marker_and_line_are_inside_and_hover_cursors_match_the_target() {
        for density in [1.0, 1.25, 2.0] {
            let context = egui::Context::default();
            context.set_pixels_per_point(density);
            let rect = Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0));
            for position in [time(0.0), time(1.003), time(5.0), time(9.997), time(10.0)] {
                let x = 20.0 + position.as_seconds_f64() as f32 * 40.0;
                let mut pointers = vec![
                    (egui::pos2(x, 34.0), egui::CursorIcon::ResizeHorizontal),
                    (egui::pos2(x, 70.0), egui::CursorIcon::Text),
                    (egui::pos2(120.0, 70.0), egui::CursorIcon::ResizeHorizontal),
                    (egui::pos2(320.0, 70.0), egui::CursorIcon::ResizeHorizontal),
                    (egui::pos2(180.0, 80.0), egui::CursorIcon::ResizeRow),
                ];
                if position == time(5.0) {
                    let axis = cti_x(rect, x, 1.0 / density);
                    for (dx, dy, hits) in [
                        (-3.0, 5.0, true),
                        (3.0, 5.0, true),
                        (-2.0, 7.0, true),
                        (2.0, 7.0, true),
                        (0.0, 8.9, true),
                        (-3.0, 8.0, false),
                        (3.0, 8.0, false),
                        (-4.0, 3.0, true),
                        (4.0, 3.0, true),
                        (0.0, 9.9, true),
                        (-5.0, 3.0, false),
                        (5.0, 3.0, false),
                        (0.0, 10.1, false),
                    ] {
                        pointers.push((
                            egui::pos2(axis + dx, rect.top() + dy),
                            if hits {
                                egui::CursorIcon::ResizeHorizontal
                            } else {
                                egui::CursorIcon::Text
                            },
                        ));
                    }
                }
                for (pointer, expected) in pointers {
                    let mut output = egui::FullOutput::default();
                    for _ in 0..3 {
                        output = context.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(500.0, 200.0),
                                )),
                                events: vec![egui::Event::PointerMoved(pointer)],
                                ..Default::default()
                            },
                            |ui| {
                                let response = ui.interact(
                                    rect,
                                    "marker-test".into(),
                                    egui::Sense::click_and_drag(),
                                );
                                let result = show(
                                    ui,
                                    &response,
                                    time(10.0),
                                    position,
                                    TimeRange::new(time(2.5), time(7.5)),
                                    None,
                                    true,
                                );
                                assert!(
                                    result.seek.is_none()
                                        && result.selection.is_none()
                                        && result.edit.is_none()
                                );
                            },
                        );
                    }
                    assert_eq!(output.platform_output.cursor_icon, expected);
                    let (points, stroke) = cti_line(&output);
                    let stem = Rect::from_two_pos(points[0], points[1])
                        .expand2(egui::vec2(stroke.width * 0.5, 0.0));
                    assert!(rect.contains_rect(stem));
                    assert!((stem.width() * density - 1.0).abs() < 0.001);
                    assert_eq!(stem.top(), rect.top() + 10.0);
                    assert_eq!(stem.bottom(), rect.bottom());
                    let marker = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh)
                                if mesh.vertices.len() == 4
                                    && mesh.texture_id != egui::TextureId::default() =>
                            {
                                Some(mesh)
                            }
                            _ => None,
                        })
                        .expect("cached CTI SVG");
                    let bounds = marker.calc_bounds();
                    assert!((bounds.size() - egui::vec2(9.0, 10.0)).length() < 0.001);
                    assert!((bounds.center().x - stem.center().x).abs() <= 0.5 / density);

                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == crate::chrome::muted_color())));
                }
            }
        }
    }

    #[test]
    fn selection_release_and_cancellation_follow_event_order() {
        for interrupt in [
            egui::Event::WindowFocused(false),
            egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ] {
            for release_first in [true, false] {
                for batched_press in [false, true] {
                    let context = egui::Context::default();
                    let selected = TimeRange::new(time(1.0), time(2.0));
                    frame(&context, vec![], true, selected);
                    let mut events = vec![
                        button(120.0, true),
                        egui::Event::PointerMoved(egui::pos2(320.0, 70.0)),
                    ];
                    if !batched_press {
                        let press = frame(&context, events.clone(), true, selected);
                        assert_eq!(press.len(), 1);
                        assert_eq!(press[0].seek, Some(time(2.5)));
                        assert!(press[0].selection.is_none() && press[0].edit.is_none());
                        events.clear();
                    }
                    if release_first {
                        events.extend([button(320.0, false), interrupt.clone()]);
                    } else {
                        events.extend([interrupt.clone(), button(320.0, false)]);
                    }
                    let results = frame(&context, events, true, selected);
                    assert_eq!(
                        results.len(),
                        usize::from(release_first),
                        "interrupt={interrupt:?}, release_first={release_first}, batched_press={batched_press}"
                    );
                    if release_first {
                        assert_eq!(
                            results[0].selection,
                            Some(TimeRange::new(time(2.5), time(7.5)))
                        );
                        assert_eq!(results[0].seek, batched_press.then_some(time(2.5)));
                        assert!(results[0].edit.is_none());
                    }
                    assert!(!crate::timeline_input::is_active(&context));
                    assert!(frame(&context, vec![], true, selected).is_empty());
                }
            }
        }
    }

    #[test]
    fn cancellation_retains_selection_and_a_new_press_rechooses_the_gesture() {
        for interruption in 0..4 {
            let context = egui::Context::default();
            let selected = TimeRange::new(time(1.0), time(2.0));
            frame(&context, vec![], true, selected);
            frame(&context, vec![button(20.0, true)], true, selected);
            frame(
                &context,
                vec![egui::Event::PointerMoved(egui::pos2(200.0, 70.0))],
                true,
                selected,
            );
            match interruption {
                0 => {
                    crate::timeline_input::cancel(&context);
                }
                1 => {
                    frame(&context, vec![], false, selected);
                }
                2 => {
                    frame(
                        &context,
                        vec![egui::Event::WindowFocused(false)],
                        true,
                        selected,
                    );
                }
                _ => {
                    frame(
                        &context,
                        vec![egui::Event::Key {
                            key: egui::Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        true,
                        selected,
                    );
                }
            }
            assert!(frame(&context, vec![button(200.0, false)], true, selected).is_empty());
            let results = frame(
                &context,
                vec![
                    egui::Event::WindowFocused(true),
                    button(120.0, true),
                    egui::Event::PointerMoved(egui::pos2(320.0, 70.0)),
                    button(320.0, false),
                ],
                true,
                selected,
            );
            assert_eq!(results.len(), 1);
            assert_eq!(
                results[0].selection,
                Some(TimeRange::new(time(2.5), time(7.5)))
            );
            assert_eq!(results[0].seek, Some(time(2.5)));
        }
    }

    #[test]
    fn relative_gain_drag_preserves_ratios_history_and_returns_to_one_neutral_line() {
        use towavue_core::{EditHistory, EditOperation, MediaKind};

        let range = |a, b| TimeRange::new(time(a), time(b)).expect("range");
        let rect = Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0));
        for density in [1.0, 1.25, 2.0] {
            for batched in [false, true] {
                for (at, gain, selected, affected) in [
                    (1.0, 1.0, None, range(0.0, 10.0)),
                    (4.0, 1.0, None, range(0.0, 10.0)),
                    (8.0, 1.0, None, range(0.0, 10.0)),
                    (4.0, 1.0, Some(range(2.0, 8.0)), range(2.0, 8.0)),
                    (4.0, 1.0, Some(range(0.0, 10.0)), range(0.0, 10.0)),
                ] {
                    let context = egui::Context::default();
                    context.enable_accesskit();
                    let mut history = EditHistory::default();
                    for edit in [
                        TimelineEdit::Delete(range(1.0, 2.0)),
                        TimelineEdit::Stretch(range(3.0, 4.0), time(2.0)),
                        TimelineEdit::SetVolume(range(2.0, 6.0), 0.5),
                    ] {
                        assert!(history.push(EditOperation::Timeline(edit), MediaKind::Audio));
                    }
                    let before = history.timeline(time(10.0)).expect("edited plan");
                    let frame = |events| {
                        let mut edits = Vec::new();
                        let mut previews = Vec::new();
                        let mut input = egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(500.0, 200.0),
                            )),
                            events,
                            ..Default::default()
                        };
                        input
                            .viewports
                            .get_mut(&egui::ViewportId::ROOT)
                            .expect("viewport")
                            .native_pixels_per_point = Some(density);
                        let painted = context.run_ui(input, |ui| {
                            let response = ui.interact(
                                rect,
                                "local-gain-test".into(),
                                egui::Sense::click_and_drag(),
                            );
                            let output = show(
                                ui,
                                &response,
                                time(10.0),
                                time(0.0),
                                selected,
                                Some(&before),
                                true,
                            );
                            assert!(output.selection.is_none() && output.seek.is_none());
                            if let Some((_, head, _)) = context.data(|data| {
                                data.get_temp::<(u64, MediaTime, Option<TimeRange>)>(
                                    response.id.with("cti-preview"),
                                )
                            }) {
                                assert_eq!(
                                    head,
                                    time(0.0),
                                    "gain press/drag must not move the painted CTI"
                                );
                            }
                            edits.extend(output.edit);
                            previews.extend(output.gain_preview);
                            if context.current_pass_index() == 0 {
                                context.request_discard("local gain release must not replay");
                            }
                        });
                        let held = crate::timeline_input::is_active(&context);
                        let displayed_gain = if held {
                            previews.last().map_or(1.0, |(_, gain)| *gain)
                        } else {
                            1.0
                        };
                        let lines: Vec<_> = painted
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::LineSegment { points, stroke }
                                    if stroke.color == crate::chrome::muted_color()
                                        && points[0].y == points[1].y =>
                                {
                                    Some(points)
                                }
                                _ => None,
                            })
                            .collect();
                        let active = held && !previews.is_empty();
                        let left = if active {
                            rect.left()
                                + rect.width() * affected.start().as_seconds_f64() as f32 / 10.0
                        } else {
                            rect.left()
                        };
                        let right = if active {
                            rect.left()
                                + rect.width() * affected.end().as_seconds_f64() as f32 / 10.0
                        } else {
                            rect.right()
                        };
                        assert_eq!(
                            lines.len(),
                            1 + usize::from(left > rect.left()) + usize::from(right < rect.right())
                        );
                        for points in lines {
                            let moving = points[0].x == left && points[1].x == right;
                            assert_eq!(
                                points[0].y,
                                adjustment::gain_y(rect, if moving { displayed_gain } else { 1.0 })
                            );
                        }
                        if selected.is_some() && !edits.is_empty() {
                            let tree = painted
                                .platform_output
                                .accesskit_update
                                .as_ref()
                                .expect("tree");
                            let node = tree
                                .nodes
                                .iter()
                                .find(|(_, node)| node.label() == Some("Relative gain (dB)"))
                                .expect("gain control");
                            assert_eq!(
                                node.1.numeric_value(),
                                Some(0.0),
                                "release resets the relative control"
                            );
                        }
                        (edits, previews)
                    };
                    frame(vec![]);
                    let start = egui::pos2(
                        rect.left() + rect.width() * at / 10.0,
                        adjustment::gain_y(rect, gain),
                    );
                    let end = start - egui::vec2(0.0, rect.height() * 0.1875);
                    let button = |pos, pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    frame(vec![egui::Event::PointerMoved(start)]);
                    let events = vec![
                        button(start, true),
                        egui::Event::PointerMoved(end),
                        button(end, false),
                    ];
                    let (edits, previews) =
                        if batched {
                            frame(events)
                        } else {
                            assert!(frame(vec![events[0].clone()]).0.is_empty());
                            let (edits, previews) = frame(vec![events[1].clone()]);
                            assert!(edits.is_empty());
                            assert!(!previews.is_empty());
                            assert!(
                                previews.iter().all(|preview| *preview
                                    == (affected, gain * std::f32::consts::SQRT_2))
                            );
                            frame(vec![events[2].clone()])
                        };
                    assert_eq!(
                        edits,
                        vec![TimelineEdit::ScaleVolume(
                            affected,
                            gain * std::f32::consts::SQRT_2
                        )]
                    );
                    assert!(!previews.is_empty());
                    assert!(
                        previews
                            .iter()
                            .all(|preview| *preview == (affected, gain * std::f32::consts::SQRT_2))
                    );
                    assert!(frame(vec![]).0.is_empty());
                    assert_eq!(history.timeline(time(10.0)), Some(before.clone()));
                    let mut expected = before.clone();
                    assert!(expected.apply(TimelineEdit::ScaleVolume(
                        affected,
                        gain * std::f32::consts::SQRT_2
                    )));
                    assert!(history.push(EditOperation::Timeline(edits[0]), MediaKind::Audio));
                    assert_eq!(history.timeline(time(10.0)), Some(expected.clone()));
                    assert!(history.undo());
                    assert_eq!(history.timeline(time(10.0)), Some(before));
                    assert!(history.redo());
                    assert_eq!(history.timeline(time(10.0)), Some(expected));
                }
            }
        }
    }

    #[test]
    fn gain_and_stretch_commit_once_and_keep_press_modifiers() {
        let selected = TimeRange::new(time(2.5), time(7.5));
        for batched in [false, true] {
            for (selection, stretch, gain, travel) in [
                (None, false, 0.0, 37.5),
                (selected, false, 0.0, 37.5),
                (None, false, 0.031_622_775, 18.75),
                (selected, false, std::f32::consts::SQRT_2, -18.75),
                (None, false, 2.0, -37.5),
                (selected, false, 2.0, -37.5),
                (None, false, 0.0, 80.0),
                (selected, false, 2.0, -80.0),
                (selected, true, 0.0, 40.0),
            ] {
                let context = egui::Context::default();
                frame(&context, vec![], true, selection);
                let origin = egui::pos2(220.0, if stretch { 70.0 } else { 80.0 });
                let end = if stretch {
                    origin + egui::vec2(80.0, 40.0)
                } else {
                    origin + egui::vec2(10.0, travel)
                };
                let press = egui::Event::PointerButton {
                    pos: origin,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: if stretch {
                        egui::Modifiers::ALT
                    } else {
                        egui::Modifiers::NONE
                    },
                };
                let release = egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                };
                let events = vec![press, egui::Event::PointerMoved(end), release];
                let results = if batched {
                    frame(&context, events, true, selection)
                } else {
                    assert!(frame(&context, vec![events[0].clone()], true, selection).is_empty());
                    assert!(frame(&context, vec![events[1].clone()], true, selection).is_empty());
                    frame(&context, vec![events[2].clone()], true, selection)
                };
                assert_eq!(results.len(), 1);
                let range = selection
                    .unwrap_or_else(|| TimeRange::new(time(0.0), time(10.0)).expect("whole range"));
                assert_eq!(
                    results[0].edit,
                    Some(if stretch {
                        TimelineEdit::Stretch(range, time(7.0))
                    } else {
                        TimelineEdit::ScaleVolume(range, gain)
                    })
                );
                assert!(results[0].seek.is_none() && results[0].selection.is_none());
                assert!(frame(&context, vec![], true, selection).is_empty());
            }
        }
    }

    #[test]
    fn adjustment_cancellation_never_commits_or_changes_selection() {
        let selected = TimeRange::new(time(2.5), time(7.5));
        for stretch in [false, true] {
            for interruption in 0..4 {
                let context = egui::Context::default();
                frame(&context, vec![], true, selected);
                let origin = egui::pos2(220.0, 80.0);
                frame(
                    &context,
                    vec![egui::Event::PointerButton {
                        pos: origin,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: if stretch {
                            egui::Modifiers::ALT
                        } else {
                            egui::Modifiers::NONE
                        },
                    }],
                    true,
                    selected,
                );
                assert!(
                    frame(
                        &context,
                        vec![egui::Event::PointerMoved(
                            origin
                                + if stretch {
                                    egui::vec2(80.0, 25.0)
                                } else {
                                    egui::vec2(0.0, 25.0)
                                }
                        )],
                        true,
                        selected
                    )
                    .is_empty()
                );
                match interruption {
                    0 => {
                        crate::timeline_input::cancel(&context);
                    }
                    1 => {
                        frame(&context, vec![], false, selected);
                    }
                    2 => {
                        frame(
                            &context,
                            vec![egui::Event::WindowFocused(false)],
                            true,
                            selected,
                        );
                    }
                    _ => {
                        frame(
                            &context,
                            vec![egui::Event::Key {
                                key: egui::Key::Escape,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }],
                            true,
                            selected,
                        );
                    }
                }
                assert!(frame(&context, vec![button(300.0, false)], true, selected).is_empty());
            }
        }
    }

    #[test]
    fn selection_readouts_follow_held_previews_without_committing() {
        use egui::accesskit;

        let rect = Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0));
        let original = TimeRange::new(time(2.5), time(5.0));
        for density in [1.0, 1.25, 2.0] {
            for discard in [false, true] {
                for cancel in [false, true] {
                    for (selection, origin, target, modifiers) in [
                        (None, 120.0, 320.0, egui::Modifiers::NONE),
                        (None, 320.0, 120.0, egui::Modifiers::NONE),
                        (original, 220.0, 320.0, egui::Modifiers::NONE),
                        (original, 180.0, 280.0, egui::Modifiers::ALT),
                        (original, 180.0, 480.0, egui::Modifiers::ALT),
                    ] {
                        let preview_length = if target > rect.right() { 10.0 } else { 5.0 };
                        let expected_labels = [
                            "In 0:02:500".to_owned(),
                            format!(
                                "Out {}",
                                crate::format_time_precise(time(2.5 + preview_length))
                            ),
                        ];
                        let context = egui::Context::default();
                        context.set_pixels_per_point(density);
                        context.enable_accesskit();
                        let draw = |events| {
                            let mut results = Vec::new();
                            let output = context.run_ui(
                                egui::RawInput {
                                    screen_rect: Some(Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(500.0, 200.0),
                                    )),
                                    events,
                                    ..Default::default()
                                },
                                |ui| {
                                    let response = ui.interact(
                                        rect,
                                        "readout-preview".into(),
                                        egui::Sense::click_and_drag(),
                                    );
                                    let result = show(
                                        ui,
                                        &response,
                                        time(10.0),
                                        time(0.0),
                                        selection,
                                        None,
                                        true,
                                    );
                                    if result.seek.is_some()
                                        || result.selection.is_some()
                                        || result.edit.is_some()
                                    {
                                        results.push(result);
                                    }
                                    if discard && context.current_pass_index() == 0 {
                                        context.request_discard(
                                            "readout preview must survive a discarded pass",
                                        );
                                    }
                                },
                            );
                            let labels: Vec<_> = output
                                .shapes
                                .iter()
                                .filter_map(|shape| {
                                    if let egui::Shape::Text(text) = &shape.shape {
                                        let text = text.galley.text();
                                        if text.starts_with("In ") || text.starts_with("Out ") {
                                            return Some(text.to_owned());
                                        }
                                    }
                                    None
                                })
                                .collect();
                            if labels == expected_labels {
                                let lengths: Vec<_> = output
                                    .shapes
                                    .iter()
                                    .filter_map(|shape| {
                                        if let egui::Shape::Text(text) = &shape.shape {
                                            return text
                                                .galley
                                                .text()
                                                .starts_with("Length ")
                                                .then(|| text.galley.text().to_owned());
                                        }
                                        None
                                    })
                                    .collect();
                                assert_eq!(
                                    lengths,
                                    [format!(
                                        "Length {}",
                                        crate::format_time_precise(time(preview_length))
                                    )],
                                    "one current length label, including the discarded release pass"
                                );
                            }
                            let tree = output
                                .platform_output
                                .accesskit_update
                                .expect("accessibility tree");
                            if labels == expected_labels
                                && discard
                                && results.iter().any(|result| {
                                    result.selection.is_some() || result.edit.is_some()
                                })
                            {
                                let node = tree
                                    .nodes
                                    .iter()
                                    .find(|(_, node)| {
                                        node.label() == Some("Selected duration (seconds)")
                                    })
                                    .expect("release keeps the duration control");
                                assert_eq!(node.1.numeric_value(), Some(preview_length));
                                if target > rect.right() {
                                    assert!(!node.1.supports_action(accesskit::Action::SetValue));
                                }
                            }
                            for (prefix, name) in [
                                ("In ", "Time selection start (seconds)"),
                                ("Out ", "Time selection end (seconds)"),
                            ] {
                                if let Some(value) =
                                    labels.iter().find_map(|label| label.strip_prefix(prefix))
                                {
                                    let parts: Vec<f64> = value
                                        .split(':')
                                        .map(|part| part.parse().expect("clock field"))
                                        .collect();
                                    assert!((3..=4).contains(&parts.len()));
                                    let seconds = parts[..parts.len() - 1]
                                        .iter()
                                        .fold(0.0, |value, part| value * 60.0 + part);
                                    let value = seconds + parts[parts.len() - 1] / 1000.0;
                                    let node = tree
                                        .nodes
                                        .iter()
                                        .find(|(_, node)| node.label() == Some(name))
                                        .expect("endpoint node");
                                    assert_eq!(
                                        node.1.numeric_value(),
                                        Some(value),
                                        "accessible and visible endpoints agree"
                                    );
                                    assert!(
                                        node.1.max_numeric_value().expect("upper bound") >= value
                                    );
                                    if labels == expected_labels && target > rect.right() {
                                        for action in [
                                            accesskit::Action::SetValue,
                                            accesskit::Action::Increment,
                                            accesskit::Action::Decrement,
                                        ] {
                                            assert!(!node.1.supports_action(action));
                                        }
                                    }
                                }
                            }
                            (labels, results)
                        };
                        let button = |x, pressed| egui::Event::PointerButton {
                            pos: egui::pos2(x, 70.0),
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers,
                        };
                        draw(vec![]);
                        draw(vec![button(origin, true)]);
                        let (labels, actions) =
                            draw(vec![egui::Event::PointerMoved(egui::pos2(target, 70.0))]);
                        assert!(
                            actions.is_empty(),
                            "held preview must not commit or seek again"
                        );
                        assert_eq!(
                            labels, expected_labels,
                            "readouts follow the displayed range"
                        );
                        let (labels, actions) = draw(vec![if cancel {
                            egui::Event::Key {
                                key: egui::Key::Escape,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }
                        } else {
                            button(target, false)
                        }]);
                        if cancel {
                            assert!(actions.is_empty());
                            let expected = if selection.is_some() {
                                vec!["In 0:02:500", "Out 0:05:000"]
                            } else {
                                vec![]
                            };
                            assert_eq!(labels, expected, "cancel restores the committed readout");
                        } else {
                            assert_eq!(labels, expected_labels);
                            assert_eq!(actions.len(), 1, "release commits once");
                            if modifiers.alt {
                                assert_eq!(
                                    actions[0].edit,
                                    Some(TimelineEdit::Stretch(
                                        original.expect("selection"),
                                        time(preview_length)
                                    ))
                                );
                            } else {
                                assert_eq!(
                                    actions[0].selection,
                                    Some(TimeRange::new(time(2.5), time(7.5)))
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn selection_press_and_held_preview_keep_the_cti_through_discarded_passes() {
        let rect = Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0));
        for density in [1.0, 1.25, 2.0] {
            for reverse in [false, true] {
                let context = egui::Context::default();
                context.set_pixels_per_point(density);
                let draw = |events| {
                    let mut results = Vec::new();
                    let output = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(500.0, 200.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let response = ui.interact(
                                rect,
                                "cti-press-test".into(),
                                egui::Sense::click_and_drag(),
                            );
                            let result =
                                show(ui, &response, time(10.0), time(9.0), None, None, true);
                            if result.seek.is_some()
                                || result.selection.is_some()
                                || result.edit.is_some()
                            {
                                results.push(result);
                            }
                            if context.current_pass_index() == 0 {
                                context.request_discard("test final CTI paint");
                            }
                        },
                    );
                    let axis = cti_line(&output).0[0].x;
                    (results, axis, output.platform_output.cursor_icon)
                };
                draw(vec![]);
                let start = if reverse { 320.0 } else { 120.0 };
                let end = if reverse { 120.0 } else { 320.0 };
                let (press, axis, cursor) = draw(vec![button(start, true)]);
                assert_eq!(cursor, egui::CursorIcon::Text);
                assert_eq!(press.len(), 1);
                assert_eq!(press[0].seek, Some(time(if reverse { 7.5 } else { 2.5 })));
                assert_eq!(axis, cti_x(rect, start, 1.0 / density));
                let (held, axis, cursor) =
                    draw(vec![egui::Event::PointerMoved(egui::pos2(end, 70.0))]);
                assert!(
                    held.is_empty(),
                    "held selection does not restart the pipeline"
                );
                assert_eq!(axis, cti_x(rect, 120.0, 1.0 / density));
                assert_eq!(cursor, egui::CursorIcon::Text);
                let (released, axis, _) = draw(vec![button(end, false)]);
                assert_eq!(released.len(), 1);
                assert_eq!(
                    released[0].selection,
                    Some(TimeRange::new(time(2.5), time(7.5)))
                );
                assert_eq!(released[0].seek, reverse.then_some(time(2.5)));
                assert_eq!(axis, cti_x(rect, 120.0, 1.0 / density));
                assert!(draw(vec![]).0.is_empty());
                let (_, axis, cursor) = draw(vec![
                    egui::Event::PointerButton {
                        pos: egui::pos2(380.0, 34.0),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerMoved(egui::pos2(220.0, 70.0)),
                ]);
                assert_eq!(cursor, egui::CursorIcon::ResizeHorizontal);
                assert_eq!(axis, cti_x(rect, 220.0, 1.0 / density));
                let (released, _, _) = draw(vec![button(220.0, false)]);
                assert_eq!(released.len(), 1);
                assert_eq!(released[0].seek, Some(time(5.0)));
            }
        }
    }

    #[test]
    fn volume_line_locks_first_direction_but_horizontal_drags_still_select() {
        for vertical in [false, true] {
            let context = egui::Context::default();
            frame(&context, vec![], true, None);
            let origin = egui::pos2(120.0, 80.0);
            let end = egui::pos2(320.0, 117.5);
            let results = frame(
                &context,
                vec![
                    egui::Event::PointerButton {
                        pos: origin,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerMoved(
                        origin
                            + if vertical {
                                egui::vec2(0.0, 20.0)
                            } else {
                                egui::vec2(20.0, 0.0)
                            },
                    ),
                    egui::Event::PointerMoved(end),
                    egui::Event::PointerButton {
                        pos: end,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                true,
                None,
            );
            assert_eq!(results.len(), 1);
            if vertical {
                assert_eq!(
                    results[0].edit,
                    Some(TimelineEdit::ScaleVolume(
                        TimeRange::new(time(0.0), time(10.0)).expect("whole range"),
                        0.0
                    ))
                );
                assert!(results[0].selection.is_none());
            } else {
                assert_eq!(
                    results[0].selection,
                    Some(TimeRange::new(time(2.5), time(7.5)))
                );
                assert!(results[0].edit.is_none());
            }
            assert_eq!(results[0].seek, (!vertical).then_some(time(2.5)));
        }
    }

    #[test]
    fn accessible_endpoints_select_without_editing_and_guard_stale_or_modal_actions() {
        use crate::*;
        let Some(root) = crate::tests::isolated_test_root(
            "time_selection::tests::accessible_endpoints_select_without_editing_and_guard_stale_or_modal_actions",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let context = fonts::test_context();
        context.enable_accesskit();
        app.ui_context = Some(context.clone());
        let tab = app.tabs.open_new(root.join("audio.wav"), MediaKind::Audio);
        app.media_kind = Some(MediaKind::Audio);
        app.timeline_open = true;
        app.media_duration = Some(std::time::Duration::from_secs(10));
        app.state = PlaybackState::Paused;
        let draw = |app: &mut Application<_>, events| {
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.draw_timeline(ui, &mut actions),
            );
            (
                output.platform_output.accesskit_update.expect("tree"),
                actions,
            )
        };
        draw(&mut app, vec![]);
        let (tree, _) = draw(&mut app, vec![]);
        let event = |name, value| {
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some(name))
                    .expect("named endpoint")
                    .0,
                data: Some(egui::accesskit::ActionData::NumericValue(value)),
            })
        };
        let (_, actions) = draw(
            &mut app,
            vec![
                event("Time selection start (seconds)", 3.0),
                event("Time selection end (seconds)", 7.0),
            ],
        );
        assert!(
            matches!(actions.as_slice(),[UiAction::TimeSelection(id,_,Some(range))] if *id==tab && *range==TimeRange::new(time(3.0),time(7.0)).expect("range"))
        );
        for action in actions {
            app.handle_ui_action(action);
        }
        let selected = app.time_selection;
        assert!(app.edits.is_empty());
        let (_, actions) = draw(
            &mut app,
            vec![event("Relative gain (dB)", 20.0 * 0.5_f64.log10())],
        );
        assert!(
            matches!(actions.as_slice(), [UiAction::TimeAdjustment(_, _, _, TimelineEdit::ScaleVolume(_, gain))] if *gain == 0.5)
        );
        for action in actions {
            app.handle_ui_action(action);
        }
        assert_eq!(app.time_selection, selected);
        let plan = app.edits[&tab].timeline(time(10.0)).expect("gain plan");
        assert_eq!(
            plan.spans()
                .iter()
                .map(|span| span.volume())
                .collect::<Vec<_>>(),
            vec![1.0, 0.5, 1.0]
        );
        let history = app.edits[&tab].clone();
        let edit = TimelineEdit::Stretch(selected.expect("selection"), time(8.0));
        for (id, generation, selection) in [
            (tab, app.generation.next(), selected),
            (tab, app.generation, None),
        ] {
            app.handle_ui_action(UiAction::TimeAdjustment(id, generation, selection, edit));
            assert_eq!(app.edits[&tab], history);
        }
        app.pending_guard = Some(GuardedAction::CloseTab(tab));
        app.handle_ui_action(UiAction::TimeAdjustment(
            tab,
            app.generation,
            selected,
            edit,
        ));
        assert_eq!(app.edits[&tab], history);
        app.pending_guard = None;
        let (_, actions) = draw(&mut app, vec![event("Selected duration (seconds)", 8.0)]);
        assert!(
            matches!(actions.as_slice(), [UiAction::TimeAdjustment(_, _, _, TimelineEdit::Stretch(_, length))] if *length == time(8.0))
        );
        for action in actions {
            app.handle_ui_action(action);
        }
        assert_eq!(app.time_selection, TimeRange::new(time(3.0), time(11.0)));
        assert_eq!(
            app.edits[&tab]
                .timeline(time(10.0))
                .expect("stretch plan")
                .duration(),
            time(14.0)
        );
        app.undo_edit(false);
        assert_eq!(app.edits[&tab].operations(), history.operations());
        app.undo_edit(false);
        app.time_selection = selected;
        // Undo keeps its redo branch; the following guard checks must not mutate it.
        let history = app.edits[&tab].clone();
        let stale = UiAction::TimeSelection(tab, app.generation.next(), None);
        app.handle_ui_action(stale);
        assert_eq!(app.time_selection, selected);
        app.pending_guard = Some(GuardedAction::CloseTab(tab));
        app.handle_ui_action(UiAction::TimeSelection(tab, app.generation, None));
        app.dispatch(CommandId::DeleteTimeSelection);
        assert_eq!(app.time_selection, selected);
        assert_eq!(app.edits[&tab], history);
        app.pending_guard = None;
        app.process_shortcut("Delete".parse().expect("key"));
        let plan = app.edits[&tab].timeline(time(10.0)).expect("deleted plan");
        assert_eq!(plan.duration(), time(6.0));
        assert_eq!(plan.spans()[1].source().start(), time(7.0));
        assert!(app.time_selection.is_none());
        app.undo_edit(false);
        app.handle_ui_action(UiAction::TimeSelection(tab, app.generation, selected));
        app.process_shortcut("Ctrl+Y".parse().expect("keep key"));
        let plan = app.edits[&tab].timeline(time(10.0)).expect("kept plan");
        assert_eq!(plan.duration(), time(4.0));
        assert_eq!(plan.spans()[0].source(), selected.expect("selected"));
    }

    #[test]
    fn held_stretch_previews_each_pass_and_cancellation_restores_unedited_waveform() {
        let selected = TimeRange::new(time(2.5), time(7.5));
        for cancel in [false, true] {
            let context = egui::Context::default();
            let run = |events| {
                let mut results = Vec::new();
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(500.0, 200.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let rect =
                            Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(400.0, 100.0));
                        let response = ui.interact(
                            rect,
                            "stretch-waveform-test".into(),
                            egui::Sense::click_and_drag(),
                        );
                        results.push(show(
                            ui,
                            &response,
                            time(10.0),
                            time(0.0),
                            selected,
                            None,
                            true,
                        ));
                        if context.current_pass_index() == 0 {
                            context.request_discard("preview persists across passes");
                        }
                    },
                );
                results
            };
            run(vec![]);
            run(vec![egui::Event::PointerButton {
                pos: egui::pos2(220.0, 70.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::ALT,
            }]);
            for x in [300.0, 260.0] {
                let outputs = run(vec![egui::Event::PointerMoved(egui::pos2(x, 70.0))]);
                assert!(outputs.len() > 1, "discard path exercised");
                let expected = Some((
                    selected.expect("range"),
                    time(5.0 + f64::from(x - 220.0) / 40.0),
                ));
                for output in outputs {
                    assert_eq!(output.stretch_preview, expected);
                    assert!(
                        output.edit.is_none()
                            && output.selection.is_none()
                            && output.seek.is_none()
                    );
                }
            }
            if cancel {
                crate::timeline_input::cancel(&context);
            }
            let released = run(vec![button(260.0, false)]);
            assert_eq!(
                released
                    .iter()
                    .filter(|output| output.edit.is_some())
                    .count(),
                usize::from(!cancel)
            );
            if cancel {
                assert!(
                    released
                        .iter()
                        .all(|output| output.stretch_preview.is_none())
                );
            }
            assert!(
                run(vec![])
                    .iter()
                    .all(|output| output.stretch_preview.is_none() && output.edit.is_none())
            );
        }
    }
}
