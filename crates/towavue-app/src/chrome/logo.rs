use super::{FAINT, FOREGROUND, ICON_SIZE, MUTED};
use crate::menu::Section;
use egui::{ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Ui, Vec2};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

// Owner-supplied silhouettes. The long lower-right stroke belongs only
// to the base artwork, never to the selected diagonal arrow.
fn polygon(section: Option<Section>) -> &'static [(f32, f32)] {
    match section {
        None => &[
            (15.62, 15.09),
            (6.88, 5.88),
            (15.48, 2.14),
            (15.22, 1.46),
            (6.79, 4.45),
            (8.14, 0.28),
            (7.45, 0.0),
            (5.39, 4.43),
            (1.55, 1.02),
            (1.02, 1.55),
            (4.43, 5.39),
            (0.0, 7.45),
            (0.28, 8.14),
            (4.45, 6.79),
            (1.46, 15.22),
            (2.14, 15.48),
            (5.88, 6.88),
            (15.09, 15.62),
        ],
        Some(Section::View) => &[
            (15.48, 2.15),
            (5.42, 6.52),
            (1.02, 1.56),
            (1.55, 1.03),
            (5.39, 4.44),
            (7.45, 0.01),
            (8.14, 0.29),
            (6.78, 4.46),
            (15.22, 1.47),
        ],
        Some(Section::File) => &[
            (1.55, 1.03),
            (1.02, 1.56),
            (4.42, 5.4),
            (0.0, 7.46),
            (0.27, 8.15),
            (4.44, 6.8),
            (1.45, 15.23),
            (2.14, 15.49),
            (6.51, 5.43),
        ],
        Some(Section::Edit) => &[
            (8.14, 0.28),
            (6.21, 6.21),
            (0.28, 8.14),
            (0.0, 7.46),
            (4.43, 5.39),
            (1.02, 1.56),
            (1.55, 1.02),
            (5.39, 4.43),
            (7.45, 0.0),
        ],
    }
}

fn render(section: Option<Section>, size: u32) -> Option<Pixmap> {
    let points = polygon(section);
    let mut path = PathBuilder::new();
    path.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] {
        path.line_to(x, y);
    }
    path.close();
    let mut mask = Pixmap::new(size, size)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    mask.fill_path(
        &path.finish()?,
        &paint,
        FillRule::Winding,
        Transform::from_scale(size as f32 / 15.62, size as f32 / 15.62),
        None,
    );
    Some(mask)
}

pub fn logo(ui: &Ui, rect: Rect, selected: Option<Section>, highlighted: bool) {
    sized_logo(ui, rect, selected, highlighted, ICON_SIZE);
}

pub(crate) fn sized_logo(
    ui: &Ui,
    rect: Rect,
    selected: Option<Section>,
    highlighted: bool,
    points: f32,
) {
    let density = ui.ctx().pixels_per_point();
    let size = (points * density).round().clamp(1.0, 256.0) as u32;
    let origin = (rect.center() * density - Vec2::splat(size as f32 * 0.5)).round() / density;
    let bounds = Rect::from_min_size(origin, Vec2::splat(size as f32 / density));
    let base = if selected.is_some() {
        FAINT
    } else if highlighted {
        MUTED
    } else {
        FOREGROUND
    };
    for (section, tint) in
        std::iter::once((None, base)).chain(selected.map(|s| (Some(s), FOREGROUND)))
    {
        // Keep at most one DPI per mask. Hover changes only the tint.
        let id = ui.id().with(("menu-logo", section.map(|s| s as u8)));
        let cached = ui.ctx().data(|d| d.get_temp::<TextureHandle>(id));
        let texture = if let Some(texture) = cached.filter(|t| t.size()[0] == size as usize) {
            texture
        } else {
            let Some(mask) = render(section, size) else {
                continue;
            };
            let texture = ui.ctx().load_texture(
                "menu-logo",
                ColorImage::from_rgba_premultiplied([size as usize; 2], mask.data()),
                TextureOptions::LINEAR,
            );
            ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        };
        ui.painter().image(
            texture.id(),
            bounds,
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
            tint,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_base_contains_the_long_lower_right_stroke() {
        for size in [16, 20, 32, 64] {
            for section in [
                None,
                Some(Section::Edit),
                Some(Section::File),
                Some(Section::View),
            ] {
                let mask = render(section, size).expect("mask");
                let lit = |x, y| mask.pixel(x, y).expect("pixel").alpha() > 0;
                assert!(lit(size / 5, size / 5));
                assert_eq!(lit(size * 3 / 4, size * 3 / 4), section.is_none());
                assert_eq!(
                    lit(size / 5, size * 3 / 4),
                    matches!(section, None | Some(Section::File))
                );
                assert_eq!(
                    lit(size * 3 / 4, size / 5),
                    matches!(section, None | Some(Section::View))
                );
            }
        }
    }
}
