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
enum Gesture {
    Pan(scene::Camera),
    Marquee(BTreeSet<u64>),
    Move,
    Scale(Pos2, SelectionDrag),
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
                Gesture::Scale(anchor, edge)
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
        drag.current = p;
        let delta = (p - drag.start) / scene.camera.zoom;
        let start = scene.camera.world(self.view, drag.start);
        let end = start + delta;
        let moved = p.distance(drag.start) > 1.;
        match &drag.gesture {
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
                        Gesture::Scale(anchor, edge) => {
                            let ratio = |a: f32, b: f32| {
                                if a.abs() < 0.0001 {
                                    1.
                                } else {
                                    (b / a).clamp(0.001, 1000.)
                                }
                            };
                            let a = start - anchor;
                            let b = end - anchor;
                            let factor = match edge {
                                SelectionDrag::Left | SelectionDrag::Right => {
                                    vec2(ratio(a.x, b.x), 1.)
                                }
                                SelectionDrag::Top | SelectionDrag::Bottom => {
                                    vec2(1., ratio(a.y, b.y))
                                }
                                _ => Vec2::splat(ratio(a.length(), b.length())),
                            };
                            pose.stretch(anchor, factor);
                        }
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
                Gesture::Scale(_, edge) => edge.cursor(),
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
