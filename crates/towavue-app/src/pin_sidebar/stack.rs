//! Front-to-back layout in the demo's 1000-unit diagonal coordinate system.
use egui::{Rect, pos2, vec2};
use std::collections::VecDeque;

const EPS: f64 = 1e-7;
const INF: f64 = f64::INFINITY;
fn edge(length: f64) -> f64 {
    50.0_f64.min(length / 2.)
}

#[derive(Clone, Copy, Default)]
struct Tile {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
impl Tile {
    fn dimensions(ratio: f64) -> Self {
        let h = 1000. / ratio.hypot(1.);
        Self {
            x: 0.,
            y: 0.,
            w: h * ratio,
            h,
        }
    }
    fn at(self, x: f64, y: f64) -> Self {
        Self { x, y, ..self }
    }
    fn edges(self) -> [f64; 4] {
        [
            self.x - self.w / 2.,
            self.x + self.w / 2.,
            self.y - self.h / 2.,
            self.y + self.h / 2.,
        ]
    }
    fn aligned(self, x: f64, y: f64, front: &[Self]) -> Self {
        let [l, r, t, b] = self.at(x, y).edges();
        let mut dx: f64 = 0.;
        let mut dy: f64 = 0.;
        for p in front {
            let [pl, pr, pt, pb] = p.edges();
            if pr <= l || pl >= r || pb <= t || pt >= b {
                continue;
            }
            for (d, a, z, m) in [
                (&mut dx, pl - l, r - pr, edge(self.w)),
                (&mut dy, pt - t, b - pb, edge(self.h)),
            ] {
                if a < m && a > d.abs() {
                    *d = a
                }
                if z < m && z > d.abs() {
                    *d = -z
                }
            }
        }
        self.at(x + dx, y + dy)
    }
}

fn bounds(stack: &[Tile]) -> [f64; 4] {
    stack
        .iter()
        .fold([INF, -INF, INF, -INF], |[l, r, t, b], p| {
            let [a, c, d, e] = p.edges();
            [l.min(a), r.max(c), t.min(d), b.max(e)]
        })
}

// Both sweep orders stay fixed while evaluating positions behind the same foreground.
struct Masks<'a> {
    front: &'a [Tile],
    orders: [[Tile; 4]; 2],
}
impl<'a> Masks<'a> {
    fn prepare(front: &'a [Tile]) -> Self {
        let mut orders = [[Tile::default(); 4]; 2];
        for (axis, order) in orders.iter_mut().enumerate() {
            let items = &mut order[..front.len()];
            items.copy_from_slice(front);
            items.sort_by(|a, b| a.edges()[axis * 2].total_cmp(&b.edges()[axis * 2]));
        }
        Self { front, orders }
    }
    fn scan(&self, tile: Tile, vertical: bool) -> f64 {
        let intervals = |p: Tile| {
            let [l, r, t, b] = p.edges();
            if vertical { [t, b, l, r] } else { [l, r, t, b] }
        };
        let [start, end, mut pos, limit] = intervals(tile);
        let minimum = edge(end - start) - EPS;
        let mut area = 0.;
        while pos < limit - EPS {
            let (mut next, mut cursor, mut visible) = (limit, start, 0.);
            for &p in &self.orders[vertical as usize][..self.front.len()] {
                let [a, b, low, high] = intervals(p);
                if a >= end - EPS || cursor >= end - EPS {
                    break;
                }
                if b <= cursor + EPS || high <= pos + EPS {
                    continue;
                }
                if low > pos + EPS {
                    next = next.min(low);
                    continue;
                }
                next = next.min(high);
                if a > cursor + EPS {
                    if a - cursor < minimum {
                        return 0.;
                    }
                    visible += a - cursor;
                }
                cursor = b;
            }
            if end > cursor + EPS {
                if end - cursor < minimum {
                    return 0.;
                }
                visible += end - cursor;
            }
            if !vertical {
                area += visible * (next - pos)
            }
            pos = next;
        }
        if vertical { 1. } else { area }
    }
    fn visible_fraction(&self, r: Tile) -> f64 {
        for p in self.front {
            if (r.x - p.x).abs() >= (r.w + p.w) / 2. - 0.3 * r.w.min(p.w)
                || (r.y - p.y).abs() >= (r.h + p.h) / 2. - 0.3 * r.h.min(p.h)
            {
                continue;
            }
            let area = self.scan(r, false);
            if area < 0.05 * r.w * r.h || self.scan(r, true) == 0. {
                return 0.;
            }
            return area / (r.w * r.h);
        }
        0.
    }
}

