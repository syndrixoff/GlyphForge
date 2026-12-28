//! Contour operations: extremes, simplify, offset, balance, harmonize, clean-up, direction.
//! Offset, balance, harmonize and rounding keep the node structure, so masters stay compatible.

use crate::boolean::{build_contour, contour_segments, line_hit, winding, Seg, P};
use crate::geometry::{flatten_contour, signed_area};
use crate::model::{Contour, Node, NodeKind, Pt};

fn deriv_roots(s: &Seg) -> Vec<f64> {
    let mut out = Vec::new();
    let mut push = |t: f64| {
        if t > 1e-3 && t < 1.0 - 1e-3 {
            out.push(t);
        }
    };
    match *s {
        Seg::Line(..) => {}
        Seg::Quad(a, q, b) => {
            for (a, q, b) in [(a.0, q.0, b.0), (a.1, q.1, b.1)] {
                let den = a - 2.0 * q + b;
                if den.abs() > 1e-9 {
                    push((a - q) / den);
                }
            }
        }
        Seg::Cubic(a, b, c, d) => {
            for (a, b, c, d) in [(a.0, b.0, c.0, d.0), (a.1, b.1, c.1, d.1)] {
                let (u, v, w) = (b - a, c - b, d - c);
                let (qa, qb, qc) = (u - 2.0 * v + w, 2.0 * (v - u), u);
                if qa.abs() < 1e-9 {
                    if qb.abs() > 1e-9 {
                        push(-qc / qb);
                    }
                } else {
                    let disc = qb * qb - 4.0 * qa * qc;
                    if disc > 0.0 {
                        push((-qb + disc.sqrt()) / (2.0 * qa));
                        push((-qb - disc.sqrt()) / (2.0 * qa));
                    }
                }
            }
        }
    }
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    out
}

/// Add on-curve nodes at the horizontal and vertical extremes of curves.
pub fn add_extremes(c: &Contour) -> Option<Contour> {
    if !c.closed {
        return None;
    }
    let mut out = Vec::new();
    let mut added = false;
    for s in contour_segments(c) {
        let mut t0 = 0.0;
        for t in deriv_roots(&s) {
            out.push(s.range(t0, t));
            t0 = t;
            added = true;
        }
        out.push(if t0 == 0.0 { s } else { s.range(t0, 1.0) });
    }
    added.then(|| build_contour(&out))
}

fn hyp(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn seg_distance(p: P, a: P, b: P) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1);
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 < 1e-12 { 0.0 } else { (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0) };
    hyp(p, (a.0 + d.0 * t, a.1 + d.1 * t))
}

/// Join two neighbouring segments into one when the result stays within `tol`.
fn merge_pair(a: &Seg, b: &Seg, tol: f64) -> Option<Seg> {
    let joined = match (*a, *b) {
        (Seg::Line(p, m), Seg::Line(_, q)) => {
            return (seg_distance(m, p, q) <= tol && hyp(p, q) > hyp(p, m).max(hyp(m, q))).then_some(Seg::Line(p, q));
        }
        (Seg::Cubic(p0, h0, h1, m), Seg::Cubic(_, h2, h3, p3)) => {
            let (la, lb) = (hyp(h1, m), hyp(m, h2));
            if la < 1e-6 || lb < 1e-6 {
                return None;
            }
            let (ta, tb) = (((m.0 - h1.0) / la, (m.1 - h1.1) / la), ((h2.0 - m.0) / lb, (h2.1 - m.1) / lb));
            if ta.0 * tb.0 + ta.1 * tb.1 < 0.995 || ta.0.abs() < 0.01 || ta.1.abs() < 0.01 {
                return None; // a corner, or an extreme worth keeping
            }
            let t = la / (la + lb); // undo a de Casteljau split
            let h = (p0.0 + (h0.0 - p0.0) / t, p0.1 + (h0.1 - p0.1) / t);
            let k = (p3.0 + (h3.0 - p3.0) / (1.0 - t), p3.1 + (h3.1 - p3.1) / (1.0 - t));
            Seg::Cubic(p0, h, k, p3)
        }
        _ => return None,
    };
    let pts: Vec<P> = (0..=48).map(|i| joined.eval(i as f64 / 48.0)).collect();
    let near = |s: &Seg| (0..=12).all(|i| {
        let p = s.eval(i as f64 / 12.0);
        pts.windows(2).map(|w| seg_distance(p, w[0], w[1])).fold(f64::MAX, f64::min) <= tol
    });
    (near(a) && near(b)).then_some(joined)
}

