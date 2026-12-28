//! Hand editing of paths: smooth points that stay smooth, segments that are picked and dragged,
//! and the other drawings of a glyph that should get the same change.

use crate::geometry::{eval_cubic, eval_quad};
use crate::model::{Contour, Glyph, GlyphLayer, NodeKind, Pt};

/// The node beside `i`, `step` being 1 or -1; `None` past the end of an open contour.
pub fn beside(c: &Contour, i: usize, step: isize) -> Option<usize> {
    let n = c.nodes.len() as isize;
    let j = i as isize + step;
    let j = if c.closed { j.rem_euclid(n) } else { j };
    ((0..n).contains(&j) && j != i as isize).then_some(j as usize)
}

fn smooth(c: &Contour, i: usize) -> bool {
    matches!(c.nodes[i].kind, NodeKind::Smooth | NodeKind::Genius)
}

/// Places where a smooth point joins a straight line to a curve and the two are in line:
/// the point, the far end of the line and the handle.
pub fn tangents(c: &Contour) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for i in (0..c.nodes.len()).filter(|&i| smooth(c, i)) {
        let (Some(a), Some(b)) = (beside(c, i, -1), beside(c, i, 1)) else { continue };
        for (line, handle) in [(a, b), (b, a)] {
            if c.nodes[line].is_on_curve() && !c.nodes[handle].is_on_curve() {
                let (u, v) = (c.nodes[i].pt.sub(c.nodes[line].pt).norm(), c.nodes[handle].pt.sub(c.nodes[i].pt).norm());
                if (u.x * v.y - u.y * v.x).abs() < 0.035 && u.x * v.x + u.y * v.y > 0.0 {
                    out.push((i, line, handle));
                }
            }
        }
    }
    out
}

/// Turn the handles of `tangents` (taken before an edit) after their lines.
pub fn keep_tangents(c: &mut Contour, list: &[(usize, usize, usize)]) {
    for &(on, line, handle) in list {
        let (o, l, h) = (c.nodes[on].pt, c.nodes[line].pt, c.nodes[handle].pt);
        let to = o.add(o.sub(l).norm().scale(o.dist(h)));
        if o.dist(l) > 0.01 && to.dist(h) > 0.01 {
            c.nodes[handle].pt = to;
        }
    }
}

/// Move one handle. At a smooth point the handle on the other side turns with it, and beside a
/// straight line it only slides along the line. `unpair` makes such points corners instead.
/// Returns where the handle went.
pub fn move_handle(c: &mut Contour, i: usize, to: Pt, unpair: bool) -> Pt {
    let mut to = to;
    let ends: Vec<(usize, isize)> = [-1, 1].into_iter().filter_map(|s| beside(c, i, s).map(|a| (a, s))).filter(|&(a, _)| c.nodes[a].is_on_curve() && smooth(c, a)).collect();
    if unpair {
        for &(a, _) in &ends {
            c.nodes[a].kind = NodeKind::Corner;
        }
    } else {
        for &(a, s) in &ends {
            let Some(other) = beside(c, a, s) else { continue };
            let o = c.nodes[a].pt;
            if c.nodes[other].is_on_curve() {
                let dir = o.sub(c.nodes[other].pt).norm();
                let along = (to.x - o.x) * dir.x + (to.y - o.y) * dir.y;
                if dir.len() > 0.5 {
                    to = o.add(dir.scale(along.max(0.0)));
                }
            }
        }
        for &(a, s) in &ends {
            let Some(other) = beside(c, a, s).filter(|&k| k != i && !c.nodes[k].is_on_curve()) else { continue };
            let o = c.nodes[a].pt;
            if to.dist(o) > 0.01 {
                c.nodes[other].pt = o.add(o.sub(to).norm().scale(o.dist(c.nodes[other].pt)));
            }
        }
    }
    c.nodes[i].pt = to;
    to
}

