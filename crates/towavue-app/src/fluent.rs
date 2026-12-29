use egui::{Color32, Rect, TextureHandle, TextureOptions, Ui};
use tiny_skia::{FillRule, Paint, Pixmap, Transform};

mod paths;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Kind {
    Rotate,
    Search,
    Pin,
    ChevronUp,
    ChevronRight,
    ChevronDown,
    ChevronLeft,
    Circle,
    Speaker,
    SpeakerMute,
    Settings,
    #[cfg(test)]
    Dismiss,
    TabDismiss,
    KeyCommand,
    Keyboard,
    ArrowSortDownLines,
    ArrowEnterLeft,
    Edit,
    Add,
    Play,
    Pause,
    Previous,
    Next,
    Repeat,
    RepeatOff,
    RepeatOne,
    ClockPause,
    Shuffle,
    ShuffleOff,
    Image,
    DocumentArrowRight,
    FolderOpen,
    Folder,
    Checkmark,
    Frame,
    #[cfg(test)]
    ImageMultipleOff,
    ImageMultiple,
    Link,
    LinkOff,
    FolderOpenVertical,
    Video,
    Audio,
    Back,
    Move,
}

// The Add path has one-unit arms centered at (8, 8). Center odd-width
// strokes on texels and even-width strokes between them.
fn add_offset(size: u32) -> f32 {
    let width = (size as f32 / 16.0).round().max(1.0);
    let edge = (size as f32 - width) * 0.5;
    edge.round() - edge
}

/// Shared, pinned SVG geometry for UI glyphs and the native taskbar transport.
/// White premultiplied texels allow UI tinting without another rasterization.
pub(crate) fn render(kind: Kind, size: u32, logical_size: f32) -> Option<Pixmap> {
    if !(1..=256).contains(&size) || !logical_size.is_finite() || logical_size <= 0.0 {
        return None;
    }
    let mut image = Pixmap::new(size, size)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    // Crop tab artwork to its ink bounds so the outer edges land on physical
    // pixel boundaries. Paths are generated in a shared 16-unit coordinate space.
    let (origin, extent) = match kind {
        Kind::TabDismiss => (2.0 * 16.0 / 12.0, 8.0 * 16.0 / 12.0),
        Kind::Circle => (1.0, 14.0),
        _ => (0.0, 16.0),
    };
    let scale = size as f32 / extent;
    let mut transform = Transform::from_scale(scale, scale).pre_translate(-origin, -origin);
    if kind == Kind::Checkmark {
        // Enlarge the ink inside the same slot. The long arm runs from
        // (5.5, 11.54) to (13.5, 4). Make it a 45-degree diagonal through
        // pixel centers so its coverage stays constant along the stroke.
        let sx = size as f32 / 15.0;
        let sy = sx * 8.0 / 7.54;
        let center = size as f32 * 0.5;
        let x = center - 8.0 * sx;
        let tip_x = center + 5.5 * sx;
        let tip_y = center - 3.75 * sy;
        let y = (tip_x + tip_y).round() - tip_x - 4.0 * sy;
        transform = Transform::from_scale(sx, sy).post_translate(x, y);
    }
    if kind == Kind::ArrowEnterLeft {
        // In the 20-unit original the return stroke is centered at y=11.5
        // and the stem at x=17.5. Snap each independently inside the same slot.
        let unit = size as f32 / 20.;
        let half = unit.round().max(1.) * 0.5;
        let offset = |center: f32| (center * unit - half).round() + half - center * unit;
        transform = transform.post_translate(offset(17.5), offset(11.5));
    }
    if kind == Kind::Add {
        let offset = add_offset(size);
        transform = transform.post_translate(offset, offset);
        // At fractional DPI, sample the thin arms at pixel centers so the
        // stroke occupies whole pixels. Keep rounded caps at integral scales.
        paint.anti_alias = scale.fract() == 0.0;
    }
    fill(&mut image, kind, &paint, transform);
    Some(image)
}

