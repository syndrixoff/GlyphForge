//! What a point could line up with while it is moved: edges and centres of other contours, the
//! stem widths the glyph already has, the middle between its neighbours, and the direction in
//! which a neighbouring curve or line arrives.

use crate::geometry::flatten_contour;
use crate::model::{Contour, FontProject, GlyphLayer, Pt};

/// Element, contour and node.
pub type At = (usize, usize, usize);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum On {
    X(f32),
    Y(f32),
    /// A line through `from` in this direction.
    Line(Pt),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Near {
    pub what: &'static str,
    /// The coordinate, or for a width that width, or an angle in degrees.
    pub value: f32,
    pub on: On,
    /// Where the guide starts; it ends at the point.
    pub from: Pt,
}

impl Near {
    pub fn label(&self) -> String {
        let v = format!("{:.1}", self.value);
        format!("{} {}{}", self.what, v.trim_end_matches(".0"), if matches!(self.on, On::Line(_)) { "°" } else { "" })
    }

    fn off(&self, p: Pt) -> f32 {
        match self.on {
            On::X(x) => (p.x - x).abs(),
            On::Y(y) => (p.y - y).abs(),
            On::Line(d) => (p.sub(self.from).x * d.y - p.sub(self.from).y * d.x).abs(),
        }
    }

    /// The place on the guide next to `p`.
    pub fn place(&self, p: Pt) -> Pt {
        match self.on {
            On::X(x) => Pt::new(x, p.y),
            On::Y(y) => Pt::new(p.x, y),
            On::Line(d) => {
                let v = p.sub(self.from);
                self.from.add(d.scale(v.x * d.x + v.y * d.y))
            }
        }
    }
}

/// Everything around a point that stays where it is while the point moves.
#[derive(Debug, Clone, Default)]
pub struct Field {
    /// Lower left and upper right corner of the other contours.
    boxes: Vec<(Pt, Pt)>,
    pieces: Vec<(Pt, Pt)>,
    /// Widths of the vertical and of the horizontal stems.
    stems: [Vec<f32>; 2],
    /// For both ways: do upward sides begin the ink?
    begins: [bool; 2],
    /// Starts and directions.
    lines: Vec<(Pt, Pt)>,
    advance: f32,
    /// Places given beside the outlines.
    pub also: Vec<Near>,
}

fn swap(p: Pt) -> Pt {
    Pt::new(p.y, p.x)
}

/// Where a horizontal line at `y` crosses the pieces, with the way they go. `slack` lets it meet
/// a piece that ends just above or below.
fn crossings(pieces: &[(Pt, Pt)], y: f32, slack: f32) -> Vec<(f32, bool)> {
    let mut out: Vec<(f32, bool)> = pieces
        .iter()
        .filter(|(a, b)| a.y != b.y && y >= a.y.min(b.y) - slack && y <= a.y.max(b.y) + slack)
        .map(|(a, b)| (a.lerp(*b, ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0)).x, b.y > a.y))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Widths that stay the same over some height, as in straight stems, or are the thickest or
/// thinnest there, as in bowls.
fn widths(pieces: &[(Pt, Pt)], em: f32) -> Vec<f32> {
    let (lo, hi) = pieces.iter().flat_map(|p| [p.0.y, p.1.y]).fold((f32::MAX, f32::MIN), |r, y| (r.0.min(y), r.1.max(y)));
    let step = em / 100.0;
    let mut found: Vec<(f32, usize)> = Vec::new();
    // Runs of the row before: from, width, and the change of width up to it.
    let mut before: Vec<(f32, f32, Option<f32>)> = Vec::new();
    for k in 0..(((hi - lo) / step).max(0.0) as usize).min(2000) {
        // Off the round numbers, where points lie.
        let row = crossings(pieces, lo + (k as f32 + 0.437) * step, 0.0);
        let (mut turns, mut runs) = (0, Vec::new());
        for w in row.windows(2) {
            turns += if w[0].1 { 1 } else { -1 };
            let width = w[1].0 - w[0].0;
            if turns == 0 || width < em / 200.0 || width > em * 0.3 {
                continue;
            }
            let last = before.iter().find(|b| (b.1 - width).abs() < em / 300.0 && (b.0 - w[0].0).abs() < step * 2.0);
            let change = last.map(|b| width - b.1);
            if let Some((was, d0, d1)) = last.and_then(|b| Some((b.1, b.2?, change?))) {
                if d0 * d1 <= 0.0 || d0.abs().max(d1.abs()) < em / 5000.0 {
                    match found.iter_mut().find(|f| (f.0 - was).abs() < em / 500.0) {
                        Some(f) => f.1 += 1,
                        None => found.push((was, 1)),
                    }
                }
            }
            runs.push((w[0].0, width, change));
        }
        before = runs;
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    found.into_iter().take(6).map(|f| (f.0 * 10.0).round() / 10.0).collect()
}

/// Do upward sides begin the ink, seen from the left? The outer contours decide.
fn up_begins(pieces: &[(Pt, Pt)]) -> bool {
    pieces.iter().map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>() < 0.0
}

impl Field {
    /// The surroundings of an anchor: no point of the outlines moves with it. `slope` is how far
    /// x goes with each unit of height in a slanted design.
    pub fn for_anchor(project: &FontProject, layer: &GlyphLayer, key: &str, name: &str, slope: f32) -> Field {
        let mut f = Field::new(project, layer, key, (usize::MAX, 0, 0), &[]);
        f.stems = Default::default();
        let all = f.boxes.iter().copied().reduce(|a, b| (Pt::new(a.0.x.min(b.0.x), a.0.y.min(b.0.y)), Pt::new(a.1.x.max(b.1.x), a.1.y.max(b.1.y))));
        if let Some((lo, hi)) = all {
            let mid = lo.lerp(hi, 0.5);
            if slope.abs() > 1e-3 {
                f.also.push(Near { what: "centre, slanted", value: slope.atan().to_degrees(), on: On::Line(Pt::new(slope, 1.0).norm()), from: mid });
            } else if f.boxes.len() > 1 {
                f.also.push(Near { what: "centre", value: mid.x, on: On::X(mid.x), from: mid });
            }
        }
        for a in layer.anchors.iter().filter(|a| a.name != name) {
            f.also.push(Near { what: "anchor", value: a.pt.x, on: On::X(a.pt.x), from: a.pt });
            f.also.push(Near { what: "anchor", value: a.pt.y, on: On::Y(a.pt.y), from: a.pt });
        }
        for y in crate::parts::usual_heights(project, name, key) {
            f.also.push(Near { what: "as in other glyphs", value: y, on: On::Y(y), from: Pt::new(0.0, y) });
        }
        f
    }

    /// The surroundings of the node `drag` in a layer. `moving` are the nodes that go with it.
    pub fn new(project: &FontProject, layer: &GlyphLayer, key: &str, drag: At, moving: &[At]) -> Field {
        let em = project.master(key).map_or(1000.0, |m| m.metrics.upm).max(16.0);
        let goes = |e: usize, c: usize, n: usize| (e, c, n) == drag || moving.contains(&(e, c, n));
        let mut f = Field { advance: layer.advance_width, ..Default::default() };
        let mut whole: Vec<(Pt, Pt)> = Vec::new();
        let mut add_box = |c: &Contour| f.boxes.extend(c.bounds().map(|b| (Pt::new(b.0, b.1), Pt::new(b.2, b.3))));
        let sides = |c: &Contour| {
            let p = flatten_contour(c, 12);
            let n = if c.closed { p.len() } else { p.len().saturating_sub(1) };
            (0..n).map(|i| (p[i], p[(i + 1) % p.len()])).collect::<Vec<_>>()
        };
        for (ei, e) in layer.elements.iter().enumerate().filter(|(_, e)| e.visible) {
            for (ci, c) in e.contours.iter().enumerate() {
                if c.closed {
                    whole.extend(sides(c));
                }
                let n = c.nodes.len();
                if !(0..n).any(|i| goes(ei, ci, i)) {
                    add_box(c);
                    f.pieces.extend(sides(c));
                    continue;
                }
                // Only the segments that stay.
                let on: Vec<usize> = (0..n).filter(|i| c.nodes[*i].is_on_curve()).collect();
                for (k, a) in on.iter().enumerate() {
                    let b = on[(k + 1) % on.len()];
                    if !c.closed && b <= *a {
                        continue;
                    }
                    let steps = (b + n - a) % n;
                    let ids: Vec<usize> = (0..=if steps == 0 { n } else { steps }).map(|i| (a + i) % n).collect();
                    if !ids.iter().any(|i| goes(ei, ci, *i)) {
                        f.pieces.extend(sides(&Contour::new(ids.iter().map(|i| c.nodes[*i].clone()).collect(), false)));
                    }
                }
            }
        }
        let parts = GlyphLayer { elements: layer.elements.iter().filter(|e| e.component_ref.is_some()).map(|e| crate::model::Element { contours: Vec::new(), ..e.clone() }).collect(), ..layer.clone() };
        for c in crate::ttf_compiler::resolved_layer_contours(project, &parts, key, 0).iter() {
            add_box(c);
            f.pieces.extend(sides(c));
            whole.extend(sides(c));
        }
        let turned: Vec<(Pt, Pt)> = whole.iter().map(|(a, b)| (swap(*a), swap(*b))).collect();
        f.stems = [widths(&whole, em), widths(&turned, em)];
        f.begins = [up_begins(&whole), up_begins(&turned)];
        // A neighbour that stays, and the way its other side arrives there.
        let Some(c) = layer.elements.get(drag.0).and_then(|e| e.contours.get(drag.1)) else { return f };
        let n = c.nodes.len() as i64;
        for way in [-1i64, 1] {
            let id = |k: i64| {
                let i = drag.2 as i64 + way * k;
                if c.closed { Some(i.rem_euclid(n) as usize) } else { usize::try_from(i).ok().filter(|i| (*i as i64) < n) }
            };
            let (Some(a), Some(p)) = (id(1).filter(|_| n > 2), id(2)) else { continue };
            let dir = c.nodes[a].pt.sub(c.nodes[p].pt);
            if c.nodes[a].is_on_curve() && !goes(drag.0, drag.1, a) && !goes(drag.0, drag.1, p) && dir.len() > 0.5 {
                f.lines.push((c.nodes[a].pt, dir.norm()));
            }
        }
        f
    }

    /// What lies within `reach` of `p`, nearest first.
    pub fn near(&self, p: Pt, reach: f32) -> Vec<Near> {
        let mut out = Vec::new();
        for turned in [false, true] {
            let s = |q: Pt| if turned { swap(q) } else { q };
            let on = |v: f32| if turned { On::Y(v) } else { On::X(v) };
            let q = s(p);
            for (a, b) in self.boxes.iter().map(|b| (s(b.0), s(b.1))) {
                let mid = (a.x + b.x) / 2.0;
                // The guide runs along the contour it belongs to.
                let from = |x: f32| s(Pt::new(x, if (q.y - a.y).abs() > (q.y - b.y).abs() { a.y } else { b.y }));
                out.extend([("edge", a.x), ("edge", b.x), ("centre", mid)].map(|(what, x)| Near { what, value: x, on: on(x), from: from(x) }));
            }
            if !turned && self.advance > 0.0 {
                let x = self.advance / 2.0;
                out.push(Near { what: "middle of the width", value: x, on: On::X(x), from: Pt::new(x, 0.0) });
            }
            let pieces: Vec<(Pt, Pt)> = self.pieces.iter().map(|b| (s(b.0), s(b.1))).collect();
            let row = crossings(&pieces, q.y, reach.max(1.0));
            let left = row.iter().rev().find(|r| r.0 < q.x - reach);
            let right = row.iter().find(|r| r.0 > q.x + reach);
            // A stem goes from its edge into the ink, not over the white beside it.
            let begins = self.begins[turned as usize];
            let into = [left.filter(|l| l.1 == begins).map(|l| (l.0, 1.0)), right.filter(|r| r.1 != begins).map(|r| (r.0, -1.0))];
            for w in &self.stems[turned as usize] {
                for (x, way) in into.into_iter().flatten() {
                    out.push(Near { what: "stem", value: *w, on: on(x + w * way), from: s(Pt::new(x, q.y)) });
                }
            }
            if let (Some(l), Some(r)) = (left.map(|l| l.0), right.map(|r| r.0)) {
                out.push(Near { what: "halfway", value: (r - l) / 2.0, on: on((l + r) / 2.0), from: s(Pt::new(l, q.y)) });
            }
        }
        for (from, dir) in &self.lines {
            let v = p.sub(*from);
            if v.x * dir.x + v.y * dir.y > reach {
                out.push(Near { what: "tangent", value: dir.y.atan2(dir.x).to_degrees(), on: On::Line(*dir), from: *from });
            }
        }
        out.extend(self.also.iter().cloned());
        out.retain(|n| n.off(p) <= reach);
        out.sort_by(|a, b| a.off(p).total_cmp(&b.off(p)));
        // The same place for the same reason is said once.
        let mut kept: Vec<Near> = Vec::new();
        for n in out {
            if !kept.iter().any(|k| k.what == n.what && k.on == n.on) {
                kept.push(n);
            }
        }
        kept
    }

    /// Where the point goes, and why. `at` is where it would go without this, when that is a
    /// place of its own on x or y. A tangent is kept, and x or y with it where both fit.
    pub fn snap(&self, p: Pt, at: (Option<f32>, Option<f32>), reach: f32, tangents: bool) -> (Pt, Vec<Near>) {
        let all = self.near(p, reach);
        let closer = |n: &&Near, v: f32, own: Option<f32>| own.is_none_or(|o| n.off(p) <= (o - v).abs());
        let x = all.iter().find(|n| matches!(n.on, On::X(_))).filter(|n| closer(n, p.x, at.0));
        let y = all.iter().find(|n| matches!(n.on, On::Y(_))).filter(|n| closer(n, p.y, at.1));
        let vx = x.map_or(at.0, |n| Some(n.place(p).x));
        let vy = y.map_or(at.1, |n| Some(n.place(p).y));
        let line = all.iter().filter(|n| matches!(n.on, On::Line(_)) && tangents).find(|n| n.off(p) <= reach);
        if let Some(l) = line {
            let On::Line(d) = l.on else { unreachable!() };
            let on_x = vx.filter(|_| d.x.abs() > 0.05).map(|x| Pt::new(x, l.from.y + (x - l.from.x) * d.y / d.x));
            let on_y = vy.filter(|_| d.y.abs() > 0.05).map(|y| Pt::new(l.from.x + (y - l.from.y) * d.x / d.y, y));
            for (to, other) in [(on_x, x), (on_y, y)] {
                if let Some(to) = to.filter(|t| t.dist(p) <= reach * 1.5) {
                    return (to, other.into_iter().chain([l]).cloned().collect());
                }
            }
            return (l.place(p), vec![l.clone()]);
        }
        (Pt::new(vx.unwrap_or(p.x), vy.unwrap_or(p.y)), x.into_iter().chain(y).cloned().collect())
    }
}

/// The contour and node as they are counted in Code Mode: over the drawn contours of a layer.
fn find(layer: &GlyphLayer, contour: usize, node: usize) -> Result<At, String> {
    let all = layer.elements.iter().enumerate().filter(|(_, e)| e.visible).flat_map(|(i, e)| (0..e.contours.len()).map(move |c| (i, c)));
    let count = all.clone().count();
    let (e, c) = all.clone().nth(contour).ok_or_else(|| format!("contour {} is not there: the glyph has {}", contour, count))?;
    let n = layer.elements[e].contours[c].nodes.len();
    if node < n { Ok((e, c, node)) } else { Err(format!("node {} is not there: contour {} has {}", node, contour, n)) }
}

/// The handles beside an on-curve node, which go where it goes.
pub fn handles(c: &Contour, i: usize) -> Vec<usize> {
    let n = c.nodes.len();
    if !c.nodes.get(i).is_some_and(|n| n.is_on_curve()) {
        return Vec::new();
    }
    let ends = |j: &usize| *j != i && (c.closed || j.abs_diff(i) == 1);
    let mut out: Vec<usize> = [(i + n - 1) % n, (i + 1) % n].into_iter().filter(ends).filter(|j| !c.nodes[*j].is_on_curve()).collect();
    out.dedup();
    out
}

/// Code Mode `suggest`: the places near a point, as text.
pub fn report(project: &FontProject, glyph: &str, key: &str, contour: usize, node: usize, to: Option<Pt>, reach: f32) -> Result<Vec<String>, String> {
    let g = project.glyphs.get(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    let l = g.layers.get(key).ok_or_else(|| format!("no layer `{}` in `{}`", key, glyph))?;
    let at = find(l, contour, node)?;
    let c = &l.elements[at.0].contours[at.1];
    let moving: Vec<At> = handles(c, node).into_iter().map(|i| (at.0, at.1, i)).collect();
    let now = to.unwrap_or(c.nodes[node].pt);
    let near = Field::new(project, l, key, at, &moving).near(now, reach);
    let r = |v: f32| (v * 10.0).round() / 10.0;
    let mut out = vec![format!("contour {} node {} at {},{}: {} place(s) within {}", contour, node, r(now.x), r(now.y), near.len(), reach)];
    out.extend(near.iter().map(|n| {
        let to = n.place(now);
        format!("{},{}  {}, from {},{}", r(to.x), r(to.y), n.label(), r(n.from.x), r(n.from.y))
    }));
    Ok(out)
}

/// Code Mode `move_point`: a node goes to a place, its handles with it.
pub fn move_point(layer: &mut GlyphLayer, contour: usize, node: usize, to: Pt) -> Result<Pt, String> {
    let at = find(layer, contour, node)?;
    let c = &mut layer.elements[at.0].contours[at.1];
    let was = c.nodes[node].pt;
    if c.nodes[node].is_on_curve() {
        crate::path_edit::move_nodes(c, &[node], to.sub(was));
    } else {
        crate::path_edit::move_handle(c, node, to, false);
    }
    Ok(was)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Element, Glyph, Node, NodeKind};

    fn font(contours: Vec<Contour>) -> FontProject {
        let mut p = FontProject::new("Near");
        p.glyphs.clear();
        let mut g = Glyph::new("a", Some(0x61));
        for m in ["Thin", "Regular", "Black"] {
            g.layers.insert(m.into(), GlyphLayer::new(m, 900.0, vec![Element::outline("o", contours.clone())]));
        }
        p.glyphs.insert("a".into(), g);
        p
    }

    fn field(p: &FontProject, at: At) -> Field {
        Field::new(p, &p.glyphs["a"].layers["Regular"], "Regular", at, &[])
    }

    fn said(n: &[Near]) -> Vec<String> {
        n.iter().map(|n| n.label()).collect()
    }

    #[test]
    fn edges_centres_stems_and_the_middle_are_offered() {
        // Two stems of 90 and a third whose right side is being moved.
        let p = font(vec![Contour::rect(100.0, 0.0, 190.0, 700.0), Contour::rect(500.0, 0.0, 590.0, 500.0), Contour::rect(300.0, 0.0, 420.0, 700.0)]);
        let f = field(&p, (0, 2, 2));
        assert_eq!(f.stems[0], [90.0, 120.0]);
        // 300 + 90 is the width of the others.
        let near = f.near(Pt::new(386.0, 300.0), 8.0);
        assert_eq!(said(&near), ["stem 90"]);
        assert_eq!((near[0].place(Pt::new(386.0, 300.0)).x, near[0].from), (390.0, Pt::new(300.0, 300.0)));
        // Edge and centre of the second stem, from its far end; on y the top of it.
        let near = f.near(Pt::new(547.0, 495.0), 6.0);
        assert!(said(&near).contains(&"centre 545".to_string()) && said(&near).contains(&"edge 500".to_string()), "{:?}", near);
        assert_eq!(near.iter().find(|n| n.what == "centre").unwrap().from, Pt::new(545.0, 0.0));
        // Midway between the sides that stay, 300 and 500.
        assert!(said(&f.near(Pt::new(401.0, 300.0), 3.0)).contains(&"halfway 100".to_string()));
        // Its own contour has no part in it, and far off there is nothing.
        assert!(f.near(Pt::new(700.0, 900.0), 5.0).is_empty());
        assert_eq!(f.snap(Pt::new(386.0, 495.0), (None, None), 8.0, true).0, Pt::new(390.0, 500.0));
        // A nearer place of the glyph itself wins.
        assert_eq!(f.snap(Pt::new(386.0, 300.0), (Some(385.0), None), 8.0, true).0.x, 386.0f32.floor() - 1.0);
    }

    #[test]
    fn a_handle_stays_on_the_line_of_its_neighbour() {
        let n = |x: f32, y: f32, k: NodeKind| Node::on(x, y, k);
        // A line going up to the right into a curve whose first handle is moved.
        let c = Contour::new(
            vec![n(0.0, 0.0, NodeKind::Corner), n(100.0, 100.0, NodeKind::Smooth), n(150.0, 170.0, NodeKind::OffCurveCubic), n(300.0, 400.0, NodeKind::OffCurveCubic), n(500.0, 400.0, NodeKind::Corner), n(500.0, 0.0, NodeKind::Corner)],
            true,
        );
        let p = font(vec![c]);
        let f = field(&p, (0, 0, 2));
        let (to, why) = f.snap(Pt::new(182.0, 178.0), (None, None), 6.0, true);
        assert!((to.x - 180.0).abs() < 0.01 && (to.y - 180.0).abs() < 0.01, "{:?}", to);
        assert_eq!(said(&why), ["tangent 45°"]);
        // With a place on x as well, both are met.
        assert_eq!(f.snap(Pt::new(182.0, 178.0), (Some(184.0), None), 6.0, true).0, Pt::new(184.0, 184.0));
        assert!(f.snap(Pt::new(182.0, 178.0), (None, None), 6.0, false).1.is_empty());
        // Behind the neighbour there is no line.
        assert!(f.near(Pt::new(50.0, 50.0), 6.0).iter().all(|n| n.what != "tangent"));
    }

    #[test]
    fn code_mode_lists_the_places_and_moves_the_point() {
        let mut p = font(vec![Contour::rect(100.0, 0.0, 190.0, 700.0), Contour::rect(300.0, 0.0, 385.0, 700.0)]);
        let r = crate::codemode::execute_script(&mut p, "suggest(\"a\", 1, 2, 386, 690, 12, \"Regular\"); move_point(\"a\", 1, 2, 390, 700, \"Regular\"); move_point(\"a\", 1, 3, 390, 0, \"Regular\")");
        assert_eq!(r.error, None);
        assert!(r.logs.iter().any(|l| l.starts_with("390,690  stem 90")), "{:?}", r.logs);
        assert!(r.logs.iter().any(|l| l.starts_with("386,700  edge 700")), "{:?}", r.logs);
        assert_eq!(p.glyphs["a"].layers["Regular"].bounds().unwrap().2, 390.0);
        assert_eq!(p.glyphs["a"].layers["Thin"].bounds().unwrap().2, 385.0);
        assert!(crate::codemode::execute_script(&mut p, "suggest(\"a\", 7, 0)").error.unwrap().contains("the glyph has 2"));
    }

    #[test]
    fn round_and_slanted_strokes_have_widths_too() {
        let mut p = font(vec![]);
        let svg = b"<svg><path d='M0 350A250 350 0 1 0 500 350A250 350 0 1 0 0 350ZM80 350A170 290 0 1 1 420 350A170 290 0 1 1 80 350Z'/></svg>";
        crate::svg_import::import_into(&mut p, "a", None, svg, crate::svg_import::Fit::Own, 0.0).unwrap();
        let l = &p.glyphs["a"].layers["Regular"];
        let f = Field::new(&p, l, "Regular", (0, 0, 0), &[]);
        assert!(f.stems[0].iter().any(|w| (w - 80.0).abs() < 1.5), "{:?}", f.stems);
        assert!(f.stems[1].iter().any(|w| (w - 60.0).abs() < 1.5), "{:?}", f.stems);
    }
}