/// Move the nodes `moving` by `by`. An on-curve node takes its handles along, a smooth point
/// keeps its two handles in line, and a handle beside a straight line stays in line with it.
pub fn move_nodes(c: &mut Contour, moving: &[usize], by: Pt) {
    let deltas = vec![by; moving.len()];
    shift_nodes(c, moving, &deltas);
}

/// As `move_nodes`, each node by its own amount. A handle of two moved points goes half way
/// between what they ask.
pub fn shift_nodes(c: &mut Contour, moving: &[usize], by: &[Pt]) {
    let n = c.nodes.len();
    let mut asked: Vec<Vec<Pt>> = vec![Vec::new(); n];
    for (&i, &d) in moving.iter().zip(by) {
        if i < n {
            asked[i] = vec![d];
        }
    }
    let own: Vec<bool> = asked.iter().map(|a| !a.is_empty()).collect();
    for (&i, &d) in moving.iter().zip(by) {
        if i < n && c.nodes[i].is_on_curve() {
            for k in [-1, 1].into_iter().filter_map(|s| beside(c, i, s)) {
                if !c.nodes[k].is_on_curve() && !own[k] {
                    asked[k].push(d);
                }
            }
        }
    }
    let moved: Vec<bool> = asked.iter().map(|a| !a.is_empty()).collect();
    // Where point, line and handle all go the same way there is nothing to turn, and turning
    // would pull a handle that is only nearly in line.
    let went: Vec<Pt> = asked.iter().map(|a| a.iter().fold(Pt::new(0.0, 0.0), |s, d| s.add(*d)).scale(1.0 / a.len().max(1) as f32)).collect();
    let turn: Vec<_> = tangents(c).into_iter().filter(|&(a, l, h)| went[a] != went[l] || went[a] != went[h]).collect();
    for (node, d) in c.nodes.iter_mut().zip(&went) {
        node.pt = node.pt.add(*d);
    }
    for i in (0..n).filter(|&i| moved[i] && !c.nodes[i].is_on_curve()).collect::<Vec<_>>() {
        for s in [-1, 1] {
            let Some(a) = beside(c, i, s).filter(|&a| !moved[a] && c.nodes[a].is_on_curve() && smooth(c, a)) else { continue };
            let Some(other) = beside(c, a, s).filter(|&k| k != i && !moved[k] && !c.nodes[k].is_on_curve()) else { continue };
            let o = c.nodes[a].pt;
            if c.nodes[i].pt.dist(o) > 0.01 {
                c.nodes[other].pt = o.add(o.sub(c.nodes[i].pt).norm().scale(o.dist(c.nodes[other].pt)));
            }
        }
    }
    keep_tangents(c, &turn);
}

/// Put each picked point where `f` says, its handles with it, smooth points staying smooth.
/// `f` keeps straight things straight, so a contour that moves as a whole needs no repair.
pub fn map_points(c: &mut Contour, picked: &[usize], f: impl Fn(Pt) -> Pt) {
    let mut take = picked.to_vec();
    for &i in picked {
        if c.nodes.get(i).is_some_and(|n| n.is_on_curve()) {
            take.extend([-1, 1].into_iter().filter_map(|s| beside(c, i, s)).filter(|&k| !c.nodes[k].is_on_curve()));
        }
    }
    take.sort_unstable();
    take.dedup();
    take.retain(|&i| i < c.nodes.len());
    if take.len() == c.nodes.len() {
        c.nodes.iter_mut().for_each(|n| n.pt = f(n.pt));
        return;
    }
    let by: Vec<Pt> = take.iter().map(|&i| f(c.nodes[i].pt).sub(c.nodes[i].pt)).collect();
    shift_nodes(c, &take, &by);
}

