use super::*;

#[test]
fn focused_number_uses_the_shared_input_outline() {
    let ctx = crate::fonts::test_context();
    ctx.global_style_mut(style);
    let mut value = 12.;
    let mut frame = || {
        ctx.run_ui(egui::RawInput::default(), |ui| {
            number_input(ui, &mut value, -180.0..=180.0, 96., "°", "Angle").request_focus();
        })
    };
    frame();
    let output = frame();
    let selected = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().starts_with("12") => {
                Some(&t.galley.rows[0].visuals)
            }
            _ => None,
        })
        .expect("selected number");
    let glyphs = &selected.mesh.vertices[selected.glyph_vertex_range.clone()];
    assert!(!glyphs.is_empty() && glyphs.iter().all(|v| v.color == FOREGROUND));
    assert!(output.shapes.iter().any(
        |s| matches!(&s.shape,egui::Shape::Rect(r) if r.stroke.color==MUTED && r.stroke.width==1.)
    ));
}

#[test]
fn application_ui_scale_ignores_zoom_input_and_keeps_native_dpi_and_media_gestures() {
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: ctrl,
    };
    let frame = |context: &egui::Context, density, events| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
            focused: true,
            modifiers: ctrl,
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .expect("viewport")
            .native_pixels_per_point = Some(density);
        context.run_ui(input, |ui| {
            let response = ui.interact(
                Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 200.0)),
                "media zoom target".into(),
                egui::Sense::hover(),
            );
            crate::wheel_input::begin_frame(context);
            let zoom = crate::wheel_input::video_zoom_events(context, &response);
            context.data_mut(|data| data.insert_temp(egui::Id::new("zoom results"), zoom));
        })
    };
    // Prove that the same key events would change egui's default GUI scale.
    let control = egui::Context::default();
    frame(&control, 1.0, vec![key(egui::Key::Plus)]);
    frame(&control, 1.0, vec![]);
    assert!(control.zoom_factor() > 1.0);
    for density in [1.0, 1.25, 2.0] {
        let context = egui::Context::default();
        configure_input(&context);
        frame(
            &context,
            density,
            vec![egui::Event::PointerMoved(egui::pos2(100.0, 100.0))],
        );
        for input_key in [
            egui::Key::Plus,
            egui::Key::Equals,
            egui::Key::Minus,
            egui::Key::Num0,
        ] {
            frame(&context, density, vec![key(input_key)]);
            let output = frame(&context, density, vec![]);
            assert_eq!(context.zoom_factor(), 1.0);
            assert_eq!(output.pixels_per_point, density);
        }
        for event in [
            egui::Event::Zoom(1.25),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, 1.0),
                modifiers: ctrl,
                phase: egui::TouchPhase::Move,
            },
        ] {
            frame(&context, density, vec![event]);
            let zoom = context
                .data(|data| data.get_temp::<Vec<(Pos2, f32)>>(egui::Id::new("zoom results")))
                .expect("zoom results");
            assert_eq!(zoom.len(), 1, "media still receives its zoom input");
            assert!(zoom[0].1 > 1.0);
            let output = frame(&context, density, vec![]);
            assert_eq!(context.zoom_factor(), 1.0);
            assert_eq!(output.pixels_per_point, density);
        }
    }
}

#[test]
fn menu_separators_keep_border_color_without_restoring_flat_button_strokes() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.global_style_mut(style);
        context.set_pixels_per_point(density);
        let output = context.run_ui(Default::default(), |ui| {
            flat_buttons(ui);
            let before = ui.visuals().widgets.clone();
            ui.label("First group");
            separator(ui);
            ui.label("Second group");
            assert_eq!(ui.visuals().widgets, before);
        });
        assert!(output.shapes.iter().any(|shape| matches!(shape.shape,
            egui::Shape::LineSegment { points, stroke }
                if points[0].y == points[1].y && points[0].x < points[1].x
                    && stroke.color == BORDER && stroke.width == 1.0)));
    }
}

