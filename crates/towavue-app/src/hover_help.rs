use egui::{Response, Tooltip, Ui, WidgetText};

pub const TEXT_SIZE: f32 = crate::chrome::TEXT_MD;
pub const PADDING: i8 = 4;

#[cfg(test)]
mod visual_tests;

pub fn shortcut(label: &str, keys: &str) -> String {
    if keys.is_empty() {
        label.to_owned()
    } else {
        format!("{label} ({keys})")
    }
}

pub fn style(ui: &mut Ui) {
    ui.style_mut().override_font_id = Some(egui::FontId::proportional(TEXT_SIZE));
}

pub fn content<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    style(ui);
    add(ui)
}

pub fn frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::popup(style)
        .fill(crate::chrome::SURFACE)
        .inner_margin(PADDING)
        .stroke(egui::Stroke::NONE)
}

/// Use the last legal break that fits. If a single run is wider than a
/// whole row, fill the available space up to a grapheme boundary instead.
fn soft_breaks(ui: &Ui, paragraph: &str, width: f32, limit: usize, size: f32) -> Vec<usize> {
    let measured = ui.painter().layout_no_wrap(
        paragraph.to_owned(),
        egui::FontId::proportional(size),
        egui::Color32::WHITE,
    );
    let Some(row) = measured.rows.first().filter(|row| row.size.x > width) else {
        return Vec::new();
    };
    let glyphs = &row.glyphs;
    let Some(mut breaks) = towavue_runtime_windows::text_breaks(paragraph) else {
        return Vec::new();
    };
    if breaks.lines.last() != Some(&glyphs.len()) {
        return Vec::new();
    }
    // Explorer keeps punctuation inside a filename token. ICU also offers breaks
    // at hyphens and on either side of an em dash, which can strand a short prefix.
    // Keep spaces and script-specific boundaries (including Japanese kinsoku).
    let dash = |c| matches!(c, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}');
    breaks.lines.retain(|&end| {
        if end == glyphs.len() {
            return true;
        }
        let left = glyphs[end - 1].chr;
        let right = glyphs[end].chr;
        left.is_whitespace()
            || !(dash(left) || dash(right) || left.is_ascii_graphic() && right.is_ascii_graphic())
    });
    let mut result = Vec::new();
    let mut start = 0;
    while start < glyphs.len() && result.len() < limit {
        let right = glyphs[start].pos.x + width;
        let fit = start + glyphs[start..].partition_point(|glyph| glyph.max_x() <= right);
        if fit == glyphs.len() {
            break;
        }
        let count = breaks.lines.partition_point(|&end| end <= fit);
        let previous = breaks.lines[..count].last().copied().unwrap_or(0);
        let end = if previous > start {
            previous
        } else {
            let count = breaks.graphemes.partition_point(|&end| end <= fit);
            breaks.graphemes[..count]
                .last()
                .copied()
                .filter(|&end| end > start)
                .unwrap_or(breaks.graphemes[count])
        };
        if end >= glyphs.len() {
            break;
        }
        result.push(end);
        start = end;
    }
    result
}

pub(crate) fn filename_galley(
    ui: &Ui,
    text: String,
    color: egui::Color32,
    width: f32,
    rows: usize,
    size: f32,
    line_gap: f32,
) -> std::sync::Arc<egui::Galley> {
    let width = width.max(1.0);
    let mut wrapped = String::new();
    let mut soft_rows = Vec::new();
    let mut line = 0;
    for paragraph in text.split('\n') {
        if line != 0 {
            wrapped.push('\n');
        }
        let remaining = rows.saturating_sub(line + 1);
        if remaining == 0 {
            wrapped.push_str(paragraph);
        } else {
            let ends = soft_breaks(ui, paragraph, width, remaining, size);
            let mut ends = ends.into_iter().peekable();
            for (index, ch) in paragraph.chars().enumerate() {
                if ends.next_if_eq(&index).is_some() {
                    soft_rows.push(line);
                    line += 1;
                    wrapped.push('\n');
                }
                wrapped.push(ch);
            }
        }
        line += 1;
    }
    let font = egui::FontId::proportional(size);
    let line_height = (line_gap > 0.0 && line > 1)
        .then(|| ui.fonts_mut(|fonts| fonts.row_height(&font)) + line_gap);
    let job = |text| {
        let mut job = egui::text::LayoutJob::simple(text, font.clone(), color, width);
        job.sections[0].format.line_height = line_height;
        // The last visible row can use its full width before the ellipsis.
        job.wrap.break_anywhere = true;
        job.wrap.max_rows = rows;
        job.wrap.overflow_character = Some('…');
        job
    };
    if soft_rows.is_empty() {
        return ui.painter().layout_job(job(text));
    }
    // egui accepts forced breaks only as newlines. Restore the original text
    // and soft row endings for accessibility, selection and tooltip identity.
    let mut galley = ui.painter().layout_job(job(wrapped));
    let output = std::sync::Arc::make_mut(&mut galley);
    output.job = std::sync::Arc::new(job(text));
    for line in soft_rows {
        output.rows[line].ends_with_newline = false;
    }
    galley
}

