use super::*;

pub(super) const GAP: f32 = 10.0;
pub(super) const TEXT_GAP: f32 = 20.0;
pub(super) const TEXT_WIDTH: f32 = layout::DIAMETER * 1.5;
pub(super) const MAX_ROWS: usize = 2;

pub(super) fn caption_width(left: f32, rail_left: f32) -> f32 {
    // The bracket follows the actual thumbnail, so tall images leave less room.
    (rail_left - 4.0 - left).clamp(1.0, TEXT_WIDTH)
}

pub(super) fn caption(
    ui: &egui::Ui,
    text: String,
    width: f32,
    rows: usize,
) -> std::sync::Arc<egui::Galley> {
    crate::hover_help::filename_galley(
        ui,
        text,
        crate::chrome::FOREGROUND,
        width,
        rows,
        crate::chrome::TEXT_SM,
        0.0,
    )
}

// Unlike filled rectangles, texture meshes include a pixel center on the
// leading edge and exclude it on the trailing edge. Match that coverage
// at half pixels without rescaling the image.
pub(super) fn texture_bounds(rect: Rect, density: f32) -> Rect {
    // D3D11 rasterizes vertices on an eight-bit subpixel grid. A fit at
    // fractional DPI can otherwise turn a half-pixel tie into e.g. 50.500008.
    let coordinate = |value: f32| {
        let pixel = (value * density * 256.).round_ties_even() / 256.;
        (pixel - 0.5).ceil() / density
    };
    let edge = |p: egui::Pos2| egui::pos2(coordinate(p.x), coordinate(p.y));
    Rect::from_min_max(edge(rect.min), edge(rect.max))
}

/// One rectangle in content coordinates, independent of keyboard ownership.
/// Scrolling translates it with the thumbnails; changing selection interpolates
/// both position and aspect ratio without retaining an outgoing indicator.
#[derive(Default)]
pub(super) struct Indicator {
    rect: Option<Rect>,
    time: Option<f64>,
    viewport: Option<Vec2>,
    snap_frame: Option<u64>,
}

impl Indicator {
    pub fn resume(&mut self) {
        self.time = None;
        self.snap_frame = None;
    }