/// Remove nodes that change the shape by at most `tol` units. Corners and extremes stay.
pub fn simplify(c: &Contour, tol: f64) -> Option<Contour> {
    if !c.closed {
        return None;
    }
    let mut segs: Vec<Seg> = contour_segments(c);
    let before = segs.len();
    let mut i = 0;
    while segs.len() > 2 && i < segs.len() {
        let j = (i + 1) % segs.len();
        if let Some(m) = merge_pair(&segs[i], &segs[j], tol) {
            segs[i] = m;
            segs.remove(j);
            i = i.saturating_sub(usize::from(j < i));
        } else {
            i += 1;
        }
    }
    (segs.len() < before).then(|| build_contour(&segs))
}

/// `true` when the filled side is on the left of the outer contours.
fn fill_left(all: &[&Contour]) -> bool {
    all.iter().map(|c| signed_area(c)).fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m }) > 0.0
}

/// Move every node outward by `dx`, `dy` (negative makes the shape thinner). `all` are the
/// contours of the glyph and decide which side is filled.
pub fn offset(c: &Contour, all: &[&Contour], dx: f32, dy: f32) -> Contour {
    let n = c.nodes.len();
    if n < 2 || !c.closed {
        return c.clone();
    }
    let side = if fill_left(all) { 1.0 } else { -1.0 };
    let normal = |a: Pt, b: Pt| -> Pt {
        let d = b.sub(a).norm();
        Pt::new(d.y * side, -d.x * side)
    };
    let mut out = c.clone();
    for i in 0..n {
        let p = c.nodes[i].pt;
        let prev = (1..n).map(|k| c.nodes[(i + n - k) % n].pt).find(|q| q.dist(p) > 0.01);
        let next = (1..n).map(|k| c.nodes[(i + k) % n].pt).find(|q| q.dist(p) > 0.01);
        let (Some(prev), Some(next)) = (prev, next) else { continue };
        let (a, b) = (normal(prev, p), normal(p, next));
        // Mitre, limited so that sharp spikes do not shoot out.
        let k = 1.0 / (1.0 + a.x * b.x + a.y * b.y).max(0.25);
        out.nodes[i].pt = Pt::new(p.x + (a.x + b.x) * k * dx, p.y + (a.y + b.y) * k * dy);
    }
    out
}

fn cross_point(a: Pt, da: Pt, b: Pt, db: Pt) -> Option<Pt> {
    let den = da.x * db.y - da.y * db.x;
    if den.abs() < 1e-4 {
        return None;
    }
    let t = ((b.x - a.x) * db.y - (b.y - a.y) * db.x) / den;
    Some(Pt::new(a.x + da.x * t, a.y + da.y * t))
}

/// Where the handles of the cubic segment from node `i` on would meet, and how far along the way
/// each of them reaches. `None` when they do not point at a common place.
pub fn tension(c: &Contour, i: usize) -> Option<(Pt, f32, f32)> {
    let n = c.nodes.len();
    let id = [i, (i + 1) % n, (i + 2) % n, (i + 3) % n];
    if n < 4 || !c.nodes[id[0]].is_on_curve() || c.nodes[id[1]].kind != NodeKind::OffCurveCubic || !c.nodes[id[3]].is_on_curve() {
        return None;
    }
    let [a, h0, h1, b] = id.map(|k| c.nodes[k].pt);
    let x = cross_point(a, h0.sub(a), b, h1.sub(b))?;
    let (la, lb) = (x.dist(a), x.dist(b));
    if la < 1.0 || lb < 1.0 {
        return None;
    }
    let (ra, rb) = (h0.dist(a) / la, h1.dist(b) / lb);
    // Only convex segments whose handles point at the crossing.
    let ahead = |p: Pt, h: Pt| x.sub(p).x * h.sub(p).x + x.sub(p).y * h.sub(p).y >= 0.0;
    (ra <= 1.0 && rb <= 1.0 && ahead(a, h0) && ahead(b, h1)).then_some((x, ra, rb))
}

