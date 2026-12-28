//! Changes to how paths are put together: break at a point, join ends, the start point, more
//! segments on an open path; and lining up and transforming picked points.
//!
//! Contours count from 0 over the shapes that show, nodes from 0 within their contour.

use crate::model::{Contour, GlyphLayer, Node, NodeKind, Pt};
use crate::path_edit as edit;

/// The shape and the place in it of contour number `n`.
pub fn locate(l: &GlyphLayer, n: usize) -> Result<(usize, usize), String> {
    let mut left = n;
    for (ei, e) in l.elements.iter().enumerate().filter(|(_, e)| e.visible) {
        if left < e.contours.len() {
            return if e.locked { Err(format!("contour {} belongs to a locked shape", n)) } else { Ok((ei, left)) };
        }
        left -= e.contours.len();
    }
    Err(format!("no contour {}; there are {}", n, l.all_contours().len()))
}

/// The number of the contour `ci` of the shape `ei`.
pub fn number_of(l: &GlyphLayer, ei: usize, ci: usize) -> usize {
    l.elements.iter().take(ei).filter(|e| e.visible).map(|e| e.contours.len()).sum::<usize>() + ci
}

fn end_of(c: &Contour, node: usize) -> bool {
    !c.closed && (node == 0 || node + 1 == c.nodes.len()) && c.nodes.get(node).is_some_and(Node::is_on_curve)
}

/// Whether `node` of contour `n` is an end of an open contour.
pub fn is_end(l: &GlyphLayer, n: usize, node: usize) -> bool {
    edit::contour(l, n).is_some_and(|c| end_of(c, node))
}

/// Point paths of Sigma to where their points went; `None` drops the path.
fn renumber(l: &mut GlyphLayer, f: impl Fn(usize, usize) -> Option<(usize, usize)>) {
    l.sigma_trajectories.retain_mut(|s| match f(s.contour_idx, s.node_idx) {
        Some((c, n)) => {
            (s.contour_idx, s.node_idx) = (c, n);
            true
        }
        None => false,
    });
}

fn point<'a>(c: &'a Contour, node: usize) -> Result<&'a Node, String> {
    c.nodes.get(node).filter(|n| n.is_on_curve()).ok_or_else(|| format!("node {} is not a point on the curve", node))
}

/// Cut a path at a point: a closed one opens there, an open one falls in two.
pub fn break_at(l: &mut GlyphLayer, n: usize, node: usize) -> Result<(), String> {
    let (ei, ci) = locate(l, n)?;
    let c = &mut l.elements[ei].contours[ci];
    point(c, node)?;
    let len = c.nodes.len();
    if c.closed {
        c.nodes.rotate_left(node);
        let mut last = c.nodes[0].clone();
        (c.nodes[0].kind, last.kind) = (NodeKind::Corner, NodeKind::Corner);
        // A name belongs to one point.
        last.name = None;
        c.nodes.push(last);
        c.closed = false;
        renumber(l, |k, i| Some((k, if k == n { (i + len - node) % len } else { i })));
    } else {
        if node == 0 || node + 1 == len {
            return Err(format!("node {} is an end of the path already", node));
        }
        c.nodes[node].kind = NodeKind::Corner;
        let mut tail = c.nodes[node..].to_vec();
        tail[0].name = None;
        c.nodes.truncate(node + 1);
        l.elements[ei].contours.insert(ci + 1, Contour::new(tail, false));
        renumber(l, |k, i| Some(match k {
            k if k == n && i > node => (n + 1, i - node),
            k if k > n => (k + 1, i),
            k => (k, i),
        }));
    }
    Ok(())
}

/// Make `node` the first point of its contour. An open path can only start at one of its ends,
/// so asking for the other end turns it around.
pub fn set_start(l: &mut GlyphLayer, n: usize, node: usize) -> Result<(), String> {
    let (ei, ci) = locate(l, n)?;
    let c = &mut l.elements[ei].contours[ci];
    point(c, node)?;
    let len = c.nodes.len();
    if c.closed {
        c.nodes.rotate_left(node);
        renumber(l, |k, i| Some((k, if k == n { (i + len - node) % len } else { i })));
    } else if node + 1 == len {
        c.nodes.reverse();
        renumber(l, |k, i| Some((k, if k == n { len - 1 - i } else { i })));
    } else if node != 0 {
        return Err("an open path starts at one of its ends".into());
    }
    Ok(())
}

