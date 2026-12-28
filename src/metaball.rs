//! Metaballs: round fields that run into each other, traced into an outline of cubic curves.
//! The balls stay with their element, so they can be moved and the outline drawn again.

use std::collections::BTreeMap;

use crate::model::{Contour, Element, Node, NodeKind, Pt};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ball {
    pub at: Pt,
    pub radius: f32,
    /// How much it adds: 1 for a ball, below 0 to carve.
    pub weight: f32,
}

/// The most balls one element holds.
pub const MOST: usize = 50;

/// The ink starts where the field reaches 1, which is at the radius of a ball on its own.
/// Each ball is felt up to twice its radius.
fn field(balls: &[Ball], p: P) -> (f32, P) {
    let (mut sum, mut slope) = (-1.0, (0.0, 0.0));
    for b in balls {
        let (dx, dy) = (p.0 - b.at.x, p.1 - b.at.y);
        let support = 4.0 * b.radius * b.radius;
        let q = 1.0 - (dx * dx + dy * dy) / support;
        if q > 0.0 {
            let k = b.weight / (0.75 * 0.75 * 0.75);
            sum += k * q * q * q;
            let by = -6.0 * k * q * q / support;
            slope = (slope.0 + by * dx, slope.1 + by * dy);
        }
    }
    (sum, slope)
}

type P = (f32, f32);

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn along(a: P, d: P, t: f32) -> P {
    (a.0 + d.0 * t, a.1 + d.1 * t)
}
fn dot(a: P, b: P) -> f32 {
    a.0 * b.0 + a.1 * b.1
}
fn len(a: P) -> f32 {
    a.0.hypot(a.1)
}

