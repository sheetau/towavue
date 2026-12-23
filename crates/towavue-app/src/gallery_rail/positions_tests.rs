use super::*;

#[test]
fn document_markers_are_independent_of_hover_and_the_viewport_thumb_eases() {
    for (density, axis) in [1.0, 1.25, 2.0]
        .into_iter()
        .flat_map(|density| [(density, 0), (density, 1)])
    {
        let cross = 1 - axis;
        let point = |x, y| {
            if axis == 1 {
                egui::pos2(x, y)
            } else {
                egui::pos2(y, x)
            }
        };
        let context = crate::fonts::test_context();
        context.set_pixels_per_point(density);
        context.global_style_mut(chrome::style);
        let rail = egui::Rect::from_min_max(point(600.0, 40.0), point(600.0 + WIDTH, 360.0));
        let mut clock = 0.0;
        let content = std::cell::Cell::new(2400.0);
        let gallery = std::cell::Cell::new(false);
        let months = [
            Month {
                date: Some((2026, 12)),
                offset: 0.0,
            },
            Month {
                date: Some((2025, 11)),
                offset: 600.0,
            },
        ];
        let mut frame = |selected, snap, events| {
            clock += 1.0 / 60.0;
            let mut offset = 0.0;
            let output = context.run_ui(
                egui::RawInput {
                    time: Some(clock),
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        point(640.0, 400.0).to_vec2(),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ui.add_space(40.0);
                    let id = ui.make_persistent_id(egui::IdSalt::new("positions"));
                    advance(&context, id);
                    let mut output = egui::ScrollArea::new([axis == 0, axis == 1])
                        .id_salt("positions")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .max_height(320.0)
                        .max_width(320.0)
                        .show(ui, |ui| {
                            if axis == 1 {
                                ui.set_min_height(content.get());
                            } else {
                                ui.set_min_width(content.get());
                            }
                        });
                    show_positions(
                        ui,
                        &mut output,
                        rail,
                        11,
                        Some(3),
                        Some(selected),
                        snap,
                        axis,
                        gallery.get().then_some(&months),
                    );
                    offset = output.state.offset[axis];
                },
            );
            (output, offset)
        };
        frame(3, true, vec![]);
        let (output, _) = frame(3, true, vec![]);
        let lines = |output: &egui::FullOutput, color| {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(shape)
                        if shape.fill == color && rail.contains_rect(shape.rect) =>
                    {
                        Some(shape.rect)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(&output, chrome::FOREGROUND).len(), 1);
        assert_eq!(lines(&output, chrome::MUTED).len(), 1);
        gallery.set(true);
        let (history, _) = frame(3, true, vec![]);
        let (moved, _) = frame(9, true, vec![]);
        for color in [chrome::MUTED, chrome::FOREGROUND] {
            assert_eq!(lines(&history, color), lines(&moved, color));
            assert!(
                lines(&history, color)
                    .iter()
                    .all(|line| line.max[cross] != rail.center()[cross])
            );
        }
        assert!(
            lines(&history, chrome::FOREGROUND)
                .iter()
                .any(|line| line.size()[cross] == WIDTH)
        );
        gallery.set(false);
        let original = lines(&output, chrome::FOREGROUND)[0];
        let (output, _) = frame(7, false, vec![]);
        let gray = lines(&output, chrome::MUTED);
        let white = lines(&output, chrome::FOREGROUND);
        assert_eq!(gray.len(), 1);
        assert_eq!(white.len(), 1);
        assert!(gray[0].min[axis] > original.min[axis]);
        assert!(gray[0].min[axis] < rail.min[axis] + rail.size()[axis] * 0.7);
        assert_eq!(gray[0].size()[cross], white[0].size()[cross]);
        assert_eq!(white[0], original);
        assert!((white[0].size()[axis] - 1.0 / density).abs() < 0.0001);
        let point = point(616.0, 328.0);
        let (output, _) = frame(7, false, vec![egui::Event::PointerMoved(point)]);
        assert_eq!(
            lines(&output, chrome::MUTED).len(),
            1,
            "hover adds no marker"
        );
        assert_eq!(lines(&output, chrome::FOREGROUND)[0], white[0]);
        let (output, _) = frame(7, true, vec![]);
        let snapped = lines(&output, chrome::MUTED)[0];
        assert!(
            (snapped.min[axis] - (rail.min[axis] + rail.size()[axis] * 0.7)).abs() <= 1.0 / density
        );
        let button = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(7, false, vec![button(true), button(false)]);
        let (_, first) = frame(7, false, vec![]);
        assert!(
            first > 0.0 && first < 1800.0,
            "rail motion starts between endpoints: {first}"
        );
        let mut settled = first;
        for _ in 0..60 {
            settled = frame(7, false, vec![]).1;
        }
        assert!(settled > first && settled < 2400.0);
        // A minimum-size thumb keeps its grab offset throughout the
        // remaining travel, independently of the two position markers.
        content.set(320_000.0);
        let (output, _) = frame(7, true, vec![]);
        let thumb = lines(&output, thumb_color())[0];
        assert_eq!(thumb.size()[axis], 20.0);
        assert_eq!(thumb.size()[cross], 20.0);
        let mut grab = thumb.center();
        grab[axis] = thumb.min[axis] + 3.0;
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(7, true, vec![egui::Event::PointerMoved(grab)]);
        frame(7, true, vec![press(grab, true)]);
        for fraction in [0.5, 1.0, 0.0] {
            let mut moved = grab;
            moved[axis] = rail.min[axis] + 3.0 + fraction * (rail.size()[axis] - WIDTH);
            frame(7, true, vec![egui::Event::PointerMoved(moved)]);
            for _ in 0..60 {
                frame(7, true, vec![]);
            }
            let (output, offset) = frame(7, true, vec![]);
            assert!(
                (offset - fraction * (content.get() - 320.0)).abs() < 0.1,
                "{axis} {fraction} {offset}"
            );
            assert!((lines(&output, thumb_color())[0].min[axis] - moved[axis] + 3.0).abs() < 0.01);
            assert_eq!(lines(&output, chrome::MUTED), [snapped]);
            assert_eq!(lines(&output, chrome::FOREGROUND), [original]);
        }
        frame(7, true, vec![press(grab, false)]);
        content.set(200.0);
        let (output, _) = frame(7, false, vec![]);
        assert!(lines(&output, chrome::FOREGROUND).is_empty());
        assert!(lines(&output, chrome::MUTED).is_empty());
    }
}