#[test]
fn text_inputs_share_height_and_corners_without_collapsing_multiline_editors() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.global_style_mut(style);
        let mut value = String::from("Value");
        let mut multiline = String::from("First\nSecond");
        let mut baseline = multiline.clone();
        let mut readonly = String::from("Ctrl+K");
        let mut rects = [Rect::NOTHING; 5];
        let mut frame = || {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 600.0))),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .expect("root viewport")
                .native_pixels_per_point = Some(density);
            context.run_ui(input, |ui| {
                let single = crate::resize::text_input(ui, "Single", &mut value, "");
                rects[0] = single.rect;
                single.request_focus();
                rects[1] = crate::resize::unframed_text_input(ui, "Search", &mut value).rect;
                rects[2] = text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut readonly).interactive(false),
                    false,
                )
                .rect;
                rects[3] =
                    crate::resize::multiline_text_input(ui, "Multiline", &mut multiline).rect;
                rects[4] = ui
                    .add(
                        egui::TextEdit::multiline(&mut baseline)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .char_limit(4097),
                    )
                    .rect;
            })
        };
        frame();
        let output = frame();
        assert_eq!(output.pixels_per_point, density);
        for rect in &rects[..3] {
            assert!(
                (rect.height() - crate::chrome::INPUT_HEIGHT).abs() <= 1.0 / density,
                "{rect:?}"
            );
        }
        assert_eq!(rects[3].height(), rects[4].height());
        assert!(rects[3].height() > 26.0);
        for rect in [rects[0], rects[2], rects[3]] {
            let border = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(shape)
                        if shape.rect.min.distance(rect.min) <= 1.0 / density
                            && shape.rect.max.distance(rect.max) <= 1.0 / density =>
                    {
                        Some(shape)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("input frame at {density}x in {rect:?}"));
            assert_eq!(border.corner_radius, egui::CornerRadius::same(3));
        }
    }
}

#[test]
fn flat_buttons_and_combo_keep_corners_through_hover_press_and_open() {
    for density in [1.0, 1.25, 2.0] {
        for target in [0, 1] {
            let context = crate::fonts::test_context();
            context.global_style_mut(style);
            let mut rects = [Rect::NOTHING; 2];
            let mut open = false;
            let mut frame = |events| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 240.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .expect("viewport")
                    .native_pixels_per_point = Some(density);
                let output = context.run_ui(input, |ui| {
                    ui.horizontal(|ui| {
                        flat_buttons(ui);
                        rects[0] = ui.button("Apply").rect;
                        let combo = combo_box(
                            ui,
                            crate::chrome::ComboBox::from_id_salt("filter")
                                .selected_text("Bicubic"),
                            |ui| {
                                let _ = ui.selectable_label(true, "Bicubic");
                                let _ = ui.selectable_label(false, "Lanczos");
                            },
                        );
                        rects[1] = combo.response.rect;
                        open = combo.inner.is_some();
                    });
                });
                for rect in rects {
                    let shape = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(shape)
                                if shape.rect.min.distance(rect.min) <= 1.0 / density
                                    && shape.rect.max.distance(rect.max) <= 1.0 / density =>
                            {
                                Some(shape)
                            }
                            _ => None,
                        })
                        .expect("painted control background");
                    assert_eq!(shape.corner_radius, egui::CornerRadius::same(3));
                    assert_eq!(shape.stroke, Stroke::NONE);
                }
                (rects, open)
            };
            frame(vec![]);
            let initial = frame(vec![]).0;
            let position = initial[target].center();
            frame(vec![egui::Event::PointerMoved(position)]);
            frame(vec![]);
            frame(vec![egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            frame(vec![]);
            frame(vec![egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            let (final_rects, open) = frame(vec![]);
            assert_eq!(initial, final_rects, "interaction must not resize controls");
            assert_eq!(open, target == 1, "combo opens after activation");
            frame(vec![egui::Event::PointerMoved(egui::pos2(390.0, 230.0))]);
            frame(vec![]);
        }
    }
}

#[test]
fn modal_combo_text_shares_the_adjacent_label_center_without_growing_the_button() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.global_style_mut(style);
        context.set_pixels_per_point(density);
        let mut output = egui::FullOutput::default();
        let mut button_height = 0.0;
        for _ in 0..3 {
            output = context.run_ui(Default::default(), |ui| {
                egui::Grid::new("modal-labels")
                    .num_columns(2)
                    .show(ui, |ui| {
                        button_height = labeled_combo_box(
                            ui,
                            "Resample",
                            80.0,
                            120.0,
                            crate::chrome::ComboBox::from_id_salt("resample")
                                .selected_text("Lanczos"),
                            |_| {},
                        )
                        .response
                        .rect
                        .height();
                        ui.end_row();
                    });
            });
        }
        let center = |label| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos.y + text.galley.rect.center().y)
                    }
                    _ => None,
                })
                .expect("painted text")
        };
        assert!(
            (center("Resample") - center("Lanczos")).abs() <= 0.5 / density,
            "label {}, combo {}, height {button_height} at {density}",
            center("Resample"),
            center("Lanczos")
        );
        assert!(
            button_height <= INPUT_HEIGHT + 1.0 / density,
            "combo height follows the compact control height"
        );
    }
}

