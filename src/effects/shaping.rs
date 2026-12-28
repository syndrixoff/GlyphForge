//! Three live filters with more geometry than the others: skin (the drawing of another glyph
//! repeated in the shape), glue (parts that meet flow into each other) and mesh (a grid of
//! points that bends the shape).

use super::{frame, kept, moved, polygons, robust, Rings};
use crate::boolean::{boolean_contours, build_contour, contour_segments, union_contours, BoolOp, Seg, P};
use crate::contour_ops::{offset, reverse};
use crate::geometry::signed_area;
use crate::model::{Contour, FontProject, Pt};

/// Most cells of a skin and of a mesh, along each side.
pub(super) const MOST_TILES: f32 = 40.0;
pub(crate) const MOST_MESH: usize = 5;
/// Segments that a skin may cut at the edge of the shape.
const MOST_CUTS: usize = 900;

/// The sign of the largest contour: positive when the filled side is on the left.
fn sign(c: &[Contour]) -> bool {
    c.iter().map(signed_area).fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m }) > 0.0
}

fn turned(mut c: Vec<Contour>, left: bool) -> Vec<Contour> {
    if !c.is_empty() && sign(&c) != left {
        c.iter_mut().for_each(reverse);
    }
    c
}

fn split_open(src: Vec<Contour>) -> (Vec<Contour>, Vec<Contour>) {
    src.into_iter().partition(|c| c.closed && c.nodes.len() >= 2)
}

// ---- Skin --------------------------------------------------------------------------

/// The closed outlines of the glyph that a skin repeats, without its own live filters.
pub(super) fn skin_part(project: &FontProject, part: &str, master: &str) -> Vec<Contour> {
    let Some(l) = project.glyphs.get(part).and_then(|g| g.layers.get(master).or_else(|| g.layers.values().next())) else { return Vec::new() };
    split_open(crate::ttf_compiler::resolved_layer_contours(project, &super::drawn(l), master, 0)).0
}

/// Cells over the box of the shape, each with the matrix that puts the part into it.
struct Grid {
    cells: Vec<(f64, f64)>,
    size: (f64, f64),
    gap: f64,
}

impl Grid {
    fn new(shape: &[Contour], across: f32, up: f32, gap: f32) -> Self {
        let (x0, y0, w, h) = frame(shape);
        let n = |v: f32| v.round().clamp(1.0, MOST_TILES) as usize;
        let size = (w / n(across) as f64, h / n(up) as f64);
        let cells = (0..n(up)).flat_map(|r| (0..n(across)).map(move |c| (x0 + c as f64 * size.0, y0 + r as f64 * size.1))).collect();
        Grid { cells, size, gap: gap.max(0.0) as f64 }
    }

    /// The corners of a cell without the gap, moved a little by `nudge`.
    fn inner(&self, at: (f64, f64), nudge: f64) -> (f64, f64, f64, f64) {
        let (x, y) = (at.0 + self.gap * 0.5 + nudge * 0.2, at.1 + self.gap * 0.5 + nudge * 0.13);
        (x, y, x + self.size.0 - self.gap, y + self.size.1 - self.gap)
    }

    fn empty(&self) -> bool {
        self.size.0 - self.gap < 1.0 || self.size.1 - self.gap < 1.0
    }
}

/// Does the line from a to b touch the box?
fn touches(a: P, b: P, r: (f64, f64, f64, f64)) -> bool {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (from, by, lo, hi) in [(a.0, b.0 - a.0, r.0, r.2), (a.1, b.1 - a.1, r.1, r.3)] {
        if by.abs() < 1e-12 {
            if from < lo || from > hi {
                return false;
            }
            continue;
        }
        let (s, e) = ((lo - from) / by, (hi - from) / by);
        (t0, t1) = (t0.max(s.min(e)), t1.min(s.max(e)));
    }
    t0 <= t1
}

fn crosses(edges: &[Vec<P>], r: (f64, f64, f64, f64)) -> bool {
    edges.iter().any(|ring| (0..ring.len()).any(|i| touches(ring[i], ring[(i + 1) % ring.len()], r)))
}

