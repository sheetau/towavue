use super::{scene::*, *};
use egui::{CursorIcon, PointerButton, vec2};
use std::collections::btree_map::Entry;

pub(super) struct Surface {
    pub view: Rect,
    pub cropping: bool,
    drag: Option<Drag>,
    visible: BTreeMap<usize, ImagePresentation>,
}
impl Default for Surface {
    fn default() -> Self {
        Self {
            view: Rect::from_min_size(Pos2::ZERO, vec2(960., 540.)),
            cropping: false,
            drag: None,
            visible: BTreeMap::new(),
        }
    }
}
struct Scale {
    edge: SelectionDrag,
    original: Pos2,
    opposite: Vec2,
    centered: bool,
    start: Pos2,
    base_center: Pos2,
    base_factor: f32,
    center: Pos2,
    factor: f32,
    limits: (f32, f32),
}

impl Scale {
    fn new(
        scene: &Scene,
        edge: SelectionDrag,
        opposite: Pos2,
        start: Pos2,
        centered: bool,
    ) -> Self {
        let center = scene.bounds(true).center();
        let mut limits = (0.001_f32, 1000_f32);
        for layer in &scene.layers {
            if scene.selected.contains(&layer.id) {
                let scale = layer.pose.axes[0].length();
                limits.0 = limits.0.max((0.0001 / scale).min(1.));
                limits.1 = limits.1.min((10000. / scale).max(1.));
            }
        }
        Self {
            edge,
            original: center,
            opposite: opposite - center,
            centered,
            start,
            base_center: center,
            base_factor: 1.,
            center,
            factor: 1.,
            limits,
        }
    }

    fn update(&mut self, last: Pos2, point: Pos2, shift: bool) {
        // Rebase at the live pose when Shift changes. Keep a single undo
        // boundary and never apply incremental transforms to source pixels.
        if shift != self.centered {
            self.centered = shift;
            self.start = last;
            self.base_center = self.center;
            self.base_factor = self.factor;
        }
        let offset = self.opposite * self.base_factor;
        let arm = if shift { -offset } else { -offset * 2. };
        let delta = point - self.start;
        let ratio = 1. + delta.dot(arm) / arm.length_sq().max(1e-12);
        self.factor = (self.base_factor * ratio).clamp(self.limits.0, self.limits.1);
        self.center = if shift {
            self.base_center
        } else {
            self.base_center + self.opposite * (self.base_factor - self.factor)
        };
    }
}

enum Gesture {
    Pan(scene::Camera),
    Marquee(BTreeSet<u64>),
    Move,
    Scale(Scale),
    Rotate(Pos2),
    Crop,
}
struct Drag {
    start: Pos2,
    current: Pos2,
    before: Slots,
    gesture: Gesture,
}

