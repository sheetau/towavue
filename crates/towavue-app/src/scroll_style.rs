use std::{ops::Range, sync::Arc};

use egui::{Rect, ScrollArea, Style, Ui, scroll_area::ScrollAreaOutput};

/// Controls and lists use quiet handles; media surfaces retain their own style.
pub(crate) fn control_style(style: &mut Style) {
    let scroll = &mut style.spacing.scroll;
    scroll.dormant_handle_opacity = 0.15;
    scroll.active_handle_opacity = 0.15;
    scroll.interact_handle_opacity = 0.3;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.0;
    scroll.interact_background_opacity = 0.0;
}

pub(crate) fn popup_scroll_id(ui: &Ui, salt: egui::IdSalt) -> egui::Id {
    ui.make_persistent_id(egui::IdSalt::new("popup-scroll-edge"))
        .with(salt)
}

fn popup_host<R>(
    ui: &mut Ui,
    padding: f32,
    show: impl FnOnce(&mut Ui) -> ScrollAreaOutput<R>,
) -> ScrollAreaOutput<R> {
    let rect = ui.available_rect_before_wrap();
    let mut host = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("popup-scroll-edge")
            .max_rect(rect.with_max_x(rect.right() + padding)),
    );
    // Outer vertical padding is scrolling end space, not a permanent mask.
    let top = if egui::containers::menu::is_in_menu(ui) {
        padding
    } else {
        0.0
    };
    let mut clip = ui.clip_rect();
    clip.min.y -= top;
    clip.max.y += padding;
    host.set_clip_rect(clip);
    host.visuals_mut().clip_rect_margin = 0.0;
    control_style(host.style_mut());
    host.spacing_mut().scroll.floating = true;
    host.spacing_mut().scroll.floating_allocated_width = 0.0;
    host.spacing_mut().scroll.bar_outer_margin = 0.0;
    let result = show(&mut host);
    let used = host.min_rect();
    // The bar occupies existing popup padding, not extra popup width.
    ui.advance_cursor_after_rect(used.with_max_x((used.right() - padding).max(used.left())));
    result
}

fn popup_content_clip(ui: &mut Ui, padding: f32) {
    let mut clip = ui.clip_rect();
    if egui::containers::menu::is_in_menu(ui) {
        clip.min.y -= padding;
    }
    clip.max.y += padding;
    ui.set_clip_rect(clip);
}

pub(crate) trait ScrollAreaStyle {
    fn show_popup_styled<R>(
        self,
        ui: &mut Ui,
        padding: f32,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> ScrollAreaOutput<R>;
    fn show_viewport_popup_styled<R>(
        self,
        ui: &mut Ui,
        padding: f32,
        content: impl FnOnce(&mut Ui, Rect) -> R,
    ) -> ScrollAreaOutput<R>;
    fn show_rows_popup_styled<R>(
        self,
        ui: &mut Ui,
        padding: f32,
        height: f32,
        count: usize,
        content: impl FnOnce(&mut Ui, Range<usize>) -> R,
    ) -> ScrollAreaOutput<R>;
    fn show_styled<R>(self, ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R)
    -> ScrollAreaOutput<R>;
    #[cfg(test)]
    fn show_rows_styled<R>(
        self,
        ui: &mut Ui,
        height: f32,
        count: usize,
        content: impl FnOnce(&mut Ui, Range<usize>) -> R,
    ) -> ScrollAreaOutput<R>;
    /// Virtual rows with scrolling top/bottom space, independent of the bar track.
    fn show_rows_padded_styled<R>(
        self,
        ui: &mut Ui,
        height: f32,
        count: usize,
        padding: [f32; 2],
        content: impl FnOnce(&mut Ui, Range<usize>) -> R,
    ) -> ScrollAreaOutput<R>;
    fn show_viewport_styled<R>(
        self,
        ui: &mut Ui,
        content: impl FnOnce(&mut Ui, Rect) -> R,
    ) -> ScrollAreaOutput<R>;
}

fn with_style<R>(
    ui: &mut Ui,
    show: impl FnOnce(&mut Ui, Arc<Style>) -> ScrollAreaOutput<R>,
) -> ScrollAreaOutput<R> {
    let original = ui.style().clone();
    // egui paints bars with the parent's widget visuals after laying out content.
    // Restore the content's style separately, without adding a scope or changing IDs.
    let widgets = &mut ui.visuals_mut().widgets;
    // Track and thumb hover share one opaque handle color. The scroll style
    // supplies idle opacity and preserves the tab strip's separate fade.
    let handle_color = crate::chrome::FOREGROUND;
    widgets.inactive.fg_stroke.color = handle_color;
    widgets.hovered.fg_stroke.color = handle_color;
    widgets.active.fg_stroke.color = handle_color;
    for visual in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        visual.corner_radius = egui::CornerRadius::same(u8::MAX);
    }
    let result = show(ui, original.clone());
    crate::wheel_input::record_scroll_area(ui, &result);
    ui.set_style(original);
    result
}

