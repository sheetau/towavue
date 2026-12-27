use egui::{Context, Event, Id, Pos2, Response};

mod native;
pub use native::{prepare_native_input, record_scroll_area};

#[derive(Clone, Default)]
struct Position {
    frame: Option<u64>,
    start: Option<Pos2>,
    end: Option<Pos2>,
}

pub fn begin_frame(context: &Context) {
    let frame = context.cumulative_frame_nr();
    let end = context.input(|input| input.pointer.hover_pos());
    context.data_mut(|data| {
        let position = data.get_temp_mut_or_default::<Position>(Id::new("wheel-position"));
        if position.frame != Some(frame) {
            position.start = position.end;
            position.end = end;
            position.frame = Some(frame);
        }
    });
}

pub fn volume_deltas(
    context: &Context,
    targets: &[Response],
    audio_list: Option<egui::Rect>,
) -> Vec<f32> {
    positioned_events(context)
        .into_iter()
        .filter_map(|(position, event)| match event {
            Event::MouseWheel {
                unit,
                delta,
                modifiers,
                phase: egui::TouchPhase::Move,
            } if position.is_some_and(|pos| {
                let in_list = audio_list.is_some_and(|rect| rect.contains(pos));
                let allowed = if in_list {
                    modifiers.ctrl && !modifiers.shift && !modifiers.alt && !modifiers.mac_cmd
                } else {
                    modifiers.is_none()
                };
                allowed
                    && targets.iter().any(|target| {
                        target.enabled()
                            && target.interact_rect.contains(pos)
                            && context.layer_id_at(pos) == Some(target.layer_id)
                    })
            }) =>
            {
                Some(
                    delta.y
                        / if unit == egui::MouseWheelUnit::Point {
                            50.0
                        } else {
                            1.0
                        },
                )
            }
            _ => None,
        })
        .collect()
}

pub fn tab_volume_deltas(context: &Context, target: &Response) -> Vec<f32> {
    if egui::Popup::is_any_open(context)
        || context.input(|input| {
            input.pointer.any_down()
                || input.events.iter().any(|event| {
                    matches!(
                        event,
                        Event::PointerButton { pressed: true, .. } | Event::WindowFocused(false)
                    )
                })
        })
    {
        return Vec::new();
    }
    native::record_volume_target(context, target);
    volume_deltas(context, std::slice::from_ref(target), None)
        .into_iter()
        .filter(|delta| delta.is_finite() && *delta != 0.0)
        .collect()
}

/// Timeline scrolling follows the pointer position of each native event, not
/// the pointer's final location after a batch. Alt zoom uses raw detents;
/// ordinary scrolling respects Windows line/page preferences.
pub fn timeline_events(
    context: &Context,
    rect: egui::Rect,
    layer: egui::LayerId,
) -> Vec<(Pos2, f64, bool)> {
    if context.input(|input| {
        !input.focused
            || input.pointer.any_down()
            || input.events.iter().any(|event| {
                matches!(
                    event,
                    Event::PointerButton { pressed: true, .. } | Event::WindowFocused(false)
                )
            })
    }) {
        return Vec::new();
    }
    positioned_events(context)
        .into_iter()
        .filter_map(|(position, event)| {
            let point = position.filter(|point| {
                rect.contains(*point) && context.layer_id_at(*point) == Some(layer)
            })?;
            let event = native::scroll_event(context, event, rect.size());
            let Event::MouseWheel {
                unit,
                delta,
                modifiers,
                phase: egui::TouchPhase::Move,
            } = event
            else {
                return None;
            };
            if modifiers.ctrl || modifiers.shift || modifiers.mac_cmd {
                return None;
            }
            let scale = match unit {
                egui::MouseWheelUnit::Point => 1.0,
                egui::MouseWheelUnit::Line => {
                    context.options(|options| options.input_options.line_scroll_speed)
                }
                egui::MouseWheelUnit::Page => rect.width(),
            };
            let delta =
                f64::from(if delta.y != 0.0 { delta.y } else { delta.x }) * f64::from(scale);
            (delta.is_finite() && delta != 0.0).then_some((point, delta, modifiers.alt))
        })
        .collect()
}