/// Make the point `i` smooth, with its handles in line, or a corner.
pub fn set_smooth(c: &mut Contour, i: usize, on: bool) -> Result<(), String> {
    if !c.nodes.get(i).is_some_and(|n| n.is_on_curve()) {
        return Err(format!("node {} is not a point on the curve", i));
    }
    c.nodes[i].kind = if on { NodeKind::Smooth } else { NodeKind::Corner };
    let (Some(a), Some(b)) = (beside(c, i, -1), beside(c, i, 1)) else { return Ok(()) };
    if !on {
        return Ok(());
    }
    let (p, o, q) = (c.nodes[a].pt, c.nodes[i].pt, c.nodes[b].pt);
    let (before, after) = (!c.nodes[a].is_on_curve(), !c.nodes[b].is_on_curve());
    // Beside a straight line the handle takes its direction; two handles meet half way.
    let dir = match (before, after) {
        (true, true) => q.sub(p).norm(),
        (false, true) => o.sub(p).norm(),
        (true, false) => q.sub(o).norm(),
        (false, false) => return Ok(()),
    };
    if dir.len() < 0.5 {
        return Ok(());
    }
    if before {
        c.nodes[a].pt = o.sub(dir.scale(o.dist(p)));
    }
    if after {
        c.nodes[b].pt = o.add(dir.scale(o.dist(q)));
    }
    Ok(())
}

/// One segment, from an on-curve node to the next: the numbers of its nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub from: usize,
    pub off: Vec<usize>,
    pub to: usize,
}

/// The segments of a contour, counted from its first on-curve node, as `insert_point` counts them.
pub fn segments(c: &Contour) -> Vec<Segment> {
    let n = c.nodes.len();
    let on: Vec<usize> = (0..n).filter(|&i| c.nodes[i].is_on_curve()).collect();
    let count = if c.closed { on.len() } else { on.len().saturating_sub(1) };
    (0..count)
        .map(|s| {
            let (from, to) = (on[s], on[(s + 1) % on.len()]);
            let len = (to + n - from - 1) % n;
            Segment { from, off: (1..=len).map(|k| (from + k) % n).collect(), to }
        })
        .collect()
}

/// The point at `t` of a segment.
pub fn point_on(c: &Contour, s: &Segment, t: f32) -> Pt {
    let p = |i: usize| c.nodes[i].pt;
    let (a, b) = (p(s.from), p(s.to));
    match s.off.as_slice() {
        [] => a.lerp(b, t),
        [h, k] if c.nodes[*h].kind == NodeKind::OffCurveCubic => eval_cubic(a, p(*h), p(*k), b, t),
        off => {
            let along = t * off.len() as f32;
            let k = (along as usize).min(off.len() - 1);
            let start = if k == 0 { a } else { p(off[k - 1]).lerp(p(off[k]), 0.5) };
            let end = if k + 1 == off.len() { b } else { p(off[k]).lerp(p(off[k + 1]), 0.5) };
            eval_quad(start, p(off[k]), end, along - k as f32)
        }
    }
}

/// The contours of the shapes that show, in the order Code Mode numbers them.
pub fn contour(l: &GlyphLayer, contour: usize) -> Option<&Contour> {
    l.elements.iter().filter(|e| e.visible).flat_map(|e| &e.contours).nth(contour)
}

pub fn contour_mut(l: &mut GlyphLayer, contour: usize) -> Result<&mut Contour, String> {
    let count = l.all_contours().len();
    let e = l.elements.iter_mut().filter(|e| e.visible).flat_map(|e| {
        let locked = e.locked;
        e.contours.iter_mut().map(move |c| (locked, c))
    });
    match { e }.nth(contour) {
        Some((false, c)) => Ok(c),
        Some(_) => Err(format!("contour {} belongs to a locked shape", contour)),
        None => Err(format!("no contour {}; there are {}", contour, count)),
    }
}