struct Random(u32);
impl Random {
    fn range(&mut self, low: f64, high: f64) -> f64 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        low + f64::from(self.0) / 4294967296. * (high - low)
    }
    fn chance(&mut self, p: f64) -> bool {
        self.range(0., 1.) < p
    }
    fn sign(&mut self) -> f64 {
        if self.chance(0.5) { -1. } else { 1. }
    }
    fn place_next(&mut self, size: Tile, stack: &[Tile]) -> Option<Tile> {
        let box_edges = bounds(stack);
        let [l, r, t, b] = box_edges;
        let masks = Masks::prepare(stack);
        let sx = stack.iter().map(|p| p.x).sum::<f64>();
        let sy = stack.iter().map(|p| p.y).sum::<f64>();
        let target = self.range(0.08, 0.16);
        let spacing = self.range(66., 126.);
        let mut best = None;
        let mut cost = INF;
        let mut consider = |rng: &mut Self, q: Tile, best: &mut Option<Tile>| {
            let fraction = masks.visible_fraction(q);
            if fraction < 0.05 {
                return;
            }
            let distance = stack
                .iter()
                .map(|p| (q.x - p.x).powi(2) + (q.y - p.y).powi(2))
                .fold(INF, f64::min)
                .sqrt();
            let n = stack.len() as f64;
            let drift = (sx + q.x).hypot(sy + q.y) / (n + 1.);
            let [a, c, d, e] = q.edges();
            let growth = (l - a).max(0.) + (c - r).max(0.) + (t - d).max(0.) + (e - b).max(0.);
            let score = 520. * (fraction - target).abs()
                + (0.25 + 0.18 * n) * drift
                + 0.75 * (spacing - distance).max(0.)
                + 0.22 * growth
                + 0.12 * q.x.hypot(q.y)
                + rng.range(0., 18.);
            if score < cost {
                *best = Some(q);
                cost = score
            }
        };
        for _ in 0..12 {
            let q = size.aligned(self.range(-190., 190.), self.range(-190., 190.), stack);
            consider(self, q, &mut best);
        }
        for (side, &value) in box_edges.iter().enumerate() {
            let p = stack.iter().find(|p| p.edges()[side] == value)?;
            for i in 0..2 {
                let length = if side < 2 { size.w } else { size.h };
                let gap = self.range(54., 76.).min(0.55 * length);
                let shift = if i == 0 { 0. } else { self.range(-110., 110.) };
                let (x, y) = match side {
                    0 => (l + size.w / 2. - gap, p.y + shift),
                    1 => (r - size.w / 2. + gap, p.y + shift),
                    2 => (p.x + shift, t + size.h / 2. - gap),
                    _ => (p.x + shift, b - size.h / 2. + gap),
                };
                consider(self, size.aligned(x, y, stack), &mut best);
            }
        }
        if best.is_some() {
            return best;
        }
        // Very thin images can require exact alignment on both axes.
        let mut xs = vec![0.];
        let mut ys = vec![0.];
        for p in stack {
            for sign in [-1., 1.] {
                for (values, v, length) in [
                    (&mut xs, p.x + sign * (p.w - size.w) / 2., size.w),
                    (&mut ys, p.y + sign * (p.h - size.h) / 2., size.h),
                ] {
                    for a in [v, v + sign * edge(length)] {
                        if !values.contains(&a) {
                            values.push(a)
                        }
                    }
                }
            }
        }
        for x in xs {
            for &y in &ys {
                consider(self, size.at(x, y), &mut best);
            }
        }
        best
    }

    fn candidate(&mut self, sizes: &[Tile], ordered: bool) -> (Vec<Tile>, f64) {
        let mut stack = Vec::with_capacity(sizes.len());
        stack.push(sizes[0]);
        for &s in &sizes[1..] {
            let next = if ordered {
                let [l, r, t, b] = stack.last().expect("front tile").edges();
                s.at(
                    l.max(r + edge(s.w) - s.w) + s.w / 2.,
                    t.max(b + edge(s.h) - s.h) + s.h / 2.,
                )
            } else if let Some(q) = self.place_next(s, &stack) {
                q
            } else {
                return (Vec::new(), INF);
            };
            stack.push(next);
        }
        let cost = self.refine(&mut stack);
        (stack, cost)
    }
    fn refine(&mut self, stack: &mut [Tile]) -> f64 {
        let mut fractions = [1.; 5];
        let mut cost = outline_cost(stack, 1, &mut fractions);
        let mut rx = -stack.iter().map(|p| p.x).sum::<f64>();
        let mut ry = -stack.iter().map(|p| p.y).sum::<f64>();
        for step in [120., 65., 35., 16.] {
            if cost < 160. {
                break;
            }
            for n in 0..16 {
                let i = self.range(1., stack.len() as f64) as usize;
                let old = stack[i];
                let dx = if n % 3 == 0 {
                    0.
                } else if n % 5 == 1 {
                    rx
                } else {
                    self.range(-step, step)
                };
                let dy = if n % 3 == 1 {
                    0.
                } else if n % 5 == 0 {
                    ry
                } else {
                    self.range(-step, step)
                };
                let q = old.aligned(old.x + dx, old.y + dy, &stack[..i]);
                if (q.x - old.x).abs() + (q.y - old.y).abs() < EPS {
                    continue;
                }
                stack[i] = q;
                let mut trial = fractions;
                let next = outline_cost(stack, i, &mut trial);
                if next < cost {
                    cost = next;
                    rx += old.x - q.x;
                    ry += old.y - q.y;
                    fractions = trial;
                } else {
                    stack[i] = old
                }
            }
        }
        cost
    }
    fn uniform_stack(&mut self, s: Tile) -> Vec<Tile> {
        let swap = s.w > s.h || (s.w == s.h && self.chance(0.5));
        let (short, long) = (s.w.min(s.h), s.w.max(s.h));
        let (sx, sy) = (self.sign(), self.sign());
        let at = |x, y| {
            if swap {
                s.at(sy * y, sx * x)
            } else {
                s.at(sx * x, sy * y)
            }
        };
        let mut stack = Vec::with_capacity(5);
        stack.push(at(0., 0.));
        let up = self.range(55., 72.);
        let down = self.range(55., 72.);
        if long - short < 100. {
            stack.extend([at(0., up), at(0., -down)]);
            stack.push(at(
                self.range(55., 72.),
                if self.chance(0.45) { up } else { 0. },
            ));
            stack.push(at(
                -self.range(55., 72.),
                if self.chance(0.45) { -down } else { 0. },
            ));
        } else {
            let flat = self.chance(0.45);
            let target = (long - short + up + if flat { 0. } else { down }) / 2.;
            let reach = (short * self.range(0.28, 0.41)).min(target - self.range(6., 44.));
            for side in [1., -1.] {
                let gap = self.range(55., 72.);
                let outer = (gap + 50.).max(reach + self.range(-14., 14.));
                let inner = outer - gap;
                let a = at(side * outer, 0.);
                if side < 0. && flat {
                    stack.extend([at(-inner, 0.), a])
                } else {
                    let b = at(side * inner, if side > 0. { up } else { -down });
                    stack.extend(if self.chance(0.5) { [a, b] } else { [b, a] });
                }
            }
        }
        stack
    }
    fn variation(&mut self, base: &[Tile], cost: f64) -> Vec<Tile> {
        let (sx, sy) = (self.sign(), self.sign());
        let mut stack: Vec<_> = base.iter().map(|p| p.at(sx * p.x, sy * p.y)).collect();
        for n in 0..3 {
            let i = self.range(1., stack.len() as f64) as usize;
            let p = stack[i];
            let dx = if n == 1 { 0. } else { self.range(-22., 22.) };
            let dy = if n == 0 { 0. } else { self.range(-22., 22.) };
            let q = p.aligned(p.x + dx, p.y + dy, &stack[..i]);
            stack[i] = q;
            if (q.x - p.x).abs() + (q.y - p.y).abs() > 2.
                && outline_cost(&stack, 1, &mut [1.; 5]) < cost + 12.
            {
                break;
            }
            stack[i] = p;
        }
        stack
    }
}

