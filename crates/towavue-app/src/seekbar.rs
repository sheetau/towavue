use crate::timeline_input;
use egui::{Context, Rect, Response};

mod precision;

pub(crate) const HIT_HEIGHT: f32 = 14.0;
const HOVER_ABOVE: f32 = 4.0;

#[cfg(test)]
pub fn show(
    context: &Context,
    status: Rect,
    progress: f32,
    parent: Option<egui::LayerId>,
    enabled: bool,
    allow_timeline: bool,
) -> (Response, Option<egui::Pos2>, bool) {
    let (response, drag) = show_drag(context, status, progress, parent, enabled, allow_timeline);
    let commit = if drag.released { drag.position } else { None };
    (response, commit, drag.open_timeline)
}

pub fn show_drag(
    context: &Context,
    status: Rect,
    progress: f32,
    parent: Option<egui::LayerId>,
    enabled: bool,
    allow_timeline: bool,
) -> (Response, timeline_input::Drag) {
    show_drag_with_direction(
        context,
        status,
        Progress::Continuous(progress),
        parent,
        enabled,
        allow_timeline,
        false,
    )
}

#[derive(Clone, Copy)]
pub enum Progress {
    Continuous(f32),
    Folder { value: f32, positions: usize },
}

impl Progress {
    pub fn folder(
        reading: Option<towavue_core::ReadingSettings>,
        index: usize,
        count: usize,
    ) -> Self {
        Self::Folder {
            value: crate::image_navigation::image_seek_progress(reading, index, count),
            positions: reading.map_or(count, |r| r.spread_count(count)),
        }
    }
    fn value(self) -> f32 {
        match self {
            Self::Continuous(p) | Self::Folder { value: p, .. } => p,
        }
    }
    fn snap(self, visual_ratio: f32, reversed: bool) -> f32 {
        match self {
            Self::Folder { positions, .. } if positions > 1 => {
                let logical = if reversed {
                    1.0 - visual_ratio
                } else {
                    visual_ratio
                };
                let snapped = item_index(logical, positions) as f32 / (positions - 1) as f32;
                if reversed { 1.0 - snapped } else { snapped }
            }
            _ => visual_ratio,
        }
    }
}

pub fn show_directed_drag(
    context: &Context,
    status: Rect,
    progress: Progress,
    parent: Option<egui::LayerId>,
    enabled: bool,
    reversed: bool,
) -> (Response, timeline_input::Drag) {
    show_drag_with_direction(context, status, progress, parent, enabled, false, reversed)
}

fn show_drag_with_direction(
    context: &Context,
    status: Rect,
    progress: Progress,
    parent: Option<egui::LayerId>,
    enabled: bool,
    allow_timeline: bool,
    reversed: bool,
) -> (Response, timeline_input::Drag) {
    let enabled = enabled && !crate::selection::edges_claimed(context);
    let density = context.pixels_per_point();
    let center = crate::chrome::lower_border_top(status.top(), density) + 0.5 / density;
    let paint = Rect::from_min_size(
        egui::pos2(status.left(), center - HIT_HEIGHT * 0.5),
        egui::vec2(status.width(), HIT_HEIGHT),
    );
    let mut hit_top = paint.top() - HOVER_ABOVE;
    if let Some((pass, bottom)) =
        context.data(|data| data.get_temp::<(u64, f32)>(egui::Id::new("media-scroll-bottom")))
        && pass == context.cumulative_pass_nr()
    {
        hit_top = hit_top.max(bottom).min(paint.bottom());
    }
    let hit = Rect::from_min_max(egui::pos2(status.left(), hit_top), paint.max);
    // Area rounds its origin. Keep the exact track center and hover extension at fractional DPI.
    let area_top = (hit_top * density).floor() / density;
    let area = egui::Area::new("compact-seek-bar".into());
    if let Some(parent) = parent {
        context.set_sublayer(parent, area.layer());
    }
    area.order(egui::Order::Middle)
        .interactable(enabled)
        .enabled(enabled)
        .movable(false)
        .fixed_pos(egui::pos2(status.left(), area_top))
        .constrain(false)
        .show(context, |ui| {
            let (id, _) = ui.allocate_space(egui::vec2(status.width(), hit.bottom() - area_top));
            let mut response = ui.interact(hit, id, egui::Sense::click_and_drag());
            // Expand only the upper hit area; keep the track and precision origin fixed.
            response.rect.min.y = paint.top();
            response.rect.max.y = paint.bottom();
            show_control(ui, response, progress, allow_timeline, reversed, None)
        })
        .inner
}