    pub fn paint(&mut self, ui: &egui::Ui, card: Rect, origin: egui::Pos2, textured: bool) -> Rect {
        let time = ui.input(|input| input.time);
        let elapsed = self
            .time
            .map_or(0.0, |last| (time - last).clamp(0.0, 1.0 / 30.0));
        self.time = Some(time);
        let target = card.translate(-origin.to_vec2());
        let frame = ui.ctx().cumulative_frame_nr();
        if self.rect.is_none() || self.viewport != Some(ui.clip_rect().size()) {
            self.viewport = Some(ui.clip_rect().size());
            self.snap_frame = Some(frame);
        }
        let mut rect = self.rect.unwrap_or(target);
        let blend = (1.0 - (-elapsed / 0.055).exp()) as f32;
        rect.min += (target.min - rect.min) * blend;
        rect.max += (target.max - rect.max) * blend;
        if self.snap_frame == Some(frame) {
            rect = target;
        }
        if rect
            .min
            .distance(target.min)
            .max(rect.max.distance(target.max))
            < 0.5 / ui.ctx().pixels_per_point()
        {
            rect = target;
        } else {
            ui.ctx().request_repaint();
        }
        self.rect = Some(rect);
        // Keep interpolation continuous. Snap only in screen space, using the
        // original card at rest to avoid a round trip across a half-pixel tie.
        let screen = if rect == target {
            card
        } else {
            rect.translate(origin.to_vec2())
        };
        let density = ui.pixels_per_point();
        let bounds = if textured {
            texture_bounds(screen, density)
        } else {
            use egui::emath::GuiRounding;
            screen.round_to_pixels(density)
        };
        let rect = bounds.expand((GAP * density).round() / density);
        let length = (5.0 * density).round().max(1.0) / density;
        let thickness = density.round().max(1.0) / density;
        let mut mesh = egui::Mesh::default();
        for (corner, direction) in [
            (rect.left_top(), egui::vec2(1.0, 1.0)),
            (rect.right_top(), egui::vec2(-1.0, 1.0)),
            (rect.left_bottom(), egui::vec2(1.0, -1.0)),
            (rect.right_bottom(), egui::vec2(-1.0, -1.0)),
        ] {
            let outer = corner - direction * thickness;
            for size in [egui::vec2(length, thickness), egui::vec2(thickness, length)] {
                mesh.add_colored_rect(
                    Rect::from_two_pos(outer, outer + size * direction),
                    crate::chrome::FOREGROUND,
                );
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        rect
    }
}

#[cfg(test)]
pub(super) fn bracket_arms(output: &egui::FullOutput) -> Vec<Rect> {
    let mut arms = Vec::new();
    for shape in &output.shapes {
        if let egui::Shape::Mesh(mesh) = &shape.shape
            && mesh.vertices.len() == 32
            && mesh
                .vertices
                .iter()
                .all(|v| v.color == crate::chrome::FOREGROUND && v.uv == egui::epaint::WHITE_UV)
        {
            for quad in mesh.vertices.as_chunks::<4>().0 {
                arms.push(Rect::from_two_pos(quad[0].pos, quad[3].pos));
            }
        }
    }
    arms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bracket_gap_tracks_the_covered_texels_at_fractional_positions() {
        for density in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            let _ = context.run_ui(Default::default(), |ui| {
                for fraction in [0.0, 0.25, 0.5, 0.75] {
                    let card = Rect::from_min_max(
                        egui::pos2(80.0 + fraction, 75.5) / density,
                        egui::pos2(200.5, 134.0 + fraction) / density,
                    );
                    let drawn =
                        Indicator::default().paint(ui, card, egui::pos2(-2134.77, 45.2), true);
                    let gap = (GAP * density).round();
                    let shift = if fraction > 0.5 { 1.0 } else { 0.0 };
                    for (edge, expected) in [
                        (drawn.left(), 80.0 + shift - gap),
                        (drawn.top(), 75.0 - gap),
                        (drawn.right(), 200.0 + gap),
                        (drawn.bottom(), 134.0 + shift + gap),
                    ] {
                        assert!(
                            (edge * density - expected).abs() < 0.001,
                            "{card:?} at {density}x"
                        );
                    }
                }
            });
        }
    }

    #[test]
    fn tab_view_restores_its_indicator_without_interpolating_from_another_tab() {
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::indicator::tests::tab_view_restores_its_indicator_without_interpolating_from_another_tab",
        ) else {
            return;
        };
        let context = crate::fonts::test_context();
        let mut strip =
            ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                .expect("strip");
        let a = Rect::from_min_size(egui::pos2(50.0, 80.0), egui::vec2(120.0, 60.0));
        let b = Rect::from_min_size(egui::pos2(380.0, 60.0), egui::vec2(60.0, 120.0));
        let paint = |strip: &mut ThumbnailView, target, time| {
            let mut drawn = Rect::NOTHING;
            let _ = context.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, 480.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    drawn = strip.indicator.paint(ui, target, egui::Pos2::ZERO, false);
                },
            );
            drawn
        };
        let before = paint(&mut strip, a, 1.0);
        let view = strip.take_view();
        paint(&mut strip, b, 2.0);
        strip.restore_view(view);
        assert_eq!(paint(&mut strip, a, 30.0), before);
        assert_eq!(paint(&mut strip, a, 30.01), before);
    }

    #[test]
    fn selection_brackets_interpolate_and_survive_blank_clicks_window_switches_and_pages() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            let root =
                std::env::temp_dir().join(format!("towavue-indicator-{}", std::process::id()));
            let snapshot = FolderSnapshot {
                folder_identity: towavue_core::ShellIdentity::new(vec![]),
                folder_path: root.clone(),
                items: (0..30)
                    .map(|index| towavue_core::FolderMediaItem {
                        identity: towavue_core::ShellIdentity::new(vec![]),
                        path: root.join(format!("{index}.png")),
                        kind: MediaKind::Image,
                    })
                    .collect(),
                sort_columns: vec![],
                source: towavue_core::FolderSnapshotSource::NaturalNameFallback,
                generation: 1,
                captured_at: std::time::SystemTime::now(),
            };
            let mut strip = ThumbnailView::new(
                PreviewCache::new(root.join("cache")).expect("test value"),
                || {},
            )
            .expect("test value");
            for (index, size) in [[160, 80], [80, 160]].into_iter().enumerate() {
                let texture = context.load_texture(
                    "aspect",
                    egui::ColorImage::filled(size, Color32::WHITE),
                    Default::default(),
                );
                strip
                    .previews
                    .insert(snapshot.items[index].path.clone(), Ok((texture, None)));
            }
            let mut time = 0.0;
            let mut frame = |strip: &mut ThumbnailView, events, focused| {
                time += 1.0 / 60.0;
                let output = context.run_ui(
                    egui::RawInput {
                        time: Some(time),
                        events,
                        focused,
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(640.0, 480.0),
                        )),
                        ..Default::default()
                    },
                    |_| {
                        let mut actions = Vec::new();
                        strip.show_legacy_horizontal(
                            &context,
                            context.content_rect(),
                            Some(&snapshot),
                            Some(&snapshot.items[0].path),
                            true,
                            &mut actions,
                        );
                        assert!(actions.is_empty());
                        if context.current_pass_index() == 0 {
                            context.request_discard("indicator must advance once per frame");
                        }
                    },
                );
                let arms = bracket_arms(&output);
                assert_eq!(arms.len(), 8, "one persistent set of four corners");
                for arm in arms {
                    for edge in [arm.left(), arm.right(), arm.top(), arm.bottom()] {
                        let px = edge * density;
                        assert!((px - px.round()).abs() < 0.001);
                    }
                    assert!(
                        (arm.size().max_elem() * density - (5.0 * density).round()).abs() < 0.001
                    );
                    assert!((arm.size().min_elem() * density - density.round()).abs() < 0.001);
                }
                output
            };
            for _ in 0..3 {
                frame(&mut strip, vec![], true);
            }
            let old = strip.indicator.rect.expect("test value");
            let target = strip
                .card_paths
                .iter()
                .find(|(_, _, index)| *index == 1)
                .expect("test value")
                .0;
            let bounds = context.read_response(target).expect("test value").rect;
            frame(
                &mut strip,
                vec![egui::Event::PointerMoved(bounds.center())],
                true,
            );
            assert_eq!(strip.selection.as_ref(), Some(&snapshot.items[1].path));
            frame(&mut strip, vec![], true);
            let moving = strip.indicator.rect.expect("test value");
            assert!(
                moving.center().x > old.center().x && moving.center().x < old.center().x + 130.0,
                "{old:?} -> {moving:?}"
            );
            assert!(moving.width() < old.width() && moving.height() > old.height());
            for _ in 0..40 {
                frame(&mut strip, vec![], true);
            }
            assert_eq!(
                context
                    .read_response(target)
                    .expect("test value")
                    .rect
                    .size(),
                bounds.size(),
                "no thumbnail zoom"
            );
            let selected = strip.selection.clone();
            let offset = strip.scroll_offset;
            let blank = egui::pos2(20.0, 20.0);
            for pressed in [true, false] {
                frame(
                    &mut strip,
                    vec![egui::Event::PointerButton {
                        pos: blank,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    true,
                );
            }
            frame(&mut strip, vec![egui::Event::WindowFocused(false)], false);
            frame(
                &mut strip,
                vec![
                    egui::Event::WindowFocused(true),
                    egui::Event::PointerMoved(egui::pos2(320.0, 220.0)),
                ],
                true,
            );
            for _ in 0..3 {
                frame(&mut strip, vec![], true);
            }
            assert_eq!(strip.selection, selected);
            assert_eq!(strip.scroll_offset, offset);
            let page = |key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&mut strip, vec![page(egui::Key::PageDown)], true);
            assert!(
                strip.scroll_offset > offset && strip.scroll_offset < offset + 624.0,
                "page scroll interpolates"
            );
            for _ in 0..45 {
                frame(&mut strip, vec![], true);
            }
            assert!(
                (strip.scroll_offset - offset - 624.0).abs() < 0.01,
                "one viewport, once across discarded passes"
            );
            assert_eq!(strip.selection, selected);
            strip.focus_current();
            frame(&mut strip, vec![], true);
            assert_eq!(strip.scroll_offset, 0.0);
            assert_eq!(strip.selection.as_ref(), Some(&snapshot.items[0].path));
        }
    }
}