fn outline_cost(stack: &[Tile], from: usize, fractions: &mut [f64; 5]) -> f64 {
    let (mut sx, mut sy, mut area, mut exposure) = (0., 0., 0., 0.);
    let (mut il, mut ir, mut it, mut ib) = (-INF, INF, -INF, INF);
    for (i, &p) in stack.iter().enumerate() {
        if i >= from {
            fractions[i] = Masks::prepare(&stack[..i]).visible_fraction(p);
            if fractions[i] < 0.05 {
                return INF;
            }
        }
        let f = fractions[i];
        if i > 0 {
            exposure += (f - 0.145) * 110.
        }
        area += f * p.w * p.h;
        sx += p.x;
        sy += p.y;
        let [l, r, t, b] = p.edges();
        il = il.max(l);
        ir = ir.min(r);
        it = it.max(t);
        ib = ib.min(b);
    }
    let [l, r, t, b] = bounds(stack);
    let (w, h) = (r - l, b - t);
    let mut reach = [0_f64; 4];
    let mut second = [INF; 4];
    let mut seen = [false; 4];
    for p in stack {
        let [a, c, d, e] = p.edges();
        let [left, right, top, bottom] = [a - l, r - c, d - t, b - e];
        for (i, gap) in [left, right, top, bottom].into_iter().enumerate() {
            if gap == 0. && !seen[i] {
                seen[i] = true
            } else {
                second[i] = second[i].min(gap)
            }
        }
        for (i, (x, y)) in [(left, top), (right, top), (left, bottom), (right, bottom)]
            .into_iter()
            .enumerate()
        {
            reach[i] = reach[i].max(1. - x / w - y / h);
        }
    }
    let corners = reach
        .iter()
        .map(|r| ((r - 0.845).abs() - 0.065).max(0.))
        .sum::<f64>();
    let peak = second.into_iter().fold(0., f64::max);
    let drift = sx.hypot(sy) / stack.len() as f64;
    0.85 * ((w - h).abs() - 62.).max(0.)
        + 1250. * (0.90 - area / (w * h)).max(0.)
        + 2. * (peak - 76.).max(0.)
        + 0.16 * w.max(h)
        + 210. * corners
        + 1.25 * (drift - 14.).max(0.)
        + exposure
        + 1.4 * (25. - (ir - il).min(ib - it)).max(0.)
}

