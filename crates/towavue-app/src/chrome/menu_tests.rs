use super::*;

fn cascade(ui: &mut Ui, level: usize, layers: &mut Vec<(egui::LayerId, Rect)>) {
    ui.set_width(110.0);
    let button = ui.button(format!("Level {level}"));
    if level < 3 {
        let id = egui::containers::menu::SubMenu::id_from_widget_id(button.id);
        egui::containers::menu::MenuState::mark_shown(ui.ctx(), id);
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = Some(id));
        if let Some(popup) = submenu(ui, &button, None, None, |ui| cascade(ui, level + 1, layers)) {
            layers.push((popup.response.layer_id, popup.response.rect));
        }
    }
    remember_menu_bounds(ui);
}

#[test]
fn cascades_stay_above_their_parents_on_both_sides_after_parent_promotion() {
    for density in [1.0, 1.25, 2.0] {
        for x in [16.0, 340.0] {
            let context = crate::fonts::test_context();
            context.global_style_mut(|visuals| {
                style(visuals);
                visuals.animation_time = 0.0;
            });
            context.set_pixels_per_point(density);
            let mut layers = Vec::new();
            for pass in 0..8 {
                layers.clear();
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480.0, 300.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let opener = ui.button("Open");
                        let popup = egui::Popup::menu(&opener)
                            .at_position(egui::pos2(x, 80.0))
                            .open(true)
                            .show_menu(|ui| {
                                if pass >= 4 {
                                    ui.ctx().move_to_top(ui.layer_id());
                                }
                                cascade(ui, 0, &mut layers);
                            })
                            .expect("test fixture");
                        layers.push((popup.response.layer_id, popup.response.rect));
                    },
                );
                if pass >= 5 {
                    assert_eq!(layers.len(), 4);
                    // Descendants are collected first. At every overlap, the
                    // deepest visible popup must own both painting and input.
                    for pair in layers.windows(2) {
                        let overlap = pair[0].1.intersect(pair[1].1);
                        assert!(overlap.is_positive(), "shared border: {layers:?}");
                        let point = overlap.center();
                        let expected = layers
                            .iter()
                            .find(|(_, rect)| rect.contains(point))
                            .expect("test fixture")
                            .0;
                        assert_eq!(context.layer_id_at(point), Some(expected), "{layers:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn menu_rows_have_symmetric_padding_unclipped_corners_and_square_check_slots() {
    for density in [1.0, 1.25, 2.0] {
        for checkbox in [false, true] {
            let context = crate::fonts::test_context();
            context.global_style_mut(|visuals| {
                style(visuals);
                visuals.animation_time = 0.0;
            });
            context.set_pixels_per_point(density);
            let mut row = Rect::NOTHING;
            let mut frame = Rect::NOTHING;
            let mut output = egui::FullOutput::default();
            for _ in 0..5 {
                output = context.run_ui(egui::RawInput::default(), |ui| {
                    let opener = ui.button("Open");
                    frame = egui::Popup::menu(&opener)
                        .open(true)
                        .show_menu(|ui| {
                            let rows = MenuRows::new(ui);
                            let response = if checkbox {
                                menu_checkbox(ui, &mut true, "English")
                            } else {
                                ui.button("English")
                            };
                            response.request_focus();
                            row = response.rect;
                            rows.finish(ui, &[response.id]);
                        })
                        .expect("test fixture")
                        .response
                        .rect;
                });
            }
            assert!(
                ((row.left() - frame.left()) - (frame.right() - row.right())).abs()
                    <= 1.0 / density
            );
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(r) if r.stroke == Stroke::new(1., BORDER)
                    && r.stroke_kind == egui::StrokeKind::Outside && r.rect.contains_rect(row))));
            let highlight = output.shapes.iter().find(|shape| {
                matches!(&shape.shape,
                egui::Shape::Rect(rect) if rect.rect == row && rect.fill == HOVER)
            });
            if checkbox {
                assert!(highlight.is_none());
            } else {
                assert!(
                    highlight
                        .expect("row highlight")
                        .clip_rect
                        .contains_rect(row)
                );
            }
            if checkbox {
                let check = output
                    .shapes
                    .iter()
                    .find_map(|shape| {
                        crate::fluent::painted(
                            &context,
                            &shape.shape,
                            crate::fluent::Kind::Checkmark,
                        )
                    })
                    .expect("Fluent checkmark")
                    .calc_bounds();
                let slot = egui::pos2(row.left() + row.height() * 0.5, row.center().y);
                let expected = (slot * density - egui::Vec2::splat(6.0 * density)).round();
                assert!((check.min * density).distance(expected) < 0.01);
                assert!(
                    (check.size() * density - egui::Vec2::splat(12.0 * density)).length() < 0.01
                );
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == "English" => Some(text),
                        _ => None,
                    })
                    .expect("test fixture");
                assert!((text.pos.x - row.left() - row.height() - 7.0).abs() <= 1.0 / density);
                assert!(
                    (row.right() - text.pos.x - text.galley.size().x - 7.0).abs() <= 1.0 / density
                );
            }
        }
    }
}

