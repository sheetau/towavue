use super::{scene::*, *};
use egui::{CursorIcon, PointerButton, vec2};

pub(super) struct Surface {
    pub view: Rect,
    pub crop: Option<crop::Crop>,
    pub rotation_cursor: Option<usize>,
    drag: Option<Drag>,
    pub(super) display: display::Display,
}
impl Default for Surface {
    fn default() -> Self {
        Self {
            view: Rect::from_min_size(Pos2::ZERO, vec2(960., 540.)),
            crop: None,
            rotation_cursor: None,
            drag: None,
            display: Default::default(),
        }
    }
}
struct Scale {
    edge: SelectionDrag,
    original: Pos2,
    opposite: Vec2,
    start: Pos2,
    center: Pos2,
    factor: f32,
    limits: (f32, f32),
}

impl Scale {
    fn new(scene: &Scene, edge: SelectionDrag, opposite: Pos2, start: Pos2) -> Self {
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
            start,
            center,
            factor: 1.,
            limits,
        }
    }

    fn update(&mut self, point: Pos2, shift: bool) {
        // Both anchors are fixed at pointer-down. Changing Shift must give
        // exactly the pose a fresh drag in that mode would produce.
        let arm = if shift {
            -self.opposite
        } else {
            -self.opposite * 2.
        };
        let ratio = 1. + (point - self.start).dot(arm) / arm.length_sq().max(1e-12);
        self.factor = ratio.clamp(self.limits.0, self.limits.1);
        self.center = if shift {
            self.original
        } else {
            self.original + self.opposite * (1. - self.factor)
        };
    }
}

enum Gesture {
    Pan(scene::Camera),
    Marquee(BTreeSet<u64>),
    Move { bounds: Rect, toggle: Option<u64> },
    Scale(Scale),
    Rotate(Pos2, f32),
    Opacity,
    Crop(crop::Drag),
}
struct Drag {
    start: Pos2,
    current: Pos2,
    before: Slots,
    gesture: Gesture,
    raise: Option<u64>,
}

// Rasterize just the perimeter with fractional coverage. Work in physical
// pixels so the transition stays one pixel wide at every zoom and DPI.
// Interior UVs keep the same mapping; a magnified crop still clamps the
// outer half texel. The display cache and texture formats are unchanged.
fn smooth_edges(
    texture: egui::TextureId,
    corners: [Pos2; 4],
    crop: Rect,
    size: Vec2,
    density: f32,
) -> egui::Mesh {
    let x = corners[1] - corners[0];
    let y = corners[3] - corners[0];
    let stops = |length: f32, pixels: f32| {
        let edge = (0.5 / (length * density)).min(0.5);
        let clamp = (0.5 / pixels).max(edge);
        if clamp > edge && crop.size() != size {
            ([-edge, edge, clamp, 1. - clamp, 1. - edge, 1. + edge], 6)
        } else {
            ([-edge, edge, 1. - edge, 1. + edge, 0., 0.], 4)
        }
    };
    let (xs, w) = stops(x.length(), crop.width());
    let (ys, h) = stops(y.length(), crop.height());
    let mut mesh = egui::Mesh::with_texture(texture);
    mesh.vertices.reserve(w * h);
    mesh.indices.reserve(6 * (w - 1) * (h - 1));
    // Only subrects need texel clamping. The full image's own sampler
    // handles its boundary without shifting the interior at high zoom.
    let sample = if crop.size() == size {
        crop
    } else {
        crop.shrink(0.5)
    };
    for (row, &v) in ys[..h].iter().enumerate() {
        for (col, &u) in xs[..w].iter().enumerate() {
            let pixel = sample.clamp(crop.min + crop.size() * vec2(u, v));
            let edge = col == 0 || row == 0 || col + 1 == w || row + 1 == h;
            mesh.vertices.push(egui::epaint::Vertex {
                pos: corners[0] + x * u + y * v,
                uv: (pixel.to_vec2() / size).to_pos2(),
                color: if edge {
                    Color32::TRANSPARENT
                } else {
                    Color32::WHITE
                },
            });
            if row > 0 && col > 0 {
                let end = (row * w + col) as u32;
                let top = end - w as u32;
                mesh.indices
                    .extend_from_slice(&[top - 1, top, end, top - 1, end, end - 1]);
            }
        }
    }
    mesh
}

