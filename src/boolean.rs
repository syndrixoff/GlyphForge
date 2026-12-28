//! Overlap removal (boolean union) that keeps the original curves.
//!
//! Every closed contour is cut where it crosses another contour or itself. A piece survives
//! when it has filled area on exactly one side (non-zero winding), and the survivors are joined
//! back into contours. Curves are never flattened or converted: a surviving piece is a
//! sub-range of the original line, quadratic or cubic segment, of the same kind. A layer without overlaps is left untouched.

use crate::model::{Contour, GlyphLayer, Node, NodeKind, Pt};

pub(crate) type P = (f64, f64);

#[derive(Debug, Clone, Copy)]
pub(crate) enum Seg {
    Line(P, P),
    Quad(P, P, P),
    Cubic(P, P, P, P),
}

fn lerp(a: P, b: P, t: f64) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn dist(a: P, b: P) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

impl Seg {
    pub(crate) fn start(&self) -> P {
        match *self {
            Seg::Line(a, _) | Seg::Quad(a, _, _) | Seg::Cubic(a, _, _, _) => a,
        }
    }

    pub(crate) fn end(&self) -> P {
        match *self {
            Seg::Line(_, b) | Seg::Quad(_, _, b) | Seg::Cubic(_, _, _, b) => b,
        }
    }

    pub(crate) fn eval(&self, t: f64) -> P {
        match *self {
            Seg::Line(a, b) => lerp(a, b, t),
            Seg::Quad(a, q, b) => lerp(lerp(a, q, t), lerp(q, b, t), t),
            Seg::Cubic(a, b, c, d) => {
                let (ab, bc, cd) = (lerp(a, b, t), lerp(b, c, t), lerp(c, d, t));
                lerp(lerp(ab, bc, t), lerp(bc, cd, t), t)
            }
        }
    }

    pub(crate) fn tangent(&self, t: f64) -> P {
        let d = match *self {
            Seg::Line(a, b) => (b.0 - a.0, b.1 - a.1),
            Seg::Quad(a, q, b) => {
                let (p, r) = (lerp(a, q, t), lerp(q, b, t));
                (r.0 - p.0, r.1 - p.1)
            }
            Seg::Cubic(a, b, c, d) => {
                let (ab, bc, cd) = (lerp(a, b, t), lerp(b, c, t), lerp(c, d, t));
                let (p, q) = (lerp(ab, bc, t), lerp(bc, cd, t));
                (q.0 - p.0, q.1 - p.1)
            }
        };
        if d.0.abs() + d.1.abs() < 1e-9 {
            let (a, b) = (self.eval((t - 0.05).max(0.0)), self.eval((t + 0.05).min(1.0)));
            (b.0 - a.0, b.1 - a.1)
        } else {
            d
        }
    }

    /// The part of the segment between parameters `t0 < t1`.
    pub(crate) fn range(&self, t0: f64, t1: f64) -> Seg {
        match *self {
            Seg::Line(..) => Seg::Line(self.eval(t0), self.eval(t1)),
            Seg::Quad(..) => {
                // The control point is where the end tangents meet.
                let (p0, d) = (self.eval(t0), self.tangent(t0));
                Seg::Quad(p0, (p0.0 + d.0 * (t1 - t0), p0.1 + d.1 * (t1 - t0)), self.eval(t1))
            }
            Seg::Cubic(..) => {
                // Hermite form of the sub-curve: end points plus scaled derivatives.
                let (p0, p3) = (self.eval(t0), self.eval(t1));
                let k = (t1 - t0) / 3.0;
                let d = |t: f64| -> P {
                    let Seg::Cubic(a, b, c, e) = *self else { unreachable!() };
                    let (ab, bc, cd) = (lerp(a, b, t), lerp(b, c, t), lerp(c, e, t));
                    let (p, q) = (lerp(ab, bc, t), lerp(bc, cd, t));
                    (3.0 * (q.0 - p.0), 3.0 * (q.1 - p.1))
                };
                let (d0, d1) = (d(t0), d(t1));
                Seg::Cubic(p0, (p0.0 + d0.0 * k, p0.1 + d0.1 * k), (p3.0 - d1.0 * k, p3.1 - d1.1 * k), p3)
            }
        }
    }

    pub(crate) fn reversed(&self) -> Seg {
        match *self {
            Seg::Line(a, b) => Seg::Line(b, a),
            Seg::Quad(a, q, b) => Seg::Quad(b, q, a),
            Seg::Cubic(a, b, c, d) => Seg::Cubic(d, c, b, a),
        }
    }

    fn steps(&self) -> usize {
        match self {
            Seg::Line(..) => 1,
            Seg::Quad(..) => 16,
            Seg::Cubic(..) => 24,
        }
    }