/// Points a skin would make; `usize::MAX` when it is more than can be cut.
pub(super) fn skin_size(src: &[Contour], part: &[Contour], across: f32, up: f32, gap: f32) -> usize {
    let nodes = |c: &[Contour]| c.iter().map(|c| c.nodes.len()).sum::<usize>();
    let segments = |c: &[Contour]| c.iter().map(|c| contour_segments(c).len()).sum::<usize>();
    let grid = Grid::new(src, across, up, gap);
    let edges = polygons(src);
    let cut = grid.cells.iter().filter(|c| crosses(&edges, grid.inner(**c, 0.0))).count();
    if cut * segments(part) + segments(src) > MOST_CUTS { usize::MAX } else { nodes(src) + grid.cells.len() * nodes(part) }
}

/// Fill the shape with copies of the part, or cut them out of it.
pub(super) fn skin(src: Vec<Contour>, part: Vec<Contour>, across: f32, up: f32, gap: f32, cut: bool) -> Vec<Contour> {
    let (closed, open) = split_open(src);
    if closed.is_empty() || part.is_empty() {
        return closed.into_iter().chain(open).collect();
    }
    let key: Vec<Contour> = closed.iter().chain(&part).cloned().collect();
    let mut out = kept(2, &key, &[closed.len() as f32, across, up, gap, cut as u8 as f32], || skin_of(&closed, &part, across, up, gap, cut));
    out.extend(open);
    out
}

fn skin_of(closed: &[Contour], part: &[Contour], across: f32, up: f32, gap: f32, cut: bool) -> Vec<Contour> {
    // Overlaps would leave holes in the wrong places.
    let shape = union_contours(closed).unwrap_or_else(|| closed.to_vec());
    let left = sign(&shape);
    let part = turned(union_contours(part).unwrap_or_else(|| part.to_vec()), left != cut);
    let grid = Grid::new(&shape, across, up, gap);
    if grid.empty() {
        return shape;
    }
    let (px, py, pw, ph) = frame(&part);
    let edges = polygons(&shape);
    let inside = Rings::new(&edges);
    robust(|nudge| {
        let (mut whole, mut partly) = (Vec::new(), Vec::new());
        for &cell in &grid.cells {
            let r = grid.inner(cell, nudge as f64);
            let (sx, sy) = ((r.2 - r.0) / pw, (r.3 - r.1) / ph);
            let tile = || part.iter().map(|c| moved(c, [sx as f32, 0.0, 0.0, sy as f32, (r.0 - px * sx) as f32, (r.1 - py * sy) as f32])).collect::<Vec<_>>();
            if crosses(&edges, r) {
                partly.push(tile());
            } else if inside.has(((r.0 + r.2) * 0.5, (r.1 + r.3) * 0.5)) {
                whole.extend(tile());
            }
        }
        let tiles: Vec<Contour> = partly.iter().flatten().chain(&whole).cloned().collect();
        let mut out = match cut {
            true if partly.is_empty() => shape.clone(),
            true => turned(boolean_contours(&shape, &partly.concat(), BoolOp::Subtract), left),
            false => partly.iter().flat_map(|t| turned(boolean_contours(&shape, t, BoolOp::Intersect), left)).collect(),
        };
        out.extend(whole);
        let (inside, tiles) = (inside.clone(), Rings::new(&polygons(&tiles)));
        (out, move |p: P| inside.has(p) && tiles.has(p) != cut)
    })
    .0
}

// ---- Glue --------------------------------------------------------------------------

/// Join parts that overlap or lie closer than `gap`, and round the inner corners where they
/// meet, or every inner corner.
pub(super) fn glue(src: Vec<Contour>, radius: f32, gap: f32, all: bool) -> Vec<Contour> {
    let (closed, open) = split_open(src);
    if closed.is_empty() {
        return open;
    }
    let mut out = kept(3, &closed, &[radius, gap, all as u8 as f32], || glue_of(&closed, radius, gap, all));
    out.extend(open);
    out
}

