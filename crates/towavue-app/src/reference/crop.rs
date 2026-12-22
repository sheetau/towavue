//! A crop stays in layer pixel coordinates until the second Crop command.
//! Camera movement, orientation and a previous crop do not change its meaning.
use super::{scene::*, *};

#[derive(Clone, Copy)]
pub(super) struct Crop {
    pub id: u64,
    pub selection: Option<UnitRect>,
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub before: Crop,
    // None moves an existing rectangle.
    pub edge: Option<SelectionDrag>,
}

impl Crop {
    pub fn pose(self, scene: &Scene) -> Option<Pose> {
        scene
            .layers
            .iter()
            .find(|l| l.id == self.id)
            .map(|l| l.pose)
    }

    pub fn hit(self, pose: Pose, point: Pos2, zoom: f32) -> Option<SelectionDrag> {
        if let Some(region) = self.selection {
            let rect = selection_rect(pose.crop, region);
            // Resolve the ordinary eight-point handle tolerance in the
            // layer's own axes, including flipped and rotated layers.
            let scale = egui::vec2(pose.axes[0].length(), pose.axes[1].length()) * zoom;
            let local = Pos2::ZERO + (point - rect.min) * scale;
            if let Some(edge) =
                selection_handle(local, Rect::from_min_size(Pos2::ZERO, rect.size() * scale))
            {
                return Some(edge);
            }
            if rect.contains(point) {
                return None;
            }
        }
        Some(SelectionDrag::New(unit_point(point, pose.crop)))
    }
}

impl Drag {
    pub fn update(self, pose: Pose, start: Pos2, end: Pos2, shift: bool) -> Option<UnitRect> {
        let size = (
            pose.crop.width().round() as u32,
            pose.crop.height().round() as u32,
        );
        let point = unit_point(end, pose.crop);
        let region = match self.edge {
            Some(SelectionDrag::New(anchor)) => {
                if !pose.crop.contains(start)
                    && !Rect::from_two_pos(start, end)
                        .intersect(pose.crop)
                        .is_positive()
                {
                    return None;
                }
                UnitRect::from_drag(anchor, point, size, shift)
            }
            Some(edge) => selection::resized(self.before.selection?, edge, point, shift, size),
            None => {
                let rect = selection_rect(pose.crop, self.before.selection?);
                let delta = (end - start)
                    .round()
                    .clamp(pose.crop.min - rect.min, pose.crop.max - rect.max);
                UnitRect {
                    min: unit_point(rect.min + delta, pose.crop),
                    max: unit_point(rect.max + delta, pose.crop),
                }
            }
        };
        PixelCrop::from_selection(region, size, MediaKind::Image).map(|crop| crop.unit_rect(size))
    }
}