#[test]
fn menu_backgrounds_preserve_antialiasing_and_clip_partial_rows_at_the_viewport() {
    for density in [1.0, 1.25, 2.0] {
        for dropdown in [false, true] {
            for top in [30.0, 50.0, 90.0] {
                let context = crate::fonts::test_context();
                context.set_pixels_per_point(density);
                context.global_style_mut(style);
                let viewport = Rect::from_min_max(egui::pos2(20.0, 40.0), egui::pos2(180.0, 100.0));
                let row = Rect::from_min_size(
                    egui::pos2(30.0, top),
                    egui::vec2(140.0, crate::chrome::CONTROL_HEIGHT),
                );
                let mut output = egui::FullOutput::default();
                for _ in 0..3 {
                    output = context.run_ui(Default::default(), |ui| {
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(row)
                                .layout(egui::Layout::top_down_justified(egui::Align::Min)),
                        );
                        child.set_clip_rect(viewport);
                        menu(&mut child);
                        if dropdown {
                            let mut rows = Dropdown::new(&child);
                            rows.row(&mut child, true, true, "Choice");
                            rows.finish(&child);
                        } else {
                            let rows = MenuRows::new(&child);
                            let response = child.button("Choice");
                            response.request_focus();
                            rows.finish(&child, &[response.id]);
                        }
                    });
                }
                let shape = output
                    .shapes
                    .iter()
                    .find(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == HOVER))
                    .expect("background");
                assert!(shape.clip_rect.left() <= row.left() - 0.5 / density);
                assert!(shape.clip_rect.right() >= row.right() + 0.5 / density);
                assert!(shape.clip_rect.top() >= viewport.top());
                assert!(shape.clip_rect.bottom() <= viewport.bottom());
                if top == 50.0 {
                    let mesh = context.tessellate(vec![shape.clone()], density);
                    for primitive in mesh {
                        if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                            assert!(primitive.clip_rect.contains_rect(mesh.calc_bounds()));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn scrolled_combo_highlight_meets_the_edge_and_follows_the_popup_corners() {
    for density in [1.0, 1.25, 2.0] {
        for (index_to_select, align) in [(0, egui::Align::Min), (8, egui::Align::Max)] {
            let ctx = crate::fonts::test_context();
            ctx.set_pixels_per_point(density);
            ctx.global_style_mut(|s| {
                style(s);
                s.spacing.combo_height = 56.0;
                s.animation_time = 0.0;
            });
            let mut selected = Rect::NOTHING;
            let mut frame = Rect::NOTHING;
            let mut output = egui::FullOutput::default();
            for _ in 0..6 {
                output = ctx.run_ui(Default::default(), |ui| {
                    let popup = ui
                        .make_persistent_id(egui::IdSalt::new("formats"))
                        .with("popup");
                    egui::Popup::open_id(&ctx, popup);
                    ComboBox::from_id_salt("formats")
                        .width(150.0)
                        .show(ui, |ui| {
                            let mut options = Dropdown::new(ui);
                            for index in 0..12 {
                                let row = options.row(ui, true, index == index_to_select, "Format");
                                if index == index_to_select {
                                    selected = row.rect;
                                    ui.scroll_to_rect_animation(
                                        Rect::from_min_size(row.rect.center(), egui::Vec2::ZERO),
                                        Some(align),
                                        egui::style::ScrollAnimation::none(),
                                    );
                                }
                            }
                            options.finish(ui);
                        });
                    frame = ctx.memory(|m| m.area_rect(popup)).expect("dropdown");
                });
            }
            let edge = if align == egui::Align::Min {
                frame.top()
            } else {
                frame.bottom()
            };
            assert!(
                selected.top() < edge && edge < selected.bottom(),
                "{selected:?} {frame:?}"
            );
            let (path, clip) = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Path(path) if path.fill == HOVER => Some((path, s.clip_rect)),
                    _ => None,
                })
                .expect("highlight intersected with the rounded popup");
            let radius = f32::from(RADIUS_SM);
            let inner = frame.shrink(radius);
            for &p in &path.points {
                assert!(
                    p.distance(inner.clamp(p)) <= radius + 0.05,
                    "outside corner at {density}: {p:?}, {frame:?}"
                );
            }
            let painted = path.visual_bounding_rect().intersect(clip);
            let end = if align == egui::Align::Min {
                painted.top()
            } else {
                painted.bottom()
            };
            assert!(
                (end - edge).abs() <= 0.05,
                "partial highlight reaches {align:?} at {density}: {clip:?}, {frame:?}"
            );
        }
    }
}

#[test]
#[ignore = "requires hidden hardware D3D11; optional menu readbacks"]
fn menus_reach_gpu_at_supported_densities() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let Some(_root) = crate::tests::isolated_test_root(
        "chrome::menu_tests::menus_reach_gpu_at_supported_densities",
    ) else {
        return;
    };
    struct Trial(bool);
    impl winit::application::ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
            let window = event_loop
                .create_window(winit::window::Window::default_attributes().with_visible(false))
                .expect("test fixture");
            let mut renderer =
                towavue_runtime_windows::FrameRenderer::new(&window).expect("test fixture");
            for density in [1.0, 1.25, 2.0] {
                let width = (480.0 * density) as u32;
                let height = (300.0 * density) as u32;
                renderer
                    .resize_surface(width, height)
                    .expect("test fixture");
                for mode in 0..6 {
                    let context = crate::fonts::test_context();
                    context.set_pixels_per_point(density);
                    context.global_style_mut(style);
                    for pass in 0..8 {
                        let output = context.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(480.0, 300.0),
                                )),
                                time: Some(f64::from(pass) * 0.25),
                                ..Default::default()
                            },
                            |ui| {
                                let opener = ui.button("Open");
                                egui::Popup::menu(&opener)
                                    .open(true)
                                    .at_position(egui::pos2(
                                        if mode == 1 { 340.0 } else { 16.0 },
                                        50.0,
                                    ))
                                    .show_menu(|ui| match mode {
                                        0 | 1 => cascade(ui, 0, &mut Vec::new()),
                                        2 => {
                                            let rows = MenuRows::new(ui);
                                            let first = menu_radio(ui, true, "English");
                                            first.request_focus();
                                            let second = menu_radio(ui, false, "Japanese");
                                            let third =
                                                menu_checkbox(ui, &mut true, "Show subtitles");
                                            rows.finish(ui, &[first.id, second.id, third.id]);
                                        }
                                        4 | 5 => {
                                            ui.set_width(123.0);
                                            if mode == 4 {
                                                let rows = MenuRows::new(ui);
                                                let response = ui.button("Choice");
                                                response.request_focus();
                                                rows.finish(ui, &[response.id]);
                                            } else {
                                                let mut rows = Dropdown::new(ui);
                                                rows.row(ui, true, true, "Choice");
                                                rows.finish(ui);
                                            }
                                        }
                                        _ => {
                                            let tabs = towavue_core::TabSet::default();
                                            crate::tab_menu::show(
                                                ui,
                                                &tabs,
                                                tabs.gallery().expect("test fixture"),
                                                true,
                                                false,
                                                &crate::shortcuts::defaults(),
                                                None,
                                            );
                                        }
                                    });
                            },
                        );
                        let reference = (pass == 7 && mode >= 4).then(|| {
                            let mut reference = output.clone();
                            for shape in &mut reference.shapes {
                                if matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == HOVER) {
                                    shape.clip_rect = shape.clip_rect.expand(2.0);
                                }
                            }
                            reference
                        });
                        renderer
                            .clear([0.18, 0.25, 0.32, 1.0])
                            .expect("test fixture");
                        renderer.render_ui(&context, output).expect("test fixture");
                        if pass == 7 {
                            let pixels =
                                renderer.verification_surface_rgba().expect("test fixture");
                            assert_eq!(pixels.len(), (width * height * 4) as usize);
                            if let Some(reference) = reference {
                                renderer
                                    .clear([0.18, 0.25, 0.32, 1.0])
                                    .expect("clear reference");
                                renderer
                                    .render_ui(&context, reference)
                                    .expect("render reference");
                                let expected = renderer
                                    .verification_surface_rgba()
                                    .expect("reference pixels");
                                assert!(
                                    pixels == expected,
                                    "row fringe differs from unclipped GPU reference: mode={mode}, density={density}"
                                );
                            }
                            if let Some(directory) =
                                std::env::var_os("TOWAVUE_REFERENCE_RENDER_DIR")
                            {
                                std::fs::write(
                                    std::path::PathBuf::from(directory)
                                        .join(format!("menu-{mode}-{width}x{height}.rgba")),
                                    pixels,
                                )
                                .expect("test fixture");
                            }
                        }
                        renderer.present_surface().expect("test fixture");
                    }
                }
            }
            self.0 = true;
            event_loop.exit();
        }
        fn window_event(
            &mut self,
            _: &winit::event_loop::ActiveEventLoop,
            _: winit::window::WindowId,
            _: winit::event::WindowEvent,
        ) {
        }
    }
    let mut trial = Trial(false);
    let mut builder = winit::event_loop::EventLoop::builder();
    builder.with_any_thread(true);
    builder
        .build()
        .expect("test fixture")
        .run_app(&mut trial)
        .expect("test fixture");
    assert!(trial.0);
}