impl ScrollAreaStyle for ScrollArea {
    fn show_popup_styled<R>(
        self,
        ui: &mut Ui,
        padding: f32,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> ScrollAreaOutput<R> {
        popup_host(ui, padding, |host| {
            self.content_margin(egui::Margin {
                right: padding as i8,
                ..Default::default()
            })
            .show_styled(host, |ui| {
                popup_content_clip(ui, padding);
                content(ui)
            })
        })
    }

    fn show_viewport_popup_styled<R>(
        self,
        ui: &mut Ui,
        padding: f32,
        content: impl FnOnce(&mut Ui, Rect) -> R,
    ) -> ScrollAreaOutput<R> {
        popup_host(ui, padding, |host| {
            self.content_margin(egui::Margin {
                right: padding as i8,
                ..Default::default()
            })
            .show_viewport_styled(host, |ui, viewport| {
                popup_content_clip(ui, padding);
                content(ui, viewport)
            })
        })
    }

    fn show_rows_popup_styled<R>(
        self,
        ui: &mut Ui,
        padding: f32,
        height: f32,
        count: usize,
        content: impl FnOnce(&mut Ui, Range<usize>) -> R,
    ) -> ScrollAreaOutput<R> {
        popup_host(ui, padding, |host| {
            self.content_margin(egui::Margin {
                right: padding as i8,
                ..Default::default()
            })
            .show_viewport_styled(host, |ui, viewport| {
                popup_content_clip(ui, padding);
                let pitch = height + ui.spacing().item_spacing.y;
                ui.set_height((count as f32 * pitch - ui.spacing().item_spacing.y).max(0.0));
                let start =
                    (((viewport.top() - padding).max(0.0) / pitch).floor() as usize).min(count);
                let end = (((viewport.bottom() + padding) / pitch).ceil() as usize + 1).min(count);
                let origin = ui.max_rect().top();
                let rect = Rect::from_x_y_ranges(
                    ui.max_rect().x_range(),
                    origin + start as f32 * pitch..=origin + end as f32 * pitch,
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.skip_ahead_auto_ids(start);
                    content(ui, start..end)
                })
                .inner
            })
        })
    }

    fn show_styled<R>(
        self,
        ui: &mut Ui,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> ScrollAreaOutput<R> {
        with_style(ui, |ui, original| {
            self.show(ui, |ui| {
                ui.set_style(original);
                content(ui)
            })
        })
    }

    #[cfg(test)]
    fn show_rows_styled<R>(
        self,
        ui: &mut Ui,
        height: f32,
        count: usize,
        content: impl FnOnce(&mut Ui, Range<usize>) -> R,
    ) -> ScrollAreaOutput<R> {
        with_style(ui, |ui, original| {
            self.show_rows(ui, height, count, |ui, rows| {
                ui.set_style(original);
                content(ui, rows)
            })
        })
    }

    fn show_rows_padded_styled<R>(
        self,
        ui: &mut Ui,
        height: f32,
        count: usize,
        [top, bottom]: [f32; 2],
        content: impl FnOnce(&mut Ui, Range<usize>) -> R,
    ) -> ScrollAreaOutput<R> {
        let spacing = ui.spacing().item_spacing.y;
        let pitch = height + spacing;
        self.content_margin(egui::Margin::ZERO)
            .show_viewport_styled(ui, |ui, viewport| {
                ui.set_height((pitch * count as f32 - spacing).max(0.0) + top + bottom);
                // egui's ordinary show_rows assumes row zero starts at offset zero.
                // Subtract the leading space when virtualizing, or partial first rows
                // disappear one padding-height too early while scrolling.
                let start = (((viewport.top() - top).max(0.0) / pitch).floor() as usize).min(count);
                let end =
                    (((viewport.bottom() - top).max(0.0) / pitch).ceil() as usize + 1).min(count);
                let origin = ui.max_rect().top() + top;
                let rect = Rect::from_x_y_ranges(
                    ui.max_rect().x_range(),
                    (origin + start as f32 * pitch)..=(origin + end as f32 * pitch),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.skip_ahead_auto_ids(start);
                    content(ui, start..end)
                })
                .inner
            })
    }

