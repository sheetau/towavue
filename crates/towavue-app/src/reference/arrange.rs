//! Pack transformed bounding boxes without changing the poses or z order.
//! Interactive arrangements spend a bounded amount of work trying several
//! widths. Large selections use sorted shelves instead of scanning gaps.
use super::{Pos2, Rect, Scene, Vec2};
use egui::vec2;

struct Item {
    slot: usize,
    size: Vec2,
    original: Vec2,
}

fn transpose(v: Vec2, flipped: bool) -> Vec2 {
    if flipped { vec2(v.y, v.x) } else { v }
}

pub(super) fn pack(scene: &mut Scene, center: Pos2) {
    let mut items: Vec<_> = scene
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| scene.selected.contains(&l.id))
        .map(|(slot, l)| Item {
            slot,
            size: l.pose.bounds().size(),
            original: l.pose.center - center,
        })
        .collect();
    if items.len() < 2 {
        return;
    }
    let area: f32 = items.iter().map(|i| i.size.x * i.size.y).sum();
    let gap = (area / items.len() as f32).sqrt() * 0.035;
    for item in &mut items {
        item.size += Vec2::splat(gap);
    }
    let side = items
        .iter()
        .map(|i| i.size.x * i.size.y)
        .sum::<f32>()
        .sqrt();
    let mut best = f32::INFINITY;
    let mut targets = Vec::with_capacity(items.len());
    let mut positions = vec![Vec2::ZERO; items.len()];
    let small = items.len() <= 256;
    for flip in [false, true] {
        let size = |i: &Item| transpose(i.size, flip);
        let widest = items.iter().map(|i| size(i).x).fold(0., f32::max);
        for spatial in [false, true] {
            items.sort_by(|a, b| {
                let (u, v) = (transpose(a.original, flip), transpose(b.original, flip));
                let spatial_order = u.y.total_cmp(&v.y).then(u.x.total_cmp(&v.x));
                if spatial {
                    spatial_order
                } else {
                    size(b)
                        .y
                        .total_cmp(&size(a).y)
                        .then(size(b).x.total_cmp(&size(a).x))
                        .then(spatial_order)
                }
                .then(a.slot.cmp(&b.slot))
            });
            for ratio in [0.85, 1., 1.2, 1.5, 1.85] {
                let width = (side * ratio).max(widest);
                let mut holes = Vec::<Rect>::new();
                let mut cursor = Vec2::ZERO;
                let mut extent = Vec2::ZERO;
                for (item, pos) in items.iter().zip(&mut positions) {
                    let s = size(item);
                    // Prefer the smallest fitting hole under an earlier row.
                    let fit = holes
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.width() >= s.x && r.height() >= s.y)
                        .min_by(|(_, a), (_, b)| a.area().total_cmp(&b.area()))
                        .map(|(i, _)| i);
                    let origin = if let Some(i) = fit {
                        let hole = holes.swap_remove(i);
                        let p = hole.min;
                        if hole.width() > s.x {
                            holes.push(Rect::from_min_size(
                                p + vec2(s.x, 0.),
                                vec2(hole.width() - s.x, s.y),
                            ));
                        }
                        if hole.height() > s.y {
                            holes.push(hole.with_min_y(p.y + s.y));
                        }
                        p.to_vec2()
                    } else {
                        if cursor.x + s.x > width
                            || (small && cursor.x > 0. && cursor.y + s.y > extent.y)
                        {
                            if small && width > cursor.x && extent.y > cursor.y {
                                holes.push(Rect::from_min_max(
                                    cursor.to_pos2(),
                                    egui::pos2(width, extent.y),
                                ));
                            }
                            cursor = vec2(0., extent.y);
                        }
                        let p = cursor;
                        cursor.x += s.x;
                        if small && p.y + s.y < extent.y {
                            holes.push(Rect::from_min_size(
                                (p + vec2(0., s.y)).to_pos2(),
                                vec2(s.x, extent.y - p.y - s.y),
                            ));
                        }
                        p
                    };
                    *pos = origin + s * 0.5;
                    extent = extent.max(origin + s);
                }
                // Reflect the layout, never the images, toward their old positions.
                let mut correlation = Vec2::ZERO;
                for (p, item) in positions.iter_mut().zip(&items) {
                    *p = transpose(*p - extent * 0.5, flip);
                    correlation += *p * item.original;
                }
                let signs = vec2(
                    if correlation.x < 0. { -1. } else { 1. },
                    if correlation.y < 0. { -1. } else { 1. },
                );
                let travel = items
                    .iter()
                    .zip(&positions)
                    .map(|(i, p)| (*p * signs - i.original).length())
                    .sum::<f32>()
                    / (side * items.len() as f32);
                // Favor occupied area, with a small penalty for long strips and
                // displacement so comparable layouts retain spatial relationships.
                let aspect = (extent.x / extent.y).ln();
                let score =
                    extent.x * extent.y * (1. + 0.05 * aspect * aspect + 0.04 * travel.min(2.));
                if score < best {
                    best = score;
                    targets.clear();
                    targets.extend(
                        items
                            .iter()
                            .zip(&positions)
                            .map(|(item, p)| (item.slot, center + *p * signs)),
                    );
                }
            }
        }
    }
    for (slot, pos) in targets {
        scene.layers[slot].pose.center = pos;
    }
}
