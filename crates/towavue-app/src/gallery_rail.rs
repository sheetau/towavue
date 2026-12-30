use crate::chrome;
use crate::localization::{self, Language, Text};
use towavue_core::localization::formatted;

pub(super) const WIDTH: f32 = 20.0;

// Keep a usable grab target even for very large folders. A short rail
// still needs room for the thumb to travel from one end to the other.
fn thumb_length(track: f32, viewport: f32, content: f32) -> f32 {
    if content <= viewport {
        return track;
    }
    (track * (viewport / content)).clamp(WIDTH.min(track * 0.5), track - 1.0)
}

pub(super) fn thumb_color() -> egui::Color32 {
    chrome::MUTED.gamma_multiply(0.45)
}

#[derive(Clone, Copy)]
struct Position {
    layout: egui::Id,
    offset: f32,
    fraction: f32,
}

#[derive(Clone)]
struct Motion {
    axis: usize,
    layout: egui::Id,
    fraction: f32,
    target: f32,
    offset: f32,
    maximum: f32,
    time: f64,
    pass: u64,
}

#[derive(Clone, Copy)]
struct DragAnchor {
    pointer: f32,
    fraction: f32,
}

/// Advance one retargetable motion before laying out cards. State changes from
/// wheel, keyboard or projection replacement cancel it instead of being replayed.
pub(super) fn advance(context: &egui::Context, scroll_id: egui::Id) {
    let id = scroll_id.with("rail-motion");
    let Some(mut motion) = context.data(|data| data.get_temp::<Motion>(id)) else {
        return;
    };
    let mut state = egui::scroll_area::State::load(context, scroll_id).unwrap_or_default();
    if (state.offset[motion.axis] - motion.offset).abs() > 0.01 {
        context.data_mut(|data| data.remove::<Motion>(id));
        return;
    }
    let pass = context.cumulative_pass_nr();
    if motion.pass == pass {
        return;
    }
    motion.pass = pass;
    let now = context.input(|input| input.time);
    let dt = (now - motion.time).clamp(0.0, 0.05) as f32;
    motion.time = now;
    motion.fraction += (motion.target - motion.fraction) * (1.0 - (-dt / 0.055).exp());
    if (motion.target - motion.fraction).abs() < 0.0001 {
        motion.fraction = motion.target;
    }
    motion.offset = offset_at(motion.maximum, motion.fraction);
    let moving = motion.fraction != motion.target;
    state = egui::scroll_area::State::default();
    state.offset[motion.axis] = motion.offset;
    state.store(context, scroll_id);
    context.data_mut(|data| {
        data.insert_temp(
            scroll_id.with("gallery-rail-position"),
            Position {
                layout: motion.layout,
                offset: motion.offset,
                fraction: motion.fraction,
            },
        );
        if moving {
            data.insert_temp(id, motion);
        } else {
            data.remove::<Motion>(id);
        }
    });
    if moving {
        context.request_repaint();
    }
}

#[derive(Clone)]
pub(super) struct Month {
    pub date: Option<(u16, u16)>,
    pub offset: f32,
}

/// ThumbnailView owns its keyboard/restore offset, but shares Gallery's rail motion.
pub(super) fn advance_offset(context: &egui::Context, scroll_id: egui::Id) -> Option<f32> {
    let axis = context
        .data(|data| data.get_temp::<Motion>(scroll_id.with("rail-motion")))?
        .axis;
    advance(context, scroll_id);
    Some(
        egui::scroll_area::State::load(context, scroll_id)
            .unwrap_or_default()
            .offset[axis],
    )
}

#[derive(Clone, Copy)]
struct FocusMarker {
    position: f32,
    time: f64,
    layout: egui::Id,
}