/// The segment nearest to `p`: contour, segment, `t` on it and distance.
pub fn nearest(l: &GlyphLayer, p: Pt) -> Option<(usize, usize, f32, f32)> {
    let mut best: Option<(usize, usize, f32, f32)> = None;
    for (ci, c) in l.all_contours().into_iter().enumerate() {
        for (si, s) in segments(c).iter().enumerate() {
            let steps = 48 * s.off.len().max(1);
            let mut a = point_on(c, s, 0.0);
            for k in 1..=steps {
                let b = point_on(c, s, k as f32 / steps as f32);
                let ab = b.sub(a);
                let len = ab.x * ab.x + ab.y * ab.y;
                let u = if len > 0.0 { (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len).clamp(0.0, 1.0) } else { 0.0 };
                let d = a.lerp(b, u).dist(p);
                if best.is_none_or(|x| d < x.3) {
                    best = Some((ci, si, ((k - 1) as f32 + u) / steps as f32, d));
                }
                a = b;
            }
        }
    }
    best.map(|(c, s, t, d)| (c, s, t.clamp(0.01, 0.99), d))
}

/// Drag the point at `t` of a segment by `by`. A curve bends by its handles and its ends stay;
/// a straight line moves with both its ends.
pub fn drag_segment(c: &mut Contour, segment: usize, t: f32, by: Pt) -> Result<(), String> {
    let all = segments(c);
    let s = all.get(segment).ok_or_else(|| format!("no segment {}; the contour has {}", segment, all.len()))?;
    let t = t.clamp(0.1, 0.9);
    match s.off.as_slice() {
        [] => {
            let turn = tangents(c);
            let mut moving = vec![s.from, s.to];
            for (end, step) in [(s.from, -1), (s.to, 1)] {
                moving.extend(beside(c, end, step).filter(|&k| !c.nodes[k].is_on_curve()));
            }
            moving.sort_unstable();
            moving.dedup();
            for &i in &moving {
                c.nodes[i].pt = c.nodes[i].pt.add(by);
            }
            let apart: Vec<_> = turn.into_iter().filter(|&(a, l, h)| ![a, l, h].iter().all(|i| moving.contains(i))).collect();
            keep_tangents(c, &apart);
        }
        [h, k] if c.nodes[*h].kind == NodeKind::OffCurveCubic => {
            // The least movement of the two handles that carries the point by `by`.
            let u = 1.0 - t;
            let d = 3.0 * t * u * (u * u + t * t);
            let (a, b) = (c.nodes[*h].pt.add(by.scale(u / d)), c.nodes[*k].pt.add(by.scale(t / d)));
            move_handle(c, *h, a, false);
            move_handle(c, *k, b, false);
        }
        off => {
            let along = t * off.len() as f32;
            let i = (along as usize).min(off.len() - 1);
            let u = (along - i as f32).clamp(0.2, 0.8);
            let to = c.nodes[off[i]].pt.add(by.scale(1.0 / (2.0 * u * (1.0 - u))));
            move_handle(c, off[i], to, false);
        }
    }
    Ok(())
}

/// Give a straight segment two handles on it, so that it can be bent.
pub fn curve_segment(l: &mut GlyphLayer, number: usize, segment: usize) -> Result<(), String> {
    let c = contour_mut(l, number)?;
    let from = segments(c).get(segment).map_or(0, |s| s.from);
    curve_line(c, segment)?;
    // The points after the new handles have new numbers.
    for s in l.sigma_trajectories.iter_mut().filter(|s| s.contour_idx == number && s.node_idx > from) {
        s.node_idx += 2;
    }
    Ok(())
}

fn curve_line(c: &mut Contour, segment: usize) -> Result<(), String> {
    let all = segments(c);
    let s = all.get(segment).ok_or_else(|| format!("no segment {}", segment))?;
    if !s.off.is_empty() {
        return Err(format!("segment {} is a curve already", segment));
    }
    let (a, b) = (c.nodes[s.from].pt, c.nodes[s.to].pt);
    let (h, k) = (a.lerp(b, 1.0 / 3.0), a.lerp(b, 2.0 / 3.0));
    c.nodes.insert(s.from + 1, crate::model::Node::off_cubic(h.x, h.y));
    c.nodes.insert(s.from + 2, crate::model::Node::off_cubic(k.x, k.y));
    Ok(())
}