/// Join two ends of open paths, or close one path. With `merge` the two points become one,
/// half way between them; without it a straight line goes from one to the other.
pub fn join(l: &mut GlyphLayer, a: (usize, usize), b: (usize, usize), merge: bool) -> Result<(), String> {
    for (n, node) in [a, b] {
        let (ei, ci) = locate(l, n)?;
        if !end_of(&l.elements[ei].contours[ci], node) {
            return Err(format!("node {} of contour {} is not an end of an open path", node, n));
        }
    }
    let ((ea, ca), (eb, cb)) = (locate(l, a.0)?, locate(l, b.0)?);
    if a.0 == b.0 {
        if a.1 == b.1 {
            return Err("name two different ends".into());
        }
        let c = &mut l.elements[ea].contours[ca];
        let last = c.nodes.len() - 1;
        if merge {
            let (p, q) = (c.nodes[0].pt, c.nodes[last].pt);
            let mid = p.lerp(q, 0.5);
            edit::move_nodes(c, &[0], mid.sub(p));
            edit::move_nodes(c, &[last], mid.sub(q));
            c.nodes.pop();
            c.nodes[0].kind = NodeKind::Corner;
            renumber(l, |k, i| (k != a.0 || i != last).then_some((k, i)));
        }
        l.elements[ea].contours[ca].closed = true;
        return Ok(());
    }
    if ea != eb {
        return Err("the two paths belong to different shapes".into());
    }
    // The first path ends at the joint and the second starts there.
    let mut head = l.elements[ea].contours[ca].clone();
    let mut tail = l.elements[eb].contours[cb].clone();
    let (turn_head, turn_tail) = (head.nodes.len() > 1 && a.1 == 0, b.1 != 0);
    let (hn, tn) = (head.nodes.len(), tail.nodes.len());
    if turn_head {
        head.nodes.reverse();
    }
    if turn_tail {
        tail.nodes.reverse();
    }
    let end = hn - 1;
    if merge {
        let (p, q) = (head.nodes[end].pt, tail.nodes[0].pt);
        let mid = p.lerp(q, 0.5);
        edit::move_nodes(&mut head, &[end], mid.sub(p));
        edit::move_nodes(&mut tail, &[0], mid.sub(q));
        head.nodes[end].kind = NodeKind::Corner;
        tail.nodes.remove(0);
    } else {
        head.nodes[end].kind = NodeKind::Corner;
        tail.nodes[0].kind = NodeKind::Corner;
    }
    head.nodes.extend(tail.nodes);
    l.elements[ea].contours[ca] = head;
    l.elements[ea].contours.remove(cb);
    let joined = a.0 - usize::from(b.0 < a.0);
    let shift = usize::from(!merge);
    renumber(l, |k, i| {
        if k == a.0 {
            Some((joined, if turn_head { hn - 1 - i } else { i }))
        } else if k == b.0 {
            let i = if turn_tail { tn - 1 - i } else { i };
            // A merged point keeps the first path's.
            if i == 0 && merge { None } else { Some((joined, hn - 1 + i + shift)) }
        } else {
            Some((k - usize::from(k > b.0), i))
        }
    });
    Ok(())
}

/// Add segments to the end of an open path: `path` is what follows an `M` at that end, such as
/// `L 100 0 C 150 0 200 50 200 100`, and `Z` closes the path.
pub fn extend(l: &mut GlyphLayer, n: usize, path: &str) -> Result<(), String> {
    let (ei, ci) = locate(l, n)?;
    let c = &mut l.elements[ei].contours[ci];
    if c.closed {
        return Err(format!("contour {} is closed", n));
    }
    let end = c.nodes.last().ok_or("the path has no points")?.pt;
    if path.contains(['M', 'm']) {
        return Err("give the segments that follow the end, without another M".into());
    }
    // `Z` is read here: the parser would rework a closed path as a whole shape of its own.
    let (path, close) = match path.trim_end().strip_suffix(['Z', 'z']) {
        Some(rest) => (rest, true),
        None => (path, false),
    };
    let mut more = crate::contour_ops::parse_path(&format!("M {} {} {}", end.x, end.y, path))?;
    if close && more.is_empty() && path.trim().is_empty() {
        c.closed = true;
        return Ok(());
    }
    if more.len() != 1 || more[0].nodes.len() < 2 {
        return Err("give the segments that follow the end, without another M".into());
    }
    let mut more = more.remove(0);
    if close {
        // The path closes onto its own start, not onto the point added above.
        if c.nodes[0].pt.dist(more.nodes[more.nodes.len() - 1].pt) < 1e-3 && more.nodes[more.nodes.len() - 1].is_on_curve() {
            more.nodes.pop();
        }
        c.closed = true;
    }
    c.nodes.extend(more.nodes.into_iter().skip(1));
    Ok(())
}