/// The closed borders of the ink, as points with the direction of the border at each.
fn borders(balls: &[Ball]) -> Vec<Vec<(P, P)>> {
    let pos: Vec<&Ball> = balls.iter().filter(|b| b.weight > 0.0 && b.radius >= 1.0).collect();
    let edge = |f: fn(&Ball) -> f32, pick: fn(f32, f32) -> f32, start: f32| pos.iter().map(|b| f(b)).fold(start, pick);
    if pos.is_empty() {
        return Vec::new();
    }
    let x0 = edge(|b| b.at.x - 2.0 * b.radius, f32::min, f32::MAX) - 4.0;
    let y0 = edge(|b| b.at.y - 2.0 * b.radius, f32::min, f32::MAX) - 4.0;
    let x1 = edge(|b| b.at.x + 2.0 * b.radius, f32::max, f32::MIN) + 4.0;
    let y1 = edge(|b| b.at.y + 2.0 * b.radius, f32::max, f32::MIN) + 4.0;
    let step = ((x1 - x0) * (y1 - y0) / 250_000.0).sqrt().max(3.0);
    let (nx, ny) = (((x1 - x0) / step).ceil() as usize, ((y1 - y0) / step).ceil() as usize);
    let stride = nx + 1;
    let point = |i: usize| (x0 + (i % stride) as f32 * step, y0 + (i / stride) as f32 * step);
    let inside: Vec<bool> = (0..stride * (ny + 1)).map(|i| field(balls, point(i)).0 >= 0.0).collect();
    // Cells are cut in two triangles, which leaves no doubtful case.
    let mut next = BTreeMap::new();
    let mut at = BTreeMap::new();
    for a in (0..ny).flat_map(|y| (0..nx).map(move |x| y * stride + x)) {
        for t in [[a, a + 1, a + stride + 1], [a, a + stride + 1, a + stride]] {
            let (mut enter, mut leave) = (None, None);
            for k in 0..3 {
                let (i, j) = (t[k], t[(k + 1) % 3]);
                if inside[i] == inside[j] {
                    continue;
                }
                let e = (i.min(j), i.max(j));
                at.entry(e).or_insert_with(|| {
                    let (mut lo, mut hi) = (point(e.0), point(e.1));
                    for _ in 0..16 {
                        let mid = along(lo, sub(hi, lo), 0.5);
                        if (field(balls, mid).0 >= 0.0) == inside[e.0] {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    lo
                });
                if inside[i] {
                    leave = Some(e);
                } else {
                    enter = Some(e);
                }
            }
            if let (Some(a), Some(b)) = (leave, enter) {
                next.insert(a, b);
            }
        }
    }
    let mut loops = Vec::new();
    while let Some(start) = next.keys().next().copied() {
        let mut points: Vec<P> = Vec::new();
        let mut here = start;
        while let Some(to) = next.remove(&here) {
            // Points that crowd a grid corner add nothing.
            if points.last().is_none_or(|p| len(sub(*p, at[&here])) > step * 0.2) {
                points.push(at[&here]);
            }
            here = to;
        }
        let n = points.len();
        if n < 8 {
            continue;
        }
        loops.push((0..n).map(|i| {
            let p = points[i];
            let g = field(balls, p).1;
            let way = sub(points[(i + 1) % n], points[(i + n - 1) % n]);
            let mut t = (-g.1, g.0);
            if dot(t, way) < 0.0 {
                t = (g.1, -g.0);
            }
            let l = len(t);
            (p, if l > 0.0 { (t.0 / l, t.1 / l) } else { (way.0 / len(way), way.1 / len(way)) })
        }).collect());
    }
    loops
}

/// One cubic through the ends of `run` along its end directions, and the point it misses most.
fn fit(run: &[(P, P)]) -> ([P; 4], f32, usize) {
    let (p0, t0) = run[0];
    let (p3, t3) = run[run.len() - 1];
    let mut length = vec![0.0f32];
    for w in run.windows(2) {
        length.push(length[length.len() - 1] + len(sub(w[1].0, w[0].0)));
    }
    let total = length[length.len() - 1].max(1e-6);
    let (mut c, mut x) = ([[0.0f32; 2]; 2], [0.0f32; 2]);
    for (i, (p, _)) in run.iter().enumerate() {
        let u = length[i] / total;
        let v = 1.0 - u;
        let a = ((t0.0 * 3.0 * v * v * u, t0.1 * 3.0 * v * v * u), (-t3.0 * 3.0 * v * u * u, -t3.1 * 3.0 * v * u * u));
        let ends = v * v * v + 3.0 * v * v * u;
        let rest = sub(*p, (p0.0 * ends + p3.0 * (1.0 - ends), p0.1 * ends + p3.1 * (1.0 - ends)));
        c[0][0] += dot(a.0, a.0);
        c[0][1] += dot(a.0, a.1);
        c[1][1] += dot(a.1, a.1);
        x[0] += dot(a.0, rest);
        x[1] += dot(a.1, rest);
    }
    let det = c[0][0] * c[1][1] - c[0][1] * c[0][1];
    let chord = len(sub(p3, p0));
    let (mut h0, mut h3) = if det.abs() > 1e-6 { ((x[0] * c[1][1] - x[1] * c[0][1]) / det, (c[0][0] * x[1] - c[0][1] * x[0]) / det) } else { (0.0, 0.0) };
    if !(h0 > 0.0 && h3 > 0.0 && h0 < total && h3 < total) {
        (h0, h3) = (chord / 3.0, chord / 3.0);
    }
    let curve = [p0, along(p0, t0, h0), along(p3, t3, -h3), p3];
    let at = |u: f32| {
        let v = 1.0 - u;
        let w = [v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u];
        (0..4).fold((0.0, 0.0), |s, k| along(s, curve[k], w[k]))
    };
    let samples: Vec<P> = (0..=64).map(|i| at(i as f32 / 64.0)).collect();
    let off = |p: P| samples.windows(2).map(|w| {
        let d = sub(w[1], w[0]);
        let t = (dot(sub(p, w[0]), d) / dot(d, d).max(1e-9)).clamp(0.0, 1.0);
        len(sub(p, along(w[0], d, t)))
    }).fold(f32::MAX, f32::min);
    let (worst, miss) = run.iter().enumerate().map(|(i, (p, _))| (i, off(*p))).fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
    (curve, miss, worst)
}

fn curves(run: &[(P, P)], out: &mut Vec<[P; 4]>) {
    let (curve, miss, worst) = fit(run);
    if miss > 1.5 && run.len() > 8 {
        let cut = worst.clamp(3, run.len() - 4);
        curves(&run[..=cut], out);
        curves(&run[cut..], out);
    } else {
        out.push(curve);
    }
}

/// The outline of the balls: points at the extremes, outer contours clockwise.
pub fn outline(balls: &[Ball]) -> Vec<Contour> {
    let mut contours: Vec<Contour> = borders(balls).into_iter().map(|mut ring| {
        let n = ring.len();
        // Where the border runs level or upright.
        let mut cuts: Vec<usize> = Vec::new();
        for i in 0..n {
            let (a, b) = (ring[i].1, ring[(i + 1) % n].1);
            for axis in [0, 1] {
                let pick = |t: P| if axis == 0 { t.0 } else { t.1 };
                if (pick(a) < 0.0) != (pick(b) < 0.0) {
                    let k = if pick(a).abs() < pick(b).abs() { i } else { (i + 1) % n };
                    if cuts.iter().all(|&c| len(sub(ring[c].0, ring[k].0)) > 8.0) {
                        ring[k].1 = if axis == 0 { (0.0, ring[k].1 .1.signum()) } else { (ring[k].1 .0.signum(), 0.0) };
                        cuts.push(k);
                    }
                }
            }
        }
        cuts.sort_unstable();
        if cuts.len() < 2 {
            cuts = vec![0, n / 2];
        }
        let mut all = Vec::new();
        for (i, &from) in cuts.iter().enumerate() {
            let to = cuts[(i + 1) % cuts.len()];
            let run: Vec<(P, P)> = (0..=(to + n - from) % n).map(|k| ring[(from + k) % n]).collect();
            curves(&run, &mut all);
        }
        let node = |p: P, kind| Node::on(p.0.round(), p.1.round(), kind);
        Contour::new(all.iter().flat_map(|c| [node(c[0], NodeKind::Smooth), node(c[1], NodeKind::OffCurveCubic), node(c[2], NodeKind::OffCurveCubic)]).collect(), true)
    }).collect();
    crate::contour_ops::correct_direction(&mut contours, true);
    contours
}

/// Change the balls of an element and draw its outline again. Refused when the outline
/// is no longer what the balls drew, since drawing it again would lose those edits.
pub fn edit(e: &mut Element, change: impl FnOnce(&mut Vec<Ball>)) -> Result<(), String> {
    if !e.balls.is_empty() && e.contours != outline(&e.balls) {
        return Err("needs the outline as its balls drew it; it was edited since. Freeze the balls and start new ones".into());
    }
    change(&mut e.balls);
    e.balls.truncate(MOST);
    e.contours = outline(&e.balls);
    Ok(())
}

pub fn to_text(balls: &[Ball]) -> String {
    balls.iter().map(|b| format!("{} {} {} {}", b.at.x, b.at.y, b.radius, b.weight)).collect::<Vec<_>>().join(", ")
}

pub fn from_text(text: &str) -> Vec<Ball> {
    text.split(',').filter_map(|b| {
        let v: Vec<f32> = b.split_whitespace().filter_map(|v| v.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
        (v.len() == 4).then(|| Ball { at: Pt::new(v[0], v[1]), radius: v[2], weight: v[3] })
    }).take(MOST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ball(x: f32, y: f32, radius: f32) -> Ball {
        Ball { at: Pt::new(x, y), radius, weight: 1.0 }
    }

    #[test]
    fn balls_draw_a_circle_merge_and_carve() {
        let one = outline(&[ball(0.0, 0.0, 100.0)]);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].nodes.len(), 12, "four curves meeting at the extremes");
        for p in crate::geometry::flatten_contour(&one[0], 16) {
            assert!((p.x.hypot(p.y) - 100.0).abs() < 2.0, "{p:?}");
        }
        assert_eq!(outline(&[ball(0.0, 0.0, 100.0), ball(600.0, 0.0, 100.0)]).len(), 2);
        assert_eq!(outline(&[ball(0.0, 0.0, 100.0), ball(190.0, 0.0, 100.0)]).len(), 1);
        let ring = outline(&[ball(0.0, 0.0, 200.0), Ball { weight: -1.0, ..ball(0.0, 0.0, 100.0) }]);
        assert_eq!(ring.len(), 2, "a hole");

        let mut e = Element::outline("Metaballs", Vec::new());
        edit(&mut e, |b| b.push(ball(0.0, 0.0, 80.0))).unwrap();
        assert_eq!(from_text(&to_text(&e.balls)), e.balls);
        e.contours[0].nodes[0].pt.x += 5.0;
        assert!(edit(&mut e, |b| b.push(ball(1.0, 1.0, 1.0))).is_err());
    }
}