/// Make the same change of structure in the drawing `key` of a glyph and in every other drawing
/// that corresponds to it point by point. Returns those that did not and were left alone.
pub fn on_drawings(g: &mut Glyph, key: &str, f: impl Fn(&mut GlyphLayer) -> Result<(), String>) -> Result<Vec<String>, String> {
    let base = g.layers.get(key).ok_or_else(|| format!("`{}` is not drawn in {}", g.name, key))?.clone();
    let mut main = base.clone();
    f(&mut main)?;
    let mut skipped = Vec::new();
    for (name, l) in g.layers.iter_mut().filter(|(n, _)| *n != key) {
        let mut new = l.clone();
        if crate::variations::can_interpolate(&base, l) && f(&mut new).is_ok() && crate::variations::can_interpolate(&main, &new) {
            *l = new;
        } else {
            skipped.push(name.clone());
        }
    }
    g.layers.insert(key.to_string(), main);
    Ok(skipped)
}

/// What to say after `on_drawings`.
pub fn skipped_note(g: &Glyph, skipped: &[String]) -> String {
    let mut out = String::new();
    if !skipped.is_empty() {
        out = format!("; did not match before, left alone: {}", skipped.join(", "));
    }
    if crate::effects::names_points(g) {
        out.push_str("; check the live filters, which name points by number");
    }
    out
}