    fn bbox(&self) -> (f64, f64, f64, f64) {
        let pts: [P; 4] = match *self {
            Seg::Line(a, b) => [a, b, a, b],
            Seg::Quad(a, q, b) => [a, q, b, b],
            Seg::Cubic(a, b, c, d) => [a, b, c, d],
        };
        let mut r = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in pts {
            r = (r.0.min(p.0), r.1.min(p.1), r.2.max(p.0), r.3.max(p.1));
        }
        r
    }
}

fn pt(p: Pt) -> P {
    (p.x as f64, p.y as f64)
}

/// The segments of a closed contour.
pub(crate) fn contour_segments(c: &Contour) -> Vec<Seg> {
    let n = c.nodes.len();
    let mut out = Vec::new();
    if n < 2 {
        return out;
    }
    let quad = |a: P, q: P, b: P| Seg::Quad(a, q, b);
    let (start_idx, start_pt) = match c.nodes.iter().position(|nd| nd.is_on_curve()) {
        Some(i) => (i, pt(c.nodes[i].pt)),
        // A TrueType contour made only of off-curve points starts at an implied midpoint.
        None => (0, lerp(pt(c.nodes[n - 1].pt), pt(c.nodes[0].pt), 0.5)),
    };
    let all_off = c.nodes.iter().all(|nd| !nd.is_on_curve());
    let order: Vec<usize> = if all_off { (0..n).collect() } else { (1..=n).map(|k| (start_idx + k) % n).collect() };
    let mut cur = start_pt;
    let mut i = 0;
    while i < order.len() {
        let nd = &c.nodes[order[i]];
        if nd.is_on_curve() {
            let p = pt(nd.pt);
            if dist(cur, p) > 1e-9 {
                out.push(Seg::Line(cur, p));
            }
            cur = p;
            i += 1;
        } else if nd.kind == NodeKind::OffCurveCubic && i + 2 < order.len() + usize::from(all_off) {
            let (h1, h2) = (pt(nd.pt), pt(c.nodes[order[(i + 1) % order.len()]].pt));
            let end = pt(c.nodes[order[(i + 2) % order.len()]].pt);
            out.push(Seg::Cubic(cur, h1, h2, end));
            cur = end;
            i += 3;
        } else {
            let q = pt(nd.pt);
            let next = if i + 1 < order.len() { Some(&c.nodes[order[i + 1]]) } else { None };
            match next {
                Some(nx) if nx.is_on_curve() => {
                    let e = pt(nx.pt);
                    out.push(quad(cur, q, e));
                    cur = e;
                    i += 2;
                }
                Some(nx) => {
                    let e = lerp(q, pt(nx.pt), 0.5);
                    out.push(quad(cur, q, e));
                    cur = e;
                    i += 1;
                }
                None => {
                    out.push(quad(cur, q, start_pt));
                    cur = start_pt;
                    i += 1;
                }
            }
        }
    }
    if dist(cur, start_pt) > 1e-9 {
        out.push(Seg::Line(cur, start_pt));
    }
    out
}

fn poly(seg: &Seg) -> Vec<P> {
    let n = seg.steps();
    (0..=n).map(|k| seg.eval(k as f64 / n as f64)).collect()
}

pub(crate) fn line_hit(a: P, b: P, c: P, d: P) -> Option<(f64, f64)> {
    let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
    let den = r.0 * s.1 - r.1 * s.0;
    if den.abs() < 1e-12 {
        return None;
    }
    let q = (c.0 - a.0, c.1 - a.1);
    let (t, u) = ((q.0 * s.1 - q.1 * s.0) / den, (q.0 * r.1 - q.1 * r.0) / den);
    if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
        Some((t.clamp(0.0, 1.0), u.clamp(0.0, 1.0)))
    } else {
        None
    }
}

/// Polish an approximate crossing of two segments with a few Newton steps.
fn refine(a: &Seg, b: &Seg, mut t: f64, mut u: f64) -> (f64, f64) {
    for _ in 0..8 {
        let (pa, pb) = (a.eval(t), b.eval(u));
        let f = (pa.0 - pb.0, pa.1 - pb.1);
        if f.0.abs() + f.1.abs() < 1e-10 {
            break;
        }
        let (da, db) = (a.tangent(t), b.tangent(u));
        let k = |s: &Seg| match s {
            Seg::Line(..) => 1.0,
            Seg::Quad(..) => 2.0,
            Seg::Cubic(..) => 3.0,
        };
        let (da, db) = ((da.0 * k(a), da.1 * k(a)), (db.0 * k(b), db.1 * k(b)));
        let den = da.0 * (-db.1) - da.1 * (-db.0);
        if den.abs() < 1e-12 {
            break;
        }
        let dt = (-f.0 * (-db.1) + f.1 * (-db.0)) / den;
        let du = (da.0 * (-f.1) - da.1 * (-f.0)) / den;
        t = (t + dt).clamp(0.0, 1.0);
        u = (u + du).clamp(0.0, 1.0);
    }
    (t, u)
}

