use egui::{Response, Ui};

/// Clip at viewport edges, leaving the rounded row's antialiasing fringe intact.
/// The interaction rectangle also ends at the row itself; those edges are not
/// clipping boundaries and must not cut off the last physical pixel.
pub(super) fn background_clip(ui: &Ui, row: &Response) -> egui::Rect {
    let mut clip = ui.clip_rect();
    for axis in 0..2 {
        if row.interact_rect.min[axis] > row.rect.min[axis] {
            clip.min[axis] = clip.min[axis].max(row.interact_rect.min[axis]);
        }
        if row.interact_rect.max[axis] < row.rect.max[axis] {
            clip.max[axis] = clip.max[axis].min(row.interact_rect.max[axis]);
        }
    }
    clip
}

pub(super) fn highlighted<'a>(
    ui: &Ui,
    rows: &'a [Response],
    fallback: Option<egui::Id>,
) -> Option<&'a Response> {
    let drag = crate::menu::numeric_drag(ui.ctx());
    rows.iter()
        .find(|row| {
            if let Some(id) = drag {
                return row.id == id;
            }
            row.enabled()
                && row.contains_pointer()
                && ui
                    .ctx()
                    .pointer_hover_pos()
                    .is_some_and(|point| ui.ctx().layer_id_at(point) == Some(row.layer_id))
        })
        .or_else(|| rows.iter().find(|row| row.enabled() && row.has_focus()))
        .or_else(|| {
            rows.iter()
                .find(|row| row.enabled() && Some(row.id) == fallback)
        })
}

pub(crate) fn menu_checkbox(
    ui: &mut Ui,
    checked: &mut bool,
    label: impl Into<egui::WidgetText>,
) -> Response {
    choice_row(ui, Choice::Checkbox(checked), label.into(), true)
}

// Rows with their own explanation or full path must not stack two tooltips.
pub(crate) fn menu_checkbox_with_custom_help(
    ui: &mut Ui,
    checked: &mut bool,
    label: impl Into<egui::WidgetText>,
) -> Response {
    choice_row(ui, Choice::Checkbox(checked), label.into(), false)
}

pub(crate) fn menu_radio(
    ui: &mut Ui,
    selected: bool,
    label: impl Into<egui::WidgetText>,
) -> Response {
    choice_row(ui, Choice::Radio(selected), label.into(), true)
}

enum Choice<'a> {
    Checkbox(&'a mut bool),
    Radio(bool),
}

fn choice_row(
    ui: &mut Ui,
    choice: Choice<'_>,
    label: egui::WidgetText,
    label_help: bool,
) -> Response {
    let text = label.text().to_owned();
    let height = ui.spacing().interact_size.y;
    let padding = ui.spacing().button_padding.x;
    let galley = label.into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (ui.available_width() - height - 2.0 * padding).max(0.0),
        egui::TextStyle::Button,
    );
    let (rect, mut response) = ui.allocate_at_least(
        egui::vec2(height + galley.size().x + 2.0 * padding, height),
        egui::Sense::click(),
    );
    let (role, selected) = match choice {
        Choice::Checkbox(checked) => {
            if response.clicked() {
                *checked = !*checked;
                response.mark_changed();
            }
            (egui::WidgetType::Checkbox, *checked)
        }
        Choice::Radio(selected) => (egui::WidgetType::RadioButton, selected),
    };
    response.widget_info(|| egui::WidgetInfo::selected(role, response.enabled(), selected, &text));
    if ui.is_rect_visible(rect) {
        if label_help && galley.elided {
            use crate::hover_help::HoverHelp;
            response.clone().help_text(text);
        }
        let visuals = ui.style().interact(&response);
        let center = egui::pos2(rect.left() + height * 0.5, rect.center().y);
        if role == egui::WidgetType::RadioButton {
            // Preserve egui's circle and selection dot in the shared square slot.
            ui.painter().circle(
                center,
                ui.spacing().icon_width * 0.5 + visuals.expansion,
                visuals.bg_fill,
                visuals.bg_stroke,
            );
            if selected {
                ui.painter().circle_filled(
                    center,
                    ui.spacing().icon_width_inner / 3.0,
                    visuals.fg_stroke.color,
                );
            }
        } else {
            checkbox_mark(ui, &response, center, selected);
        }
        ui.painter().galley(
            egui::pos2(
                rect.left() + height + padding,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            visuals.fg_stroke.color,
        );
    }
    choice_response(ui, response)
}

