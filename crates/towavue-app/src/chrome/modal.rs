use egui::{Context, Id, Rect, Ui};

use crate::scroll_style::ScrollAreaStyle;

const MARGIN: f32 = 8.0;
const FRAME_SPACE: f32 = 12.0;
const MAX_CONTENT_WIDTH: f32 = 400.0;

/// Paint actions and return responses in the supplied order: primary, then cancel.
pub fn modal_actions(ui: &mut Ui, actions: &[(&str, bool)]) -> Vec<egui::Response> {
    actions_with_emphasis(ui, actions, None)
}

pub fn actions_with_emphasis(
    ui: &mut Ui,
    actions: &[(&str, bool)],
    primary: Option<(usize, &str)>,
) -> Vec<egui::Response> {
    super::flat_buttons(ui);
    ui.spacing_mut().item_spacing = egui::vec2(super::PADDING as f32, super::ITEM_GAP);
    ui.spacing_mut().interact_size.y = super::CONTROL_HEIGHT;
    ui.spacing_mut().button_padding = egui::vec2(super::PADDING as f32, 2.0);
    let gap = ui.spacing().item_spacing;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let height = (ui.text_style_height(&egui::TextStyle::Button)
        + 2.0 * ui.spacing().button_padding.y)
        .max(ui.spacing().interact_size.y)
        .ceil();
    let available = ui.available_width().max(1.0);
    let widths: Vec<_> = actions
        .iter()
        .enumerate()
        .map(|(index, (label, _))| {
            let label = primary
                .filter(|(slot, _)| *slot == index)
                .map_or(*label, |(_, widest)| widest);
            (ui.painter()
                .layout_no_wrap(label.into(), font.clone(), super::MUTED)
                .size()
                .x
                + 2.0 * ui.spacing().button_padding.x)
                .ceil()
                .max(60.0)
                .min(available)
        })
        .collect();
    let natural = widths.iter().sum::<f32>() + gap.x * actions.len().saturating_sub(1) as f32;
    let width = ui.min_size().x.max(natural.min(available));
    let mut rows = Vec::new();
    let mut start = 0;
    let mut used = 0.0;
    for (index, item) in widths.iter().copied().enumerate() {
        if index > start && used + gap.x + item > width {
            rows.push((start..index, used));
            start = index;
            used = 0.0;
        }
        used += if index == start { item } else { gap.x + item };
    }
    if start < actions.len() {
        rows.push((start..actions.len(), used));
    }
    let slot_height = height.max(super::ROW_HEIGHT);
    let total_height =
        rows.len() as f32 * slot_height + rows.len().saturating_sub(1) as f32 * gap.y;
    let rect = ui
        .allocate_exact_size(egui::vec2(width, total_height), egui::Sense::hover())
        .0;
    // An anchored Area starts with its previous size. Reposition growing content
    // before presenting the newly right-aligned actions outside the viewport.
    if !bounds(ui.ctx()).expand(1.0).contains_rect(rect) {
        ui.ctx()
            .request_discard("modal footer grew beyond its anchor");
    }
    let mut responses = Vec::with_capacity(actions.len());
    for (row, (indices, used)) in rows.into_iter().enumerate() {
        let mut x = rect.right() - used;
        for index in indices {
            let button = Rect::from_min_size(
                egui::pos2(
                    x,
                    rect.top() + row as f32 * (slot_height + gap.y) + (slot_height - height) * 0.5,
                ),
                egui::vec2(widths[index], height),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(button)
                    .layout(egui::Layout::top_down_justified(egui::Align::Center)),
            );
            if !actions[index].1 {
                child.disable();
            }
            let emphasized = primary.is_some_and(|(slot, _)| slot == index);
            if emphasized {
                let widgets = &mut child.visuals_mut().widgets;
                for (state, fill) in [
                    (&mut widgets.inactive, super::FOREGROUND),
                    (&mut widgets.hovered, super::MUTED),
                    (&mut widgets.active, super::MUTED),
                ] {
                    state.weak_bg_fill = fill;
                    state.bg_fill = fill;
                    state.fg_stroke.color = super::SURFACE;
                }
            }
            let response = child.add(
                egui::Button::new(actions[index].0)
                    .truncate()
                    .min_size(button.size()),
            );
            if !emphasized {
                super::filled_button_border(&child, &response, 3);
            }
            responses.push(response);
            x += widths[index] + gap.x;
        }
    }
    responses
}