/// Give both handles of the cubic segment from node `i` on the same relative length.
pub fn balance_segment(c: &mut Contour, i: usize) -> bool {
    let Some((x, ra, rb)) = tension(c, i).filter(|t| (t.1 - t.2).abs() >= 0.005) else { return false };
    let n = c.nodes.len();
    let (a, b) = (c.nodes[i].pt, c.nodes[(i + 3) % n].pt);
    let r = (ra + rb) * 0.5;
    c.nodes[(i + 1) % n].pt = a.lerp(x, r);
    c.nodes[(i + 2) % n].pt = b.lerp(x, r);
    true
}

/// Give both handles of each cubic segment the same relative length.
pub fn balance(c: &mut Contour) -> bool {
    (0..c.nodes.len()).fold(false, |changed, i| balance_segment(c, i) || changed)
}

/// Slide smooth nodes between two cubic curves so the curvature is equal on both sides.
pub fn harmonize(c: &mut Contour) -> bool {
    let n = c.nodes.len();
    let mut changed = false;
    if n < 6 {
        return false;
    }
    for i in 0..n {
        let id = [i + n - 2, i + n - 1, i, i + 1, i + 2].map(|k| k % n);
        let handles = [id[0], id[1], id[3], id[4]].iter().all(|&k| c.nodes[k].kind == NodeKind::OffCurveCubic);
        if !handles || !c.nodes[i].is_on_curve() {
            continue;
        }
        let [a1, a2, p, b1, b2] = id.map(|k| c.nodes[k].pt);
        // Smooth means the handles line up; imported fonts do not mark their nodes.
        let (u, v) = (p.sub(a2).norm(), b1.sub(p).norm());
        if u.x * v.x + u.y * v.y < 0.9986 {
            continue;
        }
        let Some(d) = cross_point(a1, a2.sub(a1), b2, b1.sub(b2)) else { continue };
        let (p0, p1) = (a1.dist(a2) / a2.dist(d).max(1e-3), b1.dist(d) / b1.dist(b2).max(1e-3));
        let r = (p0 * p1).sqrt();
        let q = a2.lerp(b1, r / (1.0 + r));
        if r.is_finite() && q.dist(p) > 0.05 {
            c.nodes[i].pt = q;
            changed = true;
        }
    }
    changed
}

/// Turn quadratic curves into the identical cubic curves.
pub fn to_cubic(c: &Contour) -> Option<Contour> {
    if !c.closed || !c.nodes.iter().any(|n| n.kind == NodeKind::OffCurveQuad) {
        return None;
    }
    let mix = |a: P, b: P| (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0);
    let segs: Vec<Seg> = contour_segments(c)
        .into_iter()
        .map(|s| match s {
            Seg::Quad(a, q, b) => Seg::Cubic(a, mix(a, q), mix(b, q), b),
            other => other,
        })
        .collect();
    Some(build_contour(&segs))
}

pub fn round_to(c: &mut Contour, grid: f32) -> bool {
    let mut changed = false;
    for n in &mut c.nodes {
        let q = Pt::new((n.pt.x / grid).round() * grid, (n.pt.y / grid).round() * grid);
        changed |= q.dist(n.pt) > 1e-4;
        n.pt = q;
    }
    changed
}

pub fn reverse(c: &mut Contour) {
    c.nodes.reverse();
    // Keep the starting node first.
    if c.closed && !c.nodes.is_empty() {
        c.nodes.rotate_right(1);
    }
}