/// Ways to line points up.
pub const ALIGN: [&str; 8] = ["left", "center", "right", "top", "middle", "bottom", "across", "down"];

/// Line up the picked points, or with `across` and `down` space them evenly. Handles picked
/// along with points follow their points.
pub fn align(l: &mut GlyphLayer, picked: &[(usize, usize)], how: &str) -> Result<usize, String> {
    if !ALIGN.contains(&how) {
        return Err(format!("say one of {}", ALIGN.join(", ")));
    }
    let x_axis = matches!(how, "left" | "center" | "right" | "across");
    let along = |p: Pt| if x_axis { p.x } else { p.y };
    let mut points: Vec<(usize, usize, f32)> = Vec::new();
    for &(n, i) in picked {
        let (ei, ci) = locate(l, n)?;
        let node = l.elements[ei].contours[ci].nodes.get(i).ok_or_else(|| format!("no node {} in contour {}", i, n))?;
        if node.is_on_curve() {
            points.push((n, i, along(node.pt)));
        }
    }
    let spread = matches!(how, "across" | "down");
    let need = if spread { 3 } else { 2 };
    if points.len() < need {
        return Err(format!("pick at least {} points on the curve", need));
    }
    points.sort_by(|a, b| a.2.total_cmp(&b.2));
    let (low, high) = (points[0].2, points[points.len() - 1].2);
    let last = (points.len() - 1) as f32;
    let goal = |k: usize| match how {
        "left" | "bottom" => low,
        "right" | "top" => high,
        "center" | "middle" => ((low + high) / 2.0).round(),
        _ => (low + (high - low) * k as f32 / last).round(),
    };
    let moves: Vec<(usize, usize, Pt)> = points.iter().enumerate().map(|(k, &(n, i, v))| (n, i, if x_axis { Pt::new(goal(k) - v, 0.0) } else { Pt::new(0.0, goal(k) - v) })).collect();
    each_contour(l, picked, |c, n, _| {
        let own: Vec<_> = moves.iter().filter(|m| m.0 == n).collect();
        edit::shift_nodes(c, &own.iter().map(|m| m.1).collect::<Vec<_>>(), &own.iter().map(|m| m.2).collect::<Vec<_>>());
    })?;
    Ok(points.len())
}

fn each_contour(l: &mut GlyphLayer, picked: &[(usize, usize)], mut f: impl FnMut(&mut Contour, usize, &[usize])) -> Result<(), String> {
    let mut numbers: Vec<usize> = picked.iter().map(|p| p.0).collect();
    numbers.sort_unstable();
    numbers.dedup();
    for n in numbers {
        let own: Vec<usize> = picked.iter().filter(|p| p.0 == n).map(|p| p.1).collect();
        f(edit::contour_mut(l, n)?, n, &own);
    }
    Ok(())
}

/// Left, bottom, right and top of the picked points.
pub fn bounds(l: &GlyphLayer, picked: &[(usize, usize)]) -> Option<(f32, f32, f32, f32)> {
    let mut b: Option<(f32, f32, f32, f32)> = None;
    for &(n, i) in picked {
        let p = edit::contour(l, n)?.nodes.get(i)?.pt;
        b = Some(b.map_or((p.x, p.y, p.x, p.y), |b| (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y))));
    }
    b
}