/// The thumb tracks the viewport. In Folder view, gray follows focus and white marks the current file.
#[expect(clippy::too_many_arguments)]
pub(super) fn show_positions<R>(
    ui: &mut egui::Ui,
    output: &mut egui::scroll_area::ScrollAreaOutput<R>,
    rect: egui::Rect,
    count: usize,
    current: Option<usize>,
    selected: Option<usize>,
    snap: bool,
    axis: usize,
    months: Option<&[Month]>,
) -> bool {
    let cross = 1 - axis;
    let point = |across: f32, along: f32| {
        let mut point = egui::Pos2::ZERO;
        point[cross] = across;
        point[axis] = along;
        point
    };
    let maximum = output.content_size[axis] - output.inner_rect.size()[axis];
    if (maximum <= 0.0 && months.is_none()) || count == 0 || rect.size()[axis] < 12.0 {
        ui.data_mut(|data| data.remove::<Motion>(output.id.with("rail-motion")));
        return false;
    }
    let layout = output.id.with((axis, count, maximum.to_bits()));
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    let left = rect.min[cross];
    if let Some(months) = months {
        show_months(ui, output, rect, true, months, axis);
        return true;
    }
    let right = rect.max[cross];
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    {
        let fraction = fraction_at(maximum, output.state.offset[axis]);
        let motion_id = output.id.with("rail-motion");
        if ui
            .data(|data| data.get_temp::<Motion>(motion_id))
            .is_some_and(|motion| {
                motion.layout != layout || (motion.offset - output.state.offset[axis]).abs() > 0.01
            })
        {
            ui.data_mut(|data| data.remove::<Motion>(motion_id));
        }
        let height = thumb_length(
            rect.size()[axis],
            output.inner_rect.size()[axis],
            output.content_size[axis],
        );

        ui.interact(rect, output.id.with(axis), egui::Sense::hover());
        let response = ui.interact(
            rect,
            output.id.with("position-rail"),
            egui::Sense::click_and_drag(),
        );
        response.widget_info(|| egui::WidgetInfo::new(egui::WidgetType::ScrollBar));
        let thumb = egui::Rect::from_min_max(
            point(
                left,
                rect.min[axis] + fraction * (rect.size()[axis] - height),
            ),
            point(
                right,
                rect.min[axis] + fraction * (rect.size()[axis] - height) + height,
            ),
        );
        let mut target = None;
        if (response.clicked()
            || response.is_pointer_button_down_on()
            || response.dragged()
            || response.drag_stopped())
            && let Some(point) = response.interact_pointer_pos()
        {
            target = Some(((point[axis] - rect.min[axis]) / rect.size()[axis]).clamp(0.0, 1.0));
        }
        let handle = ui.interact(
            thumb,
            output.id.with("thumb"),
            egui::Sense::click_and_drag(),
        );
        let anchor_id = output.id.with("thumb-anchor");
        if handle.enabled()
            && (handle.is_pointer_button_down_on() || handle.dragged() || handle.drag_stopped())
        {
            if let Some(point) = handle.interact_pointer_pos() {
                let anchor = ui.data_mut(|data| {
                    *data.get_temp_mut_or_insert_with(anchor_id, || DragAnchor {
                        pointer: point[axis],
                        fraction,
                    })
                });
                target = Some(
                    (anchor.fraction
                        + (point[axis] - anchor.pointer) / (rect.size()[axis] - height).max(1.0))
                    .clamp(0.0, 1.0),
                );
            }
        } else {
            ui.data_mut(|data| data.remove::<DragAnchor>(anchor_id));
        }
        if let Some(target) = target.filter(|_| ui.is_enabled() && maximum > 0.0) {
            let now = ui.input(|input| input.time);
            let mut motion = ui
                .data(|data| data.get_temp::<Motion>(motion_id))
                .unwrap_or(Motion {
                    axis,
                    layout,
                    fraction,
                    target,
                    offset: output.state.offset[axis],
                    maximum,
                    time: now,
                    pass: ui.ctx().cumulative_pass_nr(),
                });
            motion.target = target;
            motion.time = now;
            ui.data_mut(|data| data.insert_temp(motion_id, motion));
            ui.ctx().request_repaint();
        }
        painter.rect_filled(thumb, 0.0, thumb_color());
        crate::wheel_input::record_scroll_area(ui, output);
    }
    let line = |left: f32, fraction: f32, color| {
        let y = (((rect.min[axis] + fraction * rect.size()[axis] - pixel * 0.5) / pixel).round()
            * pixel)
            .clamp(
                (rect.min[axis] / pixel).ceil() * pixel,
                (rect.max[axis] / pixel).floor() * pixel - pixel,
            );
        painter.rect_filled(
            egui::Rect::from_min_max(point(left, y), point(right, y + pixel)),
            0.0,
            color,
        );
    };
    let at = |index: usize| index as f32 / count.saturating_sub(1).max(1) as f32;
    let marker_id = output.id.with("focus-marker");
    if let Some(index) = selected {
        let target = at(index);
        let now = ui.input(|input| input.time);
        let mut marker = ui
            .data(|data| data.get_temp::<FocusMarker>(marker_id))
            .filter(|marker| marker.layout == layout && !snap)
            .unwrap_or(FocusMarker {
                position: target,
                time: now,
                layout,
            });
        let dt = (now - marker.time).clamp(0.0, 1.0 / 30.0) as f32;
        marker.time = now;
        marker.position += (target - marker.position) * (1.0 - (-dt / 0.055).exp());
        if (target - marker.position).abs() * rect.size()[axis] < pixel * 0.5 {
            marker.position = target;
        } else {
            ui.ctx().request_repaint();
        }
        ui.data_mut(|data| data.insert_temp(marker_id, marker));
        line(left, marker.position, chrome::MUTED);
    } else {
        ui.data_mut(|data| data.remove::<FocusMarker>(marker_id));
    }
    if let Some(index) = current {
        line(left, at(index), chrome::FOREGROUND);
    }
    true
}