#[derive(Default)]
pub(super) struct Layouts(VecDeque<(Vec<f64>, Vec<Tile>, f64)>);
impl Layouts {
    fn layout(&mut self, ratios: &[f64], rng: &mut Random) -> Vec<Tile> {
        let size = Tile::dimensions(ratios[0]);
        if ratios.len() == 1 {
            return vec![size];
        }
        if ratios.len() == 5 && ratios.iter().all(|r| *r == ratios[0]) && size.w.min(size.h) >= 260.
        {
            return rng.uniform_stack(size);
        }
        if let Some((_, base, cost)) = self.0.iter().find(|(key, ..)| key == ratios) {
            return rng.variation(base, *cost);
        }
        let sizes: Vec<_> = ratios.iter().copied().map(Tile::dimensions).collect();
        let (mut best, mut cost) = rng.candidate(&sizes, false);
        if cost > 180. {
            let other = rng.candidate(&sizes, false);
            if other.1 < cost {
                (best, cost) = other;
            }
        }
        if best.is_empty() {
            (best, cost) = rng.candidate(&sizes, true)
        } else if cost > 210. {
            cost = rng.refine(&mut best)
        }
        if self.0.len() >= 256 {
            self.0.pop_front();
        }
        self.0.push_back((ratios.to_vec(), best.clone(), cost));
        best
    }
    pub(super) fn rectangles(&mut self, ratios: &[f64], seed: u32) -> Vec<Rect> {
        if ratios.is_empty() {
            return vec![];
        }
        let stack = self.layout(ratios, &mut Random(seed));
        let [l, r, t, b] = bounds(&stack);
        let scale = 1. / 1280_f64.max(r - l).max(b - t);
        stack
            .iter()
            .map(|p| {
                Rect::from_center_size(
                    pos2(
                        0.5 + ((p.x - (l + r) / 2.) * scale) as f32,
                        0.5 + ((p.y - (t + b) / 2.) * scale) as f32,
                    ),
                    vec2((p.w * scale) as f32, (p.h * scale) as f32),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_seeded_demo_centers() {
        for (ratios, centers) in [
            (
                [1.5, 0.6, 1., 2., 1.4],
                [
                    (0., 0.),
                    (-40.209775, 35.755500),
                    (0., 76.203292),
                    (32.954560, 41.670575),
                    (-0.068543, -102.371866),
                ],
            ),
            (
                [1.5; 5],
                [
                    (0., 0.),
                    (-69.092846, -82.007375),
                    (0., -137.805387),
                    (0., 91.825343),
                    (0., 153.923060),
                ],
            ),
        ] {
            let result = Layouts::default().layout(&ratios, &mut Random(19));
            for (p, (x, y)) in result.iter().zip(centers) {
                assert!(
                    (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6,
                    "{} {}",
                    p.x,
                    p.y
                );
            }
        }
    }
    #[test]
    fn partial_and_extreme_stacks_fit_with_equal_diagonals() {
        let mut layouts = Layouts::default();
        for n in 1..=5 {
            for seed in 1..=100 {
                let rects = layouts.rectangles(&[0.01, 70., 1., 0.3, 1.2][..n], seed);
                assert_eq!(rects.len(), n);
                for r in &rects {
                    assert!(
                        Rect::from_min_max(pos2(-0.00001, -0.00001), pos2(1.00001, 1.00001))
                            .contains_rect(*r)
                    );
                    assert!((r.size().length() - rects[0].size().length()).abs() < 1e-5);
                }
            }
        }
    }
}