pub enum ViewWheel {
    Zoom(f32),
    Pan(egui::Vec2),
}

pub fn image_events(context: &Context, target: &Response) -> Vec<(Pos2, ViewWheel)> {
    view_events_filtered(context, target, true, |_| true)
}

pub fn video_zoom_events(context: &Context, target: &Response) -> Vec<(Pos2, f32)> {
    view_events_filtered(context, target, false, |modifiers| {
        modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd
    })
    .into_iter()
    .filter_map(|(position, event)| match event {
        ViewWheel::Zoom(factor) => Some((position, factor)),
        ViewWheel::Pan(_) => None,
    })
    .collect()
}

fn view_events_filtered(
    context: &Context,
    target: &Response,
    include_scroll: bool,
    allowed: impl Fn(egui::Modifiers) -> bool,
) -> Vec<(Pos2, ViewWheel)> {
    if !target.enabled()
        || context.input(|input| {
            input
                .events
                .iter()
                .any(|event| matches!(event, Event::WindowFocused(false)))
        })
    {
        return Vec::new();
    }
    let focused = context.input(|input| input.focused);
    let gesture_allowed = focused && context.input(|input| allowed(input.modifiers));
    if let Some(touch) = context.input(|input| input.multi_touch()) {
        return context
            .input(|input| input.pointer.hover_pos())
            .filter(|_| gesture_allowed && target.hovered() && touch.zoom_delta != 1.0)
            .map(|position| (position, ViewWheel::Zoom(touch.zoom_delta)))
            .into_iter()
            .collect();
    }
    if context.input(|input| {
        input.pointer.any_down()
            || input
                .events
                .iter()
                .any(|event| matches!(event, Event::PointerButton { pressed: true, .. }))
    }) {
        return Vec::new();
    }
    let options = context.options(|options| options.input_options);
    let page_height = context.input(|input| input.viewport_rect().height());
    positioned_events(context)
        .into_iter()
        .filter_map(|(position, event)| {
            let position = position.filter(|pos| {
                target.interact_rect.contains(*pos)
                    && context.layer_id_at(*pos) == Some(target.layer_id)
            })?;
            let event = native::scroll_event(context, event, target.rect.size());
            let action = match event {
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    phase: egui::TouchPhase::Move,
                } => {
                    let points = match unit {
                        egui::MouseWheelUnit::Point => 1.0,
                        egui::MouseWheelUnit::Line => options.line_scroll_speed,
                        egui::MouseWheelUnit::Page => page_height,
                    };
                    if modifiers.matches_any(options.zoom_modifier) && allowed(modifiers) {
                        ViewWheel::Zoom(
                            (options.scroll_zoom_speed * points * (delta.x + delta.y)).exp(),
                        )
                    } else if include_scroll
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.mac_cmd
                    {
                        ViewWheel::Pan(if modifiers.shift {
                            egui::vec2(delta.x + delta.y, 0.0) * points
                        } else {
                            delta * points
                        })
                    } else {
                        return None;
                    }
                }
                Event::Zoom(factor) if gesture_allowed => ViewWheel::Zoom(factor),
                _ => return None,
            };
            match action {
                ViewWheel::Zoom(1.0) => None,
                _ => Some((position, action)),
            }
        })
        .collect()
}

fn positioned_events(context: &Context) -> Vec<(Option<Pos2>, Event)> {
    begin_frame(context);
    let mut position = context.data(|data| {
        data.get_temp::<Position>(Id::new("wheel-position"))
            .and_then(|position| position.start)
    });
    let events = native::original_events(context);
    let mut result = Vec::new();
    for event in events {
        match event {
            Event::PointerMoved(pos) | Event::PointerButton { pos, .. } => position = Some(pos),
            Event::PointerGone | Event::WindowFocused(false) => position = None,
            Event::MouseWheel { .. } | Event::Zoom(_) => result.push((position, event)),
            _ => {}
        }
    }
    result
}