impl Surface {
    pub fn cancel(&mut self, scene: &mut Scene) -> bool {
        let cropping = std::mem::take(&mut self.cropping);
        let Some(drag) = self.drag.take() else {
            return cropping;
        };
        match drag.gesture {
            Gesture::Pan(camera) => scene.camera = camera,
            Gesture::Marquee(selection) => scene.selected = selection,
            _ => {
                for (index, item) in drag.before {
                    scene.layers[index] = item;
                }
            }
        }
        true
    }
    fn corners(&self, scene: &Scene) -> [Pos2; 4] {
        let bounds = scene.bounds(true);
        [
            bounds.left_top(),
            bounds.right_top(),
            bounds.right_bottom(),
            bounds.left_bottom(),
        ]
        .map(|p| scene.camera.screen(self.view, p))
    }
    fn handle(&self, scene: &Scene, point: Pos2) -> Option<(Pos2, SelectionDrag)> {
        if scene.selected.is_empty() {
            return None;
        }
        let corners = self.corners(scene);
        let rect = Rect::from_min_max(corners[0], corners[2]);
        let edge = selection_handle(point, rect)?;
        let anchor = match edge {
            SelectionDrag::Left => rect.right_center(),
            SelectionDrag::Right => rect.left_center(),
            SelectionDrag::Top => rect.center_bottom(),
            SelectionDrag::Bottom => rect.center_top(),
            SelectionDrag::Corner { left, top } => {
                corners[match (left, top) {
                    (true, true) => 2,
                    (false, true) => 3,
                    (true, false) => 1,
                    (false, false) => 0,
                }]
            }
            SelectionDrag::New(_) => return None,
        };
        Some((scene.camera.world(self.view, anchor), edge))
    }
    fn start(&mut self, scene: &mut Scene, p: Pos2, pan: bool, mods: egui::Modifiers) {
        let world = scene.camera.world(self.view, p);
        let gesture = if pan {
            Gesture::Pan(scene.camera)
        } else if self.cropping {
            Gesture::Crop
        } else if let Some((anchor, edge)) = self.handle(scene, p) {
            if mods.alt {
                Gesture::Rotate(scene.bounds(true).center())
            } else {
                Gesture::Scale(Scale::new(scene, edge, anchor, world, mods.shift))
            }
        } else if let Some(id) = scene.hit(world) {
            if mods.shift {
                if !scene.selected.insert(id) {
                    scene.selected.remove(&id);
                    return;
                }
            } else if !scene.selected.contains(&id) {
                scene.selected.clear();
                scene.selected.insert(id);
            }
            if mods.alt {
                Gesture::Rotate(scene.bounds(true).center())
            } else {
                Gesture::Move
            }
        } else {
            let old = scene.selected.clone();
            if !mods.shift {
                scene.selected.clear();
            }
            Gesture::Marquee(old)
        };
        let before = if matches!(gesture, Gesture::Pan(_) | Gesture::Marquee(_)) {
            Vec::new()
        } else {
            scene.slots()
        };
        self.drag = Some(Drag {
            start: p,
            current: p,
            before,
            gesture,
        });
    }
    fn update(&mut self, scene: &mut Scene, p: Pos2, shift: bool, release: bool) {
        let Some(drag) = &mut self.drag else { return };
        let last = drag.current;
        drag.current = p;
        let delta = (p - drag.start) / scene.camera.zoom;
        let start = scene.camera.world(self.view, drag.start);
        let end = start + delta;
        let moved = p.distance(drag.start) > 1.;
        match &mut drag.gesture {
            Gesture::Scale(scale) => {
                scale.update(scene.camera.world(self.view, last), end, shift);
                for (index, item) in &drag.before {
                    let pose = &mut scene.layers[*index].pose;
                    *pose = item.pose;
                    pose.rescale(scale.original, scale.center, scale.factor);
                }
            }
            Gesture::Pan(camera) => {
                scene.previous = None;
                scene.camera.center = camera.center - delta;
            }
            Gesture::Marquee(old) => {
                scene.selected.clear();
                if shift {
                    scene.selected.clone_from(old);
                }
                if moved {
                    let rect = Rect::from_two_pos(start, end);
                    scene.selected.extend(
                        scene
                            .layers
                            .iter()
                            .filter(|l| l.pose.intersects(rect))
                            .map(|l| l.id),
                    );
                }
            }
            Gesture::Crop => {
                if let Some((index, item)) = drag.before.first() {
                    let source = item.pose;
                    let mut crop = Rect::from_two_pos(source.pixel(start), source.pixel(end));
                    crop.min = crop.min.round();
                    crop.max = crop.max.round();
                    crop = crop.intersect(source.crop);
                    let pose = &mut scene.layers[*index].pose;
                    *pose = source;
                    if moved && crop.is_positive() {
                        pose.center = source.point(crop.center());
                        pose.crop = crop;
                    }
                }
            }
            _ => {
                for (index, item) in &drag.before {
                    let pose = &mut scene.layers[*index].pose;
                    *pose = item.pose;
                    if !moved {
                        continue;
                    }
                    match drag.gesture {
                        Gesture::Move => pose.center += delta,
                        Gesture::Rotate(center) => {
                            let mut angle = (end - center).angle() - (start - center).angle();
                            if shift {
                                let step = 15_f32.to_radians();
                                angle = (angle / step).round() * step;
                            }
                            pose.center = center
                                + egui::emath::Rot2::from_angle(angle) * (pose.center - center);
                            pose.rotate(angle);
                        }
                        _ => {}
                    }
                }
            }
        }
        if release {
            let drag = self.drag.take().expect("active drag");
            if matches!(drag.gesture, Gesture::Crop) {
                self.cropping = false;
            }
            if !drag.before.is_empty() {
                scene.record(drag.before);
            }
        }
    }

