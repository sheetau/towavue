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

// A batch import keeps the supplied file order. Only manual arrangements
// may reorder, transpose or reflect a layout to respect previous positions.
pub(super) fn pack(scene: &mut Scene, center: Pos2, import_aspect: Option<f32>) {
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
    let gap = (area / items.len() as f32).sqrt() * 0.01;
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
    let ordered = import_aspect.is_some();
    let fill_holes = items.len() <= 256 && !ordered;
    let variants: &[bool] = if ordered { &[false] } else { &[false, true] };
    for &flip in variants {
        let size = |i: &Item| transpose(i.size, flip);
        let widest = items.iter().map(|i| size(i).x).fold(0., f32::max);
        for &spatial in variants {
            if !ordered {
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
            }
            for ratio in [0.85, 1., 1.2, 1.5, 1.85] {
                let width = (side * ratio * import_aspect.unwrap_or(1.).sqrt()).max(widest);
                let extent = if fill_holes {
                    fill_gaps(&items, &mut positions, width, flip)
                } else {
                    shelves(&items, &mut positions, width, flip)
                };
                let (signs, score) = if let Some(view) = import_aspect {
                    for p in &mut positions {
                        *p -= extent * 0.5;
                    }
                    (Vec2::splat(1.), (extent.x / view).max(extent.y))
                } else {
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
                    (
                        signs,
                        extent.x * extent.y * (1. + 0.05 * aspect * aspect + 0.04 * travel.min(2.)),
                    )
                };
                if score < best {
                    best = score;
                    targets.clear();
                    targets.extend(items.iter().zip(&positions).map(|(item, p)| Target {
                        slot: item.slot,
                        pos: *p * signs,
                        half: item.size * 0.5,
                    }));
                }
            }
        }
    }
    if fill_holes {
        compact(&mut targets, gap);
    }
    let bounds = targets.iter().fold(Rect::NOTHING, |bounds, t| {
        bounds.union(Rect::from_center_size(t.pos.to_pos2(), t.half * 2.))
    });
    for target in targets {
        scene.layers[target.slot].pose.center = center + (target.pos - bounds.center().to_vec2());
    }
}

struct Target {
    slot: usize,
    pos: Vec2,
    half: Vec2,
}

// Only the winning manual layout (at most 256 boxes) needs collision checks.
// Process the inner boxes first. A box can only run into a nearer neighbor
// while sliding toward the center. A second pass closes gaps exposed by the
// perpendicular sweep without iterating to convergence.
fn compact(targets: &mut [Target], gap: f32) {
    for axis in [1, 0, 1, 0] {
        let cross = 1 - axis;
        targets.sort_by(|a, b| a.pos[axis].abs().total_cmp(&b.pos[axis].abs()));
        for i in 0..targets.len() {
            let (nearer, rest) = targets.split_at_mut(i);
            let item = &mut rest[0];
            let sign = item.pos[axis].signum();
            let distance = item.pos[axis].abs();
            // When two rows meet, align their facing edges on the seam.
            // A box already spanning the seam stays anchored.
            let mut limit = item.half[axis];
            for other in nearer {
                let span = item.half + other.half;
                // Adjacent padded edges can differ by a few ulps.
                if (other.pos[cross] - item.pos[cross]).abs() < span[cross] - gap * 0.001 {
                    limit = limit.max(other.pos[axis] * sign + span[axis]);
                }
            }
            item.pos[axis] = sign * distance.min(limit);
        }
    }
}

fn fill_gaps(items: &[Item], positions: &mut [Vec2], width: f32, flip: bool) -> Vec2 {
    let size = |i: &Item| transpose(i.size, flip);
    let mut holes = Vec::<Rect>::new();
    let mut cursor = Vec2::ZERO;
    let mut extent = Vec2::ZERO;
    for (item, pos) in items.iter().zip(positions) {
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
            if cursor.x + s.x > width || (cursor.x > 0. && cursor.y + s.y > extent.y) {
                if width > cursor.x && extent.y > cursor.y {
                    holes.push(Rect::from_min_max(
                        cursor.to_pos2(),
                        egui::pos2(width, extent.y),
                    ));
                }
                cursor = vec2(0., extent.y);
            }
            let p = cursor;
            cursor.x += s.x;
            if p.y + s.y < extent.y {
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

    extent
}

// Keep rows in order, center each row and align its inner edge. This stays
// linear even for very large drops. The first pass records the row origins.
fn shelves(items: &[Item], positions: &mut [Vec2], width: f32, flip: bool) -> Vec2 {
    let size = |i: &Item| transpose(i.size, flip);
    let mut cursor = Vec2::ZERO;
    let mut extent = Vec2::ZERO;
    for (item, p) in items.iter().zip(positions.iter_mut()) {
        let s = size(item);
        if cursor.x > 0. && cursor.x + s.x > width {
            cursor = vec2(0., extent.y);
        }
        *p = cursor;
        extent = extent.max(cursor + s);
        cursor.x += s.x;
    }
    let mut start = 0;
    for end in 1..=items.len() {
        if end < items.len() && positions[end].x > 0. {
            continue;
        }
        let top = positions[start].y;
        let bottom = positions.get(end).map_or(extent.y, |p| p.y);
        let width = positions[end - 1].x + size(&items[end - 1]).x;
        for i in start..end {
            let s = size(&items[i]);
            let slack = bottom - top - s.y;
            let offset = if top + bottom < extent.y {
                slack
            } else if top + bottom == extent.y {
                slack * 0.5
            } else {
                0.
            };
            positions[i] += s * 0.5 + vec2((extent.x - width) * 0.5, offset);
        }
        start = end;
    }
    extent
}

#[cfg(test)]
#[test]
fn compact_aligns_facing_edges_in_both_directions() {
    for flip in [false, true] {
        let mut boxes = [
            (0., 0., 100.),
            (100., 0., 60.),
            (0., 100., 100.),
            (100., 100., 80.),
        ]
        .map(|(x, y, h)| Target {
            slot: 0,
            pos: transpose(vec2(x - 50., y + h * 0.5 - 100.), flip),
            half: transpose(vec2(50., h * 0.5), flip),
        });
        compact(&mut boxes, 1.);
        for t in boxes {
            assert_eq!(t.pos.abs(), t.half);
        }
    }
}
