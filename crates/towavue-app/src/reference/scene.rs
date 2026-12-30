use super::*;
use egui::emath::Rot2;
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Pose {
    pub center: Pos2,
    // Orthogonal world-space basis vectors of one source pixel.
    pub axes: [Vec2; 2],
    // Source pixels, never transformed screen coordinates.
    pub crop: Rect,
}

impl Pose {
    pub fn point(self, pixel: Pos2) -> Pos2 {
        let delta = pixel - self.crop.center();
        self.center + self.axes[0] * delta.x + self.axes[1] * delta.y
    }

    pub fn pixel(self, world: Pos2) -> Pos2 {
        let [x, y] = self.axes;
        let delta = world - self.center;
        self.crop.center() + vec2(delta.rot90().dot(y), x.rot90().dot(delta)) / x.rot90().dot(y)
    }

    pub fn rotate(&mut self, angle: f32) {
        let r = Rot2::from_angle(angle);
        self.axes = self.axes.map(|axis| r * axis);
    }

    pub fn rescale(&mut self, center: Pos2, new_center: Pos2, factor: f32) {
        self.center = new_center + (self.center - center) * factor;
        self.axes = self.axes.map(|axis| axis * factor);
    }

    pub fn cropped(self, selection: UnitRect) -> Self {
        let region = selection_rect(self.crop, selection);
        // Round-trip normalized selection edges to exact source pixels.
        let crop = Rect::from_min_max(region.min.round(), region.max.round());
        Self {
            center: self.point(crop.center()),
            crop,
            ..self
        }
    }

    pub fn corners(self) -> [Pos2; 4] {
        let r = self.crop;
        [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ]
        .map(|p| self.point(p))
    }

    pub fn bounds(self) -> Rect {
        Rect::from_center_size(
            self.center,
            self.axes[0].abs() * self.crop.width() + self.axes[1].abs() * self.crop.height(),
        )
    }

    // Separating axes of the two cropped parallelograms. Touching edges
    // have no visible overlap and must not create a stacking edit.
    pub fn overlaps(self, other: Self) -> bool {
        if !self.bounds().intersect(other.bounds()).is_positive() {
            return false;
        }
        let radius = |pose: Self, n: Vec2| {
            (pose.axes[0].dot(n).abs() * pose.crop.width()
                + pose.axes[1].dot(n).abs() * pose.crop.height())
                * 0.5
        };
        self.axes.into_iter().chain(other.axes).all(|edge| {
            let n = edge.rot90();
            (self.center - other.center).dot(n).abs() < radius(self, n) + radius(other, n)
        })
    }

    pub fn intersects(self, rect: Rect) -> bool {
        if !self.bounds().intersects(rect) {
            return false;
        }
        if self.axes[0].y == 0. && self.axes[1].x == 0. {
            return true;
        }
        // Test both sets of axes, including the empty corners of a rotated layer.
        let local = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ]
        .map(|p| self.pixel(p));
        Rect::from_points(&local).intersects(self.crop)
    }
}

#[derive(Clone)]
pub(super) struct Layer {
    pub id: u64,
    pub image: Arc<ReferenceImage>,
    pub pose: Pose,
    pub opacity: f32,
    // The axes alone cannot distinguish a vertical flip from a horizontal
    // flip followed by a half-turn. Keep the distinction through undo.
    pub vertical: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Camera {
    pub center: Pos2,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            center: Pos2::ZERO,
            zoom: 1.,
        }
    }
}

impl Camera {
    pub fn world(self, view: Rect, p: Pos2) -> Pos2 {
        self.center + (p - view.center()) / self.zoom
    }
    pub fn screen(self, view: Rect, p: Pos2) -> Pos2 {
        view.center() + (p - self.center) * self.zoom
    }
    pub fn zoom_at(&mut self, view: Rect, p: Pos2, factor: f32) {
        let anchor = self.world(view, p);
        self.zoom = (self.zoom * factor).clamp(0.0001, 512.);
        self.center += anchor - self.world(view, p);
    }
}

// A history entry owns only the touched slots. Arc clones retain the immutable
// pixels across deletion and undo, with no texture or source file dependency.
pub(super) type Slots = Vec<(usize, Layer)>;
// A save point must survive undo eviction without pinning deleted images.
// Layer IDs uniquely identify immutable pixels for the lifetime of a scene.
struct SavedLayer {
    id: u64,
    pose: Pose,
    opacity: f32,
    vertical: bool,
}

impl SavedLayer {
    fn matches(&self, item: &Layer) -> bool {
        self.id == item.id
            && self.vertical == item.vertical
            && (self.opacity - item.opacity).abs() <= f32::EPSILON
            && self.pose.equivalent(item.pose)
    }
}

