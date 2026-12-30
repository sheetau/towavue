//! Scoped text and numeric inputs with shared geometry and accessibility.
use super::{INPUT_HEIGHT, INPUT_RADIUS, SURFACE};
use egui::{Stroke, Ui};

pub fn input_style(ui: &mut Ui) {
    let style = ui.style_mut();
    for visuals in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        visuals.corner_radius = egui::CornerRadius::same(INPUT_RADIUS);
    }
    style.spacing.interact_size.y = INPUT_HEIGHT;
}

// egui uses the selection stroke for both selected glyphs and the focused frame.
// Keep the shared foreground on glyphs and only retint the editor's own outline.
fn input_frame(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    let layer = ui.layer_id();
    let start = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let response = show(ui);
    if response.has_focus() {
        let stroke = ui.visuals().selection.stroke;
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            for index in start.0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(index), |s| {
                    if let egui::Shape::Rect(rect) = &mut s.shape
                        && rect.stroke == stroke
                        && rect.rect.contains(response.rect.center())
                    {
                        rect.stroke.color = super::MUTED;
                    }
                });
            }
        });
    }
    response
}

pub fn text_edit(ui: &mut Ui, editor: egui::TextEdit<'_>, multiline: bool) -> egui::Response {
    ui.scope(|ui| {
        input_style(ui);
        input_frame(ui, |ui| {
            if multiline {
                ui.add(editor)
            } else {
                ui.add_sized(
                    [
                        ui.spacing().text_edit_width.min(ui.available_width()),
                        INPUT_HEIGHT,
                    ],
                    editor
                        .margin(egui::Margin::symmetric(super::ITEM_PADDING, 2))
                        .vertical_align(egui::Align::Center),
                )
            }
        })
    })
    .inner
}

/// Fixed geometry for editable numeric controls, including their drag state.
pub fn number_input(
    ui: &mut Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    width: f32,
    suffix: &str,
    label: &str,
) -> egui::Response {
    numeric_editor(ui, value, range, width, suffix, label, 1)
}

pub fn integer_input(
    ui: &mut Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    width: f32,
    suffix: &str,
    label: &str,
) -> egui::Response {
    numeric_editor(ui, value, range, width, suffix, label, 0)
}

fn numeric_editor(
    ui: &mut Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    width: f32,
    suffix: &str,
    label: &str,
    decimals: usize,
) -> egui::Response {
    let response = ui
        .scope(|ui| {
            input_style(ui);
            ui.spacing_mut().interact_size = egui::vec2(width, INPUT_HEIGHT);
            ui.style_mut().drag_value_text_style = egui::TextStyle::Body;
            ui.spacing_mut().button_padding = egui::vec2(f32::from(super::ITEM_PADDING), 2.0);
            ui.visuals_mut().widgets.inactive.weak_bg_fill = ui.visuals().extreme_bg_color;
            ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
            ui.visuals_mut().widgets.hovered.weak_bg_fill = SURFACE;
            ui.visuals_mut().widgets.hovered.bg_fill = SURFACE;
            let layout = egui::Layout::left_to_right(egui::Align::Center)
                .with_main_align(egui::Align::Min)
                .with_cross_justify(true)
                .with_main_justify(true);
            ui.allocate_ui_with_layout(egui::vec2(width, INPUT_HEIGHT), layout, |ui| {
                let id = ui.next_auto_id();
                ui.input_mut(|input| {
                    input.consume_accesskit_action_requests(id, |request| {
                        matches!(request.data,
                            Some(egui::accesskit::ActionData::NumericValue(value))
                                if !value.is_finite())
                    });
                });
                if let Some(response) = edit_number(ui, value, &range, decimals, "") {
                    return response;
                }
                ui.add(
                    egui::DragValue::from_get_set(|next| {
                        if let Some(next) = next.filter(|v| v.is_finite()) {
                            *value = next;
                        }
                        *value
                    })
                    .range(range)
                    .speed(if decimals == 0 { 1.0 } else { 0.1 })
                    .fixed_decimals(decimals)
                    .suffix((egui::Atom::grow(), suffix)),
                )
            })
            .inner
        })
        .inner;
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(label));
    response
}

/// DragValue disables clipping in keyboard mode. Keep its button and drag handling,
/// but use a scrolling editor with the same ID and spin-button actions on focus.
pub(crate) fn edit_number(
    ui: &mut Ui,
    value: &mut f64,
    range: &std::ops::RangeInclusive<f64>,
    decimals: usize,
    unit: &str,
) -> Option<egui::Response> {
    use egui::accesskit::{Action, ActionData};
    let id = ui.next_auto_id();
    if !ui.is_enabled() || !ui.memory(|mem| mem.has_focus(id)) {
        ui.data_mut(|data| data.remove::<String>(id.with("numeric-text")));
        return None;
    }
    let step = if decimals == 0 { 1.0 } else { 0.1 };
    let before = *value;
    let (min, max) = (*range.start(), *range.end());
    let delta = ui.input_mut(|input| {
        input.consume_accesskit_action_requests(id, |request| {
            if let Some(ActionData::NumericValue(number)) = request.data
                && request.action == Action::SetValue
            {
                if number.is_finite() {
                    *value = number.clamp(min, max);
                }
                return true;
            }
            false
        });
        let up = input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
            + input.num_accesskit_action_requests(id, Action::Increment);
        let down = input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
            + input.num_accesskit_action_requests(id, Action::Decrement);
        up as f64 - down as f64
    });
    if delta != 0.0 {
        *value = egui::emath::round_to_decimals(*value + step * delta, decimals).clamp(min, max);
    }

    let key = id.with("numeric-text");
    let previous = ui.data_mut(|data| data.remove_temp::<String>(key));
    let entered = previous.is_none() || ui.memory(|mem| !mem.had_focus_last_frame(id));
    let mut text = previous
        .filter(|_| !entered && *value == before)
        .unwrap_or_else(|| {
            ui.style()
                .number_formatter
                .format(*value, decimals..=decimals)
        });
    if entered {
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::default(),
                egui::text::CCursor::new(text.chars().count()),
            )));
        state.store(ui.ctx(), id);
    }
    let size = ui.spacing().interact_size;
    let mut response = input_frame(ui, |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(id)
                .margin(egui::Margin::symmetric(super::ITEM_PADDING, 2))
                .min_size(size)
                .desired_width(size.x)
                .vertical_align(egui::Align::Center)
                .font(ui.style().drag_value_text_style.clone()),
        )
    });
    if response.changed() {
        let raw = text.trim().strip_suffix(unit).unwrap_or(text.trim()).trim();
        if let Ok(number) = raw.replace('−', "-").parse::<f64>()
            && number.is_finite()
        {
            *value = number.clamp(min, max);
        }
    }
    if ui.memory(|mem| mem.has_focus(id)) {
        ui.data_mut(|data| data.insert_temp(key, text));
    }
    // An incomplete edit (e.g. just a minus sign) is not a setting change.
    response
        .flags
        .set(egui::response::Flags::CHANGED, *value != before);
    response.widget_info(|| egui::WidgetInfo::drag_value(true, *value));
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_min_numeric_value(min);
        node.set_max_numeric_value(max);
        node.set_numeric_value_step(step);
        node.add_action(Action::SetValue);
        if *value < max {
            node.add_action(Action::Increment);
        }
        if *value > min {
            node.add_action(Action::Decrement);
        }
    });
    Some(response)
}
