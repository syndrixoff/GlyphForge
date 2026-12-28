//! The sketch layer: pencil lines behind the glyph, kept with the project and never exported.
//! Freehand points become smooth curves, and a sketch can be turned into outlines.

use crate::boolean::{contour_segments, union_contours, Seg};
use crate::model::{Contour, Element, FontProject, GlyphLayer, Node, NodeKind, Pt, Stroke};

/// The segments of a contour that may be open.
pub(crate) fn segments(c: &Contour) -> Vec<Seg> {
    if c.closed {
        return contour_segments(c);
    }
    let on = |n: &Node| n.is_on_curve();
    let (Some(first), Some(last)) = (c.nodes.iter().position(on), c.nodes.iter().rposition(on)) else { return Vec::new() };
    let mut s = contour_segments(&Contour::new(c.nodes[first..=last].to_vec(), false));
    // Without the line that would close it. Points on the same spot make no segment, so the
    // nodes cannot be counted for this.
    if c.nodes[first].pt != c.nodes[last].pt {
        s.pop();
    }
    s
}

fn pt(p: (f64, f64)) -> Pt {
    Pt::new(p.0 as f32, p.1 as f32)
}

fn angle(a: Pt, b: Pt) -> f32 {
    (a.x * b.x + a.y * b.y).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Points at even distances along a polyline.
fn resample(p: &[Pt], step: f32) -> Vec<Pt> {
    let mut out = vec![p[0]];
    let mut left = step;
    for w in p.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        while a.dist(b) >= left {
            a = a.lerp(b, left / a.dist(b).max(1e-6));
            out.push(a);
            left = step;
        }
        left -= a.dist(b);
    }
    let end = p[p.len() - 1];
    if out.len() > 1 && out[out.len() - 1].dist(end) < step * 0.5 {
        out.pop();
    }
    out.push(end);
    out
}

/// A freehand line as curves. `smooth` goes from 0 (close to the hand) to 100. A line that comes
/// back to its start is closed.
pub fn freehand(points: &[Pt], smooth: f32, upm: f32) -> Option<Contour> {
    let k = smooth.clamp(0.0, 100.0) / 100.0;
    let step = upm / 200.0;
    let mut raw = points.to_vec();
    raw.dedup_by(|a, b| a.dist(*b) < 0.01);
    let length: f32 = raw.windows(2).map(|w| w[0].dist(w[1])).sum();
    if raw.len() < 2 || length < step {
        return None;
    }
    let closed = raw.len() > 3 && length > upm * 0.2 && raw[0].dist(raw[raw.len() - 1]) < (upm * 0.05).min(length * 0.15);
    if closed {
        raw.push(raw[0]);
    }
    let mut p = resample(&raw, step);
    let n = p.len();
    // Sharp turns stay sharp.
    let reach = 5usize;
    let turn: Vec<f32> = (0..n).map(|i| if i < reach || i + reach >= n { 0.0 } else { angle(p[i].sub(p[i - reach]).norm(), p[i + reach].sub(p[i]).norm()) }).collect();
    let mut marks: Vec<usize> = (0..n).filter(|&i| turn[i] > 50.0 && (1..=reach).all(|k| turn[i] > turn[i.saturating_sub(k)] && turn[i] >= turn[(i + k).min(n - 1)])).collect();
    marks.insert(0, 0);
    marks.push(n - 1);
    for _ in 0..(k * 12.0).round() as usize {
        let old = p.clone();
        (1..n - 1).filter(|i| marks.binary_search(i).is_err()).for_each(|i| p[i] = old[i].lerp(old[i - 1].lerp(old[i + 1], 0.5), 0.5));
    }
    let tol = upm * (0.0015 + 0.0085 * k);
    let r = reach.min(n - 1);
    let (first, last) = (p[r].sub(p[0]).norm(), p[n - 1 - r].sub(p[n - 1]).norm());
    let round = closed && angle(first, last.scale(-1.0)) < 50.0;
    let joint = first.sub(last).norm();
    let mut nodes = vec![Node::on(p[0].x, p[0].y, if round { NodeKind::Smooth } else { NodeKind::Corner })];
    for w in marks.windows(2) {
        let part = &p[w[0]..=w[1]];
        let r = reach.min(part.len() - 1);
        let t0 = if round && w[0] == 0 { joint } else { part[r].sub(part[0]).norm() };
        let t1 = if round && w[1] == n - 1 { joint.scale(-1.0) } else { part[part.len() - 1 - r].sub(part[part.len() - 1]).norm() };
        crate::trace::fit(part, t0, t1, tol, 7, &mut nodes);
    }
    if closed {
        nodes.pop();
    }
    nodes.iter_mut().for_each(|n| n.pt = Pt::new(n.pt.x.round(), n.pt.y.round()));
    (nodes.len() > 1).then(|| Contour::new(nodes, closed))
}