/// Make outer contours run clockwise (TrueType) or counter-clockwise (PostScript) and
/// holes the other way, judged by how deeply each contour is nested.
pub fn correct_direction(contours: &mut [Contour], clockwise: bool) -> bool {
    let rings: Vec<Vec<P>> = contours.iter().map(|c| flatten_contour(c, 12).iter().map(|p| (p.x as f64, p.y as f64)).collect()).collect();
    let mut changed = false;
    let areas: Vec<f32> = contours.iter().map(signed_area).collect();
    let largest = areas.iter().copied().fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m });
    let boxes: Vec<_> = contours.iter().map(|c| c.bounds().unwrap_or((0.0, 0.0, -1.0, -1.0))).collect();
    let apart = |i: usize, j: usize| {
        let (a, b) = (boxes[i], boxes[j]);
        a.2 < b.0 - 1.0 || b.2 < a.0 - 1.0 || a.3 < b.1 - 1.0 || b.3 < a.1 - 1.0
    };
    for i in 0..contours.len() {
        let area = areas[i];
        if !contours[i].closed || rings[i].is_empty() || area.abs() < 1.0 {
            continue;
        }
        let depth = (0..rings.len())
            .filter(|&j| j != i && !apart(i, j) && areas[j].abs() > area.abs() && rings[i].iter().all(|p| winding(*p, &rings[j..j + 1]) != 0))
            .count();
        // A shape crossing or touching another one is neither inside nor outside it: keep its relation to
        // the largest contour instead of guessing.
        let crosses = (0..rings.len()).any(|j| {
            if j == i || rings[j].is_empty() || apart(i, j) {
                return false;
            }
            let edge = |r: &[P], k: usize| (r[k], r[(k + 1) % r.len()]);
            (0..rings[i].len()).any(|k| {
                let (a, b) = edge(&rings[i], k);
                (0..rings[j].len()).any(|m| {
                    let (c, d) = edge(&rings[j], m);
                    seg_distance(a, c, d) < 1.0 || line_hit(a, b, c, d).is_some()
                })
            })
        });
        let flip = if crosses { (largest < 0.0) != clockwise } else { (area < 0.0) != (clockwise == (depth % 2 == 0)) };
        if flip {
            reverse(&mut contours[i]);
            changed = true;
        }
    }
    changed
}

/// Start the contour at its lowest, then leftmost, on-curve node.
pub fn normalize_start(c: &mut Contour) -> bool {
    let best = (0..c.nodes.len())
        .filter(|&i| c.nodes[i].is_on_curve())
        .min_by(|&a, &b| (c.nodes[a].pt.y, c.nodes[a].pt.x).partial_cmp(&(c.nodes[b].pt.y, c.nodes[b].pt.x)).unwrap_or(std::cmp::Ordering::Equal));
    match best {
        Some(i) if c.closed && i != 0 => {
            c.nodes.rotate_left(i);
            true
        }
        _ => false,
    }
}