fn glue_of(closed: &[Contour], radius: f32, gap: f32, all: bool) -> Vec<Contour> {
    let grown = |nudge: f32| {
        // A hair more than half the gap, so that parts just that far apart overlap.
        let by = if gap > 0.0 { gap * 0.5 + 0.5 } else { 0.0 } + nudge.abs() * 0.2;
        let refs: Vec<&Contour> = closed.iter().collect();
        (by, if by > 0.0 { closed.iter().map(|c| offset(c, &refs, by, by)).collect() } else { closed.to_vec() })
    };
    let (mut joined, nudge) = robust(|nudge| {
        let big = grown(nudge).1;
        let rings = Rings::new(&polygons(&big));
        (union_contours(&big).unwrap_or(big), move |p: P| rings.has(p))
    });
    let (by, big) = grown(nudge);
    let met = union_contours(&big).is_some();
    if !met && !all {
        return closed.to_vec();
    }
    if !met {
        joined = closed.to_vec();
    }
    let old: Vec<Pt> = big.iter().flat_map(|c| &c.nodes).filter(|n| n.is_on_curve()).map(|n| n.pt).collect();
    let refs: Vec<&Contour> = joined.iter().collect();
    let back: Vec<Contour> = if by > 0.0 && met { joined.iter().map(|c| offset(c, &refs, -by, -by)).collect() } else { joined.clone() };
    // The points that were in no part: there the parts meet.
    let new = joined.iter().zip(&back).flat_map(|(j, b)| j.nodes.iter().zip(&b.nodes)).filter(|(j, _)| met && j.is_on_curve() && old.iter().all(|o| o.dist(j.pt) > 0.6));
    let joints: Vec<Pt> = new.map(|(_, b)| b.pt).collect();
    let left = sign(&back);
    back.iter().map(|c| fillet(c, left, radius, |p| all || joints.iter().any(|j| j.dist(p) < 0.1))).collect()
}

/// The parameter at a length along a segment, from its start.
fn along(s: &Seg, want: f64) -> f64 {
    let (mut done, mut last) = (0.0, s.eval(0.0));
    for k in 1..=64 {
        let p = s.eval(k as f64 / 64.0);
        let step = ((p.0 - last.0).powi(2) + (p.1 - last.1).powi(2)).sqrt();
        if done + step >= want && step > 0.0 {
            return (k as f64 - 1.0 + (want - done) / step) / 64.0;
        }
        (done, last) = (done + step, p);
    }
    1.0
}

/// Round the inner corners that `wanted` names.
fn fillet(c: &Contour, left: bool, radius: f32, wanted: impl Fn(Pt) -> bool) -> Contour {
    let segs = contour_segments(c);
    let n = segs.len();
    if n < 2 || radius <= 0.0 {
        return c.clone();
    }
    let quad = segs.iter().any(|s| matches!(s, Seg::Quad(..)));
    let lengths: Vec<f64> = segs.iter().map(super::length).collect();
    // How far each corner is cut back, where it is one.
    let cut: Vec<Option<f64>> = (0..n)
        .map(|k| {
            let before = (k + n - 1) % n;
            let (a, b, at) = (segs[before].tangent(1.0), segs[k].tangent(0.0), segs[k].start());
            let cross = a.0 * b.1 - a.1 * b.0;
            let turn = cross.abs().atan2(a.0 * b.0 + a.1 * b.1);
            if (cross > 0.0) == left || turn < 0.15 || !wanted(Pt::new(at.0 as f32, at.1 as f32)) {
                return None;
            }
            Some((radius as f64 * (turn * 0.5).tan()).min(lengths[before] * 0.45).min(lengths[k] * 0.45))
        })
        .collect();
    if cut.iter().all(Option::is_none) {
        return c.clone();
    }
    let ends: Vec<(f64, f64)> = (0..n).map(|k| (cut[k].map_or(0.0, |d| along(&segs[k], d)), cut[(k + 1) % n].map_or(1.0, |d| 1.0 - along(&segs[k].reversed(), d)))).collect();
    let mut out = Vec::new();
    for k in 0..n {
        out.push(segs[k].range(ends[k].0, ends[k].1));
        let next = (k + 1) % n;
        if cut[next].is_none() {
            continue;
        }
        let (p, r) = (segs[k].eval(ends[k].1), segs[next].eval(ends[next].0));
        let (a, b) = (segs[k].tangent(ends[k].1), segs[next].tangent(ends[next].0));
        // Where the two directions cross; the old corner when they do not.
        let den = a.0 * b.1 - a.1 * b.0;
        let s = ((r.0 - p.0) * b.1 - (r.1 - p.1) * b.0) / den;
        let q = if den.abs() > 1e-9 && s > 0.0 && s.is_finite() { (p.0 + a.0 * s, p.1 + a.1 * s) } else { segs[next].start() };
        let near = |e: P| (e.0 + (q.0 - e.0) * 0.58, e.1 + (q.1 - e.1) * 0.58);
        out.push(if quad { Seg::Quad(p, q, r) } else { Seg::Cubic(p, near(p), near(r), r) });
    }
    build_contour(&out)
}