pub fn filename(ui: &Ui, text: String, width: f32) -> std::sync::Arc<egui::Galley> {
    filename_galley(
        ui,
        text,
        ui.visuals().text_color(),
        width,
        4,
        TEXT_SIZE,
        1.0,
    )
}

pub(crate) fn show_full_name(ui: &mut Ui, text: String) {
    let galley = filename_galley(
        ui,
        text,
        ui.visuals().text_color(),
        ui.available_width(),
        usize::MAX,
        TEXT_SIZE,
        0.0,
    );
    ui.add(egui::Label::new(galley));
}

// Atom buttons retain the full unwrapped width, including fixed icons,
// gaps and padding, even when their label has been truncated.
pub(crate) fn row_elided(response: &Response) -> bool {
    response
        .intrinsic_size()
        .is_some_and(|size| size.x > response.rect.width() + 0.01)
}

pub trait HoverHelp {
    fn help_path(self, path: &std::path::Path) -> Self;
    fn help_text(self, text: impl Into<WidgetText>) -> Self;
    fn disabled_help_text(self, text: impl Into<WidgetText>) -> Self;
    fn help_ui(self, content: impl FnOnce(&mut Ui)) -> Self;
    fn help_ui_above(self, content: impl FnOnce(&mut Ui)) -> Self;
}

impl HoverHelp for Response {
    fn help_path(self, path: &std::path::Path) -> Self {
        self.help_ui(|ui| show_full_name(ui, path.display().to_string()))
    }

    fn help_text(self, text: impl Into<WidgetText>) -> Self {
        self.help_ui(|ui| text_content(ui, text))
    }

    fn disabled_help_text(self, text: impl Into<WidgetText>) -> Self {
        if !self.enabled() {
            show(&self, false, |ui| text_content(ui, text));
        }
        self
    }

    fn help_ui(self, content: impl FnOnce(&mut Ui)) -> Self {
        if self.enabled() {
            show(&self, false, content);
        }
        self
    }

    fn help_ui_above(self, content: impl FnOnce(&mut Ui)) -> Self {
        if self.enabled() {
            show(&self, true, content);
        }
        self
    }
}

fn text_content(ui: &mut Ui, text: impl Into<WidgetText>) {
    ui.label(text);
}

fn max_width(ctx: &egui::Context) -> f32 {
    // An unbroken run can overhang egui's wrap width by part of a glyph.
    // Leave one em and a gutter outside the wider of the two help frames.
    let style = ctx.global_style();
    let margin = egui::Frame::popup(&style)
        .total_margin()
        .sum()
        .x
        .max(frame(&style).total_margin().sum().x);
    (ctx.content_rect().width() - margin - TEXT_SIZE - 2.0 * f32::from(PADDING)).max(1.0)
}

pub fn constrain_width(ctx: &egui::Context) {
    // egui also shows its own help for some controls and elided labels.
    let width = max_width(ctx).min(egui::style::Spacing::default().tooltip_width);
    if ctx.global_style().spacing.tooltip_width != width {
        ctx.global_style_mut(|style| style.spacing.tooltip_width = width);
    }
}

