use crate::chrome;
use egui::{ColorImage, Context, Id, Painter, Rect, Shape, TextureHandle, TextureOptions};

pub(super) fn set(context: &Context, enabled: bool) {
    context.data_mut(|data| data.insert_temp(Id::new("transparency-background"), enabled));
}

pub(super) fn enabled(context: &Context) -> bool {
    context
        .data(|data| data.get_temp(Id::new("transparency-background")))
        .unwrap_or(false)
}

fn tile() -> ColorImage {
    ColorImage::new(
        [2, 2],
        vec![chrome::TRACK, chrome::BORDER, chrome::BORDER, chrome::TRACK],
    )
}

fn cached(context: &Context) -> Option<TextureHandle> {
    context.data(|data| data.get_temp(Id::new("checker-tile")))
}

pub(super) fn restored_tile(
    context: &Context,
) -> Option<(egui::TextureId, egui::epaint::ImageDelta)> {
    Some((
        cached(context)?.id(),
        egui::epaint::ImageDelta::full(tile(), TextureOptions::NEAREST_REPEAT),
    ))
}

// A repeated two-by-two texture keeps the geometry constant at every zoom level.
// Clip before computing UVs so even a very large image uses viewport-sized coordinates.
pub(super) fn checkerboard(painter: &Painter, rect: Rect) -> Shape {
    let rect = rect.intersect(painter.clip_rect());
    if !rect.is_positive() {
        return Shape::Noop;
    }
    let context = painter.ctx();
    let handle = cached(context).unwrap_or_else(|| {
        let texture = context.load_texture("checker-tile", tile(), TextureOptions::NEAREST_REPEAT);
        context.data_mut(|data| data.insert_temp(Id::new("checker-tile"), texture.clone()));
        texture
    });
    let uv = Rect::from_min_size(egui::Pos2::ZERO, rect.size() / 24.0);
    Shape::image(handle.id(), rect, uv, egui::Color32::WHITE)
}

// Keep the image mesh at the top level for image-sequence presentation tracking.
pub(super) fn behind_image(painter: &Painter, rect: Rect) {
    if enabled(painter.ctx()) {
        painter.add(checkerboard(painter, rect));
    }
}

pub(super) fn reserve(painter: &Painter) -> Option<egui::layers::ShapeIdx> {
    enabled(painter.ctx()).then(|| painter.add(Shape::Noop))
}

pub(super) fn thumbnail(painter: &Painter, rect: Rect) {
    if enabled(painter.ctx()) {
        painter.rect_filled(rect, 0.0, chrome::BORDER);
    }
}