// ---- Mesh --------------------------------------------------------------------------

/// A smooth line through evenly spaced values, at `t` from 0 to 1.
fn through(v: &[P], t: f64) -> P {
    let n = v.len() - 1;
    let s = t.clamp(0.0, 1.0) * n as f64;
    let i = (s as usize).min(n - 1);
    let f = s - i as f64;
    let ext = |a: P, b: P| (2.0 * a.0 - b.0, 2.0 * a.1 - b.1);
    let before = if i == 0 { ext(v[0], v[1]) } else { v[i - 1] };
    let after = if i + 1 == n { ext(v[n], v[n - 1]) } else { v[i + 2] };
    let one = |a: f64, b: f64, c: f64, d: f64| b + 0.5 * f * (c - a + f * (2.0 * a - 5.0 * b + 4.0 * c - d + f * (3.0 * (b - c) + d - a)));
    (one(before.0, v[i].0, v[i + 1].0, after.0), one(before.1, v[i].1, v[i + 1].1, after.1))
}

pub(super) fn mesh_pieces(cols: usize, rows: usize) -> usize {
    // Ends of pieces lie on the lines of the grid.
    cols.max(rows) * 2
}

/// Bend the shape by the moves of the points of a grid over its box, row by row from the
/// bottom left. The shape passes through every point of the grid.
pub(super) fn mesh(contours: Vec<Contour>, cols: usize, rows: usize, by: &[Pt]) -> Vec<Contour> {
    if by.len() != (cols + 1) * (rows + 1) || cols == 0 || rows == 0 {
        return contours;
    }
    let grid: Vec<Vec<P>> = by.chunks(cols + 1).map(|r| r.iter().map(|p| (p.x as f64, p.y as f64)).collect()).collect();
    let (x0, y0, w, h) = frame(&contours);
    let at = |p: P| -> P {
        let line: Vec<P> = grid.iter().map(|r| through(r, (p.0 - x0) / w)).collect();
        let d = through(&line, (p.1 - y0) / h);
        (p.0 + d.0, p.1 + d.1)
    };
    // A handle leaves its point the way the grid runs there, so the outline goes through what
    // the grid says and stays smooth.
    let handle = |end: P, h: P| -> P {
        const E: f64 = 0.02;
        let (a, b) = (at(end), at((end.0 + (h.0 - end.0) * E, end.1 + (h.1 - end.1) * E)));
        (a.0 + (b.0 - a.0) / E, a.1 + (b.1 - a.1) / E)
    };
    let n = mesh_pieces(cols, rows);
    super::closed_only(contours, |c| {
        let segs = contour_segments(c);
        let parts: Vec<Seg> = segs.iter().flat_map(|s| {
            let [a, b, c, d] = super::cubic(s);
            let whole = Seg::Cubic(a, b, c, d);
            (0..n).map(move |k| whole.range(k as f64 / n as f64, (k + 1) as f64 / n as f64))
        }).map(|s| {
            let [a, b, c, d] = super::cubic(&s);
            Seg::Cubic(at(a), handle(a, b), handle(d, c), at(d))
        }).collect();
        if parts.is_empty() { c.clone() } else { build_contour(&parts) }
    })
}