/// Reuse exact upstream compound paths, including holes, at every native surface.
pub(crate) fn fill(image: &mut Pixmap, kind: Kind, paint: &Paint<'_>, transform: Transform) {
    // Upstream Play uses optical centering (issue #137). Its silhouette spans
    // x=4..15 in a 16-point canvas. Center its bounds for our compact buttons;
    // applying the translation before scaling also fixes native taskbar icons.
    let transform = if kind == Kind::Play {
        // Snap the vertical edge in device space without scaling the glyph.
        let left = transform.tx + 2.5 * transform.sx;
        transform
            .pre_translate(-1.5, 0.0)
            .post_translate(left.round() - left, 0.0)
    } else if matches!(
        kind,
        Kind::Link | Kind::LinkOff | Kind::ChevronRight | Kind::ChevronDown | Kind::ChevronLeft
    ) {
        let angle = match kind {
            Kind::ChevronDown => 180.0,
            Kind::ChevronLeft => -90.0,
            _ => 90.0,
        };
        transform
            .pre_translate(8.0, 8.0)
            .pre_rotate(angle)
            .pre_translate(-8.0, -8.0)
    } else {
        transform
    };
    for path in paths::paths(kind) {
        image.fill_path(&path, paint, FillRule::Winding, transform, None);
        // At 100–125% the one-unit strokes are thinner than a texel. Reinforce
        // their coverage inside the same outline without widening the glyph.
        if kind == Kind::ArrowEnterLeft && image.width() <= 15 {
            image.fill_path(&path, paint, FillRule::Winding, transform, None);
        }
    }
}

pub(crate) fn paint(ui: &Ui, rect: Rect, kind: Kind, color: Color32) {
    paint_icon(ui.painter(), rect, kind, color);
}

pub(crate) fn paint_icon(painter: &egui::Painter, rect: Rect, kind: Kind, color: Color32) {
    let points = match kind {
        Kind::TabDismiss | Kind::Circle => 8.0,
        Kind::ArrowEnterLeft => 12.0,
        Kind::Checkmark if rect.width() < 16.0 => 12.0,
        _ => 16.0,
    };
    let density = painter.ctx().pixels_per_point();
    let size = (points * density).round().clamp(1.0, 256.0) as u32;
    // Reuse each glyph across controls and tints, replacing its texture on DPI changes.
    let id = egui::Id::new(("fluent-icon", kind));
    // Checkbox and palette marks may be visible together at different sizes.
    let id = if points == 12.0 {
        id.with("checkbox")
    } else {
        id
    };
    let cached = painter
        .ctx()
        .data(|data| data.get_temp::<(u32, TextureHandle)>(id));
    let texture = if let Some((old_size, texture)) = cached
        && old_size == size
    {
        texture
    } else {
        let Some(pixels) = render(kind, size, 16.0) else {
            return;
        };
        let texture = painter.ctx().load_texture(
            "fluent-icon",
            egui::ColorImage::from_rgba_premultiplied([size as usize; 2], pixels.data()),
            TextureOptions::LINEAR,
        );
        painter
            .ctx()
            .data_mut(|data| data.insert_temp(id, (size, texture.clone())));
        texture
    };
    let mut center = size as f32 * 0.5;
    if kind == Kind::Add {
        center += add_offset(size);
    }
    let origin = (rect.center() * density - egui::Vec2::splat(center)).round() / density;
    let bounds = Rect::from_min_size(origin, egui::Vec2::splat(size as f32 / density));
    painter.image(
        texture.id(),
        bounds,
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        color,
    );
}