/// Non-zero winding number of `p` against flattened closed polygons.
pub(crate) fn winding(p: P, polys: &[Vec<P>]) -> i32 {
    let mut w = 0;
    for poly in polys {
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            if a.1 <= p.1 {
                if b.1 > p.1 && (b.0 - a.0) * (p.1 - a.1) - (p.0 - a.0) * (b.1 - a.1) > 0.0 {
                    w += 1;
                }
            } else if b.1 <= p.1 && (b.0 - a.0) * (p.1 - a.1) - (p.0 - a.0) * (b.1 - a.1) < 0.0 {
                w -= 1;
            }
        }
    }
    w
}

fn poly_area(poly: &[P]) -> f64 {
    let mut a = 0.0;
    for k in 0..poly.len() {
        let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
        a += p.0 * q.1 - q.0 * p.1;
    }
    a * 0.5
}

struct Piece {
    seg: Seg,
    origin: usize,
    t0: f64,
    t1: f64,
    rev: bool,
}

fn key(p: P) -> (i64, i64) {
    ((p.0 * 8.0).round() as i64, (p.1 * 8.0).round() as i64)
}

pub(crate) fn build_contour(pieces: &[Seg]) -> Contour {
    let n = pieces.len();
    let mut nodes = Vec::new();
    let kind_at = |before: &Seg, after: &Seg| -> NodeKind {
        let (a, b) = (before.tangent(1.0), after.tangent(0.0));
        let (la, lb) = ((a.0 * a.0 + a.1 * a.1).sqrt(), (b.0 * b.0 + b.1 * b.1).sqrt());
        let curved = !matches!(before, Seg::Line(..)) || !matches!(after, Seg::Line(..));
        if curved && la > 1e-9 && lb > 1e-9 && (a.0 * b.0 + a.1 * b.1) / (la * lb) > 0.9986 {
            NodeKind::Smooth
        } else {
            NodeKind::Corner
        }
    };
    let r = |v: f64| ((v * 100.0).round() / 100.0) as f32;
    let first = pieces[n - 1].end();
    nodes.push(Node::on(r(first.0), r(first.1), kind_at(&pieces[n - 1], &pieces[0])));
    for (i, s) in pieces.iter().enumerate() {
        match *s {
            Seg::Cubic(_, b, c, _) => {
                nodes.push(Node::off_cubic(r(b.0), r(b.1)));
                nodes.push(Node::off_cubic(r(c.0), r(c.1)));
            }
            Seg::Quad(_, q, _) => nodes.push(Node::off_quad(r(q.0), r(q.1))),
            Seg::Line(..) => {}
        }
        if i + 1 < n {
            let e = s.end();
            nodes.push(Node::on(r(e.0), r(e.1), kind_at(s, &pieces[i + 1])));
        }
    }
    Contour::new(nodes, true)
}

/// Boolean operation between two shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOp {
    Union,
    Subtract,
    Intersect,
    Exclude,
    /// Filled where an odd number of contours lie around, whichever shape they belong to.
    EvenOdd,
}

/// Union the closed contours. Returns `None` when nothing overlaps (the input is already clean).
pub fn union_contours(contours: &[Contour]) -> Option<Vec<Contour>> {
    combine(contours, contours.len(), BoolOp::Union)
}

/// Combine shape `a` with shape `b`; each side is filled under the non-zero rule.
pub fn boolean_contours(a: &[Contour], b: &[Contour], op: BoolOp) -> Vec<Contour> {
    let all: Vec<Contour> = a.iter().chain(b).cloned().collect();
    combine(&all, a.len(), op).unwrap_or(all)
}