/// A blurred picture of the closed contours, traced where `threshold` of the ink is left: corners
/// and small notches get round. `radius` is the deviation of the Gaussian in font units.
/// Open contours stay as they are.
pub(super) fn blur(contours: Vec<Contour>, radius: f32, threshold: f32) -> Vec<Contour> {
    let radius = radius.clamp(0.0, 200.0);
    let (closed, open): (Vec<Contour>, Vec<Contour>) = contours.iter().cloned().partition(|c| c.closed && c.nodes.len() >= 2);
    let polys: Vec<Vec<(f32, f32)>> = closed.iter().map(|c| crate::geometry::flatten_contour(c, 16).iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()).filter(|p| p.len() > 2).collect();
    let Some(first) = polys.first().map(|p| p[0]).filter(|_| radius >= 0.5) else { return contours };
    let (x0, y0, x1, y1) = polys.iter().flatten().fold((first.0, first.1, first.0, first.1), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)));
    let pad = radius * 3.0 + 2.0;
    let (left, top) = (x0 - pad, y1 + pad);
    let (w, h) = (x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad);
    // The blur is some cells wide, as long as the picture stays small.
    let cell = (radius / 6.0).max(w.max(h) / 480.0);
    let (cols, rows) = ((w / cell).ceil() as usize + 1, (h / cell).ceil() as usize + 1);

    // How much of each cell is ink: exact across, four lines down.
    const LINES: usize = 4;
    let mut ink = vec![0.0f32; cols * rows];
    let mut cuts: Vec<(f32, i32)> = Vec::new();
    for line in 0..rows * LINES {
        let y = top - (line as f32 + 0.5) / LINES as f32 * cell;
        cuts.clear();
        for p in &polys {
            for (i, a) in p.iter().enumerate() {
                let b = p[(i + 1) % p.len()];
                if (a.1 <= y) != (b.1 <= y) {
                    cuts.push(((a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1) - left) / cell, if b.1 > a.1 { 1 } else { -1 }));
                }
            }
        }
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let row = &mut ink[line / LINES * cols..][..cols];
        let mut wind = 0;
        for k in 0..cuts.len().saturating_sub(1) {
            wind += cuts[k].1;
            let (from, to) = (cuts[k].0, cuts[k + 1].0);
            if wind != 0 && to > from {
                for (c, v) in row.iter_mut().enumerate().take((to.ceil() as usize).min(cols)).skip(from as usize) {
                    *v += (to.min(c as f32 + 1.0) - from.max(c as f32)).max(0.0) / LINES as f32;
                }
            }
        }
    }

    // The Gaussian, across and then down.
    let sigma = radius / cell;
    let reach = (sigma * 3.0).ceil() as usize;
    let mut kernel: Vec<f32> = (0..=2 * reach).map(|i| (-(i as f32 - reach as f32).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    // Outside the picture there is no ink.
    let pass = |from: &[f32], step: usize, count: usize, at: &dyn Fn(usize) -> usize| {
        let mut to = vec![0.0f32; from.len()];
        for (i, v) in from.iter().enumerate().filter(|v| *v.1 > 0.0) {
            let k = at(i);
            for (n, weight) in kernel.iter().enumerate() {
                if let Some(t) = (k + n).checked_sub(reach).filter(|t| *t < count) {
                    to[i - k * step + t * step] += v * weight;
                }
            }
        }
        to
    };
    let ink = pass(&pass(&ink, 1, cols, &|i| i % cols), cols, rows, &|i| i / cols);

    let picture = crate::trace::Bitmap { width: cols, height: rows, ink: ink.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8).collect() };
    let mut out = crate::trace::smooth_outlines(&picture, threshold.clamp(0.05, 0.95) * 255.0, 0.15);
    for n in out.iter_mut().flat_map(|c| c.nodes.iter_mut()) {
        n.pt = Pt::new(left + n.pt.x * cell, top - n.pt.y * cell);
    }
    // The outer contours run the way they did.
    let largest = closed.iter().map(crate::geometry::signed_area).fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m });
    crate::contour_ops::correct_direction(&mut out, false);
    let now = out.iter().map(crate::geometry::signed_area).fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m });
    if now * largest < 0.0 {
        crate::contour_ops::correct_direction(&mut out, true);
    }
    out.extend(open);
    out
}