fn choice_response(ui: &Ui, response: Response) -> Response {
    let pass = ui.ctx().cumulative_pass_nr();
    if response.clicked() {
        // Keep choice menus open for successive comparisons in this pass.
        let root = egui::containers::menu::find_menu_root(ui).id;
        ui.data_mut(|data| data.insert_temp(root.with("menu-choice-click"), pass));
    }
    ui.data_mut(|data| data.insert_temp(response.id.with("menu-choice"), pass));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn checkbox_mark(ui: &Ui, response: &Response, center: egui::Pos2, checked: bool) {
    let visuals = ui.style().interact(response);
    let checkbox = egui::Rect::from_center_size(center, egui::Vec2::splat(ui.spacing().icon_width));
    ui.painter().rect(
        checkbox,
        visuals.corner_radius,
        super::BORDER,
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    if checked {
        crate::fluent::paint(
            ui,
            egui::Rect::from_center_size(center, egui::Vec2::splat(12.0)),
            crate::fluent::Kind::Checkmark,
            visuals.fg_stroke.color,
        );
    }
}

/// Resolve pointer, keyboard and open-submenu feedback to one row per popup.
/// Row widgets still own text, checkmarks and accessibility state.
pub(crate) struct MenuRows(egui::layers::ShapeIdx);

impl MenuRows {
    pub fn new(ui: &Ui) -> Self {
        Self(ui.painter().add(egui::Shape::Noop))
    }

    pub fn finish(self, ui: &Ui, ids: &[egui::Id]) {
        let rows: Vec<_> = ids
            .iter()
            .filter_map(|id| ui.ctx().read_response(*id))
            .collect();
        let open = egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item);
        let fallback = rows
            .iter()
            .find(|row| Some(egui::containers::menu::SubMenu::id_from_widget_id(row.id)) == open)
            .map(|row| row.id);
        let selected = highlighted(ui, &rows, fallback);
        ui.ctx().graphics_mut(|graphics| {
            let list = graphics.entry(ui.layer_id());
            let end = list.next_idx().0;
            for index in self.0.0 + 1..end {
                list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                    clear_row_backgrounds(&mut clipped.shape, &rows);
                    disabled_foreground(&mut clipped.shape, &rows);
                    if let Some(row) = selected {
                        shortcut_foreground(&mut clipped.shape, row);
                    }
                });
            }
        });
        ui.ctx().graphics_mut(|graphics| {
            graphics.entry(ui.layer_id()).mutate_shape(self.0, |shape| {
                shape.clip_rect = shape.clip_rect.intersect(ui.clip_rect());
            });
        });
        let pass = ui.ctx().cumulative_pass_nr();
        if let Some(row) = selected
            && !ui.data(|data| data.get_temp::<u64>(row.id.with("menu-choice")) == Some(pass))
        {
            ui.painter()
                .with_clip_rect(ui.clip_rect())
                .set(self.0, egui::Shape::rect_filled(row.rect, 3, super::HOVER));
            ui.ctx().graphics_mut(|graphics| {
                graphics.entry(ui.layer_id()).mutate_shape(self.0, |shape| {
                    shape.clip_rect = shape.clip_rect.intersect(background_clip(ui, row))
                })
            });
        }
    }
}

fn shortcut_foreground(shape: &mut egui::Shape, row: &Response) {
    match shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                shortcut_foreground(shape, row);
            }
        }
        egui::Shape::Text(text)
            if row.enabled()
                && row.rect.contains(text.visual_bounding_rect().center())
                && text
                    .galley
                    .job
                    .sections
                    .iter()
                    .all(|section| section.format.color == super::DISABLED) =>
        {
            text.override_text_color = Some(super::FAINT);
        }
        _ => {}
    }
}

fn disabled_foreground(shape: &mut egui::Shape, rows: &[Response]) {
    if let egui::Shape::Vec(shapes) = shape {
        for shape in shapes {
            disabled_foreground(shape, rows);
        }
        return;
    }
    if !rows
        .iter()
        .any(|row| !row.enabled() && row.rect.contains(shape.visual_bounding_rect().center()))
    {
        return;
    }
    // egui disables input/opacity without changing the response's click sense.
    // Use an opaque foreground for disabled rows, preserving their backgrounds.
    match shape {
        egui::Shape::Text(text) => {
            text.fallback_color = super::DISABLED;
            text.override_text_color = Some(super::DISABLED);
        }
        egui::Shape::Mesh(mesh) => {
            for vertex in &mut std::sync::Arc::make_mut(mesh).vertices {
                vertex.color = super::DISABLED.gamma_multiply(vertex.color.a() as f32 / 255.0);
            }
        }
        egui::Shape::Path(path) => {
            path.stroke.color = egui::epaint::ColorMode::Solid(super::DISABLED);
        }
        egui::Shape::LineSegment { stroke, .. } => stroke.color = super::DISABLED,
        egui::Shape::Circle(circle) if circle.fill != super::BORDER => {
            circle.fill = super::DISABLED;
        }
        _ => {}
    }
}