#[test]
fn maximized_top_gutter_activates_tabs_without_moving_the_title() {
    for density in [1.0, 1.25, 2.0] {
        for maximized in [false, true] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            context.global_style_mut(style);
            if maximized {
                context.data_mut(|data| data.insert_temp(egui::Id::new("tab-hit-top"), 0.0_f32));
            }
            let rect = Rect::from_min_size(egui::pos2(20.0, 4.0), egui::vec2(160.0, 24.0));
            let point = egui::pos2(50.0, 0.5 / density);
            let mut clicked = false;
            let mut paint_y = None;
            for pressed in [None, None, Some(true), Some(false)] {
                let mut events = vec![egui::Event::PointerMoved(point)];
                if let Some(pressed) = pressed {
                    events.push(egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let output = context.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        tab_style(ui, rect, false, true);
                        let response = tab_title(ui, rect, "Top gutter", false);
                        clicked |= response.clicked();
                    },
                );
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == "Top gutter" => Some(text),
                        _ => None,
                    })
                    .expect("title painted");
                if let Some(y) = paint_y {
                    assert_eq!(text.pos.y, y);
                }
                paint_y = Some(text.pos.y);
            }
            assert_eq!(clicked, maximized, "density={density}");
        }
    }
}

#[test]
fn filled_combo_popup_rows_align_with_button_and_keep_two_point_gap() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.global_style_mut(|s| {
            style(s);
            s.animation_time = 0.0;
        });
        context.set_pixels_per_point(density);
        let mut button = Rect::NOTHING;
        let mut row = Rect::NOTHING;
        let mut frame = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(
                        Rect::from_min_max(egui::pos2(20.0, 20.0), egui::pos2(380.0, 280.0)),
                    ));
                    let ui = &mut child;
                    button = combo_box(
                        ui,
                        ComboBox::from_id_salt("aligned")
                            .width(120.0)
                            .selected_text("First"),
                        |ui| {
                            let mut rows = Dropdown::new(ui);
                            row = rows.value(ui, &mut 0, 0, "First").rect;
                        },
                    )
                    .response
                    .rect;
                },
            );
            (output, button, row)
        };
        frame(vec![]);
        let point = frame(vec![]).1.center();
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        for _ in 0..3 {
            frame(vec![]);
        }
        let (output, button, row) = frame(vec![]);
        assert!(
            (row.left() - button.left()).abs() <= 1.0 / density,
            "{button:?} {row:?}"
        );
        assert!(
            (row.width() - button.width()).abs() <= 1.0 / density,
            "{button:?} {row:?}"
        );
        fn popup_frame(shape: &egui::Shape, row: Rect) -> Option<Rect> {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| popup_frame(shape, row)),
                egui::Shape::Rect(rect)
                    if rect.fill == FLOATING_BACKGROUND && rect.rect.contains(row.center()) =>
                {
                    Some(rect.rect)
                }
                _ => None,
            }
        }
        let popup = output
            .shapes
            .iter()
            .find_map(|shape| popup_frame(&shape.shape, row))
            .expect("popup frame");
        assert!((popup.left() - button.left() + 3.0).abs() <= 1.0 / density);
        assert!((popup.top() - button.bottom() - 2.0).abs() <= 1.0 / density);
        assert!((popup.width() - button.width() - 6.0).abs() <= 1.0 / density);
    }
}

#[test]
fn combo_repress_closes_on_down_and_does_not_reopen_on_release() {
    for density in [1.0, 1.25, 2.0] {
        for in_modal in [false, true] {
            let context = crate::fonts::test_context();
            context.global_style_mut(style);
            context.set_pixels_per_point(density);
            let draw = |events| {
                let mut button = Rect::NOTHING;
                let mut visible = false;
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            Pos2::ZERO,
                            egui::vec2(640.0, 480.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let mut content = |ui: &mut Ui| {
                            button = combo_box(
                                ui,
                                ComboBox::from_id_salt("repress").selected_text("Choose"),
                                |ui| {
                                    visible = true;
                                    ui.label("Menu content");
                                },
                            )
                            .response
                            .rect;
                        };
                        if in_modal {
                            set_modal_bounds(&context, context.content_rect());
                            modal(&context, egui::Id::new("modal"), false).show(&context, content);
                        } else {
                            content(ui);
                        }
                    },
                );
                (button, visible)
            };
            for _ in 0..3 {
                draw(vec![]);
            }
            let point = draw(vec![]).0.center();
            let press = |pressed| egui::Event::PointerButton {
                pos: point,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            for batched in [false, true] {
                draw(vec![egui::Event::PointerMoved(point), press(true)]);
                draw(vec![press(false)]);
                assert!(draw(vec![]).1, "open: modal={in_modal}, density={density}");
                let events = if batched {
                    vec![press(true), press(false)]
                } else {
                    vec![press(true)]
                };
                assert!(!draw(events).1, "press closes immediately");
                if !batched {
                    assert!(!draw(vec![press(false)]).1, "release stays closed");
                }
                assert!(!draw(vec![]).1);
            }
        }
    }
}