/// Adjacent groups each keep five points of padding plus their five-point gap.
/// Their horizontal inset is supplied by modal_body's shared content frame.
pub fn modal_group_gap(ui: &mut Ui) {
    ui.add_space((3.0 * super::PADDING as f32 - ui.spacing().item_spacing.y).max(0.0));
}

pub fn modal_description(ui: &mut Ui, text: impl Into<String>) -> egui::Response {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text.into())
                .size(super::TEXT_SM)
                .color(super::FAINT),
        )
        .wrap(),
    )
}

pub fn set_modal_bounds(context: &Context, bounds: Rect) {
    let pass = context.cumulative_pass_nr();
    context.data_mut(|data| data.insert_temp(Id::new("modal-media-bounds"), (pass, bounds)));
}

pub(crate) fn bounds(context: &Context) -> Rect {
    let rect = context
        .data(|data| data.get_temp::<(u64, Rect)>(Id::new("modal-media-bounds")))
        .filter(|(pass, _)| *pass == context.cumulative_pass_nr())
        .map_or_else(|| context.content_rect(), |(_, rect)| rect);
    // Release the outer vertical gap before clipping compact dialog controls.
    let vertical_gap = MARGIN.min(((rect.height() - 112.0) * 0.5).max(0.0));
    rect.shrink2(egui::vec2(MARGIN, vertical_gap))
}

pub(crate) fn modal_frame(context: &Context) -> egui::Frame {
    egui::Frame::popup(&context.global_style())
        .inner_margin(super::PADDING)
        .fill(super::BACKGROUND)
        .stroke(egui::Stroke::new(1.0, super::BORDER))
}

pub fn modal(context: &Context, id: Id, preview: bool) -> egui::Modal {
    let media = bounds(context);
    let client = context.content_rect();
    // Keep the backdrop's clip and hit area over the full client. Only the
    // dialog's anchor and body budget follow the media viewport.
    let (anchor, offset) = if preview {
        (
            egui::Align2::RIGHT_BOTTOM,
            media.right_bottom() - client.right_bottom(),
        )
    } else {
        (
            egui::Align2::CENTER_CENTER,
            media.center() - client.center(),
        )
    };
    let area = egui::Modal::default_area(id)
        .constrain_to(client)
        .anchor(anchor, offset);
    let frame = modal_frame(context);
    let modal = egui::Modal::new(id).area(area).frame(frame);
    if preview {
        modal.backdrop_color(egui::Color32::TRANSPARENT)
    } else {
        modal.backdrop_color(super::MODAL_BACKDROP)
    }
}

pub(crate) fn modal_heading(
    ui: &mut Ui,
    text: &str,
    headings: &[&str],
    wrap: egui::TextWrapMode,
) -> f32 {
    let inset = 2.0 * super::PADDING as f32;
    let heading_width = if headings.is_empty() && wrap == egui::TextWrapMode::Wrap {
        ui.available_width()
    } else {
        (ui.available_width() - inset).max(1.0)
    };
    let heading_galley = |title: &str| {
        egui::WidgetText::from(
            egui::RichText::new(title)
                .size(super::TEXT_LG)
                .color(super::FOREGROUND),
        )
        .into_galley(ui, Some(wrap), heading_width, egui::TextStyle::Body)
    };
    let title = heading_galley(text);
    let heading_size = headings.iter().fold(title.size(), |size, text| {
        size.max(heading_galley(text).size())
    });
    let (header, _) = ui.allocate_exact_size(
        egui::vec2(
            heading_size.x + inset,
            heading_size.y.max(super::ROW_HEIGHT),
        ),
        egui::Sense::hover(),
    );
    let elided = title.elided;
    let heading = ui.put(
        header
            .with_max_x(header.left() + title.size().x + inset)
            .shrink2(egui::vec2(super::PADDING as f32, 0.0)),
        egui::Label::new(title).halign(egui::Align::Min),
    );
    let height = if headings.is_empty() {
        heading.rect.height()
    } else {
        header.height()
    };
    if elided {
        heading.on_hover_text(text);
    }
    height
}

/// Header and action rows stay outside the sole scrolling body. Measure their
/// space at the current width, so a short dialog shrinks naturally and a long
/// one can use the media viewport before it needs to scroll.
pub fn modal_body<R>(
    ui: &mut Ui,
    title: &str,
    actions: &[&str],
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    paged_modal_body(ui, title, &[], actions, content)
}