#[cfg(test)]
pub(crate) fn painted<'a>(
    context: &egui::Context,
    shape: &'a egui::Shape,
    kind: Kind,
) -> Option<&'a egui::Mesh> {
    let egui::Shape::Mesh(mesh) = shape else {
        return None;
    };
    let id = egui::Id::new(("fluent-icon", kind));
    [id, id.with("checkbox")].into_iter().find_map(|key| {
        context
            .data(|data| data.get_temp::<(u32, TextureHandle)>(key))
            .filter(|(_, texture)| texture.id() == mesh.texture_id)
            .map(|_| mesh.as_ref())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkmarks_keep_a_sharp_diagonal_inside_both_slots() {
        for size in [12, 15, 16, 18, 20, 21, 24, 28, 32] {
            let mark = render(Kind::Checkmark, size, 16.0).expect("checkmark");
            let alpha = |x, y| mark.pixel(x, y).expect("pixel").alpha();
            for i in 0..size {
                assert_eq!(
                    alpha(0, i) | alpha(size - 1, i) | alpha(i, 0) | alpha(i, size - 1),
                    0
                );
            }
            // A 45-degree stroke through pixel centers has an unbroken core.
            let diagonal = size + (size as f32 / 10.0).round() as u32 - 1;
            for x in size / 2..size * 3 / 4 {
                assert!(
                    alpha(x, diagonal - x) >= 180,
                    "weak stroke at {size}px, x={x}"
                );
            }
        }
    }

    #[test]
    fn enter_strokes_land_on_physical_pixels() {
        for size in [12, 15, 18, 21, 24] {
            let icon = render(Kind::ArrowEnterLeft, size, 16.).expect("enter");
            let unit = size as f32 / 20.;
            for (center, horizontal) in [(11.5, true), (17.5, false)] {
                let axis = (center * unit - 0.5).round() as u32;
                let alpha = |i| {
                    let (x, y) = if horizontal {
                        (size / 2, i)
                    } else {
                        (i, (6.5 * unit).round() as u32)
                    };
                    icon.pixel(x, y).expect("stem").alpha()
                };
                assert!(alpha(axis) >= 140, "weak stroke at {size}");
                assert!(
                    alpha(axis - 1) <= 40 && alpha(axis + 1) <= 40,
                    "split stroke at {size}"
                );
            }
        }
    }

    #[test]
    fn add_arms_are_centered_on_whole_pixels() {
        for (size, width) in [
            (16, 1),
            (18, 1),
            (20, 1),
            (24, 2),
            (28, 2),
            (32, 2),
            (48, 3),
        ] {
            let icon = render(Kind::Add, size, 16.0).expect("add");
            let edge = (size - width).div_ceil(2);
            for i in 0..size {
                let alpha = if (edge..edge + width).contains(&i) {
                    255
                } else {
                    0
                };
                assert_eq!(
                    icon.pixel(i, size / 4).expect("vertical").alpha(),
                    alpha,
                    "size={size}, x={i}"
                );
                assert_eq!(
                    icon.pixel(size / 4, i).expect("horizontal").alpha(),
                    alpha,
                    "size={size}, y={i}"
                );
            }
        }
    }

    #[test]
    fn tab_artwork_reaches_pixel_edges_and_retains_the_regular_dismiss_stroke() {
        for density in [1.0_f32, 1.25, 1.5, 2.0] {
            let size = (8.0 * density).round() as u32;
            let full_size = (16.0 * density).round() as u32;
            let compact = render(Kind::TabDismiss, size, 8.0).expect("tab dismiss");
            let full = render(Kind::Dismiss, full_size, 16.0).expect("regular dismiss");
            let dot = render(Kind::Circle, size, 8.0).expect("unsaved circle");
            for i in [0, size - 1] {
                assert!(dot.pixel(i, size / 2).expect("pixel within glyph").alpha() >= 208);
                assert!(dot.pixel(size / 2, i).expect("pixel within glyph").alpha() >= 208);
                assert_eq!(dot.pixel(i, i).expect("pixel within glyph").alpha(), 0);
                assert!(compact.pixel(i, i).expect("pixel within glyph").alpha() >= 128);
            }
            // Compare the interior of the diagonals, away from the different
            // end caps, at the same positions relative to each glyph's center.
            let offset = (full_size - size) / 2;
            let inset = size / 4;
            for y in inset..size - inset {
                for x in inset..size - inset {
                    let tab_alpha = compact.pixel(x, y).expect("pixel within glyph").alpha();
                    let regular_alpha = full
                        .pixel(x + offset, y + offset)
                        .expect("pixel within glyph")
                        .alpha();
                    assert!(
                        tab_alpha.abs_diff(regular_alpha) <= 32,
                        "{density}x at ({x}, {y}): tab {tab_alpha}, regular {regular_alpha}"
                    );
                }
            }
        }
    }

    #[test]
    fn play_silhouette_is_centered_at_ui_and_taskbar_densities() {
        for size in [16, 20, 24, 32, 40, 48, 64, 96] {
            let image = render(Kind::Play, size, 16.0).expect("raster");
            let xs: Vec<_> = image
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, pixel)| pixel[3] > 128)
                .map(|(index, _)| index as u32 % size)
                .collect();
            let left = (2.5 * size as f32 / 16.0).round() as u32;
            for (x, alpha) in [(left - 1, 0), (left, 255)] {
                assert_eq!(
                    image.pixel(x, size / 2).expect("edge").alpha(),
                    alpha,
                    "{size}px"
                );
            }
            let sum = xs.iter().min().expect("test value") + xs.iter().max().expect("test value");
            assert!(
                (sum as f32 - (size - 1) as f32).abs() <= 1.0,
                "size={size}: bounds sum={sum}"
            );
        }
    }

    #[test]
    fn fluent_rasters_keep_distinct_premultiplied_unclipped_artwork_at_each_density() {
        let kinds = [
            Kind::Play,
            Kind::Pause,
            Kind::Previous,
            Kind::Next,
            Kind::Repeat,
            Kind::RepeatOff,
            Kind::RepeatOne,
            Kind::ClockPause,
            Kind::Shuffle,
            Kind::ShuffleOff,
            Kind::Image,
            Kind::Checkmark,
            Kind::Frame,
            Kind::ImageMultipleOff,
            Kind::ImageMultiple,
            Kind::Link,
            Kind::LinkOff,
            Kind::KeyCommand,
            Kind::Keyboard,
            Kind::FolderOpenVertical,
            Kind::Video,
            Kind::Audio,
            Kind::Back,
            Kind::Move,
            Kind::Search,
            Kind::Pin,
            Kind::ChevronUp,
            Kind::ChevronRight,
            Kind::ChevronLeft,
            Kind::ChevronDown,
            Kind::Speaker,
            Kind::SpeakerMute,
            Kind::Circle,
            Kind::Settings,
            Kind::Dismiss,
        ];
        for logical in [16.0, 32.0] {
            for density in [1.0, 1.25, 1.5, 2.0, 3.0] {
                let size = (logical * density) as u32;
                let images = kinds.map(|kind| render(kind, size, logical).expect("raster"));
                for (index, image) in images.iter().enumerate() {
                    let pixels = image.data().as_chunks::<4>().0;
                    assert!(
                        pixels
                            .iter()
                            .all(|p| p[0] == p[1] && p[1] == p[2] && p[2] == p[3])
                    );
                    // One-point diagonal strokes can cover less than a full texel
                    // at small sizes; retain the stronger bound for filled artwork.
                    let minimum = if matches!(
                        kinds[index],
                        Kind::ChevronUp
                            | Kind::ChevronRight
                            | Kind::ChevronLeft
                            | Kind::ChevronDown
                            | Kind::Dismiss
                    ) {
                        128
                    } else {
                        200
                    };
                    let coverage = pixels.iter().map(|p| p[3]).max().expect("pixels");
                    assert!(
                        coverage > minimum,
                        "{:?} at {size}px: alpha {coverage}",
                        kinds[index]
                    );
                    // Some upstream icons intentionally reach the canvas edge.
                    // Check their geometry instead of imposing Lucide's inset.
                    for path in paths::paths(kinds[index]) {
                        let bounds = path.bounds();
                        assert!(bounds.left() >= 0.0 && bounds.top() >= 0.0);
                        assert!(bounds.right() <= 16.0 && bounds.bottom() <= 16.0);
                    }
                    for other in &images[index + 1..] {
                        assert_ne!(image.data(), other.data());
                    }
                    if let Some(directory) = std::env::var_os("TOWAVUE_FLUENT_ARTIFACTS") {
                        let directory = std::path::PathBuf::from(directory);
                        std::fs::create_dir_all(&directory).expect("artifact directory");
                        std::fs::write(
                            directory.join(format!("{}-{size}-{index}.rgba", logical as u32)),
                            image.data(),
                        )
                        .expect("raster artifact");
                    }
                }
            }
        }
    }
}