    fn show_viewport_styled<R>(
        self,
        ui: &mut Ui,
        content: impl FnOnce(&mut Ui, Rect) -> R,
    ) -> ScrollAreaOutput<R> {
        with_style(ui, |ui, original| {
            self.show_viewport(ui, |ui, viewport| {
                ui.set_style(original);
                content(ui, viewport)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_end_padding_scrolls_out_without_masking_partial_rows() {
        use crate::chrome::MenuPopup as _;
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.global_style_mut(crate::chrome::style);
            context.set_pixels_per_point(density);
            for offset in [0.0, 12.0, 60.0] {
                let mut rows = Vec::new();
                let mut frame = Rect::NOTHING;
                for _ in 0..5 {
                    rows.clear();
                    let _ = context.run_ui(Default::default(), |ui| {
                        let opener = ui.button("Open");
                        frame = egui::Popup::menu(&opener)
                            .open(true)
                            .show_menu(|ui| {
                                ui.set_width(160.0);
                                ScrollArea::vertical()
                                    .max_height(80.0)
                                    .auto_shrink([false, false])
                                    .vertical_scroll_offset(offset)
                                    .show_rows_popup_styled(
                                        ui,
                                        3.0,
                                        crate::chrome::CONTROL_HEIGHT,
                                        20,
                                        |ui, indices| {
                                            for index in indices {
                                                let (rect, _) = ui.allocate_exact_size(
                                                    egui::vec2(
                                                        140.0,
                                                        crate::chrome::CONTROL_HEIGHT,
                                                    ),
                                                    egui::Sense::hover(),
                                                );
                                                rows.push((index, rect, ui.clip_rect()));
                                            }
                                        },
                                    );
                            })
                            .expect("menu")
                            .response
                            .rect;
                    });
                }
                let tolerance = 1.0 / density;
                if offset == 0.0 {
                    assert!((rows[0].1.top() - frame.top() - 3.0).abs() <= tolerance);
                } else {
                    let (_, row, clip) = rows
                        .iter()
                        .find(|(_, row, _)| row.top() < frame.top() && row.bottom() > frame.top())
                        .expect("partially visible leading row");
                    assert!(clip.top() <= frame.top() + tolerance);
                    assert!(row.intersect(*clip).height() > 0.0);
                }
                assert!(
                    rows.iter()
                        .all(|(_, _, clip)| clip.bottom() >= frame.bottom() - tolerance)
                );
            }
        }
    }

    #[test]
    fn popup_scrollbars_touch_the_border_without_moving_rows_or_vertical_ends() {
        for density in [1.0, 1.25, 2.0] {
            for padding in [4_i8, 6] {
                let context = crate::fonts::test_context();
                context.enable_accesskit();
                context.set_pixels_per_point(density);
                context.global_style_mut(crate::chrome::style);
                let mut output = egui::FullOutput::default();
                let mut frame = Rect::NOTHING;
                let mut row = Rect::NOTHING;
                let mut border = 0.0;
                for _ in 0..6 {
                    output = context.run_ui(egui::RawInput::default(), |ui| {
                        let opener = ui.button("Open");
                        let popup_frame = egui::Frame::popup(ui.style()).inner_margin(padding);
                        border = popup_frame.stroke.width;
                        frame = egui::Popup::menu(&opener)
                            .open(true)
                            .frame(popup_frame)
                            .show(|ui| {
                                ui.set_width(180.0);
                                ScrollArea::vertical()
                                    .max_height(80.0)
                                    .auto_shrink([false, true])
                                    .show_popup_styled(ui, f32::from(padding), |ui| {
                                        for index in 0..20 {
                                            let (_, bounds) = ui.allocate_space(egui::vec2(
                                                ui.available_width(),
                                                20.0,
                                            ));
                                            if index == 0 {
                                                row = bounds;
                                            }
                                        }
                                    });
                            })
                            .expect("popup")
                            .response
                            .rect;
                    });
                }
                let tree = output.platform_output.accesskit_update.expect("tree");
                let bounds = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.role() == egui::accesskit::Role::ScrollBar)
                    .expect("scrollbar")
                    .1
                    .bounds()
                    .expect("bar bounds");
                let bar = Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                );
                let tolerance = 1.5 / density;
                assert!(
                    (frame.right() - bar.right() - border).abs() <= tolerance,
                    "border: {frame:?} {bar:?}"
                );
                let inset = f32::from(padding) + border;
                assert!((frame.right() - row.right() - inset).abs() <= tolerance);
                assert!((bar.top() - frame.top() - inset).abs() <= tolerance);
                assert!((frame.bottom() - bar.bottom() - inset).abs() <= tolerance);
            }
        }
    }

    #[test]
    fn padded_rows_keep_partial_rows_and_scroll_padding_inside_the_viewport() {
        for density in [1.0, 1.25, 2.0] {
            for (height, top) in [(24.0, 0.0), (32.0, 8.0)] {
                for count in [0, 2, 10_000] {
                    let context = egui::Context::default();
                    context.set_pixels_per_point(density);
                    context.global_style_mut(crate::chrome::style);
                    let viewport =
                        Rect::from_min_max(egui::pos2(8.0, 32.0), egui::pos2(232.0, 276.0));
                    let total = height * count as f32 + top + 8.0;
                    let maximum = (total - viewport.height()).max(0.0);
                    for offset in [0.0, 31.0_f32.min(maximum), 1234.0_f32.min(maximum), maximum] {
                        let mut rows = Vec::new();
                        let mut measured = None;
                        for _ in 0..3 {
                            rows.clear();
                            let _ = context.run_ui(
                                egui::RawInput {
                                    screen_rect: Some(Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(240.0, 300.0),
                                    )),
                                    ..Default::default()
                                },
                                |ui| {
                                    let mut child =
                                        ui.new_child(egui::UiBuilder::new().max_rect(viewport));
                                    child.set_clip_rect(viewport);
                                    child.visuals_mut().clip_rect_margin = 0.0;
                                    child.spacing_mut().item_spacing.y = 0.0;
                                    let result = ScrollArea::vertical()
                                        .auto_shrink([false, false])
                                        .vertical_scroll_offset(offset)
                                        .show_rows_padded_styled(
                                            &mut child,
                                            height,
                                            count,
                                            [top, 8.0],
                                            |ui, range| {
                                                for index in range {
                                                    let response = ui.allocate_response(
                                                        egui::vec2(180.0, height),
                                                        egui::Sense::click(),
                                                    );
                                                    rows.push((
                                                        index,
                                                        response.rect,
                                                        ui.clip_rect(),
                                                    ));
                                                }
                                            },
                                        );
                                    measured = Some((result.content_size.y, result.state.offset.y));
                                },
                            );
                        }
                        let (content_height, actual_offset) =
                            measured.expect("laid out scroll area");
                        assert!(
                            (content_height - total).abs() <= 1.0 / density,
                            "content height: {content_height} vs {total}"
                        );
                        assert!((actual_offset - offset).abs() <= 1.0 / density);
                        assert!(rows.len() <= 13, "large lists remain virtualized");
                        if count == 0 {
                            assert!(rows.is_empty());
                            continue;
                        }
                        for index in 0..count {
                            let y = viewport.top() + top + index as f32 * height - offset;
                            if y < viewport.bottom() && y + height > viewport.top() {
                                let (_, rect, clip) = rows
                                    .iter()
                                    .find(|(row, _, _)| *row == index)
                                    .expect("every partially visible row must be laid out");
                                assert!((rect.top() - y).abs() <= 1.0 / density);
                                assert_eq!(clip.y_range(), viewport.y_range());
                            }
                        }
                        if maximum > 0.0 && offset == maximum {
                            let (_, last, _) = rows
                                .iter()
                                .find(|(index, _, _)| *index + 1 == count)
                                .expect("last virtual row");
                            assert!(
                                (viewport.bottom() - last.bottom() - 8.0).abs() <= 1.0 / density
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scrollbars_have_only_pill_handles_until_hovered_without_restyling_content() {
        for density in [1.0, 1.25, 2.0] {
            for (kind, horizontal) in [
                (0, false),
                (0, true),
                (1, false),
                (2, false),
                (2, true),
                (3, false),
                (3, true),
            ] {
                let context = egui::Context::default();
                context.global_style_mut(crate::chrome::style);
                if kind == 3 {
                    context.global_style_mut(control_style);
                }
                context.global_style_mut(|style| style.animation_time = 0.0);
                let mut pointer = None;
                let mut pressed = false;
                let mut render = |point: Option<egui::Pos2>, down: bool| {
                    let mut events = vec![];
                    if let Some(point) = point {
                        events.push(egui::Event::PointerMoved(point));
                        if pressed != down {
                            events.push(egui::Event::PointerButton {
                                pos: point,
                                button: egui::PointerButton::Primary,
                                pressed: down,
                                modifiers: egui::Modifiers::NONE,
                            });
                        }
                    } else if pointer.is_some() {
                        events.push(egui::Event::PointerGone);
                    }
                    pointer = point;
                    pressed = down;
                    context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(240.0, 180.0),
                            )),
                            events,
                            viewports: [(
                                egui::ViewportId::ROOT,
                                egui::ViewportInfo {
                                    native_pixels_per_point: Some(density),
                                    ..Default::default()
                                },
                            )]
                            .into_iter()
                            .collect(),
                            ..Default::default()
                        },
                        |ui| {
                            let original = ui.style().clone();
                            let area = ScrollArea::new([horizontal, !horizontal])
                                .auto_shrink([false, false]);
                            let content = |ui: &mut Ui| {
                                assert_eq!(
                                    ui.visuals().widgets,
                                    original.visuals.widgets,
                                    "content keeps button geometry"
                                );
                                ui.set_min_size(if horizontal {
                                    egui::vec2(720.0, 100.0)
                                } else {
                                    egui::vec2(100.0, 540.0)
                                });
                            };
                            match kind {
                                0 | 3 => {
                                    area.show_styled(ui, content);
                                }
                                1 => {
                                    area.show_rows_styled(ui, 18.0, 30, |ui, _| content(ui));
                                }
                                2 => {
                                    area.show_viewport_styled(ui, |ui, _| content(ui));
                                }
                                _ => unreachable!(),
                            }
                            assert_eq!(
                                ui.visuals().widgets,
                                original.visuals.widgets,
                                "siblings keep button geometry"
                            );
                        },
                    )
                };
                let bars = |output: &egui::FullOutput| {
                    output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect)
                                if rect.rect.size().min_elem() <= 5.0
                                    && rect.rect.size().max_elem() > 12.0 =>
                            {
                                Some(rect.clone())
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                };
                for _ in 0..3 {
                    render(None, false);
                }
                let idle = bars(&render(None, false));
                assert_eq!(idle[0].fill.a(), 0);
                let handle_color = crate::chrome::FOREGROUND;
                assert_eq!(
                    idle[1].fill,
                    handle_color.gamma_multiply(if kind == 3 { 0.15 } else { 0.3 })
                );
                let hovered_color = handle_color.gamma_multiply(if kind == 3 { 0.3 } else { 1.0 });
                assert!(
                    f32::from(idle[1].corner_radius.nw) >= idle[1].rect.size().min_elem() / 2.0
                );
                let output = render(Some(egui::pos2(80.0, 80.0)), false);
                let shapes = bars(&output);
                assert_eq!(shapes.len(), 2, "track and handle are painted");
                assert_eq!(
                    shapes[0].fill.a(),
                    0,
                    "hovering content does not show a track"
                );
                let handle = shapes[1].rect;
                let track = shapes[0].rect;
                let track_point = if horizontal {
                    egui::pos2(track.right() - 2.0, track.center().y)
                } else {
                    egui::pos2(track.center().x, track.bottom() - 2.0)
                };
                assert!(!handle.contains(track_point));
                let track_hover = bars(&render(Some(track_point), false));
                assert_eq!(
                    track_hover[1].fill, hovered_color,
                    "track hover shares the opaque handle color"
                );
                assert!(
                    if kind == 3 {
                        track_hover[0].fill.a() == 0
                    } else {
                        (102..=128).contains(&track_hover[0].fill.a())
                    },
                    "track remains legible over white content at 40-50% opacity"
                );
                for down in [false, true, false] {
                    let output = render(Some(handle.center()), down);
                    let shapes = bars(&output);
                    assert!(
                        if kind == 3 {
                            shapes[0].fill.a() == 0
                        } else {
                            shapes[0].fill.a() > 0
                        },
                        "interacting with the bar shows its track"
                    );
                    let handle = &shapes[1];
                    assert_eq!(
                        handle.fill, hovered_color,
                        "hover and press share the same opaque #ccc"
                    );
                    assert_eq!(output.pixels_per_point, density);
                    assert!(
                        f32::from(handle.corner_radius.nw) >= handle.rect.size().min_elem() / 2.0,
                        "handle has pill ends while hovered or dragged: {handle:?}"
                    );
                }
                render(Some(handle.center()), true);
                let outside = egui::pos2(80.0, 80.0);
                let dragging = bars(&render(Some(outside), true));
                assert_eq!(
                    dragging[1].fill, hovered_color,
                    "captured drag retains its hover color"
                );
                render(Some(outside), false);
                let released = bars(&render(Some(outside), false));
                assert_eq!(
                    released[1].fill, idle[1].fill,
                    "release restores idle opacity"
                );
            }
        }
    }
}