/// Scale by `sx`, `sy` and then turn by `degrees` counter-clockwise about `about`, the picked
/// points only. A mirrored whole contour keeps its direction.
pub fn transform(l: &mut GlyphLayer, picked: &[(usize, usize)], about: Pt, sx: f32, sy: f32, degrees: f32) -> Result<(), String> {
    for &(n, i) in picked {
        if edit::contour(l, n).and_then(|c| c.nodes.get(i)).is_none() {
            return Err(format!("no node {} in contour {}", i, n));
        }
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let map = |p: Pt| {
        let (x, y) = ((p.x - about.x) * sx, (p.y - about.y) * sy);
        Pt::new((about.x + x * cos - y * sin).round(), (about.y + x * sin + y * cos).round())
    };
    let mut mirrored = Vec::new();
    each_contour(l, picked, |c, n, own| {
        edit::map_points(c, own, map);
        if sx * sy < 0.0 && own.len() == c.nodes.len() {
            mirrored.push(n);
        }
    })?;
    for n in mirrored {
        let len = edit::contour(l, n).map_or(0, |c| c.nodes.len());
        let closed = edit::contour(l, n).is_some_and(|c| c.closed);
        if let Ok(c) = edit::contour_mut(l, n) {
            c.nodes.reverse();
            if closed {
                // The start point stays the start point.
                c.nodes.rotate_right(1);
            }
        }
        renumber(l, |k, i| Some((k, if k != n { i } else if closed { (len - i) % len } else { len - 1 - i })));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Element, SigmaTrajectory};

    fn layer(contours: Vec<Contour>) -> GlyphLayer {
        GlyphLayer::new("R", 500.0, vec![Element::outline("o", contours)])
    }

    fn square() -> Contour {
        Contour::rect(0.0, 0.0, 100.0, 100.0)
    }

    fn sigma(l: &mut GlyphLayer, contour: usize, node: usize) {
        l.sigma_trajectories.push(SigmaTrajectory { contour_idx: contour, node_idx: node, ctrl1_delta: Pt::new(1.0, 1.0), ctrl2_delta: None });
    }

    fn marked(l: &GlyphLayer) -> Pt {
        let s = &l.sigma_trajectories[0];
        l.all_contours()[s.contour_idx].nodes[s.node_idx].pt
    }

    fn pts(c: &Contour) -> Vec<(f32, f32)> {
        c.nodes.iter().map(|n| (n.pt.x, n.pt.y)).collect()
    }

    #[test]
    fn a_path_is_broken_joined_and_started_elsewhere() {
        let mut l = layer(vec![square(), square()]);
        sigma(&mut l, 0, 3);
        break_at(&mut l, 0, 2).unwrap();
        let c = l.all_contours()[0].clone();
        assert!(!c.closed && c.nodes.len() == 5 && c.nodes[0].pt == c.nodes[4].pt);
        assert_eq!(marked(&l), Pt::new(100.0, 0.0));
        // In two, then together again.
        break_at(&mut l, 0, 2).unwrap();
        assert_eq!((l.all_contours().len(), l.all_contours()[1].nodes.len(), marked(&l)), (3, 3, Pt::new(100.0, 0.0)));
        join(&mut l, (1, 0), (0, 2), true).unwrap();
        assert_eq!((l.all_contours().len(), l.all_contours()[0].nodes.len(), marked(&l)), (2, 5, Pt::new(100.0, 0.0)));
        join(&mut l, (0, 0), (0, 4), true).unwrap();
        assert!(l.all_contours()[0].closed && l.all_contours()[0].nodes.len() == 4);
        set_start(&mut l, 0, 3).unwrap();
        assert_eq!(marked(&l), Pt::new(100.0, 0.0));
        assert!(break_at(&mut l, 0, 9).is_err() && join(&mut l, (0, 0), (1, 0), false).is_err());
    }

    #[test]
    fn ends_apart_get_a_line_and_open_paths_grow() {
        let open = |x: f32| Contour::new(vec![Node::on(x, 0.0, NodeKind::Corner), Node::on(x + 10.0, 0.0, NodeKind::Corner)], false);
        for (a, b, expect) in [((0, 1), (1, 0), [0.0, 10.0, 50.0, 60.0]), ((0, 0), (1, 1), [10.0, 0.0, 60.0, 50.0])] {
            let mut l = layer(vec![open(0.0), open(50.0)]);
            sigma(&mut l, 1, b.1);
            let was = marked(&l);
            join(&mut l, a, b, false).unwrap();
            assert_eq!((pts(l.all_contours()[0]).iter().map(|p| p.0).collect::<Vec<_>>(), marked(&l)), (expect.to_vec(), was));
        }
        let mut l = layer(vec![open(0.0)]);
        set_start(&mut l, 0, 1).unwrap();
        assert_eq!(pts(l.all_contours()[0]), [(10.0, 0.0), (0.0, 0.0)]);
        extend(&mut l, 0, "L 0 40 C 5 60 15 60 20 40 Z").unwrap();
        let c = l.all_contours()[0];
        assert!(c.closed && c.nodes.len() == 6 && c.nodes[0].pt == Pt::new(10.0, 0.0), "{:?}", pts(c));
        assert!(extend(&mut l, 0, "L 1 1").is_err());
    }

    #[test]
    fn points_line_up_and_transform() {
        let mut l = layer(vec![Contour::new([(0.0, 0.0), (10.0, 5.0), (90.0, 9.0), (100.0, 40.0)].iter().map(|p| Node::on(p.0, p.1, NodeKind::Corner)).collect(), true)]);
        let all = [(0, 0), (0, 1), (0, 2), (0, 3)];
        assert_eq!(align(&mut l, &all, "across").unwrap(), 4);
        assert_eq!(pts(l.all_contours()[0]).iter().map(|p| p.0).collect::<Vec<_>>(), [0.0, 33.0, 67.0, 100.0]);
        align(&mut l, &all[..3], "top").unwrap();
        assert_eq!(pts(l.all_contours()[0])[..3].iter().map(|p| p.1).collect::<Vec<_>>(), [9.0, 9.0, 9.0]);
        assert!(align(&mut l, &all[..1], "left").is_err() && align(&mut l, &all, "up").is_err());
        let mut l = layer(vec![square()]);
        sigma(&mut l, 0, 1);
        transform(&mut l, &all, Pt::new(50.0, 50.0), -1.0, 1.0, 0.0).unwrap();
        // Mirrored: the same direction round, the same point first.
        assert_eq!(pts(l.all_contours()[0]), [(100.0, 0.0), (0.0, 0.0), (0.0, 100.0), (100.0, 100.0)]);
        assert_eq!(marked(&l), Pt::new(100.0, 100.0));
        transform(&mut l, &all, Pt::new(0.0, 0.0), 1.0, 2.0, 90.0).unwrap();
        assert_eq!(bounds(&l, &all), Some((-200.0, 0.0, 0.0, 100.0)));
    }

    #[test]
    fn whole_contours_move_without_bending_and_open_is_not_closed() {
        // A handle one degree off its line stays so when everything moves.
        let near = Contour::new(vec![Node::on(0.0, 0.0, NodeKind::Corner), Node::on(100.0, 0.0, NodeKind::Smooth), Node::off_cubic(200.0, 2.0), Node::off_cubic(300.0, 100.0), Node::on(300.0, 200.0, NodeKind::Corner)], true);
        let mut c = near.clone();
        edit::move_nodes(&mut c, &[0, 1, 4], Pt::new(10.0, 0.0));
        assert_eq!(c.nodes[2].pt, Pt::new(210.0, 2.0));
        let mut c = near.clone();
        edit::map_points(&mut c, &[0, 1, 2, 3, 4], |p| Pt::new(p.x * 2.0, p.y));
        assert_eq!(c.nodes[2].pt, Pt::new(400.0, 2.0));
        let (a, mut b) = (layer(vec![square()]), layer(vec![square()]));
        b.elements[0].contours[0].closed = false;
        assert!(!crate::variations::can_interpolate(&a, &b));
        // `Z` alone closes, and with more segments the earlier points stay as they are.
        let mut l = layer(vec![Contour::new(vec![Node::on(0.0, 0.0, NodeKind::Corner), Node::on(50.0, 0.0, NodeKind::Corner)], false)]);
        extend(&mut l, 0, "L 50 50 Z").unwrap();
        assert_eq!(pts(l.all_contours()[0]), [(0.0, 0.0), (50.0, 0.0), (50.0, 50.0)]);
        l.elements[0].contours[0].closed = false;
        assert!(extend(&mut l, 0, "M 1 1 L 2 2").is_err());
        extend(&mut l, 0, "Z").unwrap();
        assert!(l.all_contours()[0].closed);
    }
}