/// Contours as an SVG-style path in font units (y up): the inverse of [`parse_path`].
pub fn to_path(contours: &[&Contour]) -> String {
    let n = |v: f64| {
        let t = format!("{:.2}", v);
        t.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let mut out: Vec<String> = Vec::new();
    for c in contours.iter().filter(|c| c.closed) {
        let segs = contour_segments(c);
        let Some(first) = segs.first().map(|s| s.start()) else { continue };
        out.push(format!("M {} {}", n(first.0), n(first.1)));
        for s in &segs {
            let (cmd, pts): (&str, Vec<P>) = match *s {
                Seg::Line(_, b) => ("L", vec![b]),
                Seg::Quad(_, q, b) => ("Q", vec![q, b]),
                Seg::Cubic(_, a, b, d) => ("C", vec![a, b, d]),
            };
            out.push(format!("{} {}", cmd, pts.iter().map(|p| format!("{} {}", n(p.0), n(p.1))).collect::<Vec<_>>().join(" ")));
        }
        out.push("Z".into());
    }
    out.join(" ")
}

/// Parse an SVG-style path (`M x y L x y Q cx cy x y C ... Z`, absolute, y up) into contours.
pub fn parse_path(text: &str) -> Result<Vec<Contour>, String> {
    let spaced: String = text.chars().flat_map(|c| if c.is_ascii_alphabetic() { vec![' ', c, ' '] } else { vec![if c == ',' { ' ' } else { c }] }).collect();
    let mut out: Vec<Contour> = Vec::new();
    let mut cur: Vec<Node> = Vec::new();
    let mut it = spaced.split_whitespace().peekable();
    let mut cmd = ' ';
    let finish = |cur: &mut Vec<Node>, out: &mut Vec<Contour>, closed: bool| {
        let mut nodes = std::mem::take(cur);
        if closed && nodes.len() > 2 && nodes[0].pt.dist(nodes[nodes.len() - 1].pt) < 1e-3 && nodes[nodes.len() - 1].is_on_curve() {
            nodes.pop();
        }
        if nodes.len() > 1 {
            out.push(Contour::new(nodes, closed));
        }
    };
    while let Some(tok) = it.peek().copied() {
        if tok.len() == 1 && tok.chars().all(|c| c.is_ascii_alphabetic()) {
            cmd = tok.chars().next().unwrap_or(' ');
            it.next();
            if matches!(cmd, 'Z' | 'z') {
                finish(&mut cur, &mut out, true);
            } else if cmd == 'M' {
                finish(&mut cur, &mut out, false);
            }
            continue;
        }
        let count = match cmd {
            'M' | 'L' => 2,
            'H' | 'V' => 1,
            'Q' => 4,
            'C' => 6,
            _ => return Err(format!("path: unsupported command `{}` (use absolute M L H V Q C Z)", cmd)),
        };
        let mut v = Vec::with_capacity(count);
        for _ in 0..count {
            let t = it.next().ok_or("path: missing number")?;
            v.push(t.parse::<f32>().ok().filter(|f| f.is_finite()).ok_or_else(|| format!("path: `{}` is not a number", t))?);
        }
        let last = cur.last().map(|n| n.pt).unwrap_or(Pt::new(0.0, 0.0));
        match cmd {
            'H' => cur.push(Node::on(v[0], last.y, NodeKind::Corner)),
            'V' => cur.push(Node::on(last.x, v[0], NodeKind::Corner)),
            'Q' => cur.extend([Node::off_quad(v[0], v[1]), Node::on(v[2], v[3], NodeKind::Corner)]),
            'C' => cur.extend([Node::off_cubic(v[0], v[1]), Node::off_cubic(v[2], v[3]), Node::on(v[4], v[5], NodeKind::Corner)]),
            _ => cur.push(Node::on(v[0], v[1], NodeKind::Corner)),
        }
        if cmd == 'M' {
            cmd = 'L';
        }
    }
    finish(&mut cur, &mut out, false);
    // Smooth joins are recognised from the geometry.
    Ok(out.into_iter().map(|c| if c.closed { build_contour(&contour_segments(&c)) } else { c }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::{boolean_contours, filled_area, BoolOp};

    fn circle(cx: f32, cy: f32, r: f32) -> Contour {
        let k = r * 0.5523;
        parse_path(&format!(
            "M {} {} C {} {} {} {} {} {} C {} {} {} {} {} {} C {} {} {} {} {} {} C {} {} {} {} {} {} Z",
            cx + r, cy, cx + r, cy + k, cx + k, cy + r, cx, cy + r, cx - k, cy + r, cx - r, cy + k, cx - r, cy,
            cx - r, cy - k, cx - k, cy - r, cx, cy - r, cx + k, cy - r, cx + r, cy - k, cx + r, cy
        ))
        .unwrap()
        .remove(0)
    }

    #[test]
    fn boolean_operations_have_the_right_area() {
        let (a, b) = (vec![Contour::rect(0.0, 0.0, 200.0, 200.0)], vec![Contour::rect(100.0, 100.0, 300.0, 300.0)]);
        let area = |op| filled_area(&boolean_contours(&a, &b, op), 1.0).abs();
        for (op, want) in [(BoolOp::Union, 70000.0), (BoolOp::Subtract, 30000.0), (BoolOp::Intersect, 10000.0), (BoolOp::Exclude, 60000.0)] {
            assert!((area(op) - want).abs() < 700.0, "{:?}: {}", op, area(op));
        }
        // A shape fully inside another one becomes a hole.
        let hole = boolean_contours(&a, &[circle(100.0, 100.0, 50.0)], BoolOp::Subtract);
        assert_eq!(hole.len(), 2);
        assert!(signed_area(&hole[0]) * signed_area(&hole[1]) < 0.0);
    }

    #[test]
    fn extremes_are_added_and_simplify_removes_split_points() {
        let arch = parse_path("M 0 0 C 0 100 200 100 200 0 Z").unwrap().remove(0);
        let e = add_extremes(&arch).unwrap();
        assert!(e.nodes.iter().any(|n| n.is_on_curve() && (n.pt.y - 75.0).abs() < 0.1 && (n.pt.x - 100.0).abs() < 0.1));
        assert!(add_extremes(&e).is_none());
        assert_eq!(to_path(&[&arch]), "M 0 0 C 0 100 200 100 200 0 L 0 0 Z");
        let s = Seg::Cubic((0.0, 0.0), (0.0, 100.0), (100.0, 200.0), (200.0, 200.0));
        let split = build_contour(&[s.range(0.0, 0.4), s.range(0.4, 1.0), Seg::Line((200.0, 200.0), (100.0, 100.0)), Seg::Line((100.0, 100.0), (0.0, 0.0))]);
        let back = simplify(&split, 0.5).unwrap();
        assert_eq!(back.nodes.iter().filter(|n| n.is_on_curve()).count(), 2);
        assert_eq!(back.nodes.iter().filter(|n| !n.is_on_curve()).count(), 2);
    }

    #[test]
    fn offset_grows_the_outside_and_shrinks_the_hole() {
        let mut shape = vec![Contour::rect(0.0, 0.0, 200.0, 200.0), Contour::rect(50.0, 50.0, 150.0, 150.0)];
        correct_direction(&mut shape, true);
        assert!(signed_area(&shape[0]) < 0.0 && signed_area(&shape[1]) > 0.0);
        let refs: Vec<&Contour> = shape.iter().collect();
        // Shapes that only overlap keep their relation: both stay outer shapes.
        let mut pair = vec![Contour::rect(0.0, 0.0, 200.0, 200.0), Contour::rect(150.0, 50.0, 250.0, 100.0)];
        correct_direction(&mut pair, false);
        assert!(pair.iter().all(|c| signed_area(c) > 0.0));
        assert_eq!(offset(&shape[0], &refs, 10.0, 5.0).bounds(), Some((-10.0, -5.0, 210.0, 205.0)));
        assert_eq!(offset(&shape[1], &refs, 10.0, 5.0).bounds(), Some((60.0, 55.0, 140.0, 145.0)));
    }

    #[test]
    fn balance_and_harmonize_keep_nodes_and_even_out_handles() {
        let mut c = parse_path("M 0 0 C 0 20 10 100 100 100 L 100 0 Z").unwrap().remove(0);
        assert!(balance(&mut c));
        let (a, b) = (c.nodes[1].pt.y / 100.0, 1.0 - c.nodes[2].pt.x / 100.0);
        assert!((a - b).abs() < 1e-3, "{} {}", a, b);
        let mut h = parse_path("M 0 0 C 0 60 40 100 80 100 C 180 100 200 80 200 0 Z").unwrap().remove(0);
        assert!(harmonize(&mut h) && !harmonize(&mut h));
        assert!(parse_path("M 0 0 A 1 1").is_err());
    }
}