impl From<&Layer> for SavedLayer {
    fn from(l: &Layer) -> Self {
        Self {
            id: l.id,
            pose: l.pose,
            opacity: l.opacity,
            vertical: l.vertical,
        }
    }
}

impl Pose {
    // Allow roundoff from an inverse rotation, including a full turn.
    fn equivalent(self, other: Self) -> bool {
        self.crop == other.crop
            && self.center.distance(other.center) <= 0.0001
            && self
                .axes
                .into_iter()
                .zip(other.axes)
                .all(|(a, b)| (a - b).length() <= a.length() * 0.000002)
    }
}

struct Change {
    prior: u64,
    revision: u64,
    before: Slots,
    after: Slots,
}

// Keep the canvas basis orthogonal. Poses and undo slots share the same
// display axes, so layer gestures always act in screen directions.
#[derive(Default, Clone, Copy)]
struct Orientation {
    degrees: f32,
    mirrored: bool,
    vertical: bool,
}

impl Orientation {
    fn label(self) -> String {
        let angle = self.degrees + if self.vertical { 180. } else { 0. };
        let tenths = ((angle * 10.).round() as i32).rem_euclid(3600);
        let mut label = format!("{}°", tenths as f32 / 10.);
        if self.mirrored != self.vertical {
            label.push_str(" H");
        }
        if self.vertical {
            label.push_str(" V");
        }
        label
    }

    fn map(self, v: Vec2) -> Vec2 {
        let v = if self.mirrored { vec2(-v.x, v.y) } else { v };
        match self.degrees.rem_euclid(360.) {
            0. => v,
            90. => vec2(-v.y, v.x),
            180. => -v,
            270. => vec2(v.y, -v.x),
            degrees => Rot2::from_angle(degrees.to_radians()) * v,
        }
    }

    fn then(self, next: Self) -> Self {
        Self {
            degrees: (next.degrees
                + if next.mirrored {
                    -self.degrees
                } else {
                    self.degrees
                })
            .rem_euclid(360.),
            mirrored: self.mirrored != next.mirrored,
            vertical: self.vertical != next.vertical,
        }
    }

    fn from_command(command: CommandId) -> Option<Self> {
        use CommandId::*;
        let (degrees, mirrored) = match command {
            RotateClockwise => (90, false),
            RotateCounterclockwise => (-90, false),
            RotateFineClockwise => (1, false),
            RotateFineCounterclockwise => (-1, false),
            FlipHorizontal => (0, true),
            FlipVertical => (180, true),
            _ => return None,
        };
        Some(Self {
            degrees: degrees as f32,
            mirrored,
            vertical: command == FlipVertical,
        })
    }

    fn transform(self, pose: &mut Pose, pivot: Pos2) {
        pose.center = pivot + self.map(pose.center - pivot);
        pose.axes = pose.axes.map(|axis| self.map(axis));
    }
}

#[derive(Default)]
pub(super) struct Scene {
    pub layers: Vec<Layer>,
    pub selected: BTreeSet<u64>,
    pub camera: Camera,
    pub previous: Option<Camera>,
    pub revision: u64,
    pub canvas_epoch: u64,
    saved: Vec<SavedLayer>,
    pub matches_saved: bool,
    serial: u64,
    next_id: u64,
    canvas_origin: Pos2,
    orientation: Orientation,
    undo: VecDeque<Change>,
    redo: Vec<Change>,
}

impl Scene {
    pub fn from_layers(layers: Vec<Layer>) -> Self {
        Self {
            saved: layers.iter().map(SavedLayer::from).collect(),
            matches_saved: true,
            next_id: layers.len() as u64,
            layers,
            ..Default::default()
        }
    }

    // Canvas rotation can have any pivot. Undo the translation as well as
    // the orthogonal basis on a snapshot, leaving the live view unchanged.
    pub fn document_layers(&self) -> Vec<Layer> {
        let mut layers = self.layers.clone();
        let x = self.orientation.map(Vec2::X);
        let y = self.orientation.map(Vec2::Y);
        let inverse = |v: Vec2| vec2(v.dot(x), v.dot(y));
        for layer in &mut layers {
            layer.pose.center = inverse(layer.pose.center - self.canvas_origin).to_pos2();
            layer.pose.axes = layer.pose.axes.map(inverse);
        }
        layers
    }