    fn input(&mut self, ui: &mut egui::Ui, scene: &mut Scene) {
        let response = ui.interact(
            self.view,
            ui.id().with("reference-canvas"),
            egui::Sense::click_and_drag(),
        );
        let (point, primary, secondary, mods, wheel) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.secondary_pressed(),
                i.modifiers,
                i.smooth_scroll_delta.y,
            )
        });
        let Some(p) = point else {
            if self.drag.is_some() && !ui.input(|i| i.pointer.any_down()) {
                self.cancel(scene);
            }
            return;
        };
        if response.contains_pointer() && self.drag.is_none() {
            if self.cropping {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            } else if let Some((_, edge)) = self.handle(scene, p) {
                ui.ctx().set_cursor_icon(edge.cursor());
            } else if scene.hit(scene.camera.world(self.view, p)).is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            if wheel != 0. {
                scene.previous = None;
                scene.camera.zoom_at(self.view, p, (wheel * 0.004).exp());
            }
            if primary || secondary {
                self.start(scene, p, secondary, mods);
            }
        }
        if let Some(drag) = &self.drag {
            let button = if matches!(drag.gesture, Gesture::Pan(_)) {
                PointerButton::Secondary
            } else {
                PointerButton::Primary
            };
            let (released, down) = ui.input(|i| {
                (
                    i.pointer.button_released(button),
                    i.pointer.button_down(button),
                )
            });
            if !released && !down {
                self.cancel(scene);
                return;
            }
            let cursor = match drag.gesture {
                Gesture::Scale(ref scale) => scale.edge.cursor(),
                Gesture::Crop | Gesture::Marquee(_) => CursorIcon::Crosshair,
                _ => CursorIcon::Grabbing,
            };
            self.update(scene, p, mods.shift, released);
            ui.ctx().set_cursor_icon(cursor);
        }
        if response.double_clicked() && self.drag.is_none() {
            scene.fit(self.view, !scene.selected.is_empty());
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        scene: &mut Scene,
        cache: &mut ImageTextureCache,
        sampling: TextureOptions,
        enabled: bool,
        busy: bool,
    ) {
        self.view = ui.max_rect();
        if enabled && ui.ctx().current_pass_index() == 0 {
            self.input(ui, scene);
        }
        let painter = ui.painter_at(self.view);
        if scene.layers.is_empty() {
            let key = if busy {
                Text::LoadingImages
            } else {
                Text::ReferenceEmpty
            };
            painter.text(
                self.view.center(),
                egui::Align2::CENTER_CENTER,
                localization::text(ui.ctx(), key),
                egui::TextStyle::Body.resolve(ui.style()),
                chrome::MUTED,
            );
        }
        let visible = Rect::from_min_max(
            scene.camera.world(self.view, self.view.min),
            scene.camera.world(self.view, self.view.max),
        );
        let mut used = BTreeSet::new();
        for layer in &scene.layers {
            let pose = layer.pose;
            if !pose.intersects(visible) {
                continue;
            }
            // Pointer identity is valid while the presentation retains the Arc.
            let key = Arc::as_ptr(&layer.image) as usize;
            used.insert(key);
            let image = match self.visible.entry(key) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => {
                    let Ok(image) = cache.load(
                        ui.ctx(),
                        Path::new("reference"),
                        layer.image.clone(),
                        sampling,
                    ) else {
                        continue;
                    };
                    e.insert(image)
                }
            };
            image.update_sampling(sampling);
            let (w, h) = layer.image.dimensions();
            let size = vec2(w as f32, h as f32);
            let corners = pose.corners().map(|p| scene.camera.screen(self.view, p));
            let r = pose.crop;
            let mesh = if r.size() == size {
                let mut mesh = egui::Mesh::with_texture(image.texture.id());
                mesh.vertices.reserve(4);
                for (pos, uv) in corners.into_iter().zip([
                    Pos2::ZERO,
                    egui::pos2(1., 0.),
                    egui::pos2(1., 1.),
                    egui::pos2(0., 1.),
                ]) {
                    mesh.vertices.push(egui::epaint::Vertex {
                        pos,
                        uv,
                        color: Color32::WHITE,
                    });
                }
                mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
                mesh
            } else {
                // Reuse the media viewer's half-pixel edge clamp so a crop
                // cannot bleed adjacent source pixels at large zoom factors.
                let transform = ImageTransform {
                    size: (r.width(), r.height()),
                    square_pixels: false,
                    uv: [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                    ]
                    .map(|p| UnitPoint {
                        x: p.x / size.x,
                        y: p.y / size.y,
                    }),
                };
                let mut mesh = transformed_image_mesh(image.texture.id(), r, transform);
                for vertex in &mut mesh.vertices {
                    vertex.pos = scene.camera.screen(self.view, pose.point(vertex.pos));
                }
                mesh
            };
            painter.add(mesh);
            if scene.selected.contains(&layer.id)
                && (scene.selected.len() > 1 || pose.axes[0].y != 0. || pose.axes[1].x != 0.)
            {
                painter.add(egui::Shape::closed_line(
                    corners.to_vec(),
                    egui::Stroke::new(1., chrome::FOREGROUND),
                ));
            }
        }
        self.visible.retain(|key, _| used.contains(key));
        if !scene.selected.is_empty() {
            let corners = self.corners(scene);
            towavue_runtime_windows::paint_selection_outline(
                &painter,
                Rect::from_min_max(corners[0], corners[2]),
            );
            for p in corners {
                let rect = Rect::from_center_size(p, Vec2::splat(7.));
                painter.rect_filled(rect, 1., chrome::BACKGROUND);
                painter.rect_filled(rect.shrink(1.), 0., chrome::FOREGROUND);
            }
        }
        if let Some(Drag {
            gesture: Gesture::Marquee(_),
            start,
            current,
            ..
        }) = &self.drag
        {
            towavue_runtime_windows::paint_selection_outline(
                &painter,
                Rect::from_two_pos(*start, *current),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_rebases_edge_and_corner_resize_at_the_live_center() {
        for opposite in [vec2(-100., 0.), vec2(-100., -50.)] {
            let start = Pos2::ZERO - opposite;
            let mut scale = Scale {
                edge: SelectionDrag::Right,
                original: Pos2::ZERO,
                opposite,
                centered: false,
                start,
                base_center: Pos2::ZERO,
                base_factor: 1.,
                center: Pos2::ZERO,
                factor: 1.,
                limits: (0.01, 100.),
            };
            let first = start - opposite;
            scale.update(start, first, false);
            assert_eq!(scale.center, Pos2::ZERO - opposite * 0.5);
            assert_eq!(scale.factor, 1.5);
            let second = first - opposite * 0.5;
            scale.update(first, second, true);
            assert_eq!(scale.center, Pos2::ZERO - opposite * 0.5);
            assert_eq!(scale.factor, 2.);
            scale.update(second, second, false);
            let anchor = scale.center + opposite * scale.factor;
            scale.update(second, second + opposite, false);
            assert_eq!(scale.center + opposite * scale.factor, anchor);
            assert_eq!(scale.factor, 1.5);
        }
    }
}