fn clear_row_backgrounds(shape: &mut egui::Shape, rows: &[Response]) {
    match shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                clear_row_backgrounds(shape, rows);
            }
        }
        egui::Shape::Rect(rect)
            if rect.fill == super::HOVER
                && rows.iter().any(|row| {
                    row.rect.min.distance(rect.rect.min) < 1.0
                        && row.rect.max.distance(rect.rect.max) < 1.0
                }) =>
        {
            *shape = egui::Shape::Noop
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radio_choices_keep_circles_semantics_and_shared_hover_colors_without_row_backgrounds() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.global_style_mut(crate::chrome::style);
            context.set_pixels_per_point(density);
            let draw = |events, enabled| {
                let mut bounds = egui::Rect::NOTHING;
                let output = context.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        crate::chrome::menu(ui);
                        ui.add_enabled_ui(enabled, |ui| {
                            let rows = MenuRows::new(ui);
                            let selected = menu_radio(ui, true, "Selected radio");
                            assert!(!selected.changed(), "selected radio cannot toggle off");
                            let other = menu_radio(ui, false, "Other radio");
                            let checkbox = menu_checkbox(ui, &mut true, "Checkbox");
                            bounds = selected.rect;
                            rows.finish(ui, &[selected.id, other.id, checkbox.id]);
                        });
                    },
                );
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                for label in ["Selected radio", "Other radio"] {
                    let node = tree
                        .nodes
                        .iter()
                        .find(|(_, node)| node.label() == Some(label))
                        .expect("radio");
                    assert_eq!(node.1.role(), egui::accesskit::Role::RadioButton);
                }
                let checkbox = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some("Checkbox"))
                    .expect("checkbox");
                assert_eq!(checkbox.1.role(), egui::accesskit::Role::CheckBox);
                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(rect) if rect.rect == bounds && rect.fill == crate::chrome::HOVER
                )), "radio rows have no highlight background");
                let circles: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Circle(circle) if bounds.contains(circle.center) => {
                            Some(circle)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(circles.len(), 2, "outer circle and selected dot");
                let dot = circles
                    .iter()
                    .min_by(|a, b| a.radius.total_cmp(&b.radius))
                    .expect("dot");
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == "Selected radio" => {
                            Some(text)
                        }
                        _ => None,
                    })
                    .expect("label");
                let checkbox_label = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(label) if label.galley.text() == "Checkbox" => {
                            Some(label)
                        }
                        _ => None,
                    })
                    .expect("checkbox label");
                let square = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.fill == crate::chrome::BORDER
                                && r.rect
                                    .y_range()
                                    .contains(checkbox_label.visual_bounding_rect().center().y) =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .expect("checkbox square");
                let ring = circles
                    .iter()
                    .max_by(|a, b| a.radius.total_cmp(&b.radius))
                    .expect("ring");
                assert_eq!(dot.center, ring.center);
                assert_eq!(dot.center.x, square.center().x);
                assert_eq!(dot.center.y, bounds.center().y);
                assert_eq!(2.0 * ring.radius, square.width());
                assert_eq!(text.pos.x, checkbox_label.pos.x);
                assert!(
                    (bounds.right() - text.pos.x - text.galley.size().x - 7.0).abs()
                        <= 1.0 / density
                );
                assert_eq!(
                    dot.fill,
                    text.override_text_color.unwrap_or(text.fallback_color)
                );
                (bounds, dot.fill)
            };
            draw(vec![], true);
            let (bounds, color) = draw(vec![], true);
            assert_eq!(color, crate::chrome::MUTED);
            draw(vec![egui::Event::PointerMoved(bounds.center())], true);
            assert_eq!(draw(vec![], true).1, crate::chrome::FOREGROUND);
            for pressed in [true, false] {
                draw(
                    vec![egui::Event::PointerButton {
                        pos: bounds.center(),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    true,
                );
            }
            assert_eq!(
                draw(vec![egui::Event::PointerGone], false).1,
                crate::chrome::DISABLED
            );
        }
    }

    #[test]
    fn pointer_highlight_replaces_keyboard_background_and_preserves_checkmarks() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.global_style_mut(crate::chrome::style);
            context.set_pixels_per_point(density);
            let draw = |events| {
                let mut bounds = Vec::new();
                let output = context.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        crate::chrome::menu(ui);
                        let rows = MenuRows::new(ui);
                        let first = ui.button("Keyboard");
                        first.request_focus();
                        let mut checked = true;
                        let second = menu_checkbox(ui, &mut checked, "Checked");
                        assert!(checked);
                        let third = ui.add_enabled(false, egui::Button::new("Disabled"));
                        bounds.extend([first.rect, second.rect, third.rect]);
                        rows.finish(ui, &[first.id, second.id, third.id]);
                    },
                );
                let backgrounds: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect)
                            if rect.fill == crate::chrome::HOVER && bounds.contains(&rect.rect) =>
                        {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(
                    backgrounds.len() <= 1,
                    "at most one row background at {density}"
                );
                let mark = output
                    .shapes
                    .iter()
                    .find_map(|s| {
                        crate::fluent::painted(&context, &s.shape, crate::fluent::Kind::Checkmark)
                    })
                    .expect("Fluent checkmark");
                let square = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.fill == crate::chrome::BORDER
                                && r.rect.contains(mark.calc_bounds().center()) =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .expect("checkbox");
                assert!(square.contains_rect(mark.calc_bounds()));
                (bounds, backgrounds.first().copied())
            };
            draw(vec![]);
            let (bounds, highlighted) = draw(vec![]);
            assert_eq!(highlighted, Some(bounds[0]));
            draw(vec![egui::Event::PointerMoved(bounds[1].center())]);
            assert_eq!(
                draw(vec![egui::Event::PointerMoved(bounds[1].center())]).1,
                None
            );
            assert_eq!(draw(vec![egui::Event::PointerGone]).1, Some(bounds[0]));
        }
    }
}