/// The same control within an existing card layer, without a separate Area or preview.
pub fn inline(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    progress: f32,
) -> (Response, timeline_input::Drag) {
    inline_directed(ui, rect, id, progress, false)
}

pub fn inline_directed(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    progress: f32,
    reversed: bool,
) -> (Response, timeline_input::Drag) {
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    show_control(
        ui,
        response,
        Progress::Continuous(progress),
        false,
        reversed,
        None,
    )
}

/// Folder refreshes invalidate gestures, while hover animation belongs to the tab card.
pub fn folder_position(
    ui: &egui::Ui,
    rect: Rect,
    id: egui::Id,
    progress: Progress,
    reversed: bool,
) -> (Response, timeline_input::Drag) {
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    show_control(
        ui,
        response,
        progress,
        false,
        reversed,
        Some(ui.layer_id().id.with("folder-position")),
    )
}

fn show_control(
    ui: &egui::Ui,
    response: Response,
    progress: Progress,
    allow_timeline: bool,
    reversed: bool,
    visual_id: Option<egui::Id>,
) -> (Response, timeline_input::Drag) {
    let context = ui.ctx();
    let rect = response.rect;
    let enabled = response.enabled();
    let value = progress.value();
    let drag = if allow_timeline {
        timeline_input::video_seek_drag(&response)
    } else {
        precision::adjust(
            &response,
            timeline_input::compact_seek_drag(&response),
            if reversed { 1.0 - value } else { value },
        )
    };
    // The app applies the committed seek after painting. Keep its position
    // for every pass of this release frame, without replaying the action.
    let frame = context.cumulative_frame_nr();
    let release = context.data_mut(|data| {
        let id = response.id.with("release-progress");
        if drag.released
            && let Some(position) = drag.position
        {
            data.insert_temp(id, (frame, compact_ratio(rect, position.x)));
        }
        data.get_temp::<(u64, f32)>(id)
            .filter(|(saved, _)| *saved == frame && enabled)
            .map(|(_, progress)| progress)
    });
    let preview = release.or_else(|| {
        drag.dragging
            .then(|| drag.position.map(|p| compact_ratio(rect, p.x)))
            .flatten()
    });
    let active = enabled
        && (response.hovered()
            || response.has_focus()
            || preview.is_some()
            || visual_id.is_some() && ui.rect_contains_pointer(response.interact_rect));
    let progress = preview
        .map(|p| progress.snap(p, reversed))
        .unwrap_or(if reversed { 1.0 - value } else { value });
    let animation = crate::media_preview::fade::transition(
        context,
        visual_id.unwrap_or(response.id).with("seek-expansion"),
        active,
    );
    let animation = if enabled { animation } else { 0.0 };
    if !enabled {
        crate::media_preview::fade::cancel(context, response.id.with("media-preview"));
    }
    let height = egui::lerp((1.0 / context.pixels_per_point())..=5.0, animation);
    // Grow the inset with the handle so its center and the progress endpoint
    // stay joined throughout entry and exit. Input keeps the fully expanded
    // travel, independent of animation timing.
    let radius = compact_radius(rect) * animation;
    let travel = rect.shrink2(egui::vec2(radius, 0.0));
    let track = Rect::from_center_size(rect.center(), egui::vec2(rect.width(), height));
    let x = egui::lerp(travel.x_range(), progress.clamp(0.0, 1.0));
    // Rounding rectangle edges separately can move an even-pixel track off the
    // half-pixel border axis while the circle stays centered on it.
    let fill = |rect, color| {
        ui.painter()
            .add(egui::epaint::RectShape::filled(rect, 0, color).with_round_to_pixels(false));
    };
    fill(
        track,
        if active {
            crate::chrome::track_color()
        } else {
            crate::chrome::border_color()
        },
    );
    if response.hovered()
        && !drag.dragging
        && !drag.released
        && let Some(pointer) = response.hover_pos()
    {
        fill(
            progress_rect(
                track,
                pointer.x.clamp(track.left(), track.right()),
                reversed,
            ),
            crate::chrome::foreground_color().gamma_multiply(0.25),
        );
    }
    fill(
        progress_rect(track, x, reversed),
        crate::chrome::foreground_color(),
    );
    if active || animation > 0.0 {
        ui.painter().circle_filled(
            egui::pos2(x, rect.center().y),
            radius,
            crate::chrome::foreground_color(),
        );
    }
    (
        response.on_hover_cursor(egui::CursorIcon::PointingHand),
        drag,
    )
}