    pub fn hit(&self, p: Pos2) -> Option<u64> {
        self.layers
            .iter()
            .rev()
            .find(|l| l.pose.crop.contains(l.pose.pixel(p)))
            .map(|l| l.id)
    }
    pub fn slots(&self) -> Slots {
        self.layers
            .iter()
            .enumerate()
            .filter(|(_, l)| self.selected.contains(&l.id))
            .map(|(i, l)| (i, l.clone()))
            .collect()
    }
    pub fn bounds(&self, selection: bool) -> Rect {
        self.layers
            .iter()
            .filter(|l| !selection || self.selected.contains(&l.id))
            .fold(Rect::NOTHING, |r, l| r.union(l.pose.bounds()))
    }
    // Snap the moving group as a unit. Limit candidates to touching
    // projections so distant parallel edges never pull the pointer sideways.
    pub fn snap(&self, bounds: Rect, delta: Vec2) -> Vec2 {
        let moved = bounds.translate(delta);
        let tolerance = 4. / self.camera.zoom;
        let mut best = Vec2::splat(f32::INFINITY);
        for layer in &self.layers {
            if self.selected.contains(&layer.id) {
                continue;
            }
            let other = layer.pose.bounds();
            if !moved.expand(tolerance).intersects(other) {
                continue;
            }
            for axis in 0..2 {
                for a in [moved.min[axis], moved.max[axis]] {
                    for b in [other.min[axis], other.max[axis]] {
                        let gap = b - a;
                        if gap.abs() <= tolerance && gap.abs() < best[axis].abs() {
                            best[axis] = gap;
                        }
                    }
                }
            }
        }
        delta
            + vec2(
                if best.x.is_finite() { best.x } else { 0. },
                if best.y.is_finite() { best.y } else { 0. },
            )
    }

    pub fn fit(&mut self, view: Rect, selection: bool) {
        if selection && let Some(previous) = self.previous.take() {
            self.camera = previous;
            return;
        }
        let bounds = self.bounds(selection);
        if !bounds.is_positive() {
            return;
        }
        self.previous = selection.then_some(self.camera);
        let ratio = view.size() / bounds.size();
        self.camera = Camera {
            center: bounds.center(),
            zoom: (ratio.x.min(ratio.y) * if selection { 1. } else { 0.92 }).clamp(0.0001, 512.),
        };
    }
    pub fn mark_saved(&mut self) {
        self.saved = self.layers.iter().map(SavedLayer::from).collect();
        self.matches_saved = true;
    }

    fn check_saved(&mut self) {
        self.matches_saved = self.layers.len() == self.saved.len()
            && self
                .saved
                .iter()
                .zip(&self.layers)
                .all(|(a, b)| a.matches(b));
    }

    // Transform and stacking share one history entry. A stationary handle
    // or a reset to the current pose must preserve both order and redo.
    pub fn record_transform(&mut self, before: Slots) {
        if before
            .iter()
            .any(|(i, old)| !SavedLayer::from(old).matches(&self.layers[*i]))
        {
            self.layers
                .sort_by_key(|layer| self.selected.contains(&layer.id));
        }
        self.record(before);
    }