// The guide scrolls immediately and Filmstrip integrates its own motion.
// Return Windows-adjusted distances without egui's smoothing tail.
pub fn direct_scroll_distances(
    ui: &egui::Ui,
    rect: egui::Rect,
    enabled: bool,
) -> Option<impl Iterator<Item = f32>> {
    let events = scroll_events(ui, rect, enabled)?;
    let line = ui
        .ctx()
        .options(|options| options.input_options.line_scroll_speed);
    Some(events.into_iter().filter_map(move |event| {
        let Event::MouseWheel {
            unit,
            delta,
            phase: egui::TouchPhase::Move,
            ..
        } = event
        else {
            return None;
        };
        let points = match unit {
            egui::MouseWheelUnit::Point => delta,
            egui::MouseWheelUnit::Line => delta * line,
            egui::MouseWheelUnit::Page => delta * rect.size(),
        };
        let distance = -points.x - points.y;
        (distance.is_finite() && distance != 0.).then_some(distance)
    }))
}

fn scroll_events(ui: &egui::Ui, rect: egui::Rect, enabled: bool) -> Option<Vec<Event>> {
    let context = ui.ctx();
    if !enabled
        || !ui.is_enabled()
        || egui::Popup::is_any_open(context)
        || context.input(|input| {
            input.pointer.any_down()
                || input.events.iter().any(|event| {
                    matches!(
                        event,
                        Event::WindowFocused(false) | Event::PointerButton { pressed: true, .. }
                    )
                })
        })
    {
        return None;
    }
    Some(
        positioned_events(context)
            .into_iter()
            .filter_map(|(position, event)| {
                let ends = matches!(
                    event,
                    Event::MouseWheel {
                        phase: egui::TouchPhase::End | egui::TouchPhase::Cancel,
                        ..
                    }
                );
                // Remove volume input before egui combines deltas under the last
                // event's modifiers; mixed Ctrl/plain events must remain independent.
                let volume =
                    matches!(&event, Event::MouseWheel { modifiers, .. } if modifiers.ctrl);
                (ends
                    || (!volume
                        && position.is_some_and(|pos| {
                            rect.contains(pos) && context.layer_id_at(pos) == Some(ui.layer_id())
                        })))
                .then(|| native::scroll_event(context, event, rect.size()))
            })
            .collect(),
    )
}

#[derive(Default)]
pub struct Scroll {
    input: egui::InputState,
    frame: Option<u64>,
}

impl Scroll {
    pub fn clear(&mut self) {
        self.input = egui::InputState::default();
    }

