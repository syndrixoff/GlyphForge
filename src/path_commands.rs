//! Code Mode commands for drawing by hand: points, segments and paths by number.
//!
//! Contours and nodes count from 0, over the shapes that show. A command that changes the
//! structure of a path changes every drawing that matches, unless a master is named.

use crate::model::{FontProject, GlyphLayer, NodeKind, Pt};
use crate::path_edit as edit;
use crate::path_ops as ops;

pub const NAMES: [&str; 10] = ["list_points", "set_point", "drag_segment", "curve_segment", "break_path", "join_ends", "set_start_point", "extend_path", "align_points", "transform_points"];

/// The drawing a command names: a layer of the glyph (also one on its own axes) or a master.
fn key_of(p: &FontProject, glyph: &str, asked: Option<&String>) -> Result<String, String> {
    let g = p.glyphs.get(glyph).ok_or_else(|| format!("no glyph `{}`", glyph))?;
    let own = asked.filter(|k| g.layers.contains_key(*k)).cloned();
    let key = own.map_or_else(|| crate::codemode::master_arg(p, asked), Ok)?;
    if g.layers.contains_key(&key) { Ok(key) } else { Err(format!("`{}` is not drawn in {}", glyph, key)) }
}

/// Change the structure in every matching drawing, or in the named one. Returns what to add to
/// the report.
fn structure(p: &mut FontProject, glyph: &str, asked: Option<&String>, f: impl Fn(&mut GlyphLayer) -> Result<(), String>) -> Result<String, String> {
    let asked = asked.filter(|s| !s.is_empty() && *s != "*");
    let key = key_of(p, glyph, asked)?;
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph `{}`", glyph))?;
    if asked.is_some() {
        let before = g.clone();
        f(g.layers.get_mut(&key).ok_or_else(|| format!("`{}` is not drawn in {}", glyph, key))?)?;
        Ok(format!(" in {}{}", key, edit::broken_note(&before, g, &key)))
    } else {
        let skipped = edit::on_drawings(g, &key, f)?;
        Ok(edit::skipped_note(g, &skipped))
    }
}

fn number(args: &[String], i: usize, usage: &str) -> Result<usize, String> {
    args.get(i).and_then(|s| s.parse().ok()).ok_or_else(|| usage.to_string())
}

/// Points written as `0:1 0:3 2`: contour and node, a contour alone for all of it, or `all`.
fn picked(l: &GlyphLayer, text: &str) -> Result<Vec<(usize, usize)>, String> {
    let contours = l.all_contours();
    let whole = |n: usize| contours.get(n).map(|c| (0..c.nodes.len()).map(move |i| (n, i))).ok_or_else(|| format!("no contour {}; there are {}", n, contours.len()));
    let mut out = Vec::new();
    for word in text.split([' ', ';']).filter(|w| !w.is_empty()) {
        let bad = || format!("`{}` is not a point: write contour:node, a contour, or all", word);
        if word == "all" {
            for n in 0..contours.len() {
                out.extend(whole(n)?);
            }
        } else if let Some((c, i)) = word.split_once(':') {
            let (n, i): (usize, usize) = (c.parse().map_err(|_| bad())?, i.parse().map_err(|_| bad())?);
            if contours.get(n).is_none_or(|c| i >= c.nodes.len()) {
                return Err(format!("no node {} in contour {}", i, n));
            }
            out.push((n, i));
        } else {
            out.extend(whole(word.parse().map_err(|_| bad())?)?);
        }
    }
    out.sort_unstable();
    out.dedup();
    if out.is_empty() {
        return Err("name the points".into());
    }
    Ok(out)
}

/// Change the drawing of one master, and say which others no longer interpolate with it.
fn one(p: &mut FontProject, glyph: &str, asked: Option<&String>, f: impl FnOnce(&mut GlyphLayer) -> Result<String, String>) -> Result<String, String> {
    let key = key_of(p, glyph, asked)?;
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph `{}`", glyph))?;
    let before = g.clone();
    let said = f(g.layers.get_mut(&key).ok_or_else(|| format!("`{}` is not drawn in {}", glyph, key))?)?;
    Ok(format!("{} in {}{}", said, key, edit::broken_note(&before, g, &key)))
}