/// `contours[..split]` is the first shape, the rest the second one.
fn combine(contours: &[Contour], split: usize, op: BoolOp) -> Option<Vec<Contour>> {
    let usable = |c: &&Contour| c.closed && c.nodes.len() >= 2;
    let closed: Vec<&Contour> = contours.iter().filter(usable).collect();
    let first = contours[..split].iter().filter(usable).count();
    let mut segs: Vec<Seg> = Vec::new();
    let mut owner: Vec<usize> = Vec::new();
    let mut polys: Vec<Vec<P>> = Vec::new();
    let mut flat: Vec<Vec<P>> = Vec::new();
    for (ci, c) in closed.iter().enumerate() {
        let cs = contour_segments(c);
        let mut ring = Vec::new();
        for s in &cs {
            let p = poly(s);
            ring.extend_from_slice(&p[..p.len() - 1]);
            flat.push(p);
        }
        polys.push(ring);
        owner.extend(std::iter::repeat(ci).take(cs.len()));
        segs.extend(cs);
    }
    if segs.is_empty() {
        return None;
    }

    // 1. Crossings, as cut parameters per segment with one shared point for both sides.
    let boxes: Vec<(f64, f64, f64, f64)> = segs.iter().map(Seg::bbox).collect();
    let mut cuts: Vec<Vec<(f64, P)>> = vec![Vec::new(); segs.len()];
    let mut crossings = 0usize;
    let mut touching = false;
    for i in 0..segs.len() {
        for j in i + 1..segs.len() {
            let (a, b) = (boxes[i], boxes[j]);
            if a.2 < b.0 - 0.01 || b.2 < a.0 - 0.01 || a.3 < b.1 - 0.01 || b.3 < a.1 - 0.01 {
                continue;
            }
            let (ni, nj) = (flat[i].len() - 1, flat[j].len() - 1);
            for x in 0..ni {
                let (p0, p1) = (flat[i][x], flat[i][x + 1]);
                let (ax0, ax1) = if p0.0 < p1.0 { (p0.0, p1.0) } else { (p1.0, p0.0) };
                let (ay0, ay1) = if p0.1 < p1.1 { (p0.1, p1.1) } else { (p1.1, p0.1) };
                if ax1 < b.0 - 0.01 || ax0 > b.2 + 0.01 || ay1 < b.1 - 0.01 || ay0 > b.3 + 0.01 {
                    continue;
                }
                for y in 0..nj {
                    let (q0, q1) = (flat[j][y], flat[j][y + 1]);
                    if ax1 < q0.0.min(q1.0) - 1e-6
                        || ax0 > q0.0.max(q1.0) + 1e-6
                        || ay1 < q0.1.min(q1.1) - 1e-6
                        || ay0 > q0.1.max(q1.1) + 1e-6
                    {
                        continue;
                    }
                    let Some((t, u)) = line_hit(p0, p1, q0, q1) else { continue };
                    let (ti, tj) = refine(&segs[i], &segs[j], (x as f64 + t) / ni as f64, (y as f64 + u) / nj as f64);
                    let (pi, pj) = (segs[i].eval(ti), segs[j].eval(tj));
                    if dist(pi, pj) > 0.05 {
                        continue;
                    }
                    let near_end = |s: &Seg, t: f64, p: P| t < 1e-6 || t > 1.0 - 1e-6 || dist(p, s.start()) < 0.02 || dist(p, s.end()) < 0.02;
                    let (ei, ej) = (near_end(&segs[i], ti, pi), near_end(&segs[j], tj, pj));
                    if ei && ej {
                        // Ends that meet where no path goes on: contours that touch or cover each other.
                        let first = i == 0 || owner[i - 1] != owner[i];
                        let last = j + 1 == segs.len() || owner[j + 1] != owner[j];
                        touching |= owner[i] != owner[j] || !(j == i + 1 || first && last);
                        continue; // two segments meeting at their ends: a joint, not a crossing
                    }
                    let shared = if ei {
                        if dist(pi, segs[i].start()) < dist(pi, segs[i].end()) { segs[i].start() } else { segs[i].end() }
                    } else if ej {
                        if dist(pj, segs[j].start()) < dist(pj, segs[j].end()) { segs[j].start() } else { segs[j].end() }
                    } else {
                        pi
                    };
                    crossings += 1;
                    if !ei {
                        cuts[i].push((ti, shared));
                    }
                    if !ej {
                        cuts[j].push((tj, shared));
                    }
                }
            }
        }
    }

    // Fast path for non-crossing union: disjoint contours cannot drop each other.
    if op == BoolOp::Union && crossings == 0 && !touching {
        if closed.len() <= 1 {
            return None;
        }
        let mut cboxes = vec![(f64::MAX, f64::MAX, f64::MIN, f64::MIN); closed.len()];
        for (i, &b) in boxes.iter().enumerate() {
            let cb = &mut cboxes[owner[i]];
            cb.0 = cb.0.min(b.0);
            cb.1 = cb.1.min(b.1);
            cb.2 = cb.2.max(b.2);
            cb.3 = cb.3.max(b.3);
        }
        let mut overlaps = vec![false; closed.len()];
        let mut any_overlap = false;
        for i in 0..closed.len() {
            for j in i + 1..closed.len() {
                let (a, b) = (cboxes[i], cboxes[j]);
                if a.2 >= b.0 - 0.01 && b.2 >= a.0 - 0.01 && a.3 >= b.1 - 0.01 && b.3 >= a.1 - 0.01 {
                    overlaps[i] = true;
                    overlaps[j] = true;
                    any_overlap = true;
                }
            }
        }
        if !any_overlap {
            return None;
        }
        // Without crossings, every non-degenerate segment of a contour has the same inside/outside status.
        let mut rings: Vec<Vec<P>> = vec![Vec::new(); closed.len()];
        for (i, s) in segs.iter().enumerate() {
            let n = if matches!(s, Seg::Line(..)) { 2 } else { 16 };
            rings[owner[i]].extend((0..n).map(|k| s.eval(k as f64 / n as f64)));
        }
        let mut alive = vec![true; closed.len()];
        let mut any_dropped = false;
        for ci in 0..closed.len() {
            if !overlaps[ci] {
                continue;
            }
            let mut contour_alive = false;
            for (i, s) in segs.iter().enumerate() {
                if owner[i] != ci {
                    continue;
                }
                let tan = s.tangent(0.5);
                let len = (tan.0 * tan.0 + tan.1 * tan.1).sqrt();
                if len < 1e-9 {
                    continue;
                }
                let mid = s.eval(0.5);
                let nrm = (-tan.1 / len * 0.04, tan.0 / len * 0.04);
                let left = winding((mid.0 + nrm.0, mid.1 + nrm.1), &rings) != 0;
                let right = winding((mid.0 - nrm.0, mid.1 - nrm.1), &rings) != 0;
                contour_alive = left != right;
                break;
            }
            if !contour_alive {
                alive[ci] = false;
                any_dropped = true;
            }
        }
        if !any_dropped {
            return None;
        }
        let mut out: Vec<Contour> = contours.iter().filter(|c| !(c.closed && c.nodes.len() >= 2)).cloned().collect();
        out.extend(closed.iter().zip(&alive).filter(|(_, a)| **a).map(|(c, _)| (*c).clone()));
        return Some(out);
    }

    // 2. Cut the segments.
    let mut pieces: Vec<Piece> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        let mut c = std::mem::take(&mut cuts[i]);
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
        c.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-5);
        let mut t0 = 0.0;
        let mut p0 = s.start();
        for (t, p) in c.into_iter().chain(std::iter::once((1.0, s.end()))) {
            if t - t0 < 1e-7 {
                continue;
            }
            let mut part = s.range(t0, t);
            match &mut part {
                Seg::Line(a, b) | Seg::Quad(a, _, b) | Seg::Cubic(a, _, _, b) => {
                    *a = p0;
                    *b = p;
                }
            }
            pieces.push(Piece { seg: part, origin: i, t0, t1: t, rev: false });
            t0 = t;
            p0 = p;
        }
    }

    // 3. Keep the pieces that separate filled from empty, turned so the fill is on one side.
    let biggest = polys[..if op == BoolOp::Union { polys.len() } else { first }].iter().map(|p| poly_area(p)).fold(0.0f64, |m, a| if a.abs() > m.abs() { a } else { m });
    let fill_left = biggest > 0.0;
    // Winding is tested against the pieces themselves, flattened with an even step count so
    // that each piece's midpoint is a vertex: the test points then sit on the correct side
    // however coarse the flattening is.
    let mut rings: Vec<Vec<P>> = vec![Vec::new(); closed.len()];
    for p in &pieces {
        let n = if matches!(p.seg, Seg::Line(..)) { 2 } else { 16 };
        debug_assert!(n % 2 == 0);
        rings[owner[p.origin]].extend((0..n).map(|k| p.seg.eval(k as f64 / n as f64)));
    }
    let polys = rings;
    let inside = |p: P| -> bool {
        if op == BoolOp::Union {
            return winding(p, &polys) != 0;
        }
        if op == BoolOp::EvenOdd {
            return winding(p, &polys) % 2 != 0;
        }
        let (a, b) = (winding(p, &polys[..first]) != 0, winding(p, &polys[first..]) != 0);
        match op {
            BoolOp::Union | BoolOp::EvenOdd => a || b,
            BoolOp::Subtract => a && !b,
            BoolOp::Intersect => a && b,
            BoolOp::Exclude => a != b,
        }
    };
    let mut kept: Vec<Piece> = Vec::new();
    let mut dropped = 0usize;
    // Pieces of each contour, and how many of them stay.
    let mut parts = vec![(0usize, 0usize); closed.len()];
    for mut p in pieces {
        let mid = p.seg.eval(0.5);
        let tan = p.seg.tangent(0.5);
        let len = (tan.0 * tan.0 + tan.1 * tan.1).sqrt();
        if len < 1e-9 {
            dropped += 1;
            continue;
        }
        parts[owner[p.origin]].0 += 1;
        let nrm = (-tan.1 / len * 0.04, tan.0 / len * 0.04);
        let left = inside((mid.0 + nrm.0, mid.1 + nrm.1));
        let right = inside((mid.0 - nrm.0, mid.1 - nrm.1));
        if left == right {
            dropped += 1;
            continue;
        }
        if left != fill_left {
            p.seg = p.seg.reversed();
            p.rev = true;
        }
        kept.push(p);
    }
    // Identical pieces (two copies of the same edge) count once.
    let mut seen = std::collections::BTreeSet::new();
    let all = kept.len();
    kept.retain(|p| seen.insert((key(p.seg.start()), key(p.seg.eval(0.5)), key(p.seg.end()))));
    if op == BoolOp::Union && crossings == 0 && dropped == 0 && kept.len() == all {
        return None;
    }

    // Where only whole contours were dropped, keep the survivors exactly as drawn.
    kept.iter().for_each(|p| parts[owner[p.origin]].1 += 1);
    if op == BoolOp::Union && crossings == 0 && parts.iter().all(|(n, stay)| *stay == 0 || stay == n) {
        let alive: Vec<bool> = parts.iter().map(|p| p.1 > 0).collect();
        let mut out: Vec<Contour> = contours.iter().filter(|c| !(c.closed && c.nodes.len() >= 2)).cloned().collect();
        out.extend(closed.iter().zip(&alive).filter(|(_, a)| **a).map(|(c, _)| (*c).clone()));
        return Some(out);
    }

    // 4. Join the survivors into rings.
    let mut by_start: std::collections::BTreeMap<(i64, i64), Vec<usize>> = Default::default();
    for (i, p) in kept.iter().enumerate() {
        by_start.entry(key(p.seg.start())).or_default().push(i);
    }
    let mut used = vec![false; kept.len()];
    let mut out: Vec<Contour> = contours.iter().filter(|c| !(c.closed && c.nodes.len() >= 2)).cloned().collect();
    for start in 0..kept.len() {
        if used[start] {
            continue;
        }
        let mut ring = vec![start];
        used[start] = true;
        let goal = key(kept[start].seg.start());
        let mut ok = false;
        for _ in 0..kept.len() + 1 {
            let last = &kept[*ring.last().unwrap()];
            let end = key(last.seg.end());
            if end == goal {
                ok = true;
                break;
            }
            let dir = last.seg.tangent(1.0);
            let next = by_start.get(&end).and_then(|c| {
                c.iter()
                    .copied()
                    .filter(|&i| !used[i])
                    .map(|i| {
                        let d = kept[i].seg.tangent(0.0);
                        let turn = (dir.0 * d.1 - dir.1 * d.0).atan2(dir.0 * d.0 + dir.1 * d.1);
                        (i, if fill_left { turn } else { -turn })
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            });
            // A dropped sliver (a zero-width spike in the drawing) can leave a small gap: bridge
            // it to the nearest loose piece, or close the ring if its start is that near.
            let end_pt = last.seg.end();
            let next = next.or_else(|| {
                (0..kept.len())
                    .filter(|&i| !used[i])
                    .map(|i| (i, dist(kept[i].seg.start(), end_pt)))
                    .filter(|c| c.1 <= 2.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|c| c.0)
            });
            match next {
                Some(i) => {
                    used[i] = true;
                    ring.push(i);
                }
                None => {
                    ok = dist(kept[start].seg.start(), end_pt) <= 2.0;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        // Rejoin neighbours that are consecutive parts of one original segment.
        let mut merged: Vec<(Seg, usize, f64, f64, bool)> = Vec::new();
        for &i in &ring {
            let p = &kept[i];
            if let Some(m) = merged.last_mut() {
                let contiguous = m.1 == p.origin
                    && m.4 == p.rev
                    && if p.rev { (m.2 - p.t1).abs() < 1e-9 } else { (m.3 - p.t0).abs() < 1e-9 };
                if contiguous {
                    let (t0, t1) = if p.rev { (p.t0, m.3) } else { (m.2, p.t1) };
                    let (a, b) = (m.0.start(), p.seg.end());
                    let mut s = segs[p.origin].range(t0, t1);
                    if p.rev {
                        s = s.reversed();
                    }
                    match &mut s {
                        Seg::Line(x, y) | Seg::Quad(x, _, y) | Seg::Cubic(x, _, _, y) => {
                            *x = a;
                            *y = b;
                        }
                    }
                    *m = (s, p.origin, t0, t1, p.rev);
                    continue;
                }
            }
            merged.push((p.seg, p.origin, p.t0, p.t1, p.rev));
        }
        let ring_segs: Vec<Seg> = merged.into_iter().map(|m| m.0).collect();
        let flat_ring: Vec<P> = ring_segs.iter().flat_map(|s| poly(s).into_iter().skip(1)).collect();
        if ring_segs.len() >= 2 && poly_area(&flat_ring).abs() >= 1.0 {
            out.push(build_contour(&ring_segs));
        }
    }
    Some(out)
}

/// Remove overlaps in a layer: all outline contours of all elements are merged into the first
/// element that has contours. Returns `true` when the layer changed.
pub fn remove_overlap(layer: &mut GlyphLayer) -> bool {
    // Hidden and locked shapes stay as they are.
    let free = |e: &crate::model::Element| e.component_ref.is_none() && e.visible && !e.locked;
    let all: Vec<Contour> = layer
        .elements
        .iter()
        .filter(|e| free(e))
        .flat_map(|e| e.contours.iter().cloned())
        .collect();
    let Some(result) = union_contours(&all) else { return false };
    let mut result = Some(result);
    for e in layer.elements.iter_mut().filter(|e| free(e)) {
        match result.take() {
            Some(r) => e.contours = r,
            None => e.contours.clear(),
        }
    }
    true
}

/// Signed area of the filled region of a layer under the non-zero rule, by scanline sampling.
/// Used to check that overlap removal keeps the shape.
pub fn filled_area(contours: &[Contour], step: f64) -> f64 {
    let polys: Vec<Vec<P>> = contours
        .iter()
        .filter(|c| c.closed && c.nodes.len() >= 2)
        .map(|c| contour_segments(c).iter().flat_map(|s| poly(s).into_iter().skip(1)).collect())
        .collect();
    let (mut y0, mut y1) = (f64::MAX, f64::MIN);
    for p in polys.iter().flatten() {
        y0 = y0.min(p.1);
        y1 = y1.max(p.1);
    }
    if y0 >= y1 {
        return 0.0;
    }
    let mut area = 0.0;
    let mut y = y0 + step * 0.5;
    while y < y1 {
        // Crossings of this scanline, with the winding change of each.
        let mut xs: Vec<(f64, i32)> = Vec::new();
        for poly in &polys {
            for k in 0..poly.len() {
                let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
                if (a.1 <= y) != (b.1 <= y) {
                    let x = a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                    xs.push((x, if b.1 > a.1 { 1 } else { -1 }));
                }
            }
        }
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut w = 0;
        for k in 0..xs.len() {
            if w != 0 {
                area += (xs[k].0 - xs[k - 1].0) * step;
            }
            w += xs[k].1;
        }
        y += step;
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Contour {
        Contour::new(
            vec![
                Node::on(x0, y0, NodeKind::Corner),
                Node::on(x1, y0, NodeKind::Corner),
                Node::on(x1, y1, NodeKind::Corner),
                Node::on(x0, y1, NodeKind::Corner),
            ],
            true,
        )
    }

    fn circle(cx: f32, cy: f32, r: f32) -> Contour {
        let k = 0.5523 * r;
        Contour::new(
            vec![
                Node::on(cx + r, cy, NodeKind::Smooth),
                Node::off_cubic(cx + r, cy + k),
                Node::off_cubic(cx + k, cy + r),
                Node::on(cx, cy + r, NodeKind::Smooth),
                Node::off_cubic(cx - k, cy + r),
                Node::off_cubic(cx - r, cy + k),
                Node::on(cx - r, cy, NodeKind::Smooth),
                Node::off_cubic(cx - r, cy - k),
                Node::off_cubic(cx - k, cy - r),
                Node::on(cx, cy - r, NodeKind::Smooth),
                Node::off_cubic(cx + k, cy - r),
                Node::off_cubic(cx + r, cy - k),
            ],
            true,
        )
    }

    fn reversed(mut c: Contour) -> Contour {
        c.nodes.reverse();
        c
    }

    #[test]
    fn crossing_bars_become_one_plus_shape() {
        let input = vec![rect(0.0, 40.0, 100.0, 60.0), rect(40.0, 0.0, 60.0, 100.0)];
        let out = union_contours(&input).expect("overlap");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].nodes.len(), 12);
        assert!((filled_area(&out, 0.25) - 3600.0).abs() < 2.0);
        assert!(union_contours(&out).is_none(), "the result is clean");
    }

    #[test]
    fn overlapping_circles_keep_their_curves_and_area() {
        let input = vec![circle(0.0, 0.0, 100.0), circle(120.0, 0.0, 100.0)];
        let before = filled_area(&input, 0.25);
        let out = union_contours(&input).expect("overlap");
        assert_eq!(out.len(), 1);
        assert!((filled_area(&out, 0.25) - before).abs() < before * 0.001, "area {} -> {}", before, filled_area(&out, 0.25));
        assert!(out[0].nodes.iter().any(|n| n.kind == NodeKind::OffCurveCubic));
        assert_eq!(out[0].nodes.iter().filter(|n| n.is_on_curve()).count(), 8, "six arcs' ends plus two crossings");
    }

    #[test]
    fn counters_survive_and_clean_shapes_are_untouched() {
        // An O: outer ring and a reversed inner ring. Nothing overlaps.
        let o = vec![circle(0.0, 0.0, 100.0), reversed(circle(0.0, 0.0, 60.0))];
        assert!(union_contours(&o).is_none());
        // A bar through the O keeps two half counters.
        let mut input = o.clone();
        input.push(rect(-150.0, -10.0, 150.0, 10.0));
        let before = filled_area(&input, 0.25);
        let out = union_contours(&input).expect("overlap");
        assert_eq!(out.len(), 3, "outline plus two counters");
        assert!((filled_area(&out, 0.25) - before).abs() < before * 0.001);
    }

    #[test]
    fn a_zero_width_spike_does_not_break_the_outline() {
        // A self-crossing corner next to a one-unit spike, as found in a real font.
        let n = |x: f32, y: f32| Node::on(x, y, NodeKind::Corner);
        let input = vec![Contour::new(
            vec![
                n(311.0, -302.0), n(311.0, 333.0), n(321.0, 329.0),
                Node::off_quad(304.0, 294.0), n(268.0, 272.0), n(99.0, 231.0), n(99.0, 370.0), n(98.0, 370.0),
                Node::off_quad(175.0, 370.0), n(244.0, 410.0), n(485.0, 510.0), n(485.0, -302.0),
            ],
            true,
        )];
        let before = filled_area(&input, 0.25);
        let out = union_contours(&input).expect("self overlap");
        assert_eq!(out.len(), 1);
        assert!((filled_area(&out, 0.25) - before).abs() < before * 0.002, "area {} -> {}", before, filled_area(&out, 0.25));
        assert!(union_contours(&out).is_none());
    }

    #[test]
    fn nested_same_direction_contour_is_dropped_whole() {
        let input = vec![rect(0.0, 0.0, 100.0, 100.0), rect(20.0, 20.0, 60.0, 60.0)];
        let out = union_contours(&input).expect("redundant inner contour");
        assert_eq!(out, vec![input[0].clone()]);
    }

    #[test]
    fn quadratic_outlines_and_opposite_winding_fonts_work() {
        // TrueType style: clockwise outers, quadratic curves with implied points.
        let q = |cx: f32, cy: f32, r: f32| {
            Contour::new(
                vec![
                    Node::off_quad(cx + r, cy + r),
                    Node::off_quad(cx + r, cy - r),
                    Node::off_quad(cx - r, cy - r),
                    Node::off_quad(cx - r, cy + r),
                ],
                true,
            )
        };
        let input = vec![q(0.0, 0.0, 100.0), q(90.0, 0.0, 100.0)];
        let before = filled_area(&input, 0.25);
        assert!(before > 1000.0);
        let out = union_contours(&input).expect("overlap");
        assert_eq!(out.len(), 1);
        assert!((filled_area(&out, 0.25) - before).abs() < before * 0.001);
        assert!(crate::geometry::signed_area(&out[0]) < 0.0, "direction of the font is kept");
    }

    #[test]
    fn contours_that_touch_or_cover_each_other_still_become_one() {
        use crate::model::{Node, NodeKind};
        let rect = |x: f32, y: f32, w: f32| Contour::new([(x, y), (x + w, y), (x + w, y + 100.0), (x, y + 100.0)].iter().map(|p| Node::on(p.0, p.1, NodeKind::Corner)).collect(), true);
        for other in [rect(0.0, 0.0, 100.0), rect(100.0, 0.0, 100.0), rect(100.0, 50.0, 100.0)] {
            let out = union_contours(&[rect(0.0, 0.0, 100.0), other]).expect("merged");
            assert_eq!(out.len(), 1);
        }
        assert!(union_contours(&[rect(0.0, 0.0, 100.0), rect(300.0, 0.0, 100.0)]).is_none());
        // One inside another, the same way round, goes.
        let inner = Contour::new([(20.0, 20.0), (40.0, 20.0), (40.0, 40.0), (20.0, 40.0)].iter().map(|p| Node::on(p.0, p.1, NodeKind::Corner)).collect(), true);
        assert_eq!(union_contours(&[rect(0.0, 0.0, 100.0), inner]).expect("dropped").len(), 1);
    }
}