    pub fn delta(&mut self, ui: &egui::Ui, rect: egui::Rect, enabled: bool) -> egui::Vec2 {
        let context = ui.ctx();
        let frame = context.cumulative_frame_nr();
        if self.frame == Some(frame) {
            return egui::Vec2::ZERO;
        }
        self.frame = Some(frame);
        let Some(events) = scroll_events(ui, rect, enabled) else {
            self.clear();
            return egui::Vec2::ZERO;
        };
        let input = context.input(|input| egui::RawInput {
            screen_rect: Some(rect),
            time: Some(input.time),
            predicted_dt: input.stable_dt,
            events,
            ..Default::default()
        });
        self.input = std::mem::take(&mut self.input).begin_pass(
            input,
            true,
            context.pixels_per_point(),
            context.options(|options| options.input_options),
        );
        if self.input.is_scrolling() {
            context.request_repaint();
        }
        self.input.smooth_scroll_delta()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zoom_events(context: &Context, target: &Response) -> Vec<(Pos2, f32)> {
        image_events(context, target)
            .into_iter()
            .filter_map(|(position, event)| match event {
                ViewWheel::Zoom(factor) => Some((position, factor)),
                ViewWheel::Pan(_) => None,
            })
            .collect()
    }

    #[test]
    fn inactive_image_scroll_keeps_position_modifiers_and_cancellation_gates() {
        for focused in [true, false] {
            for (enabled, modifiers, inside, losing_focus, expected) in [
                (
                    true,
                    egui::Modifiers::NONE,
                    true,
                    false,
                    egui::vec2(0.0, -20.0),
                ),
                (
                    true,
                    egui::Modifiers::SHIFT,
                    true,
                    false,
                    egui::vec2(-20.0, 0.0),
                ),
                (false, egui::Modifiers::NONE, true, false, egui::Vec2::ZERO),
                (true, egui::Modifiers::CTRL, true, false, egui::Vec2::ZERO),
                (true, egui::Modifiers::NONE, false, false, egui::Vec2::ZERO),
                (true, egui::Modifiers::NONE, true, true, egui::Vec2::ZERO),
            ] {
                let context = Context::default();
                let rect =
                    egui::Rect::from_min_max(egui::pos2(20.0, 20.0), egui::pos2(200.0, 160.0));
                for index in 0..3 {
                    let mut events = vec![Event::PointerMoved(if inside {
                        rect.center()
                    } else {
                        egui::pos2(350.0, 250.0)
                    })];
                    if index == 2 {
                        if losing_focus {
                            events.push(Event::WindowFocused(false));
                        }
                        events.push(Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -20.0),
                            modifiers,
                            phase: egui::TouchPhase::Move,
                        });
                    }
                    let _ = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                Pos2::ZERO,
                                egui::vec2(400.0, 300.0),
                            )),
                            focused,
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            ui.add_enabled_ui(enabled, |ui| {
                                let target = ui.allocate_rect(rect, egui::Sense::hover());
                                let delta = image_events(ui.ctx(), &target)
                                    .into_iter()
                                    .filter_map(|(_, event)| match event {
                                        ViewWheel::Pan(delta) => Some(delta),
                                        ViewWheel::Zoom(_) => None,
                                    })
                                    .fold(egui::Vec2::ZERO, |total, delta| total + delta);
                                assert_eq!(
                                    delta,
                                    if index == 2 {
                                        expected
                                    } else {
                                        egui::Vec2::ZERO
                                    }
                                );
                            });
                        },
                    );
                    assert!(context.memory(egui::Memory::focused).is_none());
                }
            }
        }
    }

    #[test]
    fn immediate_zoom_preserves_units_event_positions_and_input_ownership() {
        let context = Context::default();
        let inside = egui::pos2(100.0, 100.0);
        let outside = egui::pos2(350.0, 250.0);
        let wheel = |unit, delta, modifiers, phase| Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, delta),
            modifiers,
            phase,
        };
        let frame = |events, enabled, focused, extra_pass| {
            let mut zooms = Vec::new();
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    focused,
                    ..Default::default()
                },
                |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        begin_frame(ui.ctx());
                        let target = ui.allocate_rect(
                            egui::Rect::from_min_size(
                                egui::pos2(20.0, 20.0),
                                egui::vec2(200.0, 160.0),
                            ),
                            egui::Sense::hover(),
                        );
                        zooms.extend(zoom_events(ui.ctx(), &target));
                        if extra_pass && ui.ctx().current_pass_index() == 0 {
                            ui.ctx().request_discard("verify wheel is not replayed");
                        }
                    });
                },
            );
            zooms
        };
        for _ in 0..3 {
            frame(vec![Event::PointerMoved(inside)], true, true, false);
        }
        let options = context.options(|options| options.input_options);
        for (unit, delta, points) in [
            (egui::MouseWheelUnit::Point, 60.0, 60.0),
            (
                egui::MouseWheelUnit::Line,
                -2.0,
                -2.0 * options.line_scroll_speed,
            ),
            (egui::MouseWheelUnit::Page, 0.1, 30.0),
        ] {
            let zooms = frame(
                vec![wheel(
                    unit,
                    delta,
                    egui::Modifiers::CTRL,
                    egui::TouchPhase::Move,
                )],
                true,
                true,
                true,
            );
            assert_eq!(zooms.len(), 1);
            assert_eq!(zooms[0].0, inside);
            assert!((zooms[0].1 - (points * options.scroll_zoom_speed).exp()).abs() < 0.0001);
            assert!(frame(vec![], true, true, false).is_empty());
        }
        for phase in [
            egui::TouchPhase::Start,
            egui::TouchPhase::End,
            egui::TouchPhase::Cancel,
        ] {
            assert!(
                frame(
                    vec![wheel(
                        egui::MouseWheelUnit::Point,
                        60.0,
                        egui::Modifiers::CTRL,
                        phase
                    )],
                    true,
                    true,
                    false
                )
                .is_empty()
            );
        }
        let zoom = || {
            wheel(
                egui::MouseWheelUnit::Point,
                60.0,
                egui::Modifiers::CTRL,
                egui::TouchPhase::Move,
            )
        };
        let zooms = frame(
            vec![
                zoom(),
                Event::PointerMoved(outside),
                zoom(),
                Event::PointerMoved(inside),
                Event::Zoom(1.25),
                Event::PointerGone,
                zoom(),
            ],
            true,
            true,
            false,
        );
        assert_eq!(zooms.len(), 2);
        assert_eq!(zooms[1], (inside, 1.25));
        assert!(frame(vec![zoom(), Event::PointerMoved(inside)], true, true, false).is_empty());
        for (unit, delta, points) in [
            (egui::MouseWheelUnit::Point, 60.0, 60.0),
            (
                egui::MouseWheelUnit::Line,
                -2.0,
                -2.0 * options.line_scroll_speed,
            ),
            (egui::MouseWheelUnit::Page, 0.1, 30.0),
        ] {
            let zooms = frame(
                vec![
                    Event::PointerMoved(inside),
                    wheel(unit, delta, egui::Modifiers::CTRL, egui::TouchPhase::Move),
                    Event::PointerMoved(outside),
                    zoom(),
                    Event::PointerMoved(inside),
                    Event::Zoom(1.25),
                ],
                true,
                false,
                true,
            );
            assert_eq!(
                zooms.len(),
                1,
                "inactive wheel only, without replay in the extra pass"
            );
            assert_eq!(zooms[0].0, inside);
            assert!((zooms[0].1 - (points * options.scroll_zoom_speed).exp()).abs() < 0.0001);
            assert!(frame(vec![], true, false, false).is_empty());
        }
        for (enabled, focused, modifiers, press) in [
            (false, true, egui::Modifiers::CTRL, false),
            (false, false, egui::Modifiers::CTRL, false),
            (true, true, egui::Modifiers::NONE, false),
            (true, true, egui::Modifiers::CTRL, true),
            (true, false, egui::Modifiers::NONE, false),
            (true, false, egui::Modifiers::CTRL, true),
        ] {
            let mut events = vec![
                Event::PointerMoved(inside),
                wheel(
                    egui::MouseWheelUnit::Point,
                    60.0,
                    modifiers,
                    egui::TouchPhase::Move,
                ),
            ];
            if press {
                for pressed in [true, false] {
                    events.push(Event::PointerButton {
                        pos: inside,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    });
                }
            }
            assert!(frame(events, enabled, focused, false).is_empty());
        }
    }

    #[test]
    fn video_zoom_uses_event_modifiers_without_relaxing_gesture_focus() {
        for focused in [false, true] {
            let context = Context::default();
            let point = egui::pos2(100.0, 100.0);
            let frame = |events, modifiers| {
                let mut result = Vec::new();
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            egui::vec2(400.0, 300.0),
                        )),
                        events,
                        modifiers,
                        focused,
                        ..Default::default()
                    },
                    |ui| {
                        begin_frame(ui.ctx());
                        let response = ui.allocate_rect(
                            egui::Rect::from_min_size(
                                egui::pos2(20.0, 20.0),
                                egui::vec2(200.0, 160.0),
                            ),
                            egui::Sense::hover(),
                        );
                        result = video_zoom_events(ui.ctx(), &response);
                    },
                );
                result
            };
            for _ in 0..3 {
                frame(vec![Event::PointerMoved(point)], egui::Modifiers::NONE);
            }
            for (modifiers, accepted) in [
                (egui::Modifiers::CTRL, true),
                (
                    egui::Modifiers {
                        ctrl: true,
                        shift: true,
                        ..Default::default()
                    },
                    true,
                ),
                (
                    egui::Modifiers {
                        ctrl: true,
                        alt: true,
                        ..Default::default()
                    },
                    false,
                ),
                (
                    egui::Modifiers {
                        ctrl: true,
                        mac_cmd: true,
                        ..Default::default()
                    },
                    false,
                ),
                (egui::Modifiers::NONE, false),
            ] {
                let zooms = frame(
                    vec![Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, 60.0),
                        phase: egui::TouchPhase::Move,
                        modifiers,
                    }],
                    if accepted {
                        egui::Modifiers::NONE
                    } else {
                        egui::Modifiers::CTRL
                    },
                );
                assert_eq!(zooms.len(), usize::from(accepted));
                if accepted {
                    assert_eq!(zooms[0].0, point);
                    assert!((zooms[0].1 - (60.0_f32 / 200.0).exp()).abs() < 0.0001);
                }
            }
            assert!(frame(vec![Event::Zoom(1.25)], egui::Modifiers::NONE).is_empty());
            assert_eq!(
                frame(vec![Event::Zoom(1.25)], egui::Modifiers::CTRL).len(),
                usize::from(focused)
            );
        }
    }

    #[test]
    fn scoped_scroll_preserves_distance_and_cancels_without_resuming_old_tail() {
        for dt in [1.0 / 30.0, 1.0 / 120.0] {
            let context = Context::default();
            let mut scroll = Scroll::default();
            let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(200.0, 180.0));
            let mut time = 0.0;
            let mut frame = |events, enabled| {
                time += dt;
                let mut delta = egui::Vec2::ZERO;
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            egui::vec2(400.0, 300.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        begin_frame(ui.ctx());
                        delta += scroll.delta(ui, rect, enabled);
                        assert_eq!(
                            scroll.delta(ui, rect, enabled),
                            egui::Vec2::ZERO,
                            "one advancement per frame"
                        );
                    },
                );
                delta
            };
            for _ in 0..3 {
                frame(vec![Event::PointerMoved(rect.center())], true);
            }
            let wheel = |unit, y, phase, modifiers| Event::MouseWheel {
                unit,
                delta: egui::vec2(0.0, y),
                phase,
                modifiers,
            };
            for (unit, y, expected) in [
                (
                    egui::MouseWheelUnit::Line,
                    -3.0,
                    -context.options(|options| options.input_options.line_scroll_speed) * 3.0,
                ),
                (egui::MouseWheelUnit::Point, -5.0, -5.0),
                (egui::MouseWheelUnit::Page, -1.0, -rect.height()),
            ] {
                let mut sum = frame(
                    vec![
                        Event::PointerMoved(rect.center()),
                        wheel(unit, y, egui::TouchPhase::Move, egui::Modifiers::NONE),
                    ],
                    true,
                )
                .y;
                for _ in 0..100 {
                    sum += frame(vec![], true).y;
                }
                assert!(
                    (sum - expected).abs() < 0.001,
                    "preserve {unit:?} distance at dt={dt}: {sum} vs {expected}"
                );
            }
            let first = frame(
                vec![wheel(
                    egui::MouseWheelUnit::Line,
                    -3.0,
                    egui::TouchPhase::Move,
                    egui::Modifiers::NONE,
                )],
                true,
            );
            assert!(first.y < 0.0);
            assert_eq!(frame(vec![], false), egui::Vec2::ZERO);
            for _ in 0..30 {
                assert_eq!(frame(vec![], true), egui::Vec2::ZERO);
            }
            frame(
                vec![wheel(
                    egui::MouseWheelUnit::Point,
                    0.0,
                    egui::TouchPhase::Start,
                    egui::Modifiers::NONE,
                )],
                true,
            );
            assert_eq!(
                frame(
                    vec![wheel(
                        egui::MouseWheelUnit::Point,
                        -20.0,
                        egui::TouchPhase::Move,
                        egui::Modifiers::NONE
                    )],
                    true
                )
                .y,
                -20.0,
                "touch movement has no added latency"
            );
            assert_eq!(
                frame(
                    vec![
                        Event::PointerMoved(egui::pos2(350.0, 250.0)),
                        wheel(
                            egui::MouseWheelUnit::Point,
                            0.0,
                            egui::TouchPhase::End,
                            egui::Modifiers::NONE
                        )
                    ],
                    true
                ),
                egui::Vec2::ZERO
            );
        }
    }

    #[test]
    fn audio_status_volume_accepts_plain_wheel_while_list_requires_control() {
        let context = Context::default();
        let list = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(300.0, 200.0));
        let label = egui::Rect::from_min_size(egui::pos2(250.0, 250.0), egui::vec2(40.0, 24.0));
        let frame = |events| {
            let mut result = Vec::new();
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    begin_frame(ui.ctx());
                    let targets = [
                        ui.interact(list, Id::new("list"), egui::Sense::hover()),
                        ui.interact(label, Id::new("volume"), egui::Sense::hover()),
                    ];
                    result = volume_deltas(ui.ctx(), &targets, Some(list));
                },
            );
            result
        };
        let wheel = |modifiers| Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers,
        };
        frame(vec![]);
        for (pos, modifiers, expected) in [
            (list.center(), egui::Modifiers::NONE, vec![]),
            (list.center(), egui::Modifiers::CTRL, vec![1.0]),
            (label.center(), egui::Modifiers::NONE, vec![1.0]),
            (label.center(), egui::Modifiers::CTRL, vec![]),
            (egui::pos2(50.0, 260.0), egui::Modifiers::NONE, vec![]),
        ] {
            assert_eq!(
                frame(vec![Event::PointerMoved(pos), wheel(modifiers)]),
                expected
            );
        }
        assert_eq!(
            frame(vec![
                Event::PointerMoved(list.center()),
                wheel(egui::Modifiers::NONE),
                wheel(egui::Modifiers::CTRL),
                Event::PointerMoved(label.center()),
                wheel(egui::Modifiers::NONE)
            ]),
            vec![1.0, 1.0]
        );
        assert!(frame(vec![]).is_empty(), "no inertial volume tail");
    }

    #[test]
    fn audio_list_splits_ctrl_volume_from_scroll_per_event() {
        let context = Context::default();
        let list = egui::Rect::from_min_max(egui::pos2(20.0, 20.0), egui::pos2(300.0, 250.0));
        let outside = egui::pos2(350.0, 150.0);
        let mut scroll = Scroll::default();
        let mut frame = |events| {
            let mut result = (Vec::new(), egui::Vec2::ZERO);
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let target = ui.interact(list, Id::new("audio-surface"), egui::Sense::hover());
                    result.0 = volume_deltas(ui.ctx(), &[target], Some(list));
                    result.1 = scroll.delta(ui, list, true);
                },
            );
            result
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let wheel = |y, modifiers| Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers,
        };
        frame(vec![Event::PointerMoved(list.center())]);
        for reversed in [false, true] {
            let mut events = vec![wheel(-2.0, egui::Modifiers::NONE), wheel(50.0, ctrl)];
            if reversed {
                events.reverse();
            }
            assert_eq!(
                frame(events),
                (vec![1.0], egui::vec2(0.0, -2.0)),
                "mixed modifiers retain separate event ownership"
            );
        }
        assert_eq!(
            frame(vec![wheel(50.0, ctrl)]),
            (vec![1.0], egui::Vec2::ZERO)
        );
        assert_eq!(
            frame(vec![]),
            (vec![], egui::Vec2::ZERO),
            "volume adds no later scroll tail"
        );
        assert_eq!(
            frame(vec![Event::PointerMoved(outside), wheel(50.0, ctrl)]),
            (vec![], egui::Vec2::ZERO)
        );
        assert_eq!(
            frame(vec![wheel(-50.0, egui::Modifiers::NONE)]),
            (vec![], egui::Vec2::ZERO)
        );
        assert_eq!(
            frame(vec![
                Event::PointerMoved(list.center()),
                wheel(50.0, ctrl | egui::Modifiers::SHIFT),
                wheel(50.0, ctrl | egui::Modifiers::ALT)
            ]),
            (vec![], egui::Vec2::ZERO)
        );
        assert_eq!(
            frame(vec![
                Event::PointerMoved(outside),
                wheel(50.0, ctrl),
                Event::PointerMoved(list.center()),
                wheel(-50.0, ctrl)
            ]),
            (vec![-1.0], egui::Vec2::ZERO)
        );
        assert_eq!(
            frame(vec![Event::WindowFocused(false), wheel(50.0, ctrl)]),
            (vec![], egui::Vec2::ZERO)
        );
    }

    #[test]
    fn volume_events_keep_their_positions_across_frames_targets_and_passes() {
        let context = Context::default();
        let first = egui::pos2(40.0, 40.0);
        let second = egui::pos2(220.0, 220.0);
        let outside = egui::pos2(350.0, 30.0);
        let wheel = |delta| Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, delta),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |events, extra_pass, overlap| {
            let mut deltas = Vec::new();
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    begin_frame(ui.ctx());
                    let targets = [
                        ui.interact(
                            egui::Rect::from_center_size(first, egui::vec2(60.0, 60.0)),
                            Id::new("first"),
                            egui::Sense::hover(),
                        ),
                        ui.interact(
                            egui::Rect::from_center_size(
                                if overlap { first } else { second },
                                egui::vec2(60.0, 60.0),
                            ),
                            Id::new("second"),
                            egui::Sense::hover(),
                        ),
                    ];
                    deltas.push(
                        volume_deltas(ui.ctx(), &targets, None)
                            .into_iter()
                            .sum::<f32>(),
                    );
                    if extra_pass && ui.ctx().current_pass_index() == 0 {
                        ui.ctx().request_discard("verify stable wheel origin");
                    }
                },
            );
            deltas
        };
        for _ in 0..3 {
            frame(vec![Event::PointerMoved(first)], false, false);
        }
        assert_eq!(
            frame(
                vec![
                    wheel(-1.0),
                    Event::PointerMoved(second),
                    wheel(-2.0),
                    Event::PointerMoved(outside),
                    wheel(-4.0)
                ],
                true,
                false
            ),
            [-3.0, 0.0],
            "egui consumes wheel events after the first pass"
        );
        assert_eq!(
            frame(vec![wheel(-1.0), Event::PointerMoved(first)], false, false),
            [0.0],
            "initial wheel still belongs to prior outside position"
        );
        assert_eq!(
            frame(
                vec![wheel(-1.0), Event::PointerGone, wheel(-2.0)],
                false,
                false
            ),
            [-1.0]
        );
        assert_eq!(frame(vec![wheel(-1.0)], false, false), [0.0]);
        assert_eq!(
            frame(vec![Event::PointerMoved(first), wheel(-1.0)], false, true),
            [-1.0],
            "overlapping targets must not double count"
        );
    }
}
