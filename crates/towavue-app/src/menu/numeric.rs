use super::*;
use crate::hover_help::HoverHelp;
use crate::palette::numeric_value::Field;

pub(super) fn submenu(
    ui: &mut egui::Ui,
    title: Text,
    enabled: bool,
    requested: Option<egui::Id>,
    ancestor: Option<egui::Rect>,
    contents: impl FnOnce(&mut egui::Ui, f32) -> (Option<CommandId>, bool),
) -> (egui::Response, Option<CommandId>) {
    let root = egui::containers::menu::find_menu_root(ui);
    let parent = ui.ctx().read_response(root.id).expect("parent menu").rect;
    let screen = ui.ctx().content_rect();
    let right = screen.right() - parent.right();
    let left = parent.left() - screen.left();
    let side = if ancestor.is_some_and(|root| root.right() <= parent.left()) {
        right
    } else {
        right.max(left)
    };
    let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
    let width = (side - margin - 2.0 - 1.0 / ui.ctx().pixels_per_point()).max(1.0);
    let egui::InnerResponse {
        response,
        inner: contents,
    } = ui
        .add_enabled_ui(enabled, |ui| {
            let category = ui.next_auto_id();
            if requested == Some(category) || crate::logo_menu::drag::submenu(ui, category) {
                let id = egui::containers::menu::SubMenu::id_from_widget_id(category);
                egui::containers::menu::MenuState::mark_shown(ui.ctx(), id);
                egui::containers::menu::MenuState::from_ui(ui, |state, _| {
                    state.open_item = Some(id)
                });
            }
            crate::chrome::menu_button(ui, text(ui.ctx(), title), |ui| contents(ui, width))
        })
        .inner;
    let (command, back) = contents.unwrap_or_default();
    if back {
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = None);
        response.request_focus();
    }
    (response, command)
}

pub(crate) struct SeekSettings {
    pub step: u16,
    pub multiplier: u16,
    pub change: Option<(Field, i32)>,
}

impl Default for SeekSettings {
    fn default() -> Self {
        use towavue_runtime_windows::ViewPreference;
        Self {
            step: ViewPreference::SeekStep.default_value(),
            multiplier: ViewPreference::SeekMultiplier.default_value(),
            change: None,
        }
    }
}

pub(super) fn row_width(ui: &egui::Ui, title: Text, sample: &str) -> f32 {
    sizing::text_width(ui, text(ui.ctx(), title))
        + sizing::text_width(ui, sample)
        + 2.0 * ui.spacing().button_padding.x
        + 2.0 * ui.spacing().item_spacing.x
        + 12.0
}

// Ancestor menus handle hover before the numeric row runs. Identify its
// drag from the previous press, including the pass that ends the drag.
pub(crate) fn numeric_drag(ctx: &egui::Context) -> Option<egui::Id> {
    let id = ctx.dragged_id().or_else(|| ctx.drag_stopped_id())?;
    ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::new("menu-number-press")))
        .filter(|pressed| *pressed == id)
}

/// Keep the entire row as one hit target in both drag and text modes.
pub(super) fn row(
    ui: &mut egui::Ui,
    title: Text,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
    unit: &str,
) -> egui::Response {
    let name = text(ui.ctx(), title);
    let label = egui::RichText::new(name)
        .text_style(egui::TextStyle::Button)
        .atom_grow(true)
        .atom_shrink(true)
        .atom_align(egui::Align2::LEFT_CENTER);
    let response = ui
        .scope(|ui| {
            ui.style_mut().drag_value_text_style = egui::TextStyle::Button;
            ui.spacing_mut().interact_size.x = ui.available_width();
            if let Some(response) = crate::chrome::edit_number(ui, value, &range, decimals, unit) {
                return response;
            }
            // Five logical points per displayed increment. Keep keyboard and
            // accessibility increments at the full unit when no button is down.
            let step = if decimals == 0 { 1.0 } else { 0.1 };
            let dragging = ui.input(|input| input.pointer.primary_down());
            ui.add(
                egui::DragValue::new(value)
                    .range(range)
                    .speed(if dragging { step / 5.0 } else { step })
                    .fixed_decimals(decimals)
                    .suffix(format!(" {unit}"))
                    .prefix(label),
            )
        })
        .inner;
    if response.is_pointer_button_down_on() {
        ui.data_mut(|data| data.insert_temp(egui::Id::new("menu-number-press"), response.id));
    }
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(name));
    response
}