pub fn run(p: &mut FontProject, name: &str, args: &[String]) -> Result<Vec<String>, String> {
    let fail = |e: String| format!("{}: {}", name, e);
    let glyph = args.first().filter(|s| !s.is_empty()).ok_or_else(|| fail("name the glyph first".into()))?;
    let said = match name {
        "list_points" => return list(p, glyph, args.get(1)).map_err(fail),
        "set_point" => {
            let usage = "set_point requires (glyph, contour, node, \"smooth\" or \"corner\", master?)";
            let (contour, node) = (number(args, 1, usage)?, number(args, 2, usage)?);
            let on = match args.get(3).map(String::as_str) {
                Some("smooth") => true,
                Some("corner") => false,
                _ => return Err(usage.into()),
            };
            let note = structure(p, glyph, args.get(4), |l| edit::set_smooth(edit::contour_mut(l, contour)?, node, on)).map_err(fail)?;
            format!("set_point {}: contour {} node {} is {}{}", glyph, contour, node, if on { "smooth" } else { "a corner" }, note)
        }
        "drag_segment" => {
            let usage = "drag_segment requires (glyph, contour, segment, t, dx, dy, master?)";
            let (contour, segment) = (number(args, 1, usage)?, number(args, 2, usage)?);
            let value = |i: usize| args.get(i).and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite() && v.abs() < 1e5).ok_or(usage);
            let (t, by) = (value(3)?, crate::model::Pt::new(value(4)?, value(5)?));
            if !(0.0..=1.0).contains(&t) {
                return Err(usage.into());
            }
            let key = key_of(p, glyph, args.get(6)).map_err(fail)?;
            let l = p.glyphs.get_mut(glyph).and_then(|g| g.layers.get_mut(&key)).ok_or_else(|| fail("no such drawing".into()))?;
            edit::contour_mut(l, contour).and_then(|c| edit::drag_segment(c, segment, t, by)).map_err(fail)?;
            format!("drag_segment {} in {}: segment {} of contour {} pulled by {},{}", glyph, key, segment, contour, by.x, by.y)
        }
        "curve_segment" => {
            let usage = "curve_segment requires (glyph, contour, segment, master?)";
            let (contour, segment) = (number(args, 1, usage)?, number(args, 2, usage)?);
            let note = structure(p, glyph, args.get(3), |l| edit::curve_segment(l, contour, segment)).map_err(fail)?;
            format!("curve_segment {}: segment {} of contour {} has two handles{}", glyph, segment, contour, note)
        }
        "break_path" => {
            let usage = "break_path requires (glyph, contour, node, master?)";
            let (contour, node) = (number(args, 1, usage)?, number(args, 2, usage)?);
            let note = structure(p, glyph, args.get(3), |l| ops::break_at(l, contour, node)).map_err(fail)?;
            format!("break_path {}: contour {} broken at node {}{}", glyph, contour, node, note)
        }
        "set_start_point" => {
            let usage = "set_start_point requires (glyph, contour, node, master?)";
            let (contour, node) = (number(args, 1, usage)?, number(args, 2, usage)?);
            let note = structure(p, glyph, args.get(3), |l| ops::set_start(l, contour, node)).map_err(fail)?;
            format!("set_start_point {}: contour {} starts at what was node {}{}", glyph, contour, node, note)
        }
        "join_ends" => {
            let usage = "join_ends requires (glyph, contour, node, other_contour, other_node, master?)";
            let a = (number(args, 1, usage)?, number(args, 2, usage)?);
            let b = (number(args, 3, usage)?, number(args, 4, usage)?);
            // Whether the two ends are one place is read once, so that all masters agree.
            let key = key_of(p, glyph, args.get(5).filter(|s| !s.is_empty() && *s != "*")).map_err(fail)?;
            let l = &p.glyphs[glyph.as_str()].layers[&key];
            let at = |x: (usize, usize)| edit::contour(l, x.0).and_then(|c| c.nodes.get(x.1)).map(|n| n.pt);
            let merge = matches!((at(a), at(b)), (Some(u), Some(v)) if u.dist(v) < 1.0);
            let note = structure(p, glyph, args.get(5), |l| ops::join(l, a, b, merge)).map_err(fail)?;
            format!("join_ends {}: {}:{} and {}:{} {}{}", glyph, a.0, a.1, b.0, b.1, if merge { "are one point" } else { "joined by a line" }, note)
        }
        "extend_path" => {
            let usage = "extend_path requires (glyph, contour, path, master?)";
            let contour = number(args, 1, usage)?;
            let path = args.get(2).ok_or_else(|| usage.to_string())?;
            one(p, glyph, args.get(3), |l| ops::extend(l, contour, path).map(|()| format!("extend_path {}: contour {} has more segments", glyph, contour))).map_err(fail)?
        }
        "align_points" => {
            let usage = "align_points requires (glyph, points, how, master?)";
            let (points, how) = (args.get(1).ok_or(usage)?, args.get(2).ok_or(usage)?);
            one(p, glyph, args.get(3), |l| ops::align(l, &picked(l, points)?, how).map(|n| format!("align_points {}: {} points {}", glyph, n, how))).map_err(fail)?
        }
        "transform_points" => {
            let usage = "transform_points requires (glyph, points, scale_x, scale_y, degrees, master?)";
            let points = args.get(1).ok_or(usage)?;
            let value = |i: usize| args.get(i).and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite() && v.abs() < 1e4).ok_or(usage);
            let (sx, sy, degrees) = (value(2)?, value(3)?, value(4)?);
            one(p, glyph, args.get(5), |l| {
                let picked = picked(l, points)?;
                let b = ops::bounds(l, &picked).ok_or("no such points")?;
                let centre = Pt::new((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0);
                ops::transform(l, &picked, centre, sx, sy, degrees)?;
                let note = if sx * sy < 0.0 { ", mirrored in one master only: the others still face the other way," } else { "" };
                Ok(format!("transform_points {}: {} nodes about {},{}{}", glyph, picked.len(), centre.x, centre.y, note))
            })
            .map_err(fail)?
        }
        _ => return Err(format!("unknown command `{}`", name)),
    };
    Ok(vec![said])
}