fn progress_rect(track: Rect, x: f32, reversed: bool) -> Rect {
    if reversed {
        Rect::from_min_max(egui::pos2(x, track.top()), track.max)
    } else {
        Rect::from_min_max(track.min, egui::pos2(x, track.bottom()))
    }
}

pub fn directed_ratio(rect: Rect, x: f32, reversed: bool) -> f32 {
    let ratio = compact_ratio(rect, x);
    if reversed { 1.0 - ratio } else { ratio }
}

pub fn value_input(
    response: &Response,
    label: &str,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    enabled: bool,
) -> Option<f64> {
    directed_value_input(response, label, value, range, step, enabled, false)
}

pub fn directed_value_input(
    response: &Response,
    label: &str,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    enabled: bool,
    reversed: bool,
) -> Option<f64> {
    use egui::accesskit::{Action, ActionData, Orientation, TreeId};
    if enabled {
        crate::tab_focus::observe_pointer_control(
            response,
            ("media-value", response.layer_id.id, label),
        );
    }
    if response.has_focus() {
        response
            .ctx
            .data_mut(|data| data.insert_temp(egui::Id::new("seek-value-control"), response.id));
    }
    let enabled = enabled && response.enabled() && !egui::Popup::is_any_open(&response.ctx);
    let value = value.clamp(*range.start(), *range.end());
    response.widget_info(|| egui::WidgetInfo::slider(enabled, value, label));
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_orientation(Orientation::Horizontal);
        node.set_min_numeric_value(*range.start());
        node.set_max_numeric_value(*range.end());
        node.set_numeric_value_step(step);
        if enabled {
            node.add_action(Action::SetValue);
            if value < *range.end() {
                node.add_action(Action::Increment);
            }
            if value > *range.start() {
                node.add_action(Action::Decrement);
            }
        }
    });
    if !enabled {
        return None;
    }
    let focused = response.has_focus();
    if focused {
        response.ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    let mut target = value;
    let mut keyboard_value = false;
    response.ctx.input_mut(|input| {
        input.events.retain(|event| {
            let next = match event {
                egui::Event::AccessKitActionRequest(request)
                    if request.target_tree == TreeId::ROOT
                        && request.target_node == response.id.accesskit_id() =>
                {
                    match (&request.action, &request.data) {
                        (Action::SetValue, Some(ActionData::NumericValue(value)))
                            if value.is_finite() =>
                        {
                            *value
                        }
                        (Action::Increment, _) => target + step,
                        (Action::Decrement, _) => target - step,
                        _ => return true,
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if focused && *modifiers == egui::Modifiers::NONE => {
                    let next = match key {
                        egui::Key::ArrowLeft => target + if reversed { step } else { -step },
                        egui::Key::ArrowRight => target + if reversed { -step } else { step },
                        egui::Key::Home => *range.start(),
                        egui::Key::End => *range.end(),
                        _ => return true,
                    };
                    keyboard_value = true;
                    next
                }
                _ => return true,
            };
            target = next.clamp(*range.start(), *range.end());
            false
        })
    });
    if keyboard_value {
        // The first focused frame may not yet have installed egui's focus-lock filter.
        response
            .ctx
            .memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    if target == value {
        return None;
    }
    // A direct value change supersedes a pending pointer gesture, including its later release.
    timeline_input::cancel(&response.ctx);
    Some(target)
}

pub fn has_value_focus(context: &Context) -> bool {
    context
        .data(|data| data.get_temp::<egui::Id>(egui::Id::new("seek-value-control")))
        .is_some_and(|id| context.memory(|memory| memory.has_focus(id)))
}

pub fn ratio(rect: Rect, x: f32) -> f32 {
    ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0)
}

fn compact_radius(rect: Rect) -> f32 {
    (rect.width() * 0.5).clamp(0.0, 6.5)
}

fn compact_travel(rect: Rect) -> Rect {
    rect.shrink2(egui::vec2(compact_radius(rect), 0.0))
}

pub fn compact_ratio(rect: Rect, x: f32) -> f32 {
    let travel = compact_travel(rect);
    ((x - travel.left()) / travel.width().max(f32::EPSILON)).clamp(0.0, 1.0)
}

pub fn preview_tooltip(response: &Response, ratio: f32) -> crate::media_preview::Preview {
    crate::media_preview::Preview::seek(response, ratio)
}

pub fn item_index(ratio: f32, count: usize) -> usize {
    (ratio.clamp(0.0, 1.0) * count.saturating_sub(1) as f32).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_seek_geometry_joins_progress_and_handle_through_entry_and_exit() {
        for density in [1.0, 1.25, 2.0] {
            for width in [8.0, 160.0, 500.0] {
                for progress in [0.0, 0.1, 0.5, 0.9, 1.0] {
                    for (inline, reversed) in
                        [(false, false), (false, true), (true, false), (true, true)]
                    {
                        let context = Context::default();
                        context.set_pixels_per_point(density);
                        let status =
                            Rect::from_min_size(egui::pos2(0.0, 270.0), egui::vec2(width, 30.0));
                        let center = std::cell::Cell::new(0.0);
                        let frame = |time, hover| {
                            context.run_ui(
                                egui::RawInput {
                                    time: Some(time),
                                    screen_rect: Some(Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(500.0, 300.0),
                                    )),
                                    events: vec![egui::Event::PointerMoved(egui::pos2(
                                        width * 0.5,
                                        if hover { 263.5 } else { 200.0 },
                                    ))],
                                    ..Default::default()
                                },
                                |ui| {
                                    let (response, drag) = if inline {
                                        inline_directed(
                                            ui,
                                            Rect::from_center_size(
                                                egui::pos2(width * 0.5, 270.0),
                                                egui::vec2(width, HIT_HEIGHT),
                                            ),
                                            "inline animation".into(),
                                            progress,
                                            reversed,
                                        )
                                    } else {
                                        show_drag_with_direction(
                                            &context,
                                            status,
                                            Progress::Continuous(progress),
                                            None,
                                            true,
                                            false,
                                            reversed,
                                        )
                                    };
                                    center.set(response.rect.center().y);
                                    assert_eq!(response.rect.height(), 14.0);
                                    assert!(!drag.released && !drag.dragging);
                                    if time >= 1.06 {
                                        assert_eq!(response.hovered(), hover);
                                    }
                                },
                            )
                        };
                        frame(0.0, false);
                        frame(0.1, false);
                        frame(1.0, true);
                        for (time, expansion, hover) in [
                            (1.03, 0.25, true),
                            (1.06, 0.5, true),
                            (1.09, 0.75, true),
                            (1.2, 1.0, true),
                            (2.0, 1.0, false),
                            (2.03, 0.75, false),
                            (2.06, 0.5, false),
                            (2.09, 0.25, false),
                        ] {
                            let output = frame(time, hover);
                            let circle = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Circle(circle) => Some(circle),
                                    _ => None,
                                })
                                .expect("animated handle");
                            let radius = (width * 0.5_f32).min(6.5) * expansion;
                            assert!((circle.radius - radius).abs() < 0.001);
                            let value = if reversed { 1.0 - progress } else { progress };
                            assert!(
                                (circle.center.x - (radius + (width - 2.0 * radius) * value)).abs()
                                    < 0.001
                            );
                            assert_eq!(circle.center.y, center.get());
                            assert!(
                                circle.center.x - circle.radius >= -0.001
                                    && circle.center.x + circle.radius <= width + 0.001
                            );
                            let played = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Rect(shape)
                                        if shape.fill == crate::chrome::foreground_color() =>
                                    {
                                        Some(shape.rect)
                                    }
                                    _ => None,
                                })
                                .expect("progress line");
                            assert_eq!(
                                if reversed {
                                    played.left()
                                } else {
                                    played.right()
                                },
                                circle.center.x,
                                "progress and handle stay joined"
                            );
                            assert_eq!(played.center().y, center.get());
                            assert!(
                                (played.height()
                                    - ((1.0 / density) * (1.0 - expansion) + 5.0 * expansion))
                                    .abs()
                                    < 0.001
                            );
                            let track = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Rect(shape)
                                        if [
                                            crate::chrome::track_color(),
                                            crate::chrome::border_color(),
                                        ]
                                        .contains(&shape.fill) =>
                                    {
                                        Some(shape.rect)
                                    }
                                    _ => None,
                                })
                                .expect("background track");
                            assert_eq!(track.x_range(), status.x_range());
                        }
                        let output = frame(2.2, false);
                        assert!(
                            !output
                                .shapes
                                .iter()
                                .any(|shape| matches!(shape.shape, egui::Shape::Circle(_)))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn hover_progress_is_between_background_and_playback_without_committing() {
        for density in [1.0, 1.25, 2.0] {
            for value in [0.0, 0.25, 1.0] {
                for (pointer, enabled, hover) in [
                    (egui::pos2(0.0, 270.0), true, true),
                    (egui::pos2(350.0, 270.0), true, true),
                    (egui::pos2(500.0, 270.0), true, true),
                    (egui::pos2(350.0, 260.0), true, true),
                    (egui::pos2(350.0, 252.0), true, false),
                    (egui::pos2(350.0, 284.0), true, false),
                    (egui::pos2(350.0, 200.0), true, false),
                    (egui::pos2(350.0, 270.0), false, false),
                ] {
                    let context = Context::default();
                    context.set_pixels_per_point(density);
                    let status =
                        Rect::from_min_max(egui::pos2(0.0, 270.0), egui::pos2(500.0, 300.0));
                    let mut output = egui::FullOutput::default();
                    for frame in 0..5 {
                        output = context.run_ui(
                            egui::RawInput {
                                time: Some(f64::from(frame)),
                                screen_rect: Some(Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(500.0, 300.0),
                                )),
                                events: vec![egui::Event::PointerMoved(pointer)],
                                ..Default::default()
                            },
                            |_| {
                                let (response, commit, open) =
                                    show(&context, status, value, None, enabled, true);
                                assert!(commit.is_none() && !open);
                                // Area positions align to physical pixels at fractional density.
                                assert!(
                                    (response.rect.center().y - status.top()).abs()
                                        <= 1.0 / density
                                );
                                assert_eq!(response.rect.top() - response.interact_rect.top(), 4.0);
                                assert_eq!(response.rect.bottom(), response.interact_rect.bottom());
                                assert_eq!(response.interact_rect.height(), 18.0);
                            },
                        );
                    }
                    let rectangles: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect) => Some(rect),
                            _ => None,
                        })
                        .collect();
                    let preview = rectangles.iter().position(|rect| {
                        rect.fill == crate::chrome::foreground_color().gamma_multiply(0.25)
                    });
                    assert_eq!(
                        preview.is_some(),
                        hover,
                        "pointer {pointer:?}, enabled {enabled}, density {density}, value {value}"
                    );
                    if let Some(index) = preview {
                        let track = rectangles[index - 1];
                        let preview = rectangles[index];
                        let played = rectangles[index + 1];
                        assert_eq!(track.fill, crate::chrome::track_color());
                        assert_eq!(track.rect.x_range(), status.x_range());
                        assert_eq!(played.fill, crate::chrome::foreground_color());
                        assert_eq!(preview.rect.left(), track.rect.left());
                        assert_eq!(
                            preview.rect.right(),
                            pointer.x.clamp(track.rect.left(), track.rect.right())
                        );
                        assert_eq!(preview.rect.y_range(), track.rect.y_range());
                        assert_eq!(played.rect.right(), 6.5 + 487.0 * value);
                        assert_eq!(played.rect.y_range(), preview.rect.y_range());
                    }
                }
            }
        }
    }

    #[test]
    fn seek_drag_keeps_the_thumbnail_and_time_visible_without_hover() {
        for allow_timeline in [false, true] {
            let context = crate::fonts::test_context();
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0));
            let status = Rect::from_min_size(egui::pos2(0.0, 270.0), egui::vec2(500.0, 30.0));
            let start = egui::pos2(80.0, 270.0);
            let end = egui::pos2(360.0, 270.0);
            let button = |position, pressed| egui::Event::PointerButton {
                pos: position,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            let frame = |events, enabled| {
                let mut visible = false;
                let mut commit = None;
                let mut dragging = false;
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |_| {
                        let (response, drag) =
                            show_drag(&context, status, 0.2, None, enabled, allow_timeline);
                        dragging = drag.dragging;
                        let mut other = response.clone();
                        other.id = response.id.with("unrelated-widget");
                        assert!(!timeline_input::is_dragging(&other));
                        if drag.released {
                            commit = drag.position;
                        }
                        visible = preview_tooltip(&response, 0.7)
                            .show(|ui| {
                                ui.allocate_space(egui::vec2(160.0, 90.0));
                                ui.monospace("00:21");
                            })
                            .is_some();
                    },
                );
                if dragging {
                    assert!(!output.shapes.iter().any(|shape| matches!(
                        &shape.shape,
                        egui::Shape::Rect(rect) if rect.fill == crate::chrome::foreground_color().gamma_multiply(0.25)
                    )), "dragging must suppress pointer hover progress");
                }
                (visible, commit)
            };
            frame(vec![], true);
            frame(vec![], true);
            frame(
                vec![egui::Event::PointerMoved(start), button(start, true)],
                true,
            );
            assert!(
                !frame(vec![], true).0,
                "press alone does not force a tooltip"
            );
            assert!(
                frame(vec![egui::Event::PointerMoved(end)], true).0,
                "owned drag must show thumbnail and time outside the track"
            );
            assert!(
                frame(
                    vec![egui::Event::PointerMoved(egui::pos2(360.0, 180.0))],
                    true
                )
                .0,
                "precision drag retains its preview above the track"
            );
            assert!(frame(vec![], true).0, "holding the drag keeps the preview");
            assert!(
                !frame(vec![], false).0,
                "disabled input cancels the drag preview"
            );
            assert_eq!(frame(vec![button(end, false)], true).1, None);
        }
    }

    #[test]
    fn release_paints_the_committed_position_across_discarded_passes() {
        for density in [1.0, 1.25, 2.0] {
            for allow_timeline in [false, true] {
                for discard in [false, true] {
                    for batched in [false, true] {
                        let context = Context::default();
                        let screen =
                            Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0));
                        let status =
                            Rect::from_min_size(egui::pos2(0.0, 270.0), egui::vec2(500.0, 30.0));
                        let start = egui::pos2(100.0, 270.0);
                        let end = egui::pos2(400.0, 270.0);
                        let button = |pos, pressed| egui::Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: egui::Modifiers::NONE,
                        };
                        let frame = |events, progress, discard| {
                            let mut commits = Vec::new();
                            let mut input = egui::RawInput {
                                time: Some(context.cumulative_frame_nr() as f64),
                                screen_rect: Some(screen),
                                events,
                                ..Default::default()
                            };
                            input
                                .viewports
                                .get_mut(&egui::ViewportId::ROOT)
                                .expect("viewport")
                                .native_pixels_per_point = Some(density);
                            let output = context.run_ui(input, |_| {
                                let (_, commit, open) =
                                    show(&context, status, progress, None, true, allow_timeline);
                                assert!(!open);
                                commits.extend(commit);
                                if discard && context.current_pass_index() == 0 {
                                    context.request_discard(
                                        "seek release paint survives another pass",
                                    );
                                }
                            });
                            assert_eq!(output.pixels_per_point, density);
                            (commits, output)
                        };
                        frame(vec![], 0.2, false);
                        frame(vec![], 0.2, false);
                        let events = if batched {
                            vec![
                                egui::Event::PointerMoved(end),
                                button(end, true),
                                button(end, false),
                            ]
                        } else {
                            assert!(
                                frame(
                                    vec![egui::Event::PointerMoved(start), button(start, true)],
                                    0.2,
                                    false
                                )
                                .0
                                .is_empty()
                            );
                            assert!(
                                frame(vec![egui::Event::PointerMoved(end)], 0.2, false)
                                    .0
                                    .is_empty()
                            );
                            vec![button(end, false)]
                        };
                        let (commits, output) = frame(events, 0.2, discard);
                        assert_eq!(commits, vec![end], "one committed action");
                        let assert_position = |output: &egui::FullOutput, progress: f32| {
                            let circle = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Circle(circle) => Some(circle),
                                    _ => None,
                                })
                                .expect("seek handle");
                            assert!(
                                (circle.center.x
                                    - (circle.radius + (500.0 - 2.0 * circle.radius) * progress))
                                    .abs()
                                    < 0.001,
                                "release must paint the committed value at the current expansion"
                            );
                            let played = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Rect(rect)
                                        if rect.fill == crate::chrome::foreground_color() =>
                                    {
                                        Some(rect)
                                    }
                                    _ => None,
                                })
                                .expect("played track");
                            assert!((played.rect.right() - circle.center.x).abs() < 0.001);
                        };
                        let committed = (end.x - 6.5) / 487.0;
                        assert_position(&output, committed);
                        let (commits, output) = frame(vec![], committed, false);
                        assert!(commits.is_empty());
                        assert_position(&output, committed);
                        let (commits, output) = frame(vec![], 0.2, false);
                        assert!(commits.is_empty());
                        assert_position(&output, 0.2);
                    }
                }
            }
        }
    }

    #[test]
    fn compact_endpoints_match_handle_centers_without_changing_timeline_coordinates() {
        let rect = Rect::from_min_max(egui::pos2(20.0, 10.0), egui::pos2(220.0, 22.0));
        for (x, expected) in [
            (0.0, 0.0),
            (20.0, 0.0),
            (24.0, 0.0),
            (120.0, 0.5),
            (216.0, 1.0),
            (220.0, 1.0),
            (240.0, 1.0),
        ] {
            assert_eq!(compact_ratio(rect, x), expected);
        }
        assert_eq!(ratio(rect, 24.0), 0.02);
        for width in [0.0, 1.0, 4.0, 8.0, 8.25, 8.5, 16.0, 500.0] {
            let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 12.0));
            let travel = compact_travel(rect);
            assert!(travel.width() >= 0.0);
            assert!(compact_ratio(rect, 0.0).is_finite());
            for value in [0.0, 0.5, 1.0] {
                let x = egui::lerp(travel.x_range(), value);
                assert!(x - compact_radius(rect) >= 0.0);
                assert!(x + compact_radius(rect) <= width);
                if travel.width() > 0.0 {
                    assert!((compact_ratio(rect, x) - value).abs() < 0.00001);
                }
            }
        }
    }

    #[test]
    fn compact_handle_stays_inside_while_idle_progress_uses_full_width() {
        for density in [1.0, 1.25, 2.0] {
            for value in [0.0, 0.5, 1.0] {
                for active in [false, true] {
                    let context = Context::default();
                    let status =
                        Rect::from_min_max(egui::pos2(0.0, 270.0), egui::pos2(500.0, 300.0));
                    let mut output = egui::FullOutput::default();
                    for frame in 0..5 {
                        let mut input = egui::RawInput {
                            time: Some(frame as f64),
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(500.0, 300.0),
                            )),
                            events: vec![egui::Event::PointerMoved(egui::pos2(
                                250.0,
                                if active { 270.0 } else { 100.0 },
                            ))],
                            ..Default::default()
                        };
                        input
                            .viewports
                            .get_mut(&egui::ViewportId::ROOT)
                            .expect("viewport")
                            .native_pixels_per_point = Some(density);
                        output = context.run_ui(input, |_| {
                            show(&context, status, value, None, true, false);
                        });
                    }
                    let circle = output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Circle(circle) => Some(circle),
                        _ => None,
                    });
                    let played = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect)
                                if rect.fill == crate::chrome::foreground_color() =>
                            {
                                Some(rect.rect)
                            }
                            _ => None,
                        })
                        .expect("progress line");
                    if active {
                        let circle = circle.expect("hover handle");
                        assert_eq!(played.right(), circle.center.x);
                        assert_eq!(circle.center.x, 6.5 + 487.0 * value);
                        assert!(circle.center.x - circle.radius >= 0.0);
                        assert!(circle.center.x + circle.radius <= 500.0);
                        let hit =
                            Rect::from_min_max(egui::pos2(0.0, 264.0), egui::pos2(500.0, 276.0));
                        assert!((compact_ratio(hit, circle.center.x) - value).abs() < 0.00001);
                    } else {
                        assert!(circle.is_none());
                        assert_eq!(played.right(), 500.0 * value);
                        let track = output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Rect(rect)
                                    if rect.fill == crate::chrome::border_color() =>
                                {
                                    Some(rect.rect)
                                }
                                _ => None,
                            })
                            .expect("idle track");
                        assert_eq!(track.x_range(), status.x_range());
                        assert!((track.height() * density - 1.0).abs() < 0.0001);
                    }
                }
            }
        }
    }

    #[test]
    fn direct_value_cancels_pending_pointer_release() {
        let context = Context::default();
        context.enable_accesskit();
        let status = Rect::from_min_max(egui::pos2(0.0, 270.0), egui::pos2(500.0, 300.0));
        let frame = |events| {
            let mut result = None;
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    let (response, commit, _) = show(&context, status, 0.25, None, true, false);
                    let value = value_input(&response, "Position", 25.0, 0.0..=100.0, 5.0, true);
                    result = Some((response, commit, value));
                },
            );
            result.expect("seek response")
        };
        frame(vec![]);
        let (response, _, _) = frame(vec![]);
        let origin = response.rect.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: origin,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(origin), button(true)]);
        assert!(timeline_input::is_active(&context));
        let (_, _, value) = frame(vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: response.id.accesskit_id(),
                data: Some(egui::accesskit::ActionData::NumericValue(50.0)),
            },
        )]);
        assert_eq!(value, Some(50.0));
        assert!(!timeline_input::is_active(&context));
        let (_, commit, value) = frame(vec![button(false)]);
        assert!(commit.is_none());
        assert!(value.is_none());
    }

    #[test]
    fn seek_coordinates_clamp_and_cover_first_and_last_folder_items() {
        let rect = Rect::from_min_max(egui::pos2(20.0, 10.0), egui::pos2(220.0, 22.0));
        assert_eq!(ratio(rect, -20.0), 0.0);
        assert_eq!(ratio(rect, 120.0), 0.5);
        assert_eq!(ratio(rect, 300.0), 1.0);
        assert_eq!(item_index(0.0, 5), 0);
        assert_eq!(item_index(0.5, 5), 2);
        assert_eq!(item_index(1.0, 5), 4);
        assert_eq!(item_index(1.0, 1), 0);
    }
}

#[cfg(test)]
#[test]
fn compact_seek_hit_area_yields_to_current_media_scrollbars() {
    let context = crate::fonts::test_context();
    let status = Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(400.0, 30.0));
    for present in [true, false] {
        for _ in 0..3 {
            let _ = context.run_ui(egui::RawInput::default(), |ui| {
                if present {
                    let pass = ui.ctx().cumulative_pass_nr();
                    ui.data_mut(|data| {
                        data.insert_temp(egui::Id::new("media-scroll-bottom"), (pass, 92.0_f32))
                    });
                }
                let (response, _) = show_drag(&context, status, 0.5, None, true, false);
                assert_eq!(
                    response.rect.center().y,
                    status.top() - 0.5,
                    "track stays centered on the border pixel"
                );
                assert_eq!(
                    response.interact_rect.top(),
                    if present { 92.0 } else { 88.5 }
                );
            });
        }
    }
}