/// The two sides and the round ends of a run of segments without corners.
fn capsule(run: &[Seg], half: f32) -> Contour {
    let straight = run.iter().all(|s| matches!(s, Seg::Line(..))) && run.len() == 1;
    let count = if straight { 1 } else { 16 };
    let mut line: Vec<(Pt, Pt)> = Vec::new();
    for (i, s) in run.iter().enumerate() {
        for k in usize::from(i > 0)..=count {
            let t = k as f64 / count as f64;
            // Handles of no length have no direction at the very end.
            let d = [t, t.clamp(0.02, 0.98)].into_iter().map(|t| pt(s.tangent(t))).find(|d| d.len() > 1e-6).map_or(Pt::new(1.0, 0.0), |d| d.norm());
            line.push((pt(s.eval(t)), d));
        }
    }
    let side = |sign: f32| line.iter().map(|(p, d)| Pt::new(p.x - d.y * half * sign, p.y + d.x * half * sign)).collect::<Vec<Pt>>();
    let (left, mut right) = (side(1.0), side(-1.0));
    right.reverse();
    let ((a, da), (b, db)) = (line[0], line[line.len() - 1]);
    let tol = (half * 0.01).clamp(0.3, 1.5);
    let mut nodes = Vec::new();
    // Half a circle around `c`, from the current point in direction `d` and back.
    let cap = |nodes: &mut Vec<Node>, c: Pt, d: Pt| {
        let (d, s) = (d.scale(half), Pt::new(-d.y * half, d.x * half));
        const K: f32 = 0.552_285;
        let tip = c.add(d);
        for (q, kind) in [
            (c.add(s).add(d.scale(K)), NodeKind::OffCurveCubic),
            (tip.add(s.scale(K)), NodeKind::OffCurveCubic),
            (tip, NodeKind::Smooth),
            (tip.sub(s.scale(K)), NodeKind::OffCurveCubic),
            (c.sub(s).add(d.scale(K)), NodeKind::OffCurveCubic),
            (c.sub(s), NodeKind::Smooth),
        ] {
            nodes.push(Node { kind, ..Node::on(q.x, q.y, NodeKind::Smooth) });
        }
    };
    crate::trace::fit(&left, da, db.scale(-1.0), tol, 8, &mut nodes);
    cap(&mut nodes, b, db);
    crate::trace::fit(&right, db.scale(-1.0), da, tol, 8, &mut nodes);
    cap(&mut nodes, a, da.scale(-1.0));
    nodes.iter_mut().filter(|n| n.kind == NodeKind::Corner).for_each(|n| n.kind = NodeKind::Smooth);
    Contour::new(nodes, true)
}

/// The shape a stroke covers: a line of its width with round ends and corners. A closed line
/// without a width is a shape itself, an open one covers nothing.
pub fn shape(s: &Stroke) -> Vec<Contour> {
    if s.width <= 0.0 {
        return if s.line.closed { vec![s.line.clone()] } else { Vec::new() };
    }
    let segs = segments(&s.line);
    let mut runs: Vec<Vec<Seg>> = Vec::new();
    for seg in segs {
        let corner = runs.last().and_then(|r| r.last()).is_none_or(|l| angle(pt(l.tangent(0.99)).norm(), pt(seg.tangent(0.01)).norm()) > 12.0);
        match runs.last_mut().filter(|_| !corner) {
            Some(r) => r.push(seg),
            None => runs.push(vec![seg]),
        }
    }
    let all: Vec<Contour> = runs.iter().map(|r| capsule(r, s.width / 2.0)).collect();
    union_contours(&all).unwrap_or(all)
}