/// A paged dialog reserves enough space for the tallest wrapped heading.
pub fn paged_modal_body<R>(
    ui: &mut Ui,
    title: &str,
    headings: &[&str],
    actions: &[&str],
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let bounds = bounds(ui.ctx());
    ui.style_mut().override_font_id = Some(egui::FontId::proportional(super::TEXT_MD));
    for text in [egui::TextStyle::Body, egui::TextStyle::Button] {
        ui.style_mut()
            .text_styles
            .insert(text, egui::FontId::proportional(super::TEXT_MD));
    }
    ui.spacing_mut().item_spacing = egui::vec2(super::PADDING as f32, super::PADDING as f32);
    ui.spacing_mut().interact_size.y = super::CONTROL_HEIGHT;
    ui.spacing_mut().button_padding = egui::vec2(super::PADDING as f32, 2.0);
    // Reset the Area's remembered maximum to permit growth, without reserving
    // empty width. The body and footer determine the minimum on every pass.
    ui.set_max_width(MAX_CONTENT_WIDTH.min((bounds.width() - FRAME_SPACE).max(1.0)));
    // Area remembers its previous content size; reset the maximum so a body can
    // grow beyond that size before the scroll area computes its available space.
    ui.set_max_height((bounds.height() - FRAME_SPACE).max(1.0));
    if bounds.height() < 200.0 {
        ui.spacing_mut().item_spacing.y = 2.0;
        if bounds.height() < 112.0 {
            // Keep a wrapped footer inside very short media areas with its full gap.
            ui.spacing_mut().button_padding.y = 0.0;
            ui.spacing_mut().interact_size.y = 16.0;
        }
    }
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::accesskit::Role::Dialog);
        node.set_label(title);
        node.set_modal();
    });
    let header_height = modal_heading(ui, title, headings, egui::TextWrapMode::Wrap);
    let header_gap = (super::PADDING as f32 - ui.spacing().item_spacing.y).max(0.0);
    ui.add_space(header_gap);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let row_height =
        ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    // Atom/button layout rounds its row allocation to logical pixels.
    let row_height = row_height.max(ui.spacing().interact_size.y).ceil();
    let mut rows = usize::from(!actions.is_empty());
    let mut used = 0.0;
    for action in actions {
        let width = ui
            .painter()
            .layout_no_wrap((*action).into(), font.clone(), super::MUTED)
            .size()
            .x
            + 2.0 * ui.spacing().button_padding.x;
        let width = width.max(60.0);
        if used > 0.0 && used + ui.spacing().item_spacing.x + width > ui.available_width() {
            rows += 1;
            used = 0.0;
        }
        used += if used == 0.0 {
            width
        } else {
            ui.spacing().item_spacing.x + width
        };
    }
    let footer_gap = if actions.is_empty() {
        0.0
    } else {
        (super::PADDING as f32 - ui.spacing().item_spacing.y).max(0.0)
    };
    let footer = rows as f32 * (row_height.max(super::ROW_HEIGHT) + ui.spacing().item_spacing.y)
        + footer_gap;
    let height = (bounds.height()
        - FRAME_SPACE
        - header_height
        - header_gap
        - ui.spacing().item_spacing.y
        - footer)
        .max(1.0);
    let clip_margin = ui.visuals().clip_rect_margin;
    // Egui rounds ScrollArea bounds separately from child widget positions.
    // Half a physical pixel retains their antialiasing at fractional densities.
    ui.visuals_mut().clip_rect_margin = 0.5 / ui.ctx().pixels_per_point();
    crate::scroll_style::control_style(ui.style_mut());
    let scroll = egui::ScrollArea::vertical();
    let scroll = if headings.is_empty() {
        scroll.id_salt("modal-body")
    } else {
        scroll.id_salt(("modal-body", title))
    };
    let body = scroll
        .auto_shrink([true, true])
        .max_height(height)
        .min_scrolled_height(1.0)
        .show_styled(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(super::PADDING)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing =
                        egui::vec2(super::PADDING as f32, super::ITEM_GAP);
                    content(ui)
                })
                .inner
        });
    ui.visuals_mut().clip_rect_margin = clip_margin;
    if !actions.is_empty() {
        ui.add_space(footer_gap);
    }
    body.inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_rows_align_right_with_primary_first_and_preserve_response_order() {
        for density in [1.0, 1.25, 2.0] {
            for width in [140.0, 220.0, 400.0] {
                let context = crate::fonts::test_context();
                context.global_style_mut(crate::chrome::style);
                context.set_pixels_per_point(density);
                for _ in 0..4 {
                    let _ = context.run_ui(Default::default(), |ui| {
                        ui.set_width(width);
                        let body = ui
                            .allocate_exact_size(egui::vec2(width, 30.0), egui::Sense::hover())
                            .0;
                        let buttons = modal_actions(
                            ui,
                            &[
                                ("Save and continue", false),
                                ("Discard", true),
                                ("Cancel", true),
                            ],
                        );
                        assert!(!buttons[0].enabled());
                        assert!(buttons[1].enabled());
                        let displayed: Vec<_> = buttons.iter().collect();
                        for (index, button) in displayed.iter().enumerate() {
                            assert!(button.rect.left() >= body.left() - 1.0 / density);
                            assert!(button.rect.right() <= body.right() + 1.0 / density);
                            if let Some(next) = displayed.get(index + 1) {
                                assert!(
                                    next.rect.top() > button.rect.top()
                                        || next.rect.left() > button.rect.left()
                                );
                            }
                            if displayed
                                .get(index + 1)
                                .is_none_or(|next| next.rect.top() > button.rect.top())
                            {
                                assert!(
                                    (button.rect.right() - body.right()).abs() <= 1.0 / density
                                );
                            }
                        }
                        assert!(
                            (ui.min_rect().bottom()
                                - buttons.last().expect("footer").rect.bottom()
                                - 1.0)
                                .abs()
                                <= 1.0 / density
                        );
                    });
                }
            }
        }
    }

    #[test]
    fn modal_width_follows_content_and_shrinks_after_larger_content() {
        for density in [1.0, 1.25, 2.0] {
            for preview in [false, true] {
                let context = crate::fonts::test_context();
                context.global_style_mut(crate::chrome::style);
                context.set_pixels_per_point(density);
                for viewport_width in [960.0, 420.0] {
                    let viewport =
                        Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(viewport_width, 260.0));
                    let media = Rect::from_min_max(
                        egui::pos2(0.0, 32.0),
                        egui::pos2(viewport_width, 230.0),
                    );
                    for width in [260.0, 140.0, 300.0, 140.0] {
                        let mut outer = Rect::NOTHING;
                        let mut content = Rect::NOTHING;
                        let mut clip = Rect::NOTHING;
                        let mut buttons = Vec::new();
                        for _ in 0..4 {
                            buttons.clear();
                            let _ =
                                context.run_ui(
                                    egui::RawInput {
                                        screen_rect: Some(viewport),
                                        ..Default::default()
                                    },
                                    |ui| {
                                        set_modal_bounds(ui.ctx(), media);
                                        outer = modal(
                                            ui.ctx(),
                                            "intrinsic-modal-width".into(),
                                            preview,
                                        )
                                        .show(ui.ctx(), |ui| {
                                            modal_body(ui, "Size", &["Apply", "Cancel"], |ui| {
                                                content = ui
                                                    .allocate_exact_size(
                                                        egui::vec2(width, 50.0),
                                                        egui::Sense::hover(),
                                                    )
                                                    .0;
                                                clip = ui.clip_rect();
                                            });
                                            ui.horizontal_wrapped(|ui| {
                                                crate::chrome::flat_buttons(ui);
                                                buttons.push(ui.button("Apply").rect);
                                                buttons.push(ui.button("Cancel").rect);
                                            });
                                        })
                                        .response
                                        .rect;
                                    },
                                );
                        }
                        assert!(
                            (outer.width()
                                - width
                                - FRAME_SPACE
                                - 2.0 * f32::from(super::super::PADDING))
                            .abs()
                                <= 1.0 / density,
                            "content determines width at density={density}, preview={preview}: {width}, {outer:?}"
                        );
                        assert!(media.contains_rect(outer), "dialog stays inside media");
                        assert!(outer.contains_rect(content));
                        assert!(
                            clip.contains_rect(content),
                            "settled content is fully visible: density={density}, preview={preview}, width={width}, viewport={viewport_width}, clip={clip:?}, content={content:?}"
                        );
                        assert!(
                            (buttons[0].top()
                                - content.bottom()
                                - 2.0 * f32::from(super::super::PADDING))
                            .abs()
                                <= 1.0 / density,
                            "footer gap matches the inner margin"
                        );
                        assert!(buttons.iter().all(|button| outer.contains_rect(*button)
                            && button.top() >= content.bottom()));
                        if preview {
                            assert!(
                                (media.right() - MARGIN - outer.right()).abs() <= 1.0 / density
                            );
                            assert!(
                                (media.bottom() - MARGIN - outer.bottom()).abs() <= 1.0 / density
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn modal_header_and_actions_stay_fixed_while_body_uses_the_media_height() {
        for density in [1.0, 1.25, 2.0] {
            for preview in [false, true] {
                for size in [
                    egui::vec2(240.0, 150.0),
                    egui::vec2(320.0, 240.0),
                    egui::vec2(960.0, 708.0),
                ] {
                    let context = crate::fonts::test_context();
                    context.global_style_mut(crate::chrome::style);
                    context.set_pixels_per_point(density);
                    let media = Rect::from_min_max(
                        egui::pos2(0.0, 32.0),
                        egui::pos2(size.x, size.y - 30.0),
                    );
                    let mut time = 0.0;
                    let mut frame = |events, rows| {
                        time += 0.1;
                        let mut geometry =
                            (Rect::NOTHING, Rect::NOTHING, Rect::NOTHING, Rect::NOTHING);
                        let output = context.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                                time: Some(time),
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                set_modal_bounds(ui.ctx(), media);
                                geometry.0 = modal(ui.ctx(), Id::new("layout-control"), preview)
                                    .show(ui.ctx(), |ui| {
                                        modal_body(
                                            ui,
                                            "Dialog title",
                                            &["Save and continue", "Discard edits", "Cancel"],
                                            |ui| {
                                                geometry.1 = ui.clip_rect();
                                                for index in 0..rows {
                                                    let row = ui.label(format!("Body row {index}"));
                                                    if index == 0 {
                                                        geometry.2 = row.rect;
                                                    }
                                                }
                                            },
                                        );
                                        ui.horizontal_wrapped(|ui| {
                                            crate::chrome::flat_buttons(ui);
                                            for action in
                                                ["Save and continue", "Discard edits", "Cancel"]
                                            {
                                                let response = ui.button(action);
                                                if action == "Cancel" {
                                                    geometry.3 = response.rect;
                                                }
                                            }
                                        });
                                    })
                                    .response
                                    .rect;
                            },
                        );
                        let title = output.shapes.iter().find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == "Dialog title" => {
                                Some(text)
                            }
                            _ => None,
                        });
                        let Some(title) = title else {
                            return (geometry, Rect::NOTHING);
                        };
                        assert_eq!(
                            title.galley.job.sections[0].format.color,
                            crate::chrome::FOREGROUND
                        );
                        assert_eq!(
                            title.galley.job.sections[0].format.font_id,
                            egui::TextStyle::Body.resolve(&context.global_style())
                        );
                        (geometry, title.galley.rect.translate(title.pos.to_vec2()))
                    };
                    for _ in 0..4 {
                        frame(vec![], 80);
                    }
                    let (before, title) = frame(vec![], 80);
                    assert!(title.is_positive(), "settled modal paints its title");
                    let expected_width = 418.0_f32.min(media.width() - 16.0);
                    assert!(
                        before.0.width() <= expected_width + 1.0 / density,
                        "content stays within its wrapping limit: {:?}",
                        before.0
                    );
                    if size.x > 400.0 {
                        assert!(
                            before.0.width() < 360.0,
                            "short rows do not reserve 400 points"
                        );
                    }
                    assert!(
                        media.expand(0.5 / density).contains_rect(before.0),
                        "{density} {size:?}: {:?}",
                        before.0
                    );
                    assert!(
                        before.0.height() >= media.height() - 20.0,
                        "long body uses available height: {density} {preview} {size:?}: {before:?}"
                    );
                    for _ in 0..12 {
                        frame(
                            vec![
                                egui::Event::PointerMoved(egui::pos2(
                                    before.2.center().x,
                                    before.1.center().y,
                                )),
                                egui::Event::MouseWheel {
                                    unit: egui::MouseWheelUnit::Point,
                                    phase: egui::TouchPhase::Move,
                                    delta: egui::vec2(0.0, -200.0),
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                            80,
                        );
                    }
                    let (after, after_title) = frame(vec![], 80);
                    assert_eq!(title, after_title, "heading does not scroll");
                    assert_eq!(before.3, after.3, "wrapped footer does not scroll");
                    assert!(
                        after.2.top() < before.2.top() - 100.0,
                        "body actually scrolled: {density} {preview} {size:?}: {before:?} -> {after:?}"
                    );
                    assert!(
                        after.3.top() >= after.1.bottom(),
                        "actions are outside body clip"
                    );
                    for _ in 0..4 {
                        frame(vec![], 1);
                    }
                    let (short, _) = frame(vec![], 1);
                    if size.y >= 240.0 {
                        assert!(
                            short.0.height() < before.0.height() - 20.0,
                            "short content shrinks naturally"
                        );
                        assert!(
                            short.1.contains_rect(short.2),
                            "short content is fully visible"
                        );
                    }
                }
            }
        }
    }
}