impl Surface {
    pub fn cancel(&mut self, scene: &mut Scene) -> bool {
        let dragging = self.cancel_drag(scene);
        self.crop.take().is_some() || dragging
    }

    pub fn canvas_preview(&self) -> f32 {
        match self.drag.as_ref().map(|d| &d.gesture) {
            Some(Gesture::Rotate(_, delta)) => *delta,
            _ => 0.,
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn selection_bounds(&self, scene: &Scene) -> Rect {
        if let Some(crop) = self.crop
            && let Some(region) = crop.selection
            && let Some(pose) = crop.pose(scene)
        {
            return pose.cropped(region).bounds();
        }
        if let Some(Drag {
            gesture: Gesture::Marquee(_),
            start,
            current,
            ..
        }) = &self.drag
        {
            return Rect::from_two_pos(
                scene.camera.world(self.view, *start),
                scene.camera.world(self.view, *current),
            )
            .intersect(scene.bounds(false));
        }
        scene.bounds(true)
    }

    pub fn toggle_crop(&mut self, scene: &mut Scene) {
        if let Some(crop) = self.crop {
            let Some(selection) = crop.selection else {
                return;
            };
            self.crop = None;
            let before = scene.slots();
            if let [(index, layer)] = before.as_slice()
                && layer.id == crop.id
            {
                scene.layers[*index].pose = layer.pose.cropped(selection);
                scene.record_transform(before);
            }
        } else if let Some(&id) = scene.selected.first()
            && scene.selected.len() == 1
        {
            self.crop = Some(crop::Crop {
                id,
                selection: None,
            });
        }
    }

    pub fn cancel_drag(&mut self, scene: &mut Scene) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        match drag.gesture {
            Gesture::Pan(camera) => scene.camera = camera,
            Gesture::Marquee(selection) => scene.selected = selection,
            Gesture::Crop(drag) => self.crop = Some(drag.before),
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
    fn rotation_zone(&self, scene: &Scene, p: Pos2) -> bool {
        if scene.selected.is_empty() {
            return false;
        }
        let corners = self.corners(scene);
        let bounds = Rect::from_min_max(corners[0], corners[2]);
        !bounds.contains(p)
            && self.handle(scene, p).is_none()
            && corners.iter().any(|corner| corner.distance(p) <= 24.)
    }

    fn hover_rotation_direction(&self, scene: &Scene, p: Pos2) -> usize {
        if !self.rotation_zone(scene, p) {
            return self.rotation_direction(scene, p);
        }
        let corners = self.corners(scene);
        let nearest = (0..4)
            .min_by(|&a, &b| {
                corners[a]
                    .distance_sq(p)
                    .total_cmp(&corners[b].distance_sq(p))
            })
            .unwrap_or_default();
        [5, 7, 1, 3][nearest]
    }

    fn rotation_direction(&self, scene: &Scene, point: Pos2) -> usize {
        let center = scene
            .camera
            .screen(self.view, scene.bounds(!scene.selected.is_empty()).center());
        (((point - center).angle() / std::f32::consts::FRAC_PI_4).round() as i32).rem_euclid(8)
            as usize
    }

    pub fn opacity(&self, scene: &Scene) -> Option<f32> {
        let Gesture::Opacity = self.drag.as_ref()?.gesture else {
            return None;
        };
        let layer = scene
            .layers
            .iter()
            .rev()
            .find(|l| scene.selected.contains(&l.id))?;
        Some(layer.opacity)
    }

    fn start(&mut self, scene: &mut Scene, p: Pos2, pan: bool, mods: egui::Modifiers) {
        let world = scene.camera.world(self.view, p);
        let mut raise = None;
        let gesture = if pan {
            Gesture::Pan(scene.camera)
        } else if let Some(before) = self.crop {
            let Some(pose) = before.pose(scene) else {
                self.crop = None;
                return;
            };
            let edge = before.hit(pose, pose.pixel(world), scene.camera.zoom);
            if matches!(edge, Some(SelectionDrag::New(_))) {
                self.crop.as_mut().expect("crop").selection = None;
            }
            Gesture::Crop(crop::Drag { before, edge })
        } else if !scene.selected.is_empty() && mods.alt && mods.ctrl {
            Gesture::Opacity
        } else if (mods.alt && !scene.layers.is_empty()) || self.rotation_zone(scene, p) {
            Gesture::Rotate(scene.bounds(!scene.selected.is_empty()).center(), 0.)
        } else if let Some((anchor, edge)) = self.handle(scene, p) {
            Gesture::Scale(Scale::new(scene, edge, anchor, world))
        } else if let Some(id) = scene.hit(world) {
            raise = Some(id);
            if !scene.selected.contains(&id) || mods.shift {
                scene.previous = None;
            }
            let toggle = (mods.shift && scene.selected.contains(&id)).then_some(id);
            if mods.shift {
                scene.selected.insert(id);
            } else if !scene.selected.contains(&id) {
                scene.selected.clear();
                scene.selected.insert(id);
            }
            Gesture::Move {
                bounds: scene.bounds(true),
                toggle,
            }
        } else {
            scene.previous = None;
            let old = scene.selected.clone();
            if !mods.shift {
                scene.selected.clear();
            }
            Gesture::Marquee(old)
        };
        let before = if matches!(gesture, Gesture::Rotate(..)) && scene.selected.is_empty() {
            scene.layers.iter().cloned().enumerate().collect()
        } else if matches!(
            gesture,
            Gesture::Pan(_) | Gesture::Marquee(_) | Gesture::Crop(_)
        ) {
            Vec::new()
        } else {
            scene.slots()
        };
        self.drag = Some(Drag {
            start: p,
            current: p,
            before,
            gesture,
            raise,
        });
    }
    fn update(&mut self, scene: &mut Scene, p: Pos2, shift: bool, release: bool) {
        let Some(drag) = &mut self.drag else { return };
        drag.current = p;
        let delta = (p - drag.start) / scene.camera.zoom;
        let start = scene.camera.world(self.view, drag.start);
        let end = start + delta;
        let moved = p.distance(drag.start) > 1.;
        match &mut drag.gesture {
            Gesture::Scale(scale) => {
                scale.update(end, shift);
                for (index, item) in &drag.before {
                    let pose = &mut scene.layers[*index].pose;
                    *pose = item.pose;
                    if moved {
                        pose.rescale(scale.original, scale.center, scale.factor);
                    }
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
            Gesture::Crop(edit) => {
                if let Some(crop) = &mut self.crop
                    && let Some(pose) = crop.pose(scene)
                {
                    crop.selection = if moved {
                        edit.update(pose, pose.pixel(start), pose.pixel(end), shift)
                    } else if matches!(edit.edge, Some(SelectionDrag::New(_))) {
                        None
                    } else {
                        edit.before.selection
                    };
                }
            }
            Gesture::Move { bounds, toggle } => {
                let offset = if !moved {
                    Vec2::ZERO
                } else if shift {
                    scene.snap(*bounds, delta)
                } else {
                    delta
                };
                for (index, item) in &drag.before {
                    scene.layers[*index].pose.center = item.pose.center + offset;
                }
                if release
                    && !moved
                    && let Some(id) = toggle
                {
                    scene.selected.remove(id);
                    drag.before.clear();
                }
            }
            Gesture::Opacity => {
                let amount = if moved {
                    (p.x - drag.start.x) / 240.
                } else {
                    0.
                };
                for (index, item) in &drag.before {
                    scene.layers[*index].opacity = (item.opacity + amount).clamp(0., 1.);
                }
            }
            Gesture::Rotate(center, preview) => {
                let mut angle = (end - *center).angle() - (start - *center).angle();
                if shift {
                    // A group has no unique source axis. Snap its displacement
                    // from the initial poses instead of privileging a layer.
                    let base = match scene.selected.len() {
                        0 => scene.canvas_angle(),
                        1 => drag.before[0].1.pose.axes[0].angle().to_degrees(),
                        _ => 0.,
                    };
                    let step = crate::rotation::SNAP_DEGREES;
                    let target = ((base + angle.to_degrees()) / step).round() * step;
                    angle = (target - base).to_radians();
                }
                *preview = if moved && scene.selected.is_empty() {
                    angle.to_degrees()
                } else {
                    0.
                };
                // Preview only live poses. Commit the same transformation
                // to retained history once on release, independent of undo.
                if release && scene.selected.is_empty() {
                    for (index, item) in &drag.before {
                        scene.layers[*index].pose = item.pose;
                    }
                    if moved {
                        scene.rotate_canvas(*center, angle);
                    }
                    drag.before.clear();
                }
                let rotation = egui::emath::Rot2::from_angle(angle);
                for (index, item) in &drag.before {
                    let pose = &mut scene.layers[*index].pose;
                    *pose = item.pose;
                    if moved {
                        pose.center = *center + rotation * (pose.center - *center);
                        pose.rotate(angle);
                    }
                }
            }
        }
        if release {
            let drag = self.drag.take().expect("active drag");
            if !drag.before.is_empty() {
                // Preview the picked layer on top during the drag. Only
                // reorder slots on release, in the gesture's one undo step.
                if let Some(id) = drag.raise
                    && let Some(index) = scene.layers.iter().position(|l| l.id == id)
                    && (drag
                        .before
                        .iter()
                        .any(|(i, l)| l.pose.center != scene.layers[*i].pose.center)
                        || scene.layers[index + 1..]
                            .iter()
                            .any(|front| scene.layers[index].pose.overlaps(front.pose)))
                {
                    scene.layers[index..].rotate_left(1);
                }
                if matches!(drag.gesture, Gesture::Rotate(..) | Gesture::Scale(_)) {
                    scene.record_transform(drag.before);
                } else {
                    scene.record(drag.before);
                }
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
            if let Some(crop) = self.crop {
                if let Some(pose) = crop.pose(scene) {
                    let pixel = pose.pixel(scene.camera.world(self.view, p));
                    let icon = crop
                        .hit(pose, pixel, scene.camera.zoom)
                        .map_or(CursorIcon::Grab, SelectionDrag::cursor);
                    ui.ctx().set_cursor_icon(icon);
                }
            } else if !scene.selected.is_empty() && mods.alt && mods.ctrl {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            } else if (!scene.layers.is_empty() && mods.alt) || self.rotation_zone(scene, p) {
                self.rotation_cursor = Some(self.hover_rotation_direction(scene, p));
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            } else if let Some((_, edge)) = self.handle(scene, p) {
                ui.ctx().set_cursor_icon(edge.cursor());
            } else if scene.hit(scene.camera.world(self.view, p)).is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            if wheel != 0. {
                scene.previous = None;
                scene.camera.zoom_at(self.view, p, (wheel * 0.004).exp());
                ui.ctx().request_repaint();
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
                Gesture::Rotate(..) => {
                    self.rotation_cursor = Some(self.rotation_direction(scene, p));
                    CursorIcon::Grab
                }
                Gesture::Opacity => CursorIcon::ResizeHorizontal,
                Gesture::Scale(ref scale) => scale.edge.cursor(),
                Gesture::Crop(edit) => edit
                    .edge
                    .map_or(CursorIcon::Grabbing, SelectionDrag::cursor),
                Gesture::Marquee(_) => CursorIcon::Crosshair,
                _ => CursorIcon::Grabbing,
            };
            self.update(scene, p, mods.shift, released);
            // The status bar was laid out before this input pass.
            if released {
                ui.ctx().request_repaint();
            }
            ui.ctx().set_cursor_icon(cursor);
        }
        // The first click can change selection.
        // Recognize the pointer's click pair even when the newly focused
        // canvas did not own egui's first widget click.
        if self.drag.is_none()
            && self.crop.is_none()
            && (response.double_clicked()
                || (response.contains_pointer()
                    && !scene.selected.is_empty()
                    && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary))
                    && scene
                        .hit(scene.camera.world(self.view, p))
                        .is_some_and(|id| scene.selected.contains(&id))))
        {
            scene.fit(self.view, !scene.selected.is_empty());
            ui.ctx().request_repaint();
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        scene: &mut Scene,
        cache: &mut ImageTextureCache,
        sampling: TextureOptions,
        enabled: bool,
    ) {
        self.view = ui.max_rect();
        if enabled && ui.ctx().current_pass_index() == 0 {
            self.input(ui, scene);
        }
        let painter = ui.painter_at(self.view);
        let visible = Rect::from_min_max(
            scene.camera.world(self.view, self.view.min),
            scene.camera.world(self.view, self.view.max),
        );
        self.display
            .prepare(ui.ctx(), scene, visible, cache, sampling);
        // Paint the crop target last, above a neutral scrim. This also
        // exposes its obscured parts without touching the stacking order.
        let target = self
            .crop
            .map(|c| c.id)
            .or_else(|| self.drag.as_ref()?.raise);
        // Preview the entire transformed group in its original relative order.
        // Commit stacking only when the release actually changes the pose.
        let transform = self.drag.as_ref().filter(|d| {
            !scene.selected.is_empty()
                && matches!(d.gesture, Gesture::Rotate(..) | Gesture::Scale(_))
                && d.start.distance(d.current) > 1.
        });
        let layers = scene
            .layers
            .iter()
            .filter(|l| {
                Some(l.id) != target && (transform.is_none() || !scene.selected.contains(&l.id))
            })
            .chain(target.and_then(|id| scene.layers.iter().find(|l| l.id == id)))
            .chain(
                transform
                    .into_iter()
                    .flat_map(|d| d.before.iter().map(|(i, _)| &scene.layers[*i])),
            );
        for layer in layers {
            if self.crop.is_some() && Some(layer.id) == target {
                painter.rect_filled(
                    self.view,
                    0.,
                    Color32::from_rgba_unmultiplied(18, 18, 18, 190),
                );
            }
            let pose = layer.pose;
            if !pose.intersects(visible) {
                continue;
            }
            let Some(texture) = self.display.texture(&layer.image) else {
                continue;
            };
            let (w, h) = layer.image.dimensions();
            let size = vec2(w as f32, h as f32);
            let corners = pose.corners().map(|p| scene.camera.screen(self.view, p));
            let r = pose.crop;
            let axis = pose.axes[0].normalized();
            let mut mesh = if axis.x.abs().min(axis.y.abs()) > 1e-6 {
                smooth_edges(texture, corners, r, size, ui.ctx().pixels_per_point())
            } else if r.size() == size {
                let mut mesh = egui::Mesh::with_texture(texture);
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
                let mut mesh = transformed_image_mesh(texture, r, transform);
                for vertex in &mut mesh.vertices {
                    vertex.pos = scene.camera.screen(self.view, pose.point(vertex.pos));
                }
                mesh
            };
            if layer.opacity < 1. {
                for vertex in &mut mesh.vertices {
                    vertex.color = vertex.color.gamma_multiply(layer.opacity);
                }
            }
            painter.add(mesh);
            if self.crop.is_none()
                && scene.selected.contains(&layer.id)
                && (scene.selected.len() > 1 || pose.axes[0].y != 0. || pose.axes[1].x != 0.)
            {
                painter.add(egui::Shape::closed_line(
                    corners.to_vec(),
                    egui::Stroke::new(1., chrome::FOREGROUND),
                ));
            }
        }

        if let Some(crop) = self.crop {
            if let Some(region) = crop.selection
                && let Some(pose) = crop.pose(scene)
            {
                let corners = pose
                    .cropped(region)
                    .corners()
                    .map(|p| scene.camera.screen(self.view, p));
                if pose.axes[0].y.abs() < 1e-5 || pose.axes[0].x.abs() < 1e-5 {
                    towavue_runtime_windows::paint_selection_outline(
                        &painter,
                        Rect::from_two_pos(corners[0], corners[2]),
                    );
                } else {
                    let pixel = 1. / ui.ctx().pixels_per_point();
                    for (width, color) in [(3., chrome::BACKGROUND), (1., chrome::FOREGROUND)] {
                        painter.add(egui::Shape::closed_line(
                            corners.to_vec(),
                            egui::Stroke::new(width * pixel, color),
                        ));
                    }
                }
            }
        } else if !scene.selected.is_empty() {
            let corners = self.corners(scene);
            let bounds = Rect::from_min_max(corners[0], corners[2]);
            towavue_runtime_windows::paint_selection_outline(&painter, bounds);
            for (outer, inner) in corner_handles(bounds, painter.ctx().pixels_per_point()) {
                painter.rect_filled(outer, 1., chrome::BACKGROUND);
                painter.rect_filled(inner, 0., chrome::FOREGROUND);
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

fn corner_handles(bounds: Rect, density: f32) -> [(Rect, Rect); 4] {
    // The outline occupies the innermost half-pixel on each outer edge.
    // Odd physical widths put both squares on its actual pixel centers.
    let centers = towavue_runtime_windows::selection_outline_pixels(bounds, density).shrink(0.5);
    let side = (3.5 * density).floor() * 2. + 1.;
    let border = density.round().max(1.).min((side - 1.) * 0.5);
    [
        centers.left_top(),
        centers.right_top(),
        centers.right_bottom(),
        centers.left_bottom(),
    ]
    .map(|p| {
        let outer = Rect::from_center_size(p, Vec2::splat(side));
        (outer / density, outer.shrink(border) / density)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_centers_follow_the_inner_outline_pixels_at_fractional_zoom() {
        for density in [1., 1.25, 1.5, 1.75, 2., 3.] {
            for size in [vec2(101.7, 82.4), vec2(0.1, 0.2)] {
                let rect = Rect::from_min_size(egui::pos2(-13.41, 7.78), size);
                let min = (rect.min.to_vec2() * density).round() + Vec2::splat(0.5);
                let max = ((rect.max.to_vec2() * density).round() - Vec2::splat(0.5)).max(min);
                let expected = [min, vec2(max.x, min.y), max, vec2(min.x, max.y)];
                for ((outer, inner), center) in
                    corner_handles(rect, density).into_iter().zip(expected)
                {
                    for square in [outer, inner] {
                        let physical = square * density;
                        assert!((physical.center().to_vec2() - center).length() < 0.001);
                        for p in [physical.min, physical.max] {
                            assert!(p.distance(p.round()) < 0.001);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shift_scales_edges_and_corners_about_the_original_center() {
        for opposite in [vec2(-100., 0.), vec2(-100., -50.)] {
            let start = Pos2::ZERO - opposite;
            let mut scale = Scale {
                edge: SelectionDrag::Right,
                original: Pos2::ZERO,
                opposite,
                start,
                center: Pos2::ZERO,
                factor: 1.,
                limits: (0.01, 100.),
            };
            let first = start - opposite;
            scale.update(first, false);
            assert_eq!(scale.center, Pos2::ZERO - opposite * 0.5);
            assert_eq!(scale.factor, 1.5);
            let second = first - opposite * 0.5;
            scale.update(second, true);
            assert_eq!(scale.center, Pos2::ZERO);
            assert_eq!(scale.factor, 2.5);
            scale.update(second, false);
            assert_eq!(scale.factor, 1.75);
            let anchor = scale.center + opposite * scale.factor;
            scale.update(second + opposite, false);
            assert_eq!(scale.center + opposite * scale.factor, anchor);
            assert_eq!(anchor, Pos2::ZERO + opposite);
            assert_eq!(scale.factor, 1.25);
        }
    }
}

#[cfg(test)]
mod gesture_tests {
    use super::*;
    use egui::{Modifiers, pos2};

    #[test]
    fn rotated_perimeter_is_one_physical_pixel_wide_and_clamps_the_crop() {
        let crop = Rect::from_min_max(pos2(4., 5.), pos2(14., 25.));
        for scale in [0.2, 1., 4.] {
            let x = vec2(0.8, 0.6) * 10. * scale;
            let y = vec2(0.6, -0.8) * 20. * scale;
            let mesh = smooth_edges(
                egui::TextureId::Managed(1),
                [Pos2::ZERO, x.to_pos2(), (x + y).to_pos2(), y.to_pos2()],
                crop,
                Vec2::splat(30.),
                2.,
            );
            assert!(mesh.is_valid());
            assert_eq!(mesh.vertices[0].color, Color32::TRANSPARENT);
            assert!((mesh.vertices[1].pos.distance(mesh.vertices[0].pos) - 0.5).abs() < 1e-5);
            assert!(mesh.vertices.iter().any(|v| v.color == Color32::WHITE));
            assert!(
                mesh.vertices
                    .iter()
                    .all(|v| crop.shrink(0.499).contains(v.uv * 30.))
            );
        }
    }

    #[test]
    fn shift_uses_absolute_angles_and_reset_only_changes_the_canvas() {
        let mut board = Board::default();
        let scene = &mut board.scene;
        let surface = &mut board.surface;
        scene.add(
            vec![super::super::tests::pixels(100, 80)],
            Some(Pos2::ZERO),
            surface.view,
            None,
        );
        let p = surface.view.center();
        let start = p + vec2(100., 0.);
        let end = p + vec2(100., -5.);
        scene.change(CommandId::RotateFineClockwise);
        surface.start(scene, start, false, Modifiers::ALT);
        surface.update(scene, end, true, true);
        assert!((scene.layers[0].pose.axes[0] - Vec2::X).length() < 1e-5);
        scene.selected.clear();
        scene.change(CommandId::RotateFineClockwise);
        surface.start(scene, start, false, Modifiers::ALT);
        surface.update(scene, end, true, true);
        assert_eq!(scene.canvas_label(0.), "0°");
        scene.change(CommandId::FlipVertical);
        assert_eq!(scene.canvas_label(0.), "0° V");
        scene.selected.insert(1);
        scene.change(CommandId::RotateClockwise);
        board.reset_canvas();
        assert_eq!(board.canvas_label(), "0°");
        assert_eq!(board.selected(), 1);
        assert!((board.scene.layers[0].pose.axes[0] + Vec2::Y).length() < 1e-5);
    }

    #[test]
    fn shift_rotates_a_mixed_group_in_steps_from_the_original_poses() {
        let mut scene = Scene::default();
        let mut surface = Surface::default();
        let image = super::super::tests::pixels(100, 80);
        scene.add(
            vec![image.clone(), image],
            Some(Pos2::ZERO),
            surface.view,
            None,
        );
        scene.layers[0].pose.rotate(-4_f32.to_radians());
        scene.layers[1].pose.rotate(6_f32.to_radians());
        let center = scene
            .camera
            .screen(surface.view, scene.bounds(true).center());
        surface.start(&mut scene, center + vec2(100., 0.), false, Modifiers::ALT);
        surface.update(&mut scene, center + vec2(100., 20.), true, true);
        for (layer, expected) in scene.layers.iter().zip([11., 21.]) {
            assert!((layer.pose.axes[0].angle().to_degrees() - expected).abs() < 0.001);
        }
    }

    #[test]
    fn unselected_alt_drag_rotates_around_content_without_moving_the_camera() {
        let mut scene = Scene::default();
        let mut surface = Surface::default();
        let center = pos2(100., 40.);
        scene.add(
            vec![super::super::tests::pixels(100, 80)],
            Some(center),
            surface.view,
            None,
        );
        scene.selected.clear();
        scene.camera.center = pos2(-10., 15.);
        let p = scene.camera.screen(surface.view, center);
        surface.start(&mut scene, p + vec2(100., 0.), false, Modifiers::ALT);
        surface.update(&mut scene, p + vec2(80., 80.), false, true);
        assert!(scene.selected.is_empty());
        assert_eq!(scene.layers[0].pose.center, center);
        assert!((scene.layers[0].pose.axes[0] - vec2(1., 1.).normalized()).length() < 0.001);
        assert_eq!(scene.camera.center, pos2(-10., 15.));
        let rotated = scene.layers[0].pose;
        // Undo removes the imported layer. The camera orientation survives.
        scene.history(false);
        assert!(scene.layers.is_empty());
        scene.history(true);
        assert!(scene.layers[0].pose == rotated);
    }
    #[test]
    fn outside_rotation_opacity_and_raise_do_not_lose_the_gesture_target() {
        let mut scene = Scene::default();
        let mut surface = Surface::default();
        let image = super::super::tests::pixels(100, 80);
        scene.add(
            vec![image.clone(), image],
            Some(Pos2::ZERO),
            surface.view,
            None,
        );
        scene.layers[0].pose.center = pos2(-120., 0.);
        scene.layers[1].pose.center = pos2(120., 0.);
        scene.selected.clear();
        let p = scene
            .camera
            .screen(surface.view, scene.layers[0].pose.center);
        let revision = scene.revision;
        surface.start(&mut scene, p, false, Modifiers::NONE);
        surface.update(&mut scene, p, false, true);
        assert_eq!(scene.revision, revision);
        assert_eq!(scene.layers[0].id, 1);
        scene.layers[1].pose.center = pos2(-20., 0.);
        assert!(!scene.layers[0].pose.overlaps(scene.layers[1].pose));
        scene.layers[1].pose.center.x -= 10.;
        surface.start(&mut scene, p, false, Modifiers::NONE);
        surface.update(&mut scene, p, false, true);
        assert_eq!(scene.layers[1].id, 1);
        scene.history(false);
        assert_eq!(scene.revision, revision);
        scene.layers[1].pose.center = pos2(120., 0.);
        surface.start(&mut scene, p, false, Modifiers::NONE);
        let p = p + vec2(10., 0.);
        surface.update(&mut scene, p, false, true);
        assert_eq!(scene.layers[1].id, 1);
        for (corner, direction) in surface.corners(&scene).into_iter().zip([5, 7, 1, 3]) {
            let point = corner + (corner - p).normalized() * 12.;
            assert_eq!(surface.hover_rotation_direction(&scene, point), direction);
        }
        let top = surface.corners(&scene)[0];
        assert!(!surface.rotation_zone(&scene, top));
        assert!(surface.rotation_zone(&scene, top - Vec2::splat(10.)));
        let outside = p + vec2(200., 0.);
        surface.start(&mut scene, outside, false, Modifiers::ALT);
        surface.update(&mut scene, p + vec2(0., 200.), false, true);
        assert_eq!(scene.selected.first(), Some(&1));
        assert!((scene.layers[1].pose.axes[0] - Vec2::Y).length() < 0.001);
        surface.start(&mut scene, outside, false, Modifiers::ALT | Modifiers::CTRL);
        surface.update(&mut scene, outside - vec2(120., 0.), false, true);
        assert_eq!(scene.layers[1].opacity, 0.5);
        assert_eq!(scene.layers[0].opacity, 1.);
        scene.history(false);
        assert_eq!(scene.layers[1].opacity, 1.);
        scene.history(false);
        scene.history(false);
        assert_eq!(scene.layers[0].id, 1);
    }
}