/// Add the shapes of the sketch to the outlines of the layer.
pub fn to_outline(l: &mut GlyphLayer) -> usize {
    let parts: Vec<Vec<Contour>> = l.sketch.iter().map(shape).collect();
    // Pencil lines join where they cross; closed thin lines keep their holes.
    let lines: Vec<Contour> = l.sketch.iter().zip(&parts).filter(|(s, _)| s.width > 0.0).flat_map(|(_, p)| p.clone()).collect();
    let mut all = union_contours(&lines).unwrap_or(lines);
    let mut thin: Vec<Contour> = l.sketch.iter().zip(&parts).filter(|(s, _)| s.width <= 0.0).flat_map(|(_, p)| p.clone()).collect();
    let clockwise = l.all_contours().iter().map(|c| crate::geometry::signed_area(c)).sum::<f32>() < 0.0;
    for set in [&mut all, &mut thin] {
        crate::contour_ops::correct_direction(set, clockwise);
    }
    all.append(&mut thin);
    all.iter_mut().flat_map(|c| &mut c.nodes).for_each(|n| n.pt = Pt::new(n.pt.x.round(), n.pt.y.round()));
    let n = all.len();
    if n > 0 {
        l.elements.push(Element::outline("Sketch", all));
    }
    n
}

/// Nearest stroke to a point and how far it is.
pub fn nearest(sketch: &[Stroke], at: Pt) -> Option<(usize, f32)> {
    let far = |s: &Stroke| {
        let p = crate::geometry::flatten_contour(&s.line, 12);
        p.windows(2)
            .map(|w| {
                let d = w[1].sub(w[0]);
                let t = if d.len() < 1e-6 { 0.0 } else { (((at.x - w[0].x) * d.x + (at.y - w[0].y) * d.y) / (d.len() * d.len())).clamp(0.0, 1.0) };
                w[0].lerp(w[1], t).dist(at)
            })
            .fold(f32::MAX, f32::min)
    };
    sketch.iter().enumerate().map(|(i, s)| (i, (far(s) - s.width / 2.0).max(0.0))).min_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
}

/// `40 M 0 0 L 100 700`: the width and the line, as typed in the action.
pub fn text(s: &Stroke) -> String {
    let n = |v: f32| ((v * 100.0).round() / 100.0).to_string();
    let mut out = n(s.width);
    if let Some(first) = s.line.nodes.iter().find(|n| n.is_on_curve()) {
        out += &format!(" M {} {}", n(first.pt.x), n(first.pt.y));
    }
    for seg in segments(&s.line) {
        let (cmd, pts) = match seg {
            Seg::Line(_, b) => ("L", vec![b]),
            Seg::Quad(_, q, b) => ("Q", vec![q, b]),
            Seg::Cubic(_, a, b, c) => ("C", vec![a, b, c]),
        };
        out += &format!(" {} {}", cmd, pts.iter().map(|p| format!("{} {}", n(p.0 as f32), n(p.1 as f32))).collect::<Vec<_>>().join(" "));
    }
    if s.line.closed {
        out += " Z";
    }
    out
}