/// What to say when an edit of the drawing `key` leaves others that no longer interpolate with it.
pub fn broken_note(before: &Glyph, after: &Glyph, key: &str) -> String {
    let fits = |g: &Glyph, other: &str| matches!((g.layers.get(key), g.layers.get(other)), (Some(a), Some(b)) if crate::variations::can_interpolate(a, b));
    let lost: Vec<&str> = after.layers.keys().filter(|n| *n != key && fits(before, n) && !fits(after, n)).map(String::as_str).collect();
    if lost.is_empty() {
        String::new()
    } else {
        format!("; {} no longer interpolates with {}", lost.join(", "), key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Node;

    fn on(x: f32, y: f32, kind: NodeKind) -> Node {
        Node::on(x, y, kind)
    }

    /// A curve into a smooth point, a curve out of it.
    fn wave() -> Contour {
        Contour::new(
            vec![
                on(0.0, 0.0, NodeKind::Corner),
                Node::off_cubic(0.0, 100.0),
                Node::off_cubic(100.0, 200.0),
                on(200.0, 200.0, NodeKind::Smooth),
                Node::off_cubic(300.0, 200.0),
                Node::off_cubic(400.0, 100.0),
                on(400.0, 0.0, NodeKind::Corner),
            ],
            true,
        )
    }

    fn in_line(c: &Contour, a: usize, o: usize, b: usize) -> bool {
        let (u, v) = (c.nodes[o].pt.sub(c.nodes[a].pt).norm(), c.nodes[b].pt.sub(c.nodes[o].pt).norm());
        (u.x * v.y - u.y * v.x).abs() < 1e-3 && u.x * v.x + u.y * v.y > 0.0
    }

    #[test]
    fn a_handle_of_a_smooth_point_turns_the_other_one() {
        let mut c = wave();
        move_handle(&mut c, 2, Pt::new(200.0, 100.0), false);
        assert!(in_line(&c, 2, 3, 4), "{:?}", c.nodes[4].pt);
        assert_eq!(c.nodes[4].pt.dist(c.nodes[3].pt).round(), 100.0);
        // Alt: the other handle stays and the point is a corner.
        let mut c = wave();
        move_handle(&mut c, 2, Pt::new(200.0, 100.0), true);
        assert_eq!((c.nodes[4].pt, c.nodes[3].kind), (Pt::new(300.0, 200.0), NodeKind::Corner));
    }

    #[test]
    fn beside_a_line_a_handle_slides_along_it_and_follows_it() {
        let mut c = Contour::new(vec![on(0.0, 0.0, NodeKind::Corner), on(100.0, 0.0, NodeKind::Smooth), Node::off_cubic(150.0, 0.0), Node::off_cubic(200.0, 50.0), on(200.0, 100.0, NodeKind::Corner)], true);
        assert_eq!(move_handle(&mut c, 2, Pt::new(180.0, 40.0), false), Pt::new(180.0, 0.0));
        // The far end of the line moves: the handle stays in line with it.
        let turn = tangents(&c);
        c.nodes[0].pt = Pt::new(0.0, -100.0);
        keep_tangents(&mut c, &turn);
        assert!(in_line(&c, 0, 1, 2));
    }

    #[test]
    fn a_dragged_segment_passes_where_it_was_pulled() {
        let l = GlyphLayer::new("R", 500.0, vec![crate::model::Element::outline("o", vec![wave()])]);
        let (ci, si, t, d) = nearest(&l, point_on(&wave(), &segments(&wave())[0], 0.4)).unwrap();
        assert!((ci, si) == (0, 0) && (t - 0.4).abs() < 0.03 && d < 0.1);
        let mut c = wave();
        // Both ends of the first segment are free of line constraints.
        let was = point_on(&c, &segments(&c)[0], 0.5);
        drag_segment(&mut c, 0, 0.5, Pt::new(20.0, -30.0)).unwrap();
        assert!(point_on(&c, &segments(&c)[0], 0.5).dist(was.add(Pt::new(20.0, -30.0))) < 0.1);
        assert!(in_line(&c, 2, 3, 4) && c.nodes[0].pt == Pt::new(0.0, 0.0) && c.nodes[3].pt == Pt::new(200.0, 200.0));
        let mut square = Contour::rect(0.0, 0.0, 100.0, 100.0);
        drag_segment(&mut square, 0, 0.5, Pt::new(-10.0, 0.0)).unwrap();
        assert_eq!((square.nodes[0].pt.x, square.nodes[1].pt.x, square.nodes[2].pt.x), (-10.0, -10.0, 100.0));
        curve_line(&mut square, 3).unwrap();
        assert_eq!(square.nodes.len(), 6);
        // A point's Sigma path stays with it when handles go in before it.
        let mut l = GlyphLayer::new("R", 500.0, vec![crate::model::Element::outline("o", vec![Contour::rect(0.0, 0.0, 100.0, 100.0)])]);
        l.sigma_trajectories.push(crate::model::SigmaTrajectory { contour_idx: 0, node_idx: 2, ctrl1_delta: Pt::new(1.0, 1.0), ctrl2_delta: None });
        curve_segment(&mut l, 0, 0).unwrap();
        assert_eq!(l.all_contours()[0].nodes[l.sigma_trajectories[0].node_idx].pt, Pt::new(100.0, 100.0));
    }

    #[test]
    fn moved_points_carry_handles_and_keep_smooth() {
        let mut c = wave();
        move_nodes(&mut c, &[3], Pt::new(0.0, 10.0));
        assert_eq!((c.nodes[2].pt, c.nodes[4].pt), (Pt::new(100.0, 210.0), Pt::new(300.0, 210.0)));
        // A handle moved with a far point still turns its partner.
        let mut c = wave();
        move_nodes(&mut c, &[2, 6], Pt::new(100.0, -100.0));
        assert!(in_line(&c, 2, 3, 4), "{:?}", c.nodes[4].pt);
        let mut c = wave();
        c.nodes[2].pt = Pt::new(200.0, 100.0);
        set_smooth(&mut c, 3, true).unwrap();
        assert!(in_line(&c, 2, 3, 4));
    }
}
