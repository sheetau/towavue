use super::*;

#[test]
fn numeric_values_stay_left_aligned_when_entering_text_edit_mode() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.set_pixels_per_point(density);
        context.global_style_mut(style);
        for editing in [false, true] {
            let mut control = Rect::NOTHING;
            let mut output = egui::FullOutput::default();
            for _ in 0..3 {
                output = context.run_ui(Default::default(), |ui| {
                    let response = number_input(ui, &mut 14.0, -180.0..=180.0, 160.0, "°", "Angle");
                    control = response.rect;
                    if editing {
                        response.request_focus();
                    }
                });
            }
            let text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "14.0" => Some(text),
                    _ => None,
                })
                .expect("numeric text");
            assert!(
                (text.pos.x - control.left() - 7.0).abs() <= 1.0 / density,
                "left-aligned value at {density}, editing={editing}"
            );
            assert!((control.height() - INPUT_HEIGHT).abs() <= 1.0 / density);
        }
    }
}

#[test]
fn modal_actions_center_visible_text_and_put_cancel_on_the_right() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.set_pixels_per_point(density);
        context.global_style_mut(style);
        let mut buttons = Vec::new();
        let mut output = egui::FullOutput::default();
        for _ in 0..3 {
            output = context.run_ui(Default::default(), |ui| {
                ui.set_width(240.0);
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(TEXT_MD));
                buttons = modal_actions(ui, &[("H", true), ("Cancel", true)]);
            });
        }
        assert!(buttons[0].rect.right() < buttons[1].rect.left());
        let text = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "H" => Some(text),
                _ => None,
            })
            .expect("primary action text");
        let ink = text.galley.mesh_bounds.translate(text.pos.to_vec2());
        assert!((ink.center().x - buttons[0].rect.center().x).abs() <= 1.0 / density);
        assert!(
            (ink.center().y - buttons[0].rect.center().y).abs() <= 1.0 / density,
            "visible cap height must be centered at {density}: {ink:?} {:?}",
            buttons[0].rect
        );
    }
}

#[test]
fn capital_ink_leaves_an_odd_spare_pixel_below_the_label() {
    for density in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let context = crate::fonts::test_context();
        context.set_pixels_per_point(density);
        context.global_style_mut(style);
        let mut labels = Vec::new();
        let output = context.run_ui(Default::default(), |ui| {
            for size in [TEXT_SM, TEXT_MD, TEXT_LG] {
                for height in [20.0, CONTROL_HEIGHT, 30.0] {
                    // Use integral physical edges, including odd pixel heights at fractional DPI.
                    let top = 80.0 * labels.len() as f32;
                    let bounds = Rect::from_min_size(
                        egui::pos2(0.0, top / density),
                        egui::vec2(100.0, (height * density).round() / density),
                    );
                    ui.painter().text(
                        bounds.center(),
                        egui::Align2::CENTER_CENTER,
                        "H",
                        egui::FontId::proportional(size),
                        FOREGROUND,
                    );
                    labels.push((size, bounds));
                }
            }
        });
        let texts = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(texts.len(), labels.len());
        for (text, (size, bounds)) in texts.into_iter().zip(labels) {
            let ink = text.galley.mesh_bounds;
            // The atlas encloses the unhinted outline in whole pixels.
            let cap_height = (size * density * 1490.0 / 2048.0).ceil();
            assert_eq!(
                (ink.height() * density).round(),
                cap_height,
                "size={size}, density={density}"
            );
            let origin = (text.pos.y * density).round();
            let above = origin + ((ink.top() - bounds.top()) * density).round();
            let below = ((bounds.bottom() - ink.bottom()) * density).round() - origin;
            assert!(
                (0.0..=1.0).contains(&(below - above)),
                "size={size}, density={density}, bounds={bounds:?}, above={above}, below={below}"
            );
        }
    }
}