/// Run one of the "Sketch" actions. `in=Bold` picks a master; otherwise it is the default one.
pub fn run_action(p: &mut FontProject, id: &str, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    let master = words.iter().find_map(|w| w.strip_prefix("in=")).map_or_else(|| p.default_master_name(), |m| m.replace('_', " "));
    let master = p.masters.iter().map(|m| &m.name).find(|n| n.replace('_', " ") == master).cloned().ok_or_else(|| format!("no master named `{}`", master))?;
    let words: Vec<&str> = words.iter().filter(|w| !w.starts_with("in=")).copied().collect();
    let upm = p.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm);
    let new = if id == "sketch_line" {
        let (width, line) = words.split_first().ok_or("the width is missing")?;
        let width = width.parse::<f32>().ok().filter(|w| (0.0..=upm).contains(w)).ok_or_else(|| format!("`{}` is not a width", width))?;
        let lines = if line.first().is_some_and(|w| w.starts_with('M')) {
            crate::contour_ops::parse_path(&line.join(" "))?
        } else {
            let point = |w: &&str| w.split_once(',').and_then(|(x, y)| Some(Pt::new(x.parse().ok()?, y.parse().ok()?))).filter(|p: &Pt| p.x.abs() < 1e5 && p.y.abs() < 1e5).ok_or_else(|| format!("`{}` is not a point: write x,y", w));
            let points = line.iter().map(point).collect::<Result<Vec<Pt>, String>>()?;
            freehand(&points, 40.0, upm).into_iter().collect()
        };
        if lines.is_empty() {
            return Err("give a path such as `M 0 0 L 100 700`, or points x,y along the line".into());
        }
        lines.into_iter().map(|line| Stroke { line, width }).collect()
    } else {
        Vec::new()
    };
    let missing: Vec<&String> = glyphs.iter().filter(|g| !p.glyphs.get(*g).is_some_and(|g| g.layers.contains_key(&master))).collect();
    if let (1, [g]) = (glyphs.len(), &missing[..]) {
        return Err(format!("`{}` is not drawn in {}", g, master));
    }
    let mut done = 0;
    for name in glyphs {
        let own = p.glyphs.get(name).and_then(|g| g.layers.get(&master)).filter(|_| id == "sketch_from_outline").map(|l| crate::ttf_compiler::resolved_layer_contours(p, l, &master, 0));
        let Some(l) = p.glyphs.get_mut(name).and_then(|g| g.layers.get_mut(&master)) else { continue };
        done += match id {
            "sketch_line" => {
                l.sketch.extend(new.iter().cloned());
                new.len()
            }
            "sketch_from_outline" => {
                let lines = own.unwrap_or_default();
                l.sketch.extend(lines.iter().map(|c| Stroke { line: c.clone(), width: 0.0 }));
                lines.len()
            }
            "sketch_to_outline" => to_outline(l),
            _ => std::mem::take(&mut l.sketch).len(),
        };
    }
    if done == 0 && glyphs.len() == 1 && id == "sketch_to_outline" {
        return Err("the sketch has no line with a width and no closed line".into());
    }
    Ok(format!("{}: {} line{}", crate::actions::find(id).map_or(id, |a| a.title), done, if done == 1 { "" } else { "s" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::filled_area;
    use crate::model::Glyph;

    #[test]
    fn an_open_line_with_a_repeated_point_stays_open() {
        let on = |x, y| Node::on(x, y, NodeKind::Corner);
        let c = Contour::new(vec![on(0.0, 0.0), on(0.0, 90.0), on(50.0, 90.0), on(50.0, 90.0)], false);
        let s = segments(&c);
        assert!(s.len() == 2 && s[1].end() == (50.0, 90.0), "{s:?}");
        let ring = Contour::new(vec![on(0.0, 0.0), on(0.0, 90.0), on(50.0, 90.0), on(0.0, 0.0)], false);
        assert_eq!(segments(&ring).len(), 3);
    }

    fn font() -> FontProject {
        let mut p = FontProject::new("S");
        p.set_single_master("Regular", 400.0, Default::default());
        let mut g = Glyph::new("a", Some(0x61));
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 600.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, 100.0, 100.0)])]));
        p.glyphs.insert("a".into(), g);
        p
    }

    #[test]
    fn a_shaky_hand_gives_few_smooth_nodes_and_keeps_corners() {
        let shake = |i: usize| if i % 2 == 0 { 2.0 } else { -2.0 };
        let ring: Vec<Pt> = (0..=88).map(|i| (i as f32 * 4.0).to_radians()).enumerate().map(|(i, a)| Pt::new((300.0 + shake(i)) * a.cos(), (300.0 + shake(i)) * a.sin())).collect();
        let c = freehand(&ring, 50.0, 1000.0).unwrap();
        assert!(c.closed && c.nodes.len() <= 24, "{}", c.nodes.len());
        assert!((filled_area(&[c], 2.0) / (std::f64::consts::PI * 90000.0) - 1.0).abs() < 0.03);
        let ell: Vec<Pt> = (0..40).map(|i| Pt::new(0.0, 700.0 - i as f32 * 17.5)).chain((0..30).map(|i| Pt::new(i as f32 * 15.0, 0.0))).collect();
        let c = freehand(&ell, 50.0, 1000.0).unwrap();
        assert!(!c.closed);
        assert_eq!(c.nodes.iter().filter(|n| n.is_on_curve()).count(), 3, "{:?}", c.nodes);
        assert!(c.nodes[c.nodes.len() / 2].pt.len() < 12.0);
        assert!(freehand(&[Pt::new(1.0, 1.0)], 0.0, 1000.0).is_none());
    }

    #[test]
    fn strokes_cover_the_area_of_a_round_pen() {
        let area = |line: &str, width: f32| {
            let s = Stroke { line: crate::contour_ops::parse_path(line).unwrap().remove(0), width };
            filled_area(&shape(&s), 1.0)
        };
        let ends = std::f64::consts::PI * 50.0 * 50.0;
        let close = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 0.01, "{} {}", a, b);
        close(area("M 0 0 L 0 700", 100.0), 70000.0 + ends);
        // A corner is round outside: a quarter of the pen, and the lines share a square.
        close(area("M 0 700 L 0 0 L 400 0", 100.0), 110000.0 - 2500.0 + ends * 1.25);
        // A ring: closed, with a hole.
        let k = 552.285 * 0.3;
        let ring = format!("M 300 0 C 300 {k} {k} 300 0 300 C -{k} 300 -300 {k} -300 0 C -300 -{k} -{k} -300 0 -300 C {k} -300 300 -{k} 300 0 Z");
        close(area(&ring, 100.0), std::f64::consts::PI * (350.0f64.powi(2) - 250.0f64.powi(2)));
        assert_eq!(area("M 0 0 L 100 0", 0.0), 0.0);
        close(area("M 0 0 L 100 0 L 100 100 L 0 100 Z", 0.0), 10000.0);
    }

    #[test]
    fn sketches_are_saved_but_never_exported() {
        let mut p = font();
        let a = ["a".to_string()];
        let plain = crate::ttf_compiler::compile_static_ttf(&p, "Regular");
        let mut run = |id: &str, text: &str| crate::actions::run(&mut p, id, text, &a).map(|_| p.clone());
        run("sketch_line", "80 M 300 0 C 300 200 500 300 500 700").unwrap();
        run("sketch_line", "0 0,0 0,300 300,300 300,0 0,0").unwrap();
        assert!(run("sketch_line", "80 1,2").is_err() && run("sketch_line", "x M 0 0 L 1 1").is_err() && run("sketch_line", "5 in=Nope 0,0 9,9").is_err());
        let q = run("sketch_from_outline", "").unwrap();
        let sketch = &q.glyphs["a"].layers["Regular"].sketch;
        assert_eq!(sketch.len(), 3);
        assert_eq!(text(&sketch[0]), "80 M 300 0 C 300 200 500 300 500 700");
        assert!(sketch[1].line.closed);
        assert_eq!(crate::ttf_compiler::compile_static_ttf(&q, "Regular").len(), plain.len());
        assert_eq!(crate::project_io::project_from_str(&crate::project_io::project_to_string(&q)).unwrap().glyphs, q.glyphs);
        // The other source formats keep it as their background layer.
        let dir = std::env::temp_dir().join(format!("glyphforge_sketch_{}", std::process::id()));
        for name in ["s.ufo", "s.glyphs", "s.designspace"] {
            let _ = std::fs::create_dir_all(&dir);
            crate::formats_io::save_source(&q, "Regular", &dir.join(name)).unwrap();
            let back = crate::formats_io::open_any(&dir.join(name)).unwrap();
            let got: Vec<String> = back.glyphs["a"].layers.values().next().unwrap().sketch.iter().map(text).collect();
            assert_eq!(got, sketch.iter().map(text).collect::<Vec<_>>(), "{}", name);
        }
        let _ = std::fs::remove_dir_all(&dir);
        let mut run = |id: &str, text: &str| crate::actions::run(&mut p, id, text, &a).map(|_| p.clone());
        let q = run("move", "10 0").unwrap();
        assert_eq!(q.glyphs["a"].layers["Regular"].sketch[0].line.nodes[0].pt, Pt::new(310.0, 0.0));
        let q = run("sketch_to_outline", "").unwrap();
        assert_eq!(q.glyphs["a"].layers["Regular"].elements.len(), 2);
        let q = run("sketch_clear", "").unwrap();
        assert!(q.glyphs["a"].layers["Regular"].sketch.is_empty());
        assert!(run("sketch_to_outline", "").is_err());
    }
}
