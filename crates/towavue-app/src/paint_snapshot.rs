use std::sync::Arc;

use egui::{Context, LayerId, TextureHandle, layers::ShapeIdx};

pub(crate) struct PaintSnapshot {
    pub(crate) shapes: Vec<egui::epaint::ClippedShape>,
    // Shape texture IDs alone do not own their pixels. Keep managed textures
    // alive after the source card/thumbnail cache releases its handles.
    _textures: Vec<TextureHandle>,
}

impl PaintSnapshot {
    pub(crate) fn capture(context: &Context, layer: LayerId, first: ShapeIdx) -> Self {
        let shapes = context.graphics(|graphics| {
            graphics
                .get(layer)
                .map(|list| {
                    list.all_entries()
                        .skip(first.0)
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        let mut ids = Vec::new();
        fn textures(shape: &egui::Shape, ids: &mut Vec<egui::TextureId>) {
            if let egui::Shape::Vec(shapes) = shape {
                for shape in shapes {
                    textures(shape, ids);
                }
            } else {
                let id = shape.texture_id();
                if matches!(id, egui::TextureId::Managed(value) if value != 0) && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
        }
        for shape in &shapes {
            textures(&shape.shape, &mut ids);
        }
        let manager = context.tex_manager();
        let textures = ids
            .into_iter()
            .filter_map(|id| {
                let mut textures = manager.write();
                textures.meta(id)?;
                textures.retain(id);
                Some(TextureHandle::new(Arc::clone(&manager), id))
            })
            .collect();
        Self {
            shapes,
            _textures: textures,
        }
    }
}