impl Month {
    fn label(&self, language: Language) -> String {
        match self.date {
            Some((year, month)) => {
                formatted::calendar_month(language, month_name(month, language), year)
            }
            None => Text::DateUnknown.in_language(language).into(),
        }
    }
}

pub(super) fn month_name(month: u16, language: Language) -> &'static str {
    const NAMES: [Text; 12] = [
        Text::January,
        Text::February,
        Text::March,
        Text::April,
        Text::May,
        Text::June,
        Text::July,
        Text::August,
        Text::September,
        Text::October,
        Text::November,
        Text::December,
    ];
    NAMES[usize::from(month) - 1].in_language(language)
}

// Date markers span the full track; the thumb retains ordinary viewport sizing.
// Both pointer paths stay linear, so month density never changes drag speed.
pub(super) fn show(
    ui: &mut egui::Ui,
    output: &mut egui::scroll_area::ScrollAreaOutput<Vec<Month>>,
    rect: egui::Rect,
    history: bool,
) {
    show_months(ui, output, rect, history, &output.inner, 1);
}

fn show_months<R>(
    ui: &mut egui::Ui,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    rect: egui::Rect,
    history: bool,
    months: &[Month],
    axis: usize,
) {
    let language = localization::language(ui.ctx());
    let cross = 1 - axis;
    let point = |across, along| {
        if axis == 1 {
            egui::pos2(across, along)
        } else {
            egui::pos2(along, across)
        }
    };
    let position_id = output.id.with("gallery-rail-position");
    if months.is_empty()
        || rect.size()[axis] < 12.0
        || (!history && output.content_size[axis] <= output.inner_rect.size()[axis])
    {
        ui.data_mut(|data| {
            data.remove::<Position>(position_id);
            data.remove::<Motion>(output.id.with("rail-motion"));
        });
        return;
    }
    let maximum = (output.content_size[axis] - output.inner_rect.size()[axis]).max(0.0);
    let layout = months
        .iter()
        .fold(output.id.with((axis, maximum.to_bits())), |id, month| {
            id.with((month.date, month.offset.to_bits()))
        });
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    let thumb_height = thumb_length(
        rect.size()[axis],
        output.inner_rect.size()[axis],
        output.content_size[axis],
    );
    let travel = rect.min[axis]..=rect.max[axis];
    let remembered = ui
        .data(|data| data.get_temp::<Position>(position_id))
        .filter(|position| {
            position.layout == layout && (position.offset - output.state.offset[axis]).abs() < 0.01
        });
    let fraction = remembered.map_or_else(
        || fraction_at(maximum, output.state.offset[axis]),
        |position| position.fraction,
    );
    let motion_id = output.id.with("rail-motion");
    if ui
        .data(|data| data.get_temp::<Motion>(motion_id))
        .is_some_and(|motion| {
            motion.layout != layout || (motion.offset - output.state.offset[axis]).abs() > 0.01
        })
    {
        ui.data_mut(|data| data.remove::<Motion>(motion_id));
    }
    let pointer_fraction = |point: egui::Pos2| {
        ((point[axis] - *travel.start()) / (travel.end() - travel.start()).max(1.0)).clamp(0.0, 1.0)
    };
    let line_x = rect.min[cross]..=rect.max[cross];
    let line = |left: f32, y: f32| {
        // A one-physical-pixel fill needs integer edges, not an integer center.
        let top = (((y - pixel * 0.5) / pixel).round() * pixel).clamp(
            (rect.min[axis] / pixel).ceil() * pixel,
            (rect.max[axis] / pixel).floor() * pixel - pixel,
        );
        egui::Rect::from_min_max(point(left, top), point(*line_x.end(), top + pixel))
    };
    // Keep the axis ID used by the native wheel adapter, including page-sized input.
    ui.interact(rect, output.id.with(axis), egui::Sense::hover());
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let start = rect.min[axis] + fraction * (rect.size()[axis] - thumb_height);
    let thumb = egui::Rect::from_min_max(
        point(rect.min[cross], start),
        point(rect.max[cross], start + thumb_height),
    );
    painter.rect_filled(thumb, 0.0, thumb_color());
    let mut target = None;
    let mut hover = None;
    let mut hint = None;
    let mut dragging = false;
    let mut last_label_bottom = f32::NEG_INFINITY;
    for (index, month) in months.iter().enumerate() {
        let start = fraction_at(maximum, month.offset);
        let date_y = |offset| rect.min[axis] + rect.size()[axis] * fraction_at(maximum, offset);
        let bottom = months
            .get(index + 1)
            .map_or(rect.max[axis], |month| date_y(month.offset));
        let band = egui::Rect::from_min_max(
            point(rect.min[cross], date_y(month.offset)),
            point(rect.max[cross], bottom),
        );
        let response = ui.interact(
            band,
            output.id.with(("month", month.date)),
            egui::Sense::click_and_drag(),
        );
        if history {
            let label = month.label(language);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), &label)
            });
        }
        if response.clicked() {
            let mut fraction = start;
            if ui.input(|input| input.pointer.primary_clicked())
                && let Some(pointer) = response.interact_pointer_pos()
            {
                fraction = pointer_fraction(pointer);
            }
            target = Some(fraction);
        }
        // The rail is direct manipulation: do not wait for egui's click/drag
        // distance threshold before following the owned primary pointer.
        if (response.is_pointer_button_down_on() || response.dragged() || response.drag_stopped())
            && ui.input(|input| input.pointer.primary_down() || input.pointer.primary_released())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            target = Some(pointer_fraction(pointer));
            dragging = true;
        }
        if history {
            let year = month.date.map(|date| date.0);
            // Newest months are above older ones. A year's chronological start is
            // the lower boundary of its oldest populated month, not its first row.
            let year_start = months
                .get(index + 1)
                .is_none_or(|next| next.date.map(|date| date.0) != year);
            let label = year_start.then(|| {
                painter.layout_no_wrap(
                    year.map_or_else(|| "?".into(), |year| year.to_string()),
                    egui::FontId::proportional(crate::chrome::TEXT_SM),
                    chrome::MUTED,
                )
            });
            if let Some(label) = label.filter(|label| {
                bottom - label.size()[axis] >= last_label_bottom.max(rect.min[axis])
            }) {
                let origin = point(
                    *line_x.end() - label.size()[cross],
                    bottom - label.size()[axis],
                );
                // Four digits can be slightly wider than the hit area at fractional DPI.
                ui.painter().galley(origin, label, chrome::MUTED);
                last_label_bottom = bottom + 2.0;
            } else {
                painter.rect_filled(
                    line(*line_x.end() - 10.0 * pixel, bottom),
                    0.0,
                    chrome::MUTED,
                );
            }
        }
        if response.hovered() || (hover.is_none() && response.has_focus()) {
            hover = Some(
                response
                    .hover_pos()
                    .map_or_else(|| pointer_fraction(band.center()), pointer_fraction),
            );
            if response.hovered() {
                hint = hover;
            }
        }
    }
    let thumb_response = ui.interact(
        thumb,
        output.id.with("thumb"),
        egui::Sense::click_and_drag(),
    );
    if thumb_response.hovered()
        && let Some(pointer) = thumb_response.hover_pos()
    {
        hover = Some(pointer_fraction(pointer));
        hint = hover;
    }
    let anchor_id = output.id.with("thumb-anchor");
    if thumb_response.enabled()
        && (thumb_response.is_pointer_button_down_on()
            || thumb_response.dragged()
            || thumb_response.drag_stopped())
    {
        if let Some(pointer) = thumb_response.interact_pointer_pos() {
            let anchor = ui.data_mut(|data| {
                *data.get_temp_mut_or_insert_with(anchor_id, || DragAnchor {
                    pointer: pointer[axis],
                    fraction,
                })
            });
            target = Some(
                (anchor.fraction
                    + (pointer[axis] - anchor.pointer)
                        / (rect.size()[axis] - thumb_height).max(1.0))
                .clamp(0.0, 1.0),
            );
            dragging = true;
        }
    } else {
        ui.data_mut(|data| data.remove::<DragAnchor>(anchor_id));
    }
    if let Some(target) = target.filter(|_| ui.is_enabled()) {
        let now = ui.input(|input| input.time);
        let mut motion = ui
            .data(|data| data.get_temp::<Motion>(motion_id))
            .unwrap_or_else(|| Motion {
                axis,
                layout,
                fraction,
                target,
                offset: output.state.offset[axis],
                maximum,
                time: now,
                pass: ui.ctx().cumulative_pass_nr(),
            });
        motion.target = target;
        motion.time = now;
        ui.data_mut(|data| data.insert_temp(motion_id, motion));
        ui.ctx().request_repaint();
    }
    let y = egui::lerp(travel.clone(), fraction);
    if let Some(hover) = hover.filter(|_| !dragging) {
        painter.rect_filled(
            line(*line_x.start(), egui::lerp(travel.clone(), hover)),
            0.0,
            chrome::MUTED,
        );
    }
    painter.rect_filled(line(*line_x.start(), y), 0.0, chrome::FOREGROUND);
    if history
        && ui.is_enabled()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.input(|input| input.raw.hovered_files.is_empty())
        && let Some(position) = if dragging { Some(fraction) } else { hint }
    {
        let index = months
            .partition_point(|month| month.offset <= offset_at(maximum, position))
            .saturating_sub(1);
        let anchor = point(*line_x.start() - 4.0, egui::lerp(travel, position));
        show_label(ui, output.id, anchor, months[index].label(language), axis);
    }
    crate::wheel_input::record_scroll_area(ui, output);
}