fn list(p: &FontProject, glyph: &str, asked: Option<&String>) -> Result<Vec<String>, String> {
    let key = key_of(p, glyph, asked)?;
    let l = &p.glyphs[glyph].layers[&key];
    let mut out = vec![format!("{} in {}:", glyph, key)];
    for (i, c) in l.all_contours().into_iter().enumerate() {
        out.push(format!("contour {} ({}, {} segments)", i, if c.closed { "closed" } else { "open" }, edit::segments(c).len()));
        for (k, n) in c.nodes.iter().enumerate() {
            let kind = match n.kind {
                NodeKind::Corner => "corner",
                NodeKind::Smooth => "smooth",
                NodeKind::Genius => "genius",
                NodeKind::OffCurveCubic => "handle",
                NodeKind::OffCurveQuad => "quadratic handle",
            };
            out.push(format!("  node {} {},{} {}", k, n.pt.x, n.pt.y, kind));
        }
    }
    if out.len() == 1 {
        out.push("no contours".into());
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::codemode::execute_script;
    use crate::model::{Contour, Element, FontProject, Glyph, GlyphLayer, Node, NodeKind, Pt};

    /// A curve into a smooth point, a curve out of it, in two masters.
    pub(crate) fn font() -> FontProject {
        let mut p = FontProject::new("Path");
        p.glyphs.clear();
        let mut g = Glyph::new("a", Some(0x61));
        for (m, w) in [("Regular", 0.0), ("Black", 40.0)] {
            let c = Contour::new(
                vec![
                    Node::on(0.0 - w, 0.0, NodeKind::Corner),
                    Node::off_cubic(0.0 - w, 100.0),
                    Node::off_cubic(100.0, 200.0),
                    Node::on(200.0, 200.0, NodeKind::Smooth),
                    Node::off_cubic(300.0, 200.0),
                    Node::off_cubic(400.0 + w, 100.0),
                    Node::on(400.0 + w, 0.0, NodeKind::Corner),
                ],
                true,
            );
            g.layers.insert(m.into(), GlyphLayer::new(m, 500.0, vec![Element::outline("o", vec![c])]));
        }
        p.glyphs.insert("a".into(), g);
        p
    }

    pub(crate) fn nodes(p: &FontProject, m: &str) -> Vec<Node> {
        p.glyphs["a"].layers[m].all_contours()[0].nodes.clone()
    }

    #[test]
    fn smooth_points_stay_smooth_from_code_mode() {
        let mut p = font();
        p.masters.retain(|m| m.name == "Regular" || m.name == "Black");
        let r = execute_script(&mut p, "move_point(a, 0, 2, 200, 100, Regular)\nlist_points(a, Regular)");
        assert!(r.error.is_none(), "{:?}", r.error);
        assert_eq!(nodes(&p, "Regular")[4].pt, Pt::new(200.0, 300.0));
        assert_eq!(nodes(&p, "Black")[4].pt, Pt::new(300.0, 200.0));
        assert!(r.logs.iter().any(|l| l.contains("node 4 200,300 handle")), "{:?}", r.logs);
        // A corner first, and the handle moves alone; both masters take the kind.
        let r = execute_script(&mut p, "set_point(a, 0, 3, corner)\nmove_point(a, 0, 2, 100, 200, Regular)");
        assert!(r.error.is_none(), "{:?}", r.error);
        assert_eq!((nodes(&p, "Regular")[4].pt, nodes(&p, "Black")[3].kind), (Pt::new(200.0, 300.0), NodeKind::Corner));
    }

    #[test]
    fn paths_are_broken_joined_and_points_lined_up_from_code_mode() {
        let mut p = font();
        let r = execute_script(&mut p, "break_path(a, 0, 3)\nextend_path(a, 0, \"L 250 300\", Regular)");
        assert!(r.error.is_none(), "{:?}", r.error);
        assert!(r.logs.iter().any(|l| l.contains("Black no longer interpolates with Regular")), "{:?}", r.logs);
        assert_eq!((nodes(&p, "Black").len(), nodes(&p, "Regular").len()), (8, 9));
        let mut p = font();
        let r = execute_script(&mut p, "break_path(a, 0, 3)\njoin_ends(a, 0, 0, 0, 7)\nset_start_point(a, 0, 3)");
        assert!(r.error.is_none(), "{:?}", r.error);
        for m in ["Regular", "Black"] {
            assert_eq!(nodes(&p, m).len(), 7);
        }
        let r = execute_script(&mut p, "align_points(a, 0, top, Regular)\ntransform_points(a, all, 0.5, 0.5, 0, Regular)");
        assert!(r.error.is_none(), "{:?}", r.error);
        assert!(execute_script(&mut p, "align_points(a, 0:99, top)").error.unwrap().contains("no node 99"));
    }

    #[test]
    fn segments_are_bent_and_dragged_from_code_mode() {
        let mut p = font();
        let r = execute_script(&mut p, "drag_segment(a, 0, 0, 0.5, -20, 10, Regular)");
        assert!(r.error.is_none(), "{:?}", r.error);
        assert!(nodes(&p, "Regular")[1].pt != Pt::new(0.0, 100.0) && nodes(&p, "Black")[1].pt == Pt::new(-40.0, 100.0));
        // The third segment closes the shape with a straight line.
        let r = execute_script(&mut p, "curve_segment(a, 0, 2)");
        assert!(r.error.is_none(), "{:?}", r.error);
        assert_eq!((nodes(&p, "Regular").len(), nodes(&p, "Black").len()), (9, 9));
        assert!(execute_script(&mut p, "curve_segment(a, 0, 2)").error.unwrap().contains("curve already"));
    }
}
