//! Only Reference owns newly uploaded textures. A normal tab's matching
//! sampler and texture may be borrowed without touching its eviction order.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Weak, mpsc};

static DETAIL_BYTES: AtomicUsize = AtomicUsize::new(0);
const DETAIL_BUDGET: usize = 384 * 1024 * 1024;

fn footprint(image: &ReferenceImage, level: u8) -> usize {
    let (w, h) = image.dimensions();
    image_texture_reservation([w, h].map(|n| (n >> level).max(1) as usize))
}

type Key = usize;
struct Tile {
    // A weak reference prevents allocator reuse of an address while cached.
    _owner: Weak<ReferenceImage>,
    level: u8,
    texture: egui::TextureHandle,
    sampling: TextureOptions,
    shared: bool,
    bytes: usize,
}
impl Drop for Tile {
    fn drop(&mut self) {
        DETAIL_BYTES.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

struct Pending {
    key: Key,
    level: u8,
    result: mpsc::Receiver<std::io::Result<egui::ColorImage>>,
}

#[derive(Default)]
pub(super) struct Display {
    tiles: BTreeMap<Key, Tile>,
    worker: Option<LatestTask>,
    pending: Option<Pending>,
    notify: Option<Arc<dyn Fn(AppEvent) + Send + Sync>>,
    failed: BTreeSet<Key>,
}

fn key(image: &Arc<ReferenceImage>) -> Key {
    Arc::as_ptr(image) as Key
}

fn desired_level(
    image: &ReferenceImage,
    density: f32,
    old: Option<u8>,
    sampling: TextureOptions,
) -> u8 {
    if sampling.mipmap_mode.is_none() {
        return 0;
    }
    let (w, h) = image.dimensions();
    let max = w.max(h).max(1).ilog2() as u8;
    // Keep the head of each chain finer than the displayed pixel grid.
    // Overlap adjacent ranges so tiny wheel reversals never thrash uploads.
    let density = density.max(1e-6);
    if let Some(level) = old {
        let ratio = density * (1_u32 << level) as f32;
        if (0.30..=0.82).contains(&ratio) {
            return level;
        }
    }
    ((0.75 / density).log2().floor() as u8).min(max)
}

impl Display {
    pub fn set_notify<N: Fn(AppEvent) + Send + Sync + 'static>(&mut self, notify: &Arc<N>) {
        self.notify.get_or_insert_with(|| notify.clone());
    }

    pub fn inactive(&mut self) {
        if self.pending.take().is_some()
            && let Some(worker) = &self.worker
        {
            worker.clear();
        }
        self.tiles.clear();
        self.failed.clear();
    }

    pub fn texture(&self, image: &Arc<ReferenceImage>) -> Option<egui::TextureId> {
        self.tiles.get(&key(image)).map(|tile| tile.texture.id())
    }

    pub fn prepare(
        &mut self,
        ctx: &egui::Context,
        scene: &Scene,
        visible: Rect,
        cache: &ImageTextureCache,
        sampling: TextureOptions,
    ) {
        let mut requests = BTreeMap::new();
        for layer in &scene.layers {
            if !layer.pose.intersects(visible) {
                continue;
            }
            // Axes measure screen density per original pixel even for a tiny
            // crop of a rotated image. Share the finest visible instance.
            let density = layer.pose.axes[0].length() * scene.camera.zoom * ctx.pixels_per_point();
            let k = key(&layer.image);
            let level = desired_level(
                &layer.image,
                density,
                self.tiles.get(&k).map(|t| t.level),
                sampling,
            );
            let (_, best) = requests.entry(k).or_insert((&layer.image, level));
            *best = (*best).min(level);
        }
        self.tiles
            .retain(|k, t| requests.contains_key(k) && (!t.shared || t.sampling == sampling));
        // Account across visible boards. Protect the frontmost selected
        // source (including small crops) and trade detail on other layers
        // only when simultaneous full chains would exceed the soft target.
        let own = self.tiles.values().map(|t| t.bytes).sum::<usize>();
        let other = DETAIL_BYTES.load(Ordering::Relaxed).saturating_sub(own);
        let mut remaining = DETAIL_BUDGET.saturating_sub(other).max(64 * 1024 * 1024);
        let mut assigned = BTreeSet::new();
        for layer in scene
            .layers
            .iter()
            .rev()
            .filter(|l| scene.selected.contains(&l.id))
            .chain(scene.layers.iter().rev())
        {
            let k = key(&layer.image);
            let Some((asset, level)) = requests.get_mut(&k) else {
                continue;
            };
            if !assigned.insert(k) {
                continue;
            }
            if assigned.len() > 1
                && let Some((last, _)) = asset.preview()
            {
                while *level < last && footprint(asset, *level) > remaining {
                    *level += 1;
                }
            }
            remaining = remaining.saturating_sub(footprint(asset, *level));
        }
        self.failed.retain(|k| requests.contains_key(k));
        if let Some(work) = self.pending.take() {
            if let Some(&(asset, level)) = requests.get(&work.key)
                && level == work.level
            {
                match work.result.try_recv() {
                    Ok(Ok(color)) => {
                        self.tiles.insert(
                            work.key,
                            upload(ctx, asset, level, Arc::new(color), sampling),
                        );
                    }
                    Err(mpsc::TryRecvError::Empty) => self.pending = Some(work),
                    _ => {
                        self.failed.insert(work.key);
                    }
                }
            } else if let Some(worker) = &self.worker {
                worker.clear();
            }
        }
        let mut next = None;
        for (&k, &(asset, level)) in &requests {
            if let std::collections::btree_map::Entry::Vacant(slot) = self.tiles.entry(k) {
                if let Some(cached) = cache.entries.iter().find(|t| {
                    Weak::ptr_eq(&t.decoded, asset.original()) && t.sampling.get() == sampling
                }) {
                    slot.insert(Tile {
                        _owner: Arc::downgrade(asset),
                        level: 0,
                        texture: cached.texture.clone(),
                        sampling,
                        shared: true,
                        bytes: 0,
                    });
                } else if let Some((base, color)) = asset.preview() {
                    slot.insert(upload(ctx, asset, base, color, sampling));
                } else if let Some(small) = asset.original().upgrade() {
                    slot.insert(upload(
                        ctx,
                        asset,
                        0,
                        Arc::new(color_image(&small.frames[0])),
                        sampling,
                    ));
                }
            }
            let Some(tile) = self.tiles.get_mut(&k) else {
                continue;
            };
            if tile.sampling != sampling {
                tile.texture.set_partial(
                    [0, 0],
                    egui::ColorImage::new([0, 0], Vec::new()),
                    sampling,
                );
                tile.sampling = sampling;
            }
            if tile.level == level || self.failed.contains(&k) {
                continue;
            }
            if let Some((preview, color)) = asset.preview()
                && level >= preview
            {
                if tile.level != preview {
                    *tile = upload(ctx, asset, preview, color, sampling);
                }
                continue;
            }
            // Defer refinements to a single worker. Keep the last usable
            // level on screen until the exact requested result can replace it.
            let priority = tile.level.saturating_sub(level);
            if next.is_none_or(|(p, _, _, _)| priority > p) {
                next = Some((priority, k, asset, level));
            }
        }
        if self.pending.is_some() {
            return;
        }
        let Some((_, key, asset, level)) = next else {
            return;
        };
        let Some(notify) = self.notify.clone() else {
            return;
        };
        if self.worker.is_none() {
            self.worker = LatestTask::new("reference-detail").ok();
        }
        let Some(worker) = &self.worker else {
            return;
        };
        let asset = asset.clone();
        let (tx, result) = mpsc::channel();
        self.pending = Some(Pending { key, level, result });
        worker.submit(move |cancel| {
            if cancel.is_cancelled() {
                return;
            }
            let image = asset.level(level);
            if !cancel.is_cancelled() && tx.send(image).is_ok() {
                notify(AppEvent::Redraw);
            }
        });
    }
}

fn upload(
    ctx: &egui::Context,
    asset: &Arc<ReferenceImage>,
    level: u8,
    color: Arc<egui::ColorImage>,
    sampling: TextureOptions,
) -> Tile {
    let texture = ctx.load_texture("reference", egui::ImageData::Color(color), sampling);
    let bytes = image_texture_reservation(texture.size());
    DETAIL_BYTES.fetch_add(bytes, Ordering::Relaxed);
    Tile {
        _owner: Arc::downgrade(asset),
        level,
        texture,
        sampling,
        shared: false,
        bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_a_complete_texture_during_refinement_and_preserves_normal_cache() {
        let context = crate::fonts::test_context();
        let mut cache = ImageTextureCache::new(8 * 1024 * 1024);
        let sampling = TextureOptions {
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..TextureOptions::LINEAR
        };
        let src = super::super::tests::pixels(1024, 1024);
        let ordinary = cache
            .load(&context, Path::new("ordinary"), src.clone(), sampling)
            .expect("original");
        let normal_id = ordinary.texture.id();
        let unrelated = super::super::tests::pixels(512, 512);
        let mut scene = Scene::default();
        scene.add(
            vec![src.clone(), unrelated],
            Some(Pos2::ZERO),
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(3000.)),
            None,
        );
        let mut display = Display::default();
        let (tx, rx) = mpsc::channel();
        let notify = Arc::new(move |_| {
            let _ = tx.send(());
        });
        display.set_notify(&notify);
        let render = |display: &mut Display, scene: &Scene| {
            display.prepare(
                &context,
                scene,
                Rect::from_center_size(Pos2::ZERO, Vec2::splat(6000.)),
                &cache,
                sampling,
            )
        };
        let first = &scene.layers[0].image;
        let second = &scene.layers[1].image;
        assert_eq!(desired_level(first, 0.10, None, sampling), 2);
        for density in [0.08, 0.10, 0.18, 0.20] {
            assert_eq!(desired_level(first, density, Some(2), sampling), 2);
        }
        scene.camera.zoom = 1.;
        render(&mut display, &scene);
        assert_eq!(display.texture(first), Some(normal_id));
        let old = display.texture(second).expect("preview");
        rx.recv_timeout(Duration::from_secs(5)).expect("worker");
        render(&mut display, &scene);
        assert_ne!(display.texture(second), Some(old));
        assert_eq!(display.tiles[&key(second)].level, 0);
        scene.camera.zoom = 0.05;
        render(&mut display, &scene);
        let small = display.tiles[&key(first)].texture.size();
        assert_eq!(small, [128, 128]);
        let bytes = image_texture_reservation(small);
        assert!(bytes * 60 < footprint(first, 0));
        eprintln!(
            "REFERENCE_DISPLAY original_chain={} overview_chain={bytes}",
            footprint(first, 0)
        );
        scene.camera.zoom = 2.;
        render(&mut display, &scene);
        assert_eq!(display.tiles[&key(first)].texture.size(), small);
        scene.camera.zoom = 0.05;
        render(&mut display, &scene);
        assert!(display.pending.is_none());
        display.inactive();
        assert!(display.tiles.is_empty());
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].texture.id(), normal_id);
    }
}