pub(super) fn seek(
    ui: &mut egui::Ui,
    command: CommandId,
    requested: Option<egui::Id>,
    ancestor: Option<egui::Rect>,
    settings: &mut SeekSettings,
) -> egui::Response {
    let (field, title, value) = match command {
        SeekStep => (Field::SeekStep, Text::CommandSeekStep, &mut settings.step),
        SeekMultiplier => (
            Field::SeekMultiplier,
            Text::CommandSeekMultiplier,
            &mut settings.multiplier,
        ),
        _ => unreachable!("seek setting"),
    };
    submenu(ui, title, true, requested, ancestor, |ui, width| {
        let key = ui.id().with("seek-editor");
        let editing = ui
            .data(|data| data.get_temp::<egui::Id>(key))
            .is_some_and(|id| ui.memory(|memory| memory.has_focus(id)));
        let keyboard = (!editing).then(|| MenuKeyboard::begin(ui));
        let back = keyboard.as_ref().is_some_and(|keyboard| keyboard.left);
        let sample = format!("{} {}", field.bounds().end(), field.unit());
        ui.set_width(width.min(row_width(ui, title, &sample)));
        let mut number = f64::from(*value);
        let bounds = field.bounds();
        let response = row(
            ui,
            title,
            &mut number,
            f64::from(*bounds.start())..=f64::from(*bounds.end()),
            0,
            field.unit(),
        )
        .help_text(text(ui.ctx(), field.hint()));
        ui.data_mut(|data| data.insert_temp(key, response.id));
        let number = number.round() as i32;
        if response.changed() && field.bounds().contains(&number) {
            *value = number as u16;
            settings.change = Some((field, number));
        }
        if let Some(keyboard) = keyboard {
            keyboard.finish(ui, vec![(response.id, response.enabled())]);
        }
        (None, back)
    })
    .0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_row_places_label_and_value_on_opposite_edges_of_one_control() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            context.global_style_mut(crate::chrome::style);
            let title = Text::SubtitleFontSize;
            let name = text(&context, title);
            let mut value = 123.0;
            let mut rect = egui::Rect::NOTHING;
            let mut render = || {
                context.run_ui(egui::RawInput::default(), |ui| {
                    crate::chrome::menu(ui);
                    ui.set_width(300.0);
                    rect = row(ui, title, &mut value, 50.0..=300.0, 0, "%").rect;
                })
            };
            render();
            let output = render();
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text(), t.pos, t.galley.size(), t.fallback_color))
                    }
                    _ => None,
                })
                .collect();
            let label = texts.iter().find(|t| t.0 == name).expect("name");
            let number = texts.iter().find(|t| t.0 == "123").expect("number");
            assert!(
                label.1.x - rect.left() <= 8.0 && number.1.x > rect.right() - 70.0,
                "{density}: {rect:?} {texts:?}"
            );
            assert!((label.1.y - number.1.y).abs() <= 1.0);
            assert_eq!(label.3, number.3);
        }
    }

    #[test]
    fn seek_submenus_drag_the_live_setting_without_dispatching_a_palette_command() {
        for (label, field, initial, expected, moves) in [
            ("Seek interval", Field::SeekStep, 5, 23, &[90.][..]),
            ("Seek interval", Field::SeekStep, 5, 23, &[20., 90.][..]),
            (
                "Seek interval",
                Field::SeekStep,
                5,
                23,
                &[10., 40., 90.][..],
            ),
            (
                "Long seek multiplier",
                Field::SeekMultiplier,
                2,
                20,
                &[10., 40., 90.][..],
            ),
        ] {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.global_style_mut(crate::chrome::style);
            let shortcuts = crate::shortcuts::defaults();
            let mut data = MenuData::default();
            let mut frame = |events| {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(960.0, 680.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.menu_button("Menu", |ui| {
                            assert!(
                                show_items(
                                    ui,
                                    Text::MenuView,
                                    CommandContext::default(),
                                    &shortcuts,
                                    &mut data,
                                    None
                                )
                                .0
                                .is_none()
                            );
                        });
                    },
                );
                output.platform_output.accesskit_update.expect("menu tree")
            };
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            // Open with the pointer. Keyboard/accessibility activation focuses
            // the single DragValue and starts text editing instead of dragging.
            let menu = egui::pos2(20.0, 12.0);
            for _ in 0..3 {
                frame(vec![egui::Event::PointerMoved(menu)]);
            }
            frame(vec![button(menu, true)]);
            frame(vec![button(menu, false)]);
            for _ in 0..4 {
                frame(vec![]);
            }
            let parents = frame(vec![]);
            let bounds = |label: &str| {
                parents
                    .nodes
                    .iter()
                    .find(|(_, node)| {
                        node.label()
                            .is_some_and(|v| v.trim_end_matches('⏵').trim() == label)
                    })
                    .unwrap_or_else(|| panic!("missing {label}"))
                    .1
                    .bounds()
                    .expect("parent row")
            };
            let row = bounds(label);
            let hover = egui::pos2(
                ((row.x0 + row.x1) * 0.5) as f32,
                ((row.y0 + row.y1) * 0.5) as f32,
            );
            frame(vec![egui::Event::PointerMoved(hover)]);
            for _ in 0..4 {
                frame(vec![]);
            }
            let tree = frame(vec![]);
            let control = tree
                .nodes
                .iter()
                .find(|(_, node)| node.numeric_value() == Some(f64::from(initial)))
                .expect("numeric seek control")
                .1
                .bounds()
                .expect("editor bounds");
            let start = egui::pos2(
                control.x0 as f32 + 10.0,
                ((control.y0 + control.y1) * 0.5) as f32,
            );
            frame(vec![egui::Event::PointerMoved(start)]);
            frame(vec![button(start, true)]);
            for &x in moves {
                frame(vec![egui::Event::PointerMoved(start + egui::vec2(x, 0.0))]);
            }
            let end = start + egui::vec2(90.0, 0.0);
            frame(vec![button(end, false)]);
            if label == "Seek interval" && moves.len() == 2 {
                let sibling = bounds("Long seek multiplier");
                let across = egui::pos2(
                    ((sibling.x0 + sibling.x1) * 0.5) as f32,
                    ((sibling.y0 + sibling.y1) * 0.5) as f32,
                );
                frame(vec![button(end, true)]);
                frame(vec![egui::Event::PointerMoved(across)]);
                for _ in 0..5 {
                    let tree = frame(vec![]);
                    assert!(
                        tree.nodes.iter().any(|(_, node)| {
                            node.numeric_value().is_some() && node.label() == Some(label)
                        }),
                        "drag must keep the original editor open over its sibling"
                    );
                }
                frame(vec![button(across, false)]);
                for _ in 0..5 {
                    frame(vec![]);
                }
                assert!(
                    frame(vec![]).nodes.iter().any(|(_, node)| {
                        node.numeric_value().is_some()
                            && node.label() == Some("Long seek multiplier")
                    }),
                    "hover resumes after release"
                );
                continue;
            }
            assert_eq!(
                data.seek.change,
                Some((field, expected)),
                "{label}, editor {control:?}, focus {:?}, popups {}",
                context.memory(|m| m.focused()),
                egui::Popup::is_any_open(&context)
            );
            assert!(egui::Popup::is_any_open(&context));
        }
    }
}
