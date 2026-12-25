use super::*;

pub(super) fn category(ui: &mut egui::Ui, label: &str) {
    heading(ui, &label.to_uppercase());
}

pub(super) fn heading(ui: &mut egui::Ui, label: &str) {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), HEADING_HEIGHT),
        egui::Sense::hover(),
    );
    let galley = egui::WidgetText::from(
        egui::RichText::new(label)
            .size(crate::chrome::TEXT_SM)
            .color(crate::chrome::FAINT),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - 2.0 * f32::from(crate::chrome::ITEM_PADDING)).max(0.0),
        egui::TextStyle::Small,
    );
    let pos = rect.left_center()
        + egui::vec2(
            f32::from(crate::chrome::ITEM_PADDING),
            -galley.size().y * 0.5,
        );
    if galley.elided {
        response.help_text(label);
    }
    ui.painter().galley(pos, galley, crate::chrome::FAINT);
}

pub(super) const KEY_GAP: f32 = 5.0;

/// Key names have caps; chord separators remain ordinary text. The width is
/// measured once and reserved in the row so long names cannot overlap actions.
pub(crate) struct Keycaps(Vec<KeyPart>, f32);

struct KeyPart {
    label: std::sync::Arc<egui::Galley>,
    size: egui::Vec2,
    cap: bool,
    enter: bool,
}

// A slash or plus can itself be a key. Split alternatives first, then chord
// boundaries; a trailing plus is the literal Plus key, not a separator.
fn key_parts(label: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    for (alternative, sequence) in label.split(" / ").enumerate() {
        if alternative > 0 {
            parts.push(("/", false));
        }
        for (index, stroke) in sequence.split_whitespace().enumerate() {
            if index > 0 {
                parts.push((" ", false));
            }
            if stroke.matches('+').count() == 1 && stroke.ends_with("+Enter") {
                parts.push((stroke, true));
                continue;
            }
            let mut remainder = stroke;
            while let Some((modifier, rest)) = remainder.split_once('+') {
                if modifier.is_empty() {
                    break;
                }
                parts.push((modifier, true));
                parts.push(("+", false));
                remainder = rest;
            }
            if !remainder.is_empty() {
                parts.push((remainder, true));
            }
        }
    }
    parts
}

// Presentation only. Keep canonical shortcut names for preferences, search,
// assistive technology and the full hover description.
fn compact_key(name: &str) -> &str {
    match name {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "PageUp" => "PgUp",
        "PageDown" => "PgDn",
        "Escape" => "Esc",
        "Insert" => "Ins",
        "Delete" => "Del",
        "Backspace" => "Bksp",
        "Plus" => "+",
        "Pipe" => "|",
        _ => name,
    }
}

impl Keycaps {
    pub fn new(ui: &egui::Ui, label: &str, selected: bool) -> Self {
        let color = if selected {
            crate::chrome::FOREGROUND
        } else {
            crate::chrome::MUTED
        };
        let height = ui.fonts_mut(|fonts| {
            fonts.row_height(&egui::FontId::proportional(crate::chrome::TEXT_MD))
        }) + 2.0;
        let parts: Vec<_> = key_parts(label)
            .into_iter()
            .map(|(text, cap)| {
                let enter = text == "Enter" || text.ends_with("+Enter");
                let text = if enter {
                    text.trim_end_matches("Enter").trim_end_matches('+')
                } else {
                    text
                };
                let label = ui.painter().layout_no_wrap(
                    compact_key(text).into(),
                    egui::FontId::proportional(crate::chrome::TEXT_SM),
                    color,
                );
                let extra = if enter {
                    if text.is_empty() { 12. } else { 14. }
                } else {
                    0.
                };
                let size = egui::vec2(label.size().x + extra + if cap { 8.0 } else { 6.0 }, height);
                KeyPart {
                    label,
                    size,
                    cap,
                    enter,
                }
            })
            .collect();
        let width = parts.iter().map(|part| part.size.x).sum();
        Self(parts, width)
    }

    // Leave room for the title ellipsis, then let either side use all the
    // remaining space. Never paint a partial key or a dangling separator.
    pub(crate) fn fit_row(&mut self, ui: &egui::Ui, body_width: f32, selected: bool) -> bool {
        let available = (body_width
            - f32::from(crate::chrome::ITEM_PADDING)
            - crate::chrome::TEXT_MD * 2.0
            - KEY_GAP)
            .max(0.0);
        if self.1 <= available {
            return false;
        }
        let color = if selected {
            crate::chrome::FOREGROUND
        } else {
            crate::chrome::MUTED
        };
        let label = ui.painter().layout_no_wrap(
            "…".into(),
            egui::FontId::proportional(crate::chrome::TEXT_SM),
            color,
        );
        let size = label.size() + egui::vec2(4.0, 0.0);
        while self.1 + size.x > available || self.0.last().is_some_and(|part| !part.cap) {
            let Some(part) = self.0.pop() else {
                self.1 = 0.0;
                return true;
            };
            self.1 -= part.size.x;
        }
        self.0.push(KeyPart {
            label,
            size,
            cap: false,
            enter: false,
        });
        self.1 = self.0.iter().map(|part| part.size.x).sum();
        true
    }