#[cfg(test)]
mod positions_tests;
#[cfg(test)]
mod tests;

fn offset_at(maximum: f32, fraction: f32) -> f32 {
    maximum * fraction.clamp(0.0, 1.0)
}

fn fraction_at(maximum: f32, offset: f32) -> f32 {
    if maximum <= 0.0 {
        0.0
    } else {
        (offset / maximum).clamp(0.0, 1.0)
    }
}

fn show_label(ui: &egui::Ui, id: egui::Id, anchor: egui::Pos2, label: String, axis: usize) {
    // Paint-only help cannot steal input from cards beneath it or delay a drag.
    // Month buttons already expose the same labels to accessibility clients.
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        id.with("month-label"),
    ));
    let frame = crate::hover_help::frame(ui.style());
    let color = ui.ctx().global_style().visuals.text_color();
    let galley = painter.layout_no_wrap(
        label,
        egui::FontId::proportional(crate::chrome::TEXT_MD),
        color,
    );
    let size = galley.size() + frame.total_margin().sum();
    let outer = egui::Rect::from_min_size(
        anchor
            - if axis == 1 {
                egui::vec2(size.x, size.y * 0.5)
            } else {
                egui::vec2(size.x * 0.5, size.y)
            },
        size,
    );
    let screen = ui.ctx().content_rect();
    let outer = egui::Rect::from_min_size(
        outer
            .min
            .clamp(screen.min, (screen.max - size).max(screen.min)),
        size,
    );
    // Pointer and eased scroll positions can both be fractional. Center the
    // label on the same physical edges as the tooltip background.
    use egui::emath::GuiRounding as _;
    let content = outer.round_to_pixels(ui.ctx().pixels_per_point()) - frame.total_margin();
    painter.add(frame.paint(content));
    let pos = content.center() - galley.size() * 0.5;
    painter.galley(pos, galley, color);
}