fn show(response: &Response, above: bool, content: impl FnOnce(&mut Ui)) {
    let open = response.is_tooltip_open();
    // A new tooltip's sizing pass can briefly cover its source at a window
    // edge. Keep the source in control of the press, including long holds.
    if response.ctx.input(|input| {
        !input.raw.hovered_files.is_empty()
            || (!open && (input.pointer.any_down() || input.pointer.any_pressed()))
    }) {
        return;
    }
    let own_layer = egui::LayerId::new(egui::Order::Tooltip, Tooltip::tooltip_id(response.id, 0));
    // Help belongs to the visible source, not an unclipped rect or a path toward the popup.
    // Its own large tooltip may cover the source without ending the hover.
    let source_hovered = response.ctx.pointer_hover_pos().is_some_and(|pointer| {
        let layer = response.ctx.layer_id_at(pointer);
        response.interact_rect.contains(pointer)
            && ((response.contains_pointer() && layer == Some(response.layer_id))
                || (open && layer == Some(own_layer)))
    });
    if !source_hovered {
        if open {
            // egui's previous-frame tooltip owner can otherwise stall the next source.
            response.ctx.request_repaint();
        }
        return;
    }
    if Tooltip::should_show_tooltip(response, false) {
        let style = response.ctx.global_style();
        let width = max_width(&response.ctx).min(style.spacing.tooltip_width);
        let mut tooltip = Tooltip::for_widget(response).width(width);
        tooltip.popup = tooltip.popup.frame(frame(&style));
        if above {
            // Keep full paths above the bottom bar even when they wrap.
            tooltip.popup = tooltip
                .popup
                .align(egui::RectAlign::TOP_START)
                .align_alternatives(&[egui::RectAlign::TOP_END]);
        }
        tooltip.show(|ui| {
            ui.spacing_mut().tooltip_width = width;
            ui.set_max_width(width);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            self::content(ui, content);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_and_caption_baselines_use_cap_height_independent_of_descenders() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            let mut labels = Vec::new();
            let output = context.run_ui(Default::default(), |ui| {
                for text in ["H", "May 2026", "September 2026", "2026年9月"] {
                    labels.push(
                        frame(ui.style())
                            .show(ui, |ui| content(ui, |ui| ui.label(text)))
                            .inner
                            .rect,
                    );
                    labels.push(crate::media_preview::caption(ui, |ui| ui.label(text)).rect);
                }
            });
            let reference = context.fonts_mut(|fonts| {
                fonts.layout_no_wrap(
                    "H".into(),
                    egui::FontId::proportional(TEXT_SIZE),
                    egui::Color32::WHITE,
                )
            });
            let text: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text),
                    _ => None,
                })
                .collect();
            assert_eq!(text.len(), 8);
            // Every line has the same cap offset from its logical layout center;
            // a descender or CJK fallback must not recenter its individual ink box.
            for (text, label) in text.iter().zip(labels) {
                assert!(
                    (text.pos.y + reference.mesh_bounds.center().y - label.center().y).abs()
                        <= 1.0 / density
                );
            }
        }
    }

    #[test]
    fn oversized_unbroken_filenames_use_the_full_width_before_elision() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            let _ = context.run_ui(Default::default(), |ui| {
                for separator in ["_", ".", "W", "-", "–", "—"] {
                    let prefix = format!("A{separator}WWWWWW");
                    let width = ui
                        .painter()
                        .layout_no_wrap(
                            prefix.clone(),
                            egui::FontId::proportional(TEXT_SIZE),
                            egui::Color32::WHITE,
                        )
                        .size()
                        .x
                        + 1.0;
                    for rows in [2, 3, 4] {
                        let name = format!("{prefix}{}WW.png", "WWWWWW".repeat(rows - 2));
                        let galley = filename_galley(
                            ui,
                            name.clone(),
                            egui::Color32::WHITE,
                            width,
                            rows,
                            TEXT_SIZE,
                            0.0,
                        );
                        assert_eq!(galley.rows.len(), rows);
                        assert_eq!(galley.rows[0].text(), prefix);
                        assert!(!galley.elided, "{name} at {density}");
                        // Even the extension may cross a line. Compare what was drawn.
                        let visible: String = galley.rows.iter().map(|row| row.text()).collect();
                        assert_eq!(visible, name, "density {density}");
                        assert_eq!(galley.text(), name);
                    }
                }
            });
        }
    }

    #[test]
    fn filenames_use_the_latest_fitting_windows_break_and_keep_explicit_newlines() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            let _ = context.run_ui(Default::default(), |ui| {
                for (name, fits, expected) in [
                    ("North beautiful day", "North beaut", "North "),
                    ("A-Blue River.mp4", "A-Blue Riv", "A-Blue "),
                    ("A Blue-River.mp4", "A Blue-Riv", "A "),
                    ("A-WWWWWWWW.png", "A-WWWWWW", "A-WWWWWW"),
                    ("A-Dreaming.png", "A-Dream", "A-Dream"),
                    ("Paris-Seine-night.jpg", "Paris-Seine-ni", "Paris-Seine-ni"),
                    ("空と「青い海」.jpg", "空と「", "空と"),
                    ("星空、夜の写真.jpg", "星空", "星"),
                ] {
                    let width = ui
                        .painter()
                        .layout_no_wrap(
                            fits.into(),
                            egui::FontId::proportional(TEXT_SIZE),
                            egui::Color32::WHITE,
                        )
                        .size()
                        .x
                        + 1.0;
                    let text = format!("1\n{name}");
                    let galley = filename_galley(
                        ui,
                        text.clone(),
                        egui::Color32::WHITE,
                        width,
                        usize::MAX,
                        TEXT_SIZE,
                        0.0,
                    );
                    assert_eq!(galley.text(), text);
                    assert!(galley.rows[0].ends_with_newline);
                    assert_eq!(galley.rows[1].text(), expected, "{name} at {density}");
                    assert!(!galley.rows[1].ends_with_newline);
                    assert!(!galley.elided);
                    assert_eq!(
                        galley
                            .rows
                            .iter()
                            .skip(1)
                            .map(|row| row.text())
                            .collect::<String>(),
                        name
                    );
                }
            });
        }
    }

    #[test]
    fn long_filenames_wrap_to_four_rows_and_elide_at_status_text_size() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            let _ = context.run_ui(Default::default(), |ui| {
                for text in ["A long file name ".repeat(50), "長いファイル名".repeat(50)] {
                    let galley = filename(ui, text, 100.0);
                    assert_eq!(galley.rows.len(), 4);
                    let normal = ui.fonts_mut(|fonts| {
                        fonts.row_height(&egui::FontId::proportional(TEXT_SIZE))
                    });
                    assert_eq!(
                        galley.job.sections[0].format.line_height,
                        Some(normal + 1.0)
                    );
                    assert!(galley.elided);
                    assert!(galley.size().x <= 100.0 + 1.0 / density);
                    assert!(
                        galley
                            .job
                            .sections
                            .iter()
                            .all(|section| section.format.font_id.size == TEXT_SIZE)
                    );
                }
            });
        }
    }

    #[test]
    fn explicitly_described_truncated_labels_show_only_one_tooltip() {
        let context = crate::fonts::test_context();
        context.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
        let label = "A long exported file name that must be truncated in its compact control";
        let mut descriptions = 0;
        for frame in 0..6 {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 300.0),
                    )),
                    time: Some(f64::from(frame)),
                    events: vec![egui::Event::PointerMoved(egui::pos2(40.0, 60.0))],
                    ..Default::default()
                },
                |ui| {
                    ui.put(
                        egui::Rect::from_min_size(egui::pos2(20.0, 50.0), egui::vec2(100.0, 20.0)),
                        egui::Label::new(label)
                            .truncate()
                            .show_tooltip_when_elided(false),
                    )
                    .help_text(label);
                },
            );
            descriptions = output
                .shapes
                .iter()
                .filter(|shape| {
                    matches!(&shape.shape,
                egui::Shape::Text(text) if !text.galley.elided && text.galley.text() == label)
                })
                .count();
        }
        assert_eq!(descriptions, 1);
    }

    #[test]
    fn long_help_wraps_inside_the_window_and_recovers_width_after_resize() {
        for density in [1.0, 1.25, 2.0] {
            for kind in 0..4 {
                let context = crate::fonts::test_context();
                context.set_pixels_per_point(density);
                context.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
                let name = format!(r"C:\Pictures\長い名前\{}.png", "WWW".repeat(19));
                let source =
                    egui::Rect::from_min_size(egui::pos2(160.0, 270.0), egui::vec2(48.0, 20.0));
                let id = egui::Id::new("long-help");
                let mut time = 0.0;
                for width in [220.0, 800.0, 420.0] {
                    let screen =
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 560.0));
                    let mut draw = || {
                        time += 0.1;
                        context.run_ui(
                            egui::RawInput {
                                screen_rect: Some(screen),
                                time: Some(time),
                                events: vec![egui::Event::PointerMoved(source.center())],
                                ..Default::default()
                            },
                            |ui| {
                                constrain_width(ui.ctx());
                                let response = ui.interact(source, id, egui::Sense::hover());
                                match kind {
                                    0 => response.help_text(name.as_str()),
                                    1 => response.help_path(std::path::Path::new(&name)),
                                    2 => response
                                        .help_ui_above(|ui| show_full_name(ui, name.clone())),
                                    _ => response.on_hover_text(name.as_str()),
                                };
                            },
                        )
                    };
                    for _ in 0..5 {
                        draw();
                    }
                    let output = draw();
                    let text = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == name => Some(text),
                            _ => None,
                        })
                        .expect("full tooltip text");
                    assert!(!text.galley.elided && text.galley.rows.len() > 1);
                    let bounds = egui::AreaState::load(&context, Tooltip::tooltip_id(id, 0))
                        .expect("tooltip area")
                        .rect();
                    assert!(
                        bounds.left() >= -0.5 && bounds.right() <= width + 0.5,
                        "kind={kind} density={density} width={width} bounds={bounds:?}"
                    );
                    if width > 500.0 {
                        assert!(bounds.width() > 220.0);
                    }
                }
            }
        }
    }

    #[test]
    fn oversized_help_stays_only_while_over_its_source() {
        let context = crate::fonts::test_context();
        let source = egui::Rect::from_min_size(egui::pos2(180.0, 120.0), egui::vec2(60.0, 20.0));
        let mut time = 0.0;
        let mut frame = |seed, pointer| {
            time += 0.1;
            let mut shown = false;
            let mut bounds = None;
            let _ = context.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |ui| {
                    let response = ui.interact(source, "large-help".into(), egui::Sense::hover());
                    let content = |ui: &mut Ui| {
                        shown = true;
                        ui.allocate_space(egui::vec2(300.0, 250.0));
                        ui.label("Large help");
                    };
                    if seed {
                        bounds = Tooltip::for_widget(&response)
                            .show(content)
                            .map(|output| output.response.rect);
                    } else {
                        response.help_ui(content);
                    }
                },
            );
            (shown, bounds)
        };
        frame(true, source.center());
        let bounds = frame(true, source.center())
            .1
            .expect("seeded tooltip bounds");
        assert!(
            bounds.contains(source.center()),
            "fixture must cover its source"
        );
        assert!(frame(false, source.center()).0);
        let outside_source = source.center() + egui::vec2(0.0, 40.0);
        assert!(bounds.contains(outside_source));
        assert!(!frame(false, outside_source).0);
    }

    #[test]
    fn help_lifetime_preserves_delay_disabled_help_and_source_actions() {
        for density in [1.0, 1.25, 2.0] {
            for enabled in [false, true] {
                let context = crate::fonts::test_context();
                context.set_pixels_per_point(density);
                context.global_style_mut(|style| {
                    style.interaction.tooltip_delay = 0.5;
                    style.interaction.show_tooltips_only_when_still = false;
                });
                let source =
                    egui::Rect::from_min_size(egui::pos2(80.0, 80.0), egui::vec2(120.0, 40.0));
                let mut time = 0.0;
                let mut previous_pointer = None;
                let mut frame = |elapsed, pointer, clipped, overlay, click| {
                    time += elapsed;
                    let mut events = Vec::new();
                    if previous_pointer != Some(pointer) {
                        events.push(egui::Event::PointerMoved(pointer));
                        previous_pointer = Some(pointer);
                    }
                    if click {
                        for pressed in [true, false] {
                            events.push(egui::Event::PointerButton {
                                pos: pointer,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            });
                        }
                    }
                    let mut clicked = false;
                    let output = context.run_ui(
                        egui::RawInput {
                            time: Some(time),
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(500.0, 400.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            if let Some(order) = overlay {
                                egui::Area::new("cover".into())
                                    .order(order)
                                    .fixed_pos(source.min)
                                    .show(ui.ctx(), |ui| {
                                        ui.allocate_exact_size(source.size(), egui::Sense::click());
                                    });
                            }
                            ui.add_enabled_ui(enabled, |ui| {
                                if clipped {
                                    ui.set_clip_rect(egui::Rect::from_min_max(
                                        source.min,
                                        egui::pos2(source.right(), source.top() + 5.0),
                                    ));
                                }
                                let response = ui
                                    .interact(source, "source".into(), egui::Sense::click())
                                    .help_text("Enabled help")
                                    .disabled_help_text("Disabled help");
                                clicked = response.clicked();
                            });
                            ui.interact(
                                source.translate(egui::vec2(200.0, 0.0)),
                                "next".into(),
                                egui::Sense::hover(),
                            )
                            .help_text("Next help");
                        },
                    );
                    let labels: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| {
                            if let egui::Shape::Text(text) = &shape.shape {
                                Some(text.galley.text().to_owned())
                            } else {
                                None
                            }
                        })
                        .collect();
                    (labels, clicked)
                };
                let label = if enabled {
                    "Enabled help"
                } else {
                    "Disabled help"
                };
                assert!(
                    frame(0.01, source.center(), false, None, false)
                        .0
                        .is_empty()
                );
                assert!(frame(0.1, source.center(), false, None, false).0.is_empty());
                frame(0.6, source.center(), false, None, false);
                assert_eq!(frame(0.1, source.center(), false, None, false).0, [label]);
                assert!(context.memory(|memory| memory.focused()).is_none());
                assert!(frame(0.01, source.center(), true, None, false).0.is_empty());
                frame(0.01, source.center(), false, None, false);
                assert_eq!(frame(0.01, source.center(), false, None, false).0, [label]);
                let next = source.center() + egui::vec2(200.0, 0.0);
                assert!(
                    frame(0.01, next, false, None, false)
                        .0
                        .iter()
                        .all(|text| text != label)
                );
                frame(0.01, next, false, None, false);
                assert_eq!(frame(0.01, next, false, None, false).0, ["Next help"]);
                assert!(
                    frame(0.01, egui::pos2(10.0, 10.0), false, None, false)
                        .0
                        .is_empty()
                );
                frame(0.6, source.center(), false, None, false);
                frame(0.1, source.center(), false, None, false);
                let (labels, clicked) = frame(0.01, source.center(), false, None, true);
                assert!(labels.is_empty());
                assert_eq!(clicked, enabled);
                for order in [egui::Order::Foreground, egui::Order::Tooltip] {
                    frame(0.6, source.center(), false, None, false);
                    frame(0.6, source.center(), false, None, false);
                    frame(0.01, source.center(), false, Some(order), false);
                    assert!(
                        frame(0.01, source.center(), false, Some(order), false)
                            .0
                            .is_empty()
                    );
                    frame(0.1, egui::pos2(10.0, 10.0), false, None, false);
                }
            }
        }
    }
    #[test]
    fn clipped_source_closes_help() {
        let context = crate::fonts::test_context();
        context.global_style_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let source = egui::Rect::from_min_size(egui::pos2(80.0, 80.0), egui::vec2(120.0, 40.0));
        let mut time = 0.0;
        let mut frame = |clipped| {
            time += 0.1;
            let mut shown = false;
            let _ = context.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500.0, 400.0),
                    )),
                    events: vec![egui::Event::PointerMoved(source.center())],
                    ..Default::default()
                },
                |ui| {
                    if clipped {
                        ui.set_clip_rect(egui::Rect::from_min_max(
                            source.min,
                            egui::pos2(source.right(), source.top() + 5.0),
                        ));
                    }
                    let response = ui.interact(source, "help-source".into(), egui::Sense::hover());
                    response.help_ui(|ui| {
                        shown = true;
                        ui.label("Help");
                    });
                },
            );
            shown
        };
        frame(false);
        assert!(frame(false));
        assert!(!frame(true), "help survived outside the source clip");
    }
}