    pub fn width(&self) -> f32 {
        self.1
    }

    pub fn paint(&self, ui: &egui::Ui, rect: egui::Rect, selected: bool) {
        // A fitted run ends exactly at the last rounded cap. Leave its
        // antialiasing fringe inside the parent clip, even at fractional DPI.
        let painter = if rect.width() + 0.01 >= self.width() {
            ui.painter().clone()
        } else {
            ui.painter().with_clip_rect(rect)
        };
        let mut x = rect.right() - self.1;
        let border = if selected {
            crate::chrome::KEYCAP_SELECTED_BORDER
        } else {
            crate::chrome::KEYCAP_BORDER
        };
        for part in &self.0 {
            let bounds = crate::chrome::keycap_rect(
                ui,
                egui::pos2(x + part.size.x * 0.5, rect.center().y),
                part.size,
            );
            if part.cap {
                painter.rect_stroke(
                    bounds,
                    crate::chrome::RADIUS_XS,
                    egui::Stroke::new(1.0, border),
                    egui::StrokeKind::Inside,
                );
            }
            let mut label_bounds = bounds;
            if part.enter {
                let icon = egui::Rect::from_center_size(
                    egui::pos2(bounds.right() - 10., bounds.center().y),
                    egui::Vec2::splat(12.),
                );
                crate::fluent::paint_icon(
                    &painter,
                    icon,
                    crate::fluent::Kind::ArrowEnterLeft,
                    if selected {
                        crate::chrome::FOREGROUND
                    } else {
                        crate::chrome::MUTED
                    },
                );
                label_bounds.max.x -= 14.;
            }
            if !part.label.text().is_empty() {
                painter.galley(
                    label_bounds.center() - part.label.size() * 0.5,
                    part.label.clone(),
                    crate::chrome::MUTED,
                );
            }
            x += part.size.x;
        }
    }
}

pub(super) struct RowActions {
    pub body: egui::Rect,
    pub remove: Option<egui::Rect>,
    pub configure: Option<egui::Rect>,
}

impl RowActions {
    pub fn new(row: egui::Rect, remove: bool, configure: bool) -> Self {
        let mut right = row.right() - crate::chrome::ITEM_PADDING as f32;
        let mut slot = |visible: bool| {
            visible.then(|| {
                let rect = egui::Rect::from_center_size(
                    egui::pos2(right - crate::chrome::ICON_SIZE * 0.5, row.center().y),
                    egui::Vec2::splat(crate::chrome::ICON_SIZE),
                );
                right = rect.left() - crate::chrome::PADDING as f32;
                rect
            })
        };
        let remove = slot(remove);
        let configure = slot(configure);
        Self {
            body: egui::Rect::from_min_max(row.min, egui::pos2(right, row.bottom())),
            remove,
            configure,
        }
    }
}

pub(super) fn label_gap(ui: &egui::Ui) -> egui::Atom<'static> {
    egui::Atom::default().atom_size(egui::vec2(ui.spacing().icon_spacing, 0.0))
}

pub(super) fn row_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    selected: bool,
    mut atoms: egui::Atoms<'_>,
) -> egui::Response {
    // RowActions reserves the outer right inset before laying out actions.
    // Keep the matching left inset inside the body button.
    atoms.push_left(
        egui::Atom::default().atom_size(egui::vec2(crate::chrome::ITEM_PADDING as f32, 0.0)),
    );
    crate::chrome::flat_buttons(ui);
    let foreground = ui.visuals().widgets.inactive.fg_stroke.color;
    let hovered = ui.visuals().widgets.hovered.fg_stroke.color;
    let active = ui.visuals().widgets.active.fg_stroke.color;
    let open = ui.visuals().widgets.open.fg_stroke.color;
    if !selected {
        // Only the Enter target uses selected text; pointer feedback keeps its fill.
        ui.visuals_mut().widgets.hovered.fg_stroke.color = foreground;
        ui.visuals_mut().widgets.active.fg_stroke.color = foreground;
        ui.visuals_mut().widgets.open.fg_stroke.color = foreground;
    }
    let response = ui.put(
        rect,
        egui::Button::selectable(selected, atoms)
            .gap(0.0)
            .frame(false)
            .truncate()
            .min_size(rect.size()),
    );
    ui.visuals_mut().widgets.inactive.fg_stroke.color = foreground;
    ui.visuals_mut().widgets.hovered.fg_stroke.color = hovered;
    ui.visuals_mut().widgets.active.fg_stroke.color = active;
    ui.visuals_mut().widgets.open.fg_stroke.color = open;
    response
}