    pub fn record(&mut self, before: Slots) {
        let after = self.slots();
        if before.len() == after.len()
            && before
                .iter()
                .zip(&after)
                .all(|((i, a), (j, b))| i == j && SavedLayer::from(a).matches(b))
        {
            for (index, layer) in before {
                self.layers[index] = layer;
            }
            return;
        }
        self.check_saved();
        self.previous = None;
        self.redo.clear();
        self.serial += 1;
        self.undo.push_back(Change {
            before,
            after,
            prior: self.revision,
            revision: self.serial,
        });
        self.revision = self.serial;
        if self.undo.len() > 100 {
            self.undo.pop_front();
        }
    }
    pub fn history(&mut self, redo: bool) {
        let change = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        };
        let Some(change) = change else { return };
        let (remove, restore) = if redo {
            (&change.before, &change.after)
        } else {
            (&change.after, &change.before)
        };
        // History changes content, never the user's current selection. Only
        // an insertion being undone or a deletion being redone removes IDs.
        if restore.is_empty() {
            for (_, item) in remove {
                self.selected.remove(&item.id);
            }
        }
        self.previous = None;
        if remove.len() == restore.len() && remove.iter().zip(restore).all(|(a, b)| a.0 == b.0) {
            for (index, item) in restore {
                self.layers[*index] = item.clone();
            }
        } else {
            // Merge the two sorted slot lists in one pass for large selections.
            let count = self.layers.len() - remove.len() + restore.len();
            let mut removed = remove.iter().peekable();
            let mut restored = restore.iter().peekable();
            let mut kept = self
                .layers
                .drain(..)
                .enumerate()
                .filter_map(|(index, layer)| {
                    if removed.next_if(|(slot, _)| *slot == index).is_some() {
                        None
                    } else {
                        Some(layer)
                    }
                });
            let layers = (0..count)
                .map(|index| {
                    restored
                        .next_if(|(slot, _)| *slot == index)
                        .map_or_else(|| kept.next().expect("untouched layer"), |(_, l)| l.clone())
                })
                .collect();
            drop(kept);
            self.layers = layers;
        }
        self.check_saved();
        self.revision = if redo { change.revision } else { change.prior };
        if redo {
            self.undo.push_back(change)
        } else {
            self.redo.push(change)
        }
    }
    pub fn canvas_angle(&self) -> f32 {
        self.orientation.degrees
    }

    pub fn canvas_label(&self, delta: f32) -> String {
        Orientation {
            degrees: self.orientation.degrees + delta,
            ..self.orientation
        }
        .label()
    }

    pub fn selection_label(&self) -> Option<String> {
        if self.selected.len() != 1 {
            return None;
        }
        let layer = self.layers.iter().find(|l| self.selected.contains(&l.id))?;
        // Project the source axes back into the canvas basis. View changes
        // must not change the orientation reported for the selected image.
        let [x, y] = layer.pose.axes;
        let mirrored = (x.x * y.y < x.y * y.x) != self.orientation.mirrored;
        let axis = vec2(
            x.dot(self.orientation.map(Vec2::X)),
            x.dot(self.orientation.map(Vec2::Y)),
        );
        Some(
            Orientation {
                degrees: axis.angle().to_degrees() - if mirrored { 180. } else { 0. },
                mirrored,
                vertical: layer.vertical,
            }
            .label(),
        )
    }

    pub fn orient_canvas(&mut self, command: CommandId) {
        let change = if command == CommandId::ResetReferenceTransform {
            let old = self.orientation;
            Orientation {
                degrees: if old.mirrored {
                    old.degrees
                } else {
                    -old.degrees
                },
                ..old
            }
        } else if let Some(transform) = Orientation::from_command(command) {
            transform
        } else {
            return;
        };
        self.apply_canvas(change, self.bounds(false).center());
    }

    pub fn rotate_canvas(&mut self, pivot: Pos2, angle: f32) {
        self.apply_canvas(
            Orientation {
                degrees: angle.to_degrees(),
                ..Orientation::default()
            },
            pivot,
        );
    }

    fn apply_canvas(&mut self, change: Orientation, pivot: Pos2) {
        self.canvas_epoch = self.canvas_epoch.wrapping_add(1);
        self.orientation = self.orientation.then(change);
        let pivot = if pivot.is_finite() {
            pivot
        } else {
            self.camera.center
        };
        self.previous = None;
        self.canvas_origin = pivot + change.map(self.canvas_origin - pivot);
        for layer in &mut self.saved {
            change.transform(&mut layer.pose, pivot);
        }
        // This is a view change, not an edit. Reproject retained poses too:
        // undo must restore the same content in the current view, even for
        // deleted layers. Pixels, zoom and the camera center stay untouched.
        for layer in
            self.layers
                .iter_mut()
                .chain(self.undo.iter_mut().chain(&mut self.redo).flat_map(|step| {
                    step.before
                        .iter_mut()
                        .chain(&mut step.after)
                        .map(|(_, layer)| layer)
                }))
        {
            change.transform(&mut layer.pose, pivot);
        }
    }

    pub fn change(&mut self, command: CommandId) {
        use CommandId::*;
        if self.selected.is_empty() {
            self.orient_canvas(command);
            return;
        }
        let before = self.slots();
        let pivot = self.bounds(true).center();
        match command {
            RemoveReference => {
                self.layers.retain(|l| !self.selected.contains(&l.id));
                self.selected.clear();
            }
            ReferenceFront | ReferenceBack => self
                .layers
                .sort_by_key(|l| self.selected.contains(&l.id) == (command == ReferenceFront)),
            ArrangeReference => super::arrange::pack(self, pivot, None),
            _ => {
                for layer in &mut self.layers {
                    if !self.selected.contains(&layer.id) {
                        continue;
                    }
                    if matches!(command, IncreaseReferenceOpacity | DecreaseReferenceOpacity) {
                        let step = if command == IncreaseReferenceOpacity {
                            0.10
                        } else {
                            -0.10
                        };
                        layer.opacity = (layer.opacity + step).clamp(0., 1.);
                    } else if command == ResetReferenceTransform {
                        layer.vertical = false;
                        layer.pose.axes = [Vec2::X, Vec2::Y].map(|axis| self.orientation.map(axis));
                    } else if let Some(change) = Orientation::from_command(command) {
                        layer.vertical ^= change.vertical;
                        change.transform(&mut layer.pose, pivot);
                    }
                }
            }
        }
        if Orientation::from_command(command).is_some() || command == ResetReferenceTransform {
            self.record_transform(before);
        } else {
            self.record(before);
        }
    }

    #[cfg(test)]
    pub fn add(
        &mut self,
        images: Vec<Arc<DecodedImage>>,
        placement: Option<Pos2>,
        view: Rect,
        transform: Option<ImageTransform>,
    ) {
        let store = ReferenceStore::default();
        self.insert(
            images
                .iter()
                .map(|image| store.store(image).expect("fixture"))
                .collect(),
            placement,
            view,
            transform,
        );
    }

    pub fn insert(
        &mut self,
        images: Vec<Arc<ReferenceImage>>,
        placement: Option<Pos2>,
        view: Rect,
        transform: Option<ImageTransform>,
    ) {
        if images.is_empty() {
            return;
        }
        let anchor = placement.unwrap_or(self.camera.center);
        let first = self.layers.is_empty();
        let previous = self.bounds(false);
        self.selected.clear();
        for image in images {
            let (w, h) = image.dimensions();
            let crop = Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32));
            self.next_id += 1;
            self.selected.insert(self.next_id);
            let mut pose = Pose {
                center: anchor,
                axes: [Vec2::X, Vec2::Y],
                crop,
            };
            // Existing tabs may display a lossless crop or orientation via UVs.
            // Preserve that exact mapping while sharing their immutable pixels.
            if let Some(transform) = transform {
                let pixels = transform
                    .uv
                    .map(|uv| pos2((uv.x * w as f32).round(), (uv.y * h as f32).round()));
                let x = (pixels[1] - pixels[0]).normalized();
                let y = (pixels[3] - pixels[0]).normalized();
                pose.axes = [vec2(x.x, y.x), vec2(x.y, y.y)];
                pose.crop = Rect::from_points(&pixels);
            }
            let vertical = pose.axes[0].x > 0. && pose.axes[1].y < 0.;
            pose.axes = pose.axes.map(|axis| self.orientation.map(axis));
            self.layers.push(Layer {
                id: self.next_id,
                image,
                pose,
                opacity: 1.,
                vertical,
            });
        }
        if self.selected.len() > 1 {
            super::arrange::pack(self, anchor, Some(view.aspect_ratio().clamp(0.5, 3.)));
        }
        let size = self.bounds(true).size();
        let ratio = view.size() / (size * self.camera.zoom);
        let scale = (ratio.x.min(ratio.y) * 0.8).min(1.);
        if first && placement.is_none() {
            self.fit(view, false);
        } else if scale < 1. {
            for l in self
                .layers
                .iter_mut()
                .filter(|l| self.selected.contains(&l.id))
            {
                l.pose.center = anchor + (l.pose.center - anchor) * scale;
                l.pose.axes = l.pose.axes.map(|axis| axis * scale);
            }
        }
        // Explicit drops stay under the pointer. Repeated centered inserts
        // should not cover an earlier layer or change its coordinates.
        if !first && placement.is_none() {
            let added = self.bounds(true);
            if self
                .layers
                .iter()
                .any(|l| !self.selected.contains(&l.id) && l.pose.intersects(added))
            {
                let gap = 12. / self.camera.zoom;
                let delta = if previous.aspect_ratio() < view.aspect_ratio() {
                    vec2(
                        previous.right() + gap - added.left(),
                        previous.center().y - added.center().y,
                    )
                } else {
                    vec2(
                        previous.center().x - added.center().x,
                        previous.bottom() + gap - added.top(),
                    )
                };
                for layer in self
                    .layers
                    .iter_mut()
                    .filter(|l| self.selected.contains(&l.id))
                {
                    layer.pose.center += delta;
                }
                let visible =
                    Rect::from_center_size(self.camera.center, view.size() / self.camera.zoom);
                if !visible.contains_rect(added.translate(delta)) {
                    self.fit(view, false);
                }
            }
        }
        self.record(Vec::new());
    }
    #[cfg(test)]
    pub fn retained_bytes(&self) -> usize {
        let mut seen = BTreeSet::new();
        self.layers
            .iter()
            .chain(
                self.undo
                    .iter()
                    .chain(&self.redo)
                    .flat_map(|c| c.before.iter().chain(&c.after).map(|(_, l)| l)),
            )
            .filter(|l| seen.insert(Arc::as_ptr(&l.image)))
            .map(|l| {
                let (w, h) = l.image.dimensions();
                w as usize * h as usize * 4
            })
            .sum()
    }
}