pub(super) fn row_icon(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    kind: crate::fluent::Kind,
) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.fg_stroke.color = crate::chrome::MUTED;
        ui.visuals_mut().widgets.hovered.fg_stroke.color = crate::chrome::FOREGROUND;
        let response = crate::chrome::icon_button_at(ui, rect, egui::Button::new("").frame(false));
        crate::fluent::paint(
            ui,
            rect,
            kind,
            ui.style().interact(&response).fg_stroke.color,
        );
        response
    })
    .inner
}

// Let scrolling rows paint through the gap below the search divider.
// The options list has its own fixed category heading above it instead.
pub(super) fn clip_to_divider(ui: &mut egui::Ui) {
    let clip = ui.clip_rect();
    ui.set_clip_rect(clip.with_min_y(clip.top() - f32::from(crate::chrome::PADDING)));
}

// ScrollArea paints and registers the floating bar after its children, so its
// full hit region takes priority over row actions beneath it without a gutter.
pub(super) fn overlay_scroll_bar(ui: &mut egui::Ui) {
    crate::scroll_style::control_style(ui.style_mut());
    ui.spacing_mut().scroll.floating = true;
    ui.spacing_mut().scroll.floating_allocated_width = 0.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_caps_distinguish_separators_from_literal_keys() {
        assert_eq!(
            key_parts("Ctrl+Enter / Alt+Enter / Enter"),
            [
                ("Ctrl+Enter", true),
                ("/", false),
                ("Alt+Enter", true),
                ("/", false),
                ("Enter", true)
            ]
        );
        assert_eq!(
            key_parts("Ctrl+K Ctrl+/ / Ctrl++ / L"),
            vec![
                ("Ctrl", true),
                ("+", false),
                ("K", true),
                (" ", false),
                ("Ctrl", true),
                ("+", false),
                ("/", true),
                ("/", false),
                ("Ctrl", true),
                ("+", false),
                ("+", true),
                ("/", false),
                ("L", true),
            ]
        );
    }

    #[test]
    fn options_caret_uses_only_frame_button_and_input_insets() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            context.global_style_mut(crate::chrome::style);
            let mut palette = CommandPalette::default();
            palette.begin_options(
                CommandId::CycleVolumeStep,
                localization::Language::English,
                (None, 0),
                vec![],
            );
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 500.0),
                        )),
                        ..Default::default()
                    },
                    |_| {
                        palette.show(
                            &context,
                            CommandContext {
                                palette_open: true,
                                ..Default::default()
                            },
                            &ShortcutBindings::default(),
                            0.0,
                        );
                    },
                );
            }
            let panel = context
                .memory(|memory| memory.area_rect(egui::Id::new("command-palette")))
                .expect("palette frame");
            let caret = output
                .platform_output
                .ime
                .expect("focused query")
                .cursor_rect;
            assert!(
                (caret.center().x - panel.left() - 29.0).abs() <= 1.5 / density,
                "caret {caret:?}, panel {panel:?}, density {density}"
            );
        }
    }

    #[test]
    fn shortcut_boxes_fit_whole_keys_across_the_available_row() {
        let context = crate::fonts::test_context();
        context.global_style_mut(crate::chrome::style);
        let _ = context.run_ui(Default::default(), |ui| {
            let mut caps = Keycaps::new(ui, "Ctrl+PageDown / Shift+Right / Escape", false);
            let keys: Vec<_> = caps
                .0
                .iter()
                .filter(|part| part.cap)
                .map(|part| {
                    assert!((part.size.x - part.label.size().x - 8.0).abs() < 0.001);
                    part.label.text()
                })
                .collect();
            assert_eq!(keys, ["Ctrl", "PgDn", "Shift", "→", "Esc"]);
            let width = caps.width();
            assert!(!caps.fit_row(ui, width * 1.5, false));
            assert_eq!(caps.width(), width);
            assert!(caps.fit_row(ui, width, false));
            assert!(caps.width() < width);
            let (last, rest) = caps.0.split_last().expect("ellipsis");
            assert!(!last.cap && last.label.text() == "…");
            assert!(rest.last().expect("whole shortcut key").cap);
            assert!(caps.fit_row(ui, 1.0, false));
            assert_eq!(caps.width(), 0.0);
        });
    }

    #[test]
    fn keycap_capitals_center_inside_the_rounded_outline() {
        for density in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            context.global_style_mut(crate::chrome::style);
            for height in [RESULT_HEIGHT, crate::chrome::CONTROL_HEIGHT] {
                let output = context.run_ui(Default::default(), |ui| {
                    let row = egui::Rect::from_min_size(
                        egui::pos2(30.0, 70.0),
                        egui::vec2(120.0, height),
                    );
                    Keycaps::new(ui, "H", true).paint(ui, row, true);
                });
                let bounds = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.fill == egui::Color32::TRANSPARENT
                                && r.stroke.color == crate::chrome::KEYCAP_SELECTED_BORDER =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .expect("key outline");
                let ink = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == "H" => {
                            Some(t.galley.mesh_bounds.translate(t.pos.to_vec2()))
                        }
                        _ => None,
                    })
                    .expect("key label");
                let above = ((ink.top() - bounds.top()) * density).round();
                let below = ((bounds.bottom() - ink.bottom()) * density).round();
                assert!(
                    (0.0..=1.0).contains(&(below - above)),
                    "{density}x height={height} above={above} below={below}"
                );
            }
        }
    }

    #[test]
    fn row_help_tracks_actual_label_elision_with_reserved_controls() {
        let ctx = crate::fonts::test_context();
        ctx.global_style_mut(crate::chrome::style);
        let title = "Toggle fullscreen";
        for width in [94., 320.] {
            let mut help = false;
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(20., 30.),
                    egui::vec2(width, RESULT_HEIGHT),
                );
                let atoms = egui::Atoms::new((
                    title,
                    egui::Atom::grow(),
                    egui::Atom::default().atom_size(egui::vec2(50., 0.)),
                ));
                help = crate::hover_help::row_elided(&row_button(ui, rect, false, atoms));
            });
            let elided = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == title => Some(t.galley.elided),
                    _ => None,
                })
                .expect("palette row");
            assert_eq!(elided, width < 100.);
            assert_eq!(help, elided);
        }
    }

    #[test]
    fn row_states_keep_selection_hover_text_and_keycaps_distinct() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            context.global_style_mut(crate::chrome::style);
            let rows = [0.0, RESULT_HEIGHT + crate::chrome::ITEM_GAP].map(|y| {
                egui::Rect::from_min_size(
                    egui::pos2(20.0, 30.0 + y),
                    egui::vec2(240.0, RESULT_HEIGHT),
                )
            });
            let mut output = egui::FullOutput::default();
            for _ in 0..3 {
                output = context.run_ui(
                    egui::RawInput {
                        events: vec![egui::Event::PointerMoved(rows[1].center())],
                        ..Default::default()
                    },
                    |ui| {
                        ui.visuals_mut().disabled_alpha = 1.0;
                        for (index, rect) in rows.into_iter().enumerate() {
                            let mut row =
                                ui.new_child(egui::UiBuilder::new().id_salt(index).max_rect(rect));
                            let slot = row.painter().add(egui::Shape::Noop);
                            let selected = index == 0;
                            let response = row_button(
                                &mut row,
                                rect,
                                selected,
                                egui::Atoms::new((
                                    ["Selected", "Hovered"][index],
                                    egui::Atom::grow(),
                                )),
                            );
                            row.painter()
                                .set(slot, row_background(&row, rect, &response, selected));
                            Keycaps::new(&row, "Ctrl+K", selected).paint(&row, rect, selected);
                        }
                    },
                );
            }
            for (index, expected) in [crate::chrome::SURFACE, crate::chrome::FLOATING_BACKGROUND]
                .into_iter()
                .enumerate()
            {
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(background) if background.rect == rows[index] && background.fill == expected)));
            }
            for (index, expected) in [crate::chrome::FOREGROUND, crate::chrome::MUTED]
                .into_iter()
                .enumerate()
            {
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.galley.text() == ["Selected", "Hovered"][index] =>
                        {
                            Some(text)
                        }
                        _ => None,
                    })
                    .expect("row label");
                assert_eq!(
                    text.override_text_color.unwrap_or(text.fallback_color),
                    expected
                );
                let cap = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.galley.text() == "Ctrl" && rows[index].contains(text.pos) =>
                        {
                            Some(text)
                        }
                        _ => None,
                    })
                    .expect("keycap");
                assert_eq!(
                    cap.galley.job.sections[0].format.font_id.size,
                    crate::chrome::TEXT_SM
                );
                let border = egui::Color32::from_gray(if index == 0 { 0x2a } else { 0x1f });
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(r) if r.fill == egui::Color32::TRANSPARENT
                        && r.stroke == egui::Stroke::new(1.0, border)
                        && r.rect.contains(cap.pos + cap.galley.size() * 0.5))));

                assert_eq!(
                    cap.galley.job.sections[0].format.color,
                    if index == 0 {
                        crate::chrome::FOREGROUND
                    } else {
                        crate::chrome::MUTED
                    }
                );
            }
        }
    }
}
