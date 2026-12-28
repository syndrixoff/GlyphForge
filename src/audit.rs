//! Outline audit: what is wrong or untidy in a drawing, where it is, and the repairs that leave
//! the shape as it is. Works beside [`audit_glyph_layer`], which finds what breaks a font.

use crate::boolean::line_hit;
use crate::geometry::{audit_glyph_layer, flatten_contour, AuditSeverity};
use crate::model::{Contour, Element, Glyph, GlyphLayer, NodeKind, Pt};
use crate::variations::{can_interpolate, insert_point};

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub code: &'static str,
    pub message: String,
    pub at: Pt,
    /// Contour, counted over the visible elements, and the node to select.
    pub contour: usize,
    pub node: usize,
    /// [`fix`] repairs it, as the shape stays.
    pub safe: bool,
}

/// A curve may pass its end points by this much before an extreme point is missed.
const BEYOND: f32 = 1.0;
/// A handle or line this little off level was meant to be level.
const OFF_LEVEL: f32 = 2.0;
/// How far a repair may move a handle or a point's old place.
const SHIFT: f32 = 2.0;
const ON_LINE: f32 = 0.5;

/// From one on-curve node to the next: their indices and those of the handles between them.
struct Run {
    from: usize,
    to: usize,
    off: Vec<usize>,
}

fn runs(c: &Contour) -> Vec<Run> {
    let n = c.nodes.len();
    let on: Vec<usize> = (0..n).filter(|i| c.nodes[*i].is_on_curve()).collect();
    let count = if c.closed { on.len() } else { on.len().saturating_sub(1) };
    (0..count)
        .map(|k| {
            let (from, to) = (on[k], on[(k + 1) % on.len()]);
            Run { from, to, off: (1..=(to + n - from - 1) % n).map(|i| (from + i) % n).collect() }
        })
        .collect()
}

/// Where a run turns back in `x` (0) or `y` (1): the position along it for [`insert_point`], the
/// point, and how far it lies beyond both ends of its curve.
fn turns(c: &Contour, run: &Run, axis: usize) -> Vec<(f32, Pt, f32)> {
    let v = |p: Pt| if axis == 0 { p.x } else { p.y };
    let p = |i: usize| c.nodes[i].pt;
    let mut out = Vec::new();
    let mut add = |t: f32, along: f32, q: Pt, a: Pt, b: Pt| {
        if t > 0.001 && t < 0.999 {
            out.push((along, q, (v(q) - v(a)).abs().min((v(q) - v(b)).abs())));
        }
    };
    let cubic = |i: &usize| c.nodes[*i].kind == NodeKind::OffCurveCubic;
    if run.off.len() == 2 && run.off.iter().all(cubic) {
        let [a, b, d, e] = [p(run.from), p(run.off[0]), p(run.off[1]), p(run.to)];
        let (x, y, z) = ((v(b) - v(a)) as f64, (v(d) - v(b)) as f64, (v(e) - v(d)) as f64);
        let (qa, qb, qc) = (x - 2.0 * y + z, 2.0 * (y - x), x);
        let roots: Vec<f64> = if qa.abs() < 1e-6 {
            if qb.abs() > 1e-6 { vec![-qc / qb] } else { Vec::new() }
        } else {
            let disc = qb * qb - 4.0 * qa * qc;
            if disc > 1e-9 { vec![(-qb - disc.sqrt()) / (2.0 * qa), (-qb + disc.sqrt()) / (2.0 * qa)] } else { Vec::new() }
        };
        for t in roots.into_iter().map(|t| t as f32) {
            let (l, m, r) = (a.lerp(b, t), b.lerp(d, t), d.lerp(e, t));
            add(t, t, l.lerp(m, t).lerp(m.lerp(r, t), t), a, e);
        }
    } else if !run.off.is_empty() && !run.off.iter().any(cubic) {
        let k = run.off.len();
        for (i, &o) in run.off.iter().enumerate() {
            let a = if i == 0 { p(run.from) } else { p(run.off[i - 1]).lerp(p(o), 0.5) };
            let b = if i + 1 == k { p(run.to) } else { p(o).lerp(p(run.off[i + 1]), 0.5) };
            let den = v(a) - 2.0 * v(p(o)) + v(b);
            if den.abs() > 1e-4 {
                let t = (v(a) - v(p(o))) / den;
                add(t, (i as f32 + t) / k as f32, a.lerp(p(o), t).lerp(p(o).lerp(b, t), t), a, b);
            }
        }
    }
    out
}

fn around(c: &Contour, i: usize) -> Option<(usize, usize)> {
    let n = c.nodes.len();
    (n > 1 && (c.closed || (i > 0 && i + 1 < n))).then(|| ((i + n - 1) % n, (i + 1) % n))
}

/// Angle in degrees by which the line through node `i` bends.
fn bend(c: &Contour, i: usize) -> Option<f32> {
    let (a, b) = around(c, i)?;
    let (u, v) = (c.nodes[i].pt.sub(c.nodes[a].pt), c.nodes[b].pt.sub(c.nodes[i].pt));
    if u.len() < 0.5 || v.len() < 0.5 {
        return None;
    }
    Some((u.x * v.y - u.y * v.x).atan2(u.x * v.x + u.y * v.y).to_degrees().abs())
}

/// The handles beside node `i` that have to be levelled together, with the axis (0: the line is
/// upright, 1: it is level). `None` when it is level already or meant to slant.
fn levelling(c: &Contour, i: usize) -> Option<(usize, Vec<usize>, bool)> {
    let p = c.nodes[i].pt;
    let (a, b) = around(c, i)?;
    let slant = |j: usize| {
        let d = c.nodes[j].pt.sub(p);
        let near = |off: f32, along: f32| off > 0.01 && off <= OFF_LEVEL && along >= 12.0 * off;
        if near(d.y.abs(), d.x.abs()) { Some(1) } else if near(d.x.abs(), d.y.abs()) { Some(0) } else { None }
    };
    let handle = |j: usize| c.nodes[j].kind == NodeKind::OffCurveCubic;
    let axis = [a, b].into_iter().filter(|j| handle(*j)).find_map(slant)?;
    let off: Vec<usize> = [a, b].into_iter().filter(|j| handle(*j) && slant(*j) == Some(axis)).collect();
    // The other side goes along, or the point would get a kink.
    let straight = bend(c, i).is_some_and(|d| d < 8.0);
    let level = |j: usize| {
        let d = c.nodes[j].pt.sub(p);
        (if axis == 1 { d.y } else { d.x }).abs() <= 0.01
    };
    let safe = !straight || [a, b].into_iter().all(|j| off.contains(&j) || level(j));
    Some((axis, off, safe))
}

/// Where the handles of node `i` go so that its line runs straight, if it should and does not.
/// The second value is the farthest any of them moves.
fn straighten(c: &Contour, i: usize) -> Option<(Vec<(usize, Pt)>, f32)> {
    let (a, b) = around(c, i)?;
    let node = &c.nodes[i];
    let handle = |j: usize| c.nodes[j].kind == NodeKind::OffCurveCubic;
    let curved = |j: usize| !c.nodes[j].is_on_curve();
    if !curved(a) && !curved(b) {
        return None;
    }
    let angle = bend(c, i)?;
    // An unmarked node between two curves counts when it is nearly smooth.
    if angle <= 1.5 || !(matches!(node.kind, NodeKind::Smooth | NodeKind::Genius) || (curved(a) && curved(b) && angle < 8.0)) {
        return None;
    }
    let (u, v) = (node.pt.sub(c.nodes[a].pt), c.nodes[b].pt.sub(node.pt));
    if angle.to_radians().sin() * u.len().min(v.len()) <= 1.2 && angle < 90.0 {
        return None; // no more than rounding to whole units does
    }
    let level = |d: Pt| d.x.abs() < 0.01 || d.y.abs() < 0.01;
    let way = match (curved(a), curved(b)) {
        (false, _) => u.norm(),
        (_, false) => v.norm(),
        _ if level(u) => u.norm(),
        _ if level(v) => v.norm(),
        _ => u.add(v).norm(),
    };
    let mut moves = Vec::new();
    let mut far = 0.0f32;
    for (j, to) in [(a, node.pt.sub(way.scale(u.len()))), (b, node.pt.add(way.scale(v.len())))] {
        let step = to.dist(c.nodes[j].pt);
        if step < 0.001 || !curved(j) {
            continue;
        }
        far = far.max(if handle(j) { step } else { f32::MAX });
        moves.push((j, to));
    }
    Some((moves, far))
}

/// Node `i` adds nothing to the straight line it lies on.
fn on_line(c: &Contour, i: usize) -> bool {
    let Some((a, b)) = around(c, i) else { return false };
    if !(c.nodes[a].is_on_curve() && c.nodes[i].is_on_curve() && c.nodes[b].is_on_curve()) || c.nodes.len() < 4 {
        return false;
    }
    let (p, a, b) = (c.nodes[i].pt, c.nodes[a].pt, c.nodes[b].pt);
    let (d, q) = (b.sub(a), p.sub(a));
    let t = (q.x * d.x + q.y * d.y) / (d.x * d.x + d.y * d.y).max(1e-6);
    t > 0.0 && t < 1.0 && a.dist(p) >= 0.5 && b.dist(p) >= 0.5 && p.dist(a.lerp(b, t)) <= ON_LINE
}

/// The on-curve node after `i` lies on the same spot.
fn doubled(c: &Contour, i: usize) -> bool {
    around(c, i).is_some_and(|(_, b)| c.nodes.len() > 3 && c.nodes[i].is_on_curve() && c.nodes[b].is_on_curve() && c.nodes[i].pt.dist(c.nodes[b].pt) < 0.5)
}

/// Both handles of the run lie on its ends: a line written as a curve.
fn folded(c: &Contour, run: &Run) -> bool {
    run.off.len() == 2 && [(run.off[0], run.from), (run.off[1], run.to)].iter().all(|(h, p)| c.nodes[*h].kind == NodeKind::OffCurveCubic && c.nodes[*h].pt.dist(c.nodes[*p].pt) < 0.5)
}

/// Left, bottom, right and top of some points.
fn extent(p: &[Pt]) -> [f32; 4] {
    p.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)])
}

fn apart(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1]
}

/// The leftmost place where two outlines cross, or where one crosses itself when there is no
/// other. Lines are compared from left to right, so artwork with thousands of them stays quick.
fn crossing(a: &[Pt], other: Option<&[Pt]>) -> Option<Pt> {
    let shared = other.map(|b| (extent(a), extent(b)));
    if shared.is_some_and(|(a, b)| apart(&a, &b)) {
        return None;
    }
    let mut lines: Vec<([f32; 4], bool, usize, [Pt; 2])> = Vec::new();
    for (second, p) in [(false, a), (true, other.unwrap_or(&[]))] {
        for i in 0..p.len() {
            let ends = [p[i], p[(i + 1) % p.len()]];
            let own = extent(&ends);
            if shared.is_none_or(|(a, b)| !apart(&own, if second { &a } else { &b })) {
                lines.push((own, second, i, ends));
            }
        }
    }
    lines.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    let f = |p: Pt| (p.x as f64, p.y as f64);
    let inner = |t: f64| t > 1e-4 && t < 1.0 - 1e-4;
    let mut first: Option<Pt> = None;
    for (k, (box_a, side, i, [p, q])) in lines.iter().enumerate() {
        if first.is_some_and(|c| c.x < box_a[0]) {
            break;
        }
        for (box_b, _, j, [r, s]) in lines[k + 1..].iter().take_while(|l| l.0[0] <= box_a[2]).filter(|l| other.is_none() || l.1 != *side) {
            let gap = i.abs_diff(*j);
            if apart(box_a, box_b) || (other.is_none() && (gap == 1 || gap + 1 == a.len())) {
                continue;
            }
            if let Some((t, _)) = line_hit(f(*p), f(*q), f(*r), f(*s)).filter(|h| inner(h.0) && inner(h.1)) {
                let at = p.lerp(*q, t as f32);
                if first.is_none_or(|c| at.x < c.x) {
                    first = Some(at);
                }
            }
        }
    }
    first
}

/// Two contours through the same points.
fn same_place(a: &Contour, b: &Contour) -> bool {
    let sorted = |c: &Contour| {
        let mut p: Vec<Pt> = c.nodes.iter().map(|n| n.pt).collect();
        p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        p
    };
    a.closed && b.closed && a.nodes.len() == b.nodes.len() && sorted(a) == sorted(b)
}

/// Everything there is to say about a layer, what breaks it first.
pub fn marks(layer: &GlyphLayer) -> Vec<Mark> {
    let all = layer.all_contours();
    let mut out: Vec<Mark> = Vec::new();
    for i in audit_glyph_layer(layer) {
        // Points and handles on one spot are found below, each with its place.
        let Some(ci) = i.contour_idx.filter(|_| i.severity != AuditSeverity::Pass && !matches!(i.code, "ZERO_SEGMENT" | "ZERO_HANDLE")) else { continue };
        let at = all[ci].nodes.first().map_or(Pt::new(0.0, 0.0), |n| n.pt);
        let what = match i.code {
            "OPEN_CONTOUR" => "The contour is open",
            "DEGENERATE_AREA" => "The contour encloses almost nothing",
            _ => "The contour runs the wrong way: see Correct direction",
        };
        out.push(Mark { code: i.code, message: what.into(), at, contour: ci, node: 0, safe: false });
    }
    for (ci, c) in all.iter().enumerate() {
        let mut add = |code, node: usize, at: Pt, safe, message: String| out.push(Mark { code, message, at, contour: ci, node, safe });
        for run in runs(c) {
            let (a, b) = (c.nodes[run.from].pt, c.nodes[run.to].pt);
            for axis in 0..2 {
                for (_, q, far) in turns(c, &run, axis).into_iter().filter(|t| t.2 > BEYOND) {
                    let side = if axis == 0 { "left or right" } else { "top or bottom" };
                    add("MISSING_EXTREME", run.from, q, c.closed, format!("No point at the {} of the curve, {:.1} units past its ends", side, far));
                }
            }
            if folded(c, &run) {
                add("ZERO_HANDLE", run.from, a.lerp(b, 0.5), true, "A line written as a curve without handles".into());
            } else {
                for &h in &run.off {
                    if c.nodes[h].pt.dist(a).min(c.nodes[h].pt.dist(b)) < 0.5 {
                        add("ZERO_HANDLE", h, c.nodes[h].pt, false, "A handle lies on its point".into());
                    }
                }
            }
            if run.off.is_empty() {
                let (w, h) = ((b.x - a.x).abs(), (b.y - a.y).abs());
                let off = w.min(h);
                if off > 0.01 && off <= 1.5 && w.max(h) >= 40.0 * off {
                    add("NEAR_LEVEL_LINE", run.from, a.lerp(b, 0.5), false, format!("The line is {} units off {}", (off * 10.0).round() / 10.0, if h < w { "level" } else { "upright" }));
                }
            }
            let long = std::iter::once(&run.from).chain(&run.off).chain(std::iter::once(&run.to)).map(|i| c.nodes[*i].pt).collect::<Vec<_>>().windows(2).map(|w| w[0].dist(w[1])).sum::<f32>();
            if (0.5..3.0).contains(&long) {
                add("TINY_SEGMENT", run.from, a, false, format!("A segment only {:.1} units long", long));
            }
        }
        for (i, node) in c.nodes.iter().enumerate().filter(|(_, n)| n.is_on_curve()) {
            if doubled(c, i) {
                add("ZERO_SEGMENT", i, node.pt, node.name.is_none(), "Two points on the same spot".into());
            }
            if on_line(c, i) {
                add("COLLINEAR", i, node.pt, node.name.is_none(), "A point in the middle of a straight line".into());
            }
            if let Some((axis, _, safe)) = levelling(c, i) {
                add("NEAR_LEVEL_HANDLE", i, node.pt, safe, format!("A handle is almost {}", if axis == 1 { "level" } else { "upright" }));
            } else if let Some((_, far)) = straighten(c, i) {
                add("KINK", i, node.pt, far <= SHIFT, format!("The curve bends by {:.1}° at a smooth point", bend(c, i).unwrap_or(0.0)));
            }
        }
    }
    let flat: Vec<Vec<Pt>> = all.iter().map(|c| if c.closed { flatten_contour(c, 10) } else { Vec::new() }).collect();
    let boxes: Vec<[f32; 4]> = flat.iter().map(|p| extent(p)).collect();
    for i in 0..flat.len() {
        for j in i..flat.len() {
            if i != j && apart(&boxes[i], &boxes[j]) {
                continue;
            }
            let twice = i != j && same_place(all[i], all[j]);
            let found = if twice { flat[i].first().copied() } else { crossing(&flat[i], (i != j).then_some(&flat[j][..])) };
            if let Some(at) = found {
                let node = (0..all[i].nodes.len()).filter(|k| all[i].nodes[*k].is_on_curve()).min_by(|a, b| all[i].nodes[*a].pt.dist(at).total_cmp(&all[i].nodes[*b].pt.dist(at))).unwrap_or(0);
                let what = if twice { "The same contour is there twice" } else if i == j { "The contour crosses itself" } else { "Two contours overlap" };
                out.push(Mark { code: "OVERLAP", message: format!("{}: see Merge overlaps", what), at, contour: i, node, safe: false });
            }
        }
    }
    // What is locked or drawn from balls is not repaired.
    let kept: Vec<bool> = layer.elements.iter().filter(|e| e.visible).flat_map(|e| e.contours.iter().map(|_| fixed(e))).collect();
    out.iter_mut().filter(|m| kept[m.contour]).for_each(|m| m.safe = false);
    out
}

fn fixed(e: &Element) -> bool {
    e.locked || !e.balls.is_empty()
}

/// The contour, unless its element is locked or drawn by something else.
fn editable(layer: &mut GlyphLayer, contour: usize) -> Option<&mut Contour> {
    let mut left = contour;
    for e in layer.elements.iter_mut().filter(|e| e.visible) {
        if left < e.contours.len() {
            return if fixed(e) { None } else { e.contours.get_mut(left) };
        }
        left -= e.contours.len();
    }
    None
}

/// Take nodes out of a contour of every layer. Curved paths between masters follow the renumbering.
fn remove(layers: &mut [GlyphLayer], contour: usize, nodes: &[usize]) -> bool {
    for l in layers.iter_mut() {
        if l.sigma_trajectories.iter().any(|s| s.contour_idx == contour && nodes.contains(&s.node_idx)) {
            return false;
        }
        let Some(c) = editable(l, contour) else { return false };
        let mut i = 0;
        c.nodes.retain(|_| {
            i += 1;
            !nodes.contains(&(i - 1))
        });
        for s in l.sigma_trajectories.iter_mut().filter(|s| s.contour_idx == contour) {
            s.node_idx -= nodes.iter().filter(|n| **n < s.node_idx).count();
        }
    }
    true
}

/// Repair layers whose points belong together. Points come and go in all of them or in none.
fn fix_together(layers: &mut Vec<GlyphLayer>) -> usize {
    let mut done = 0;
    let fits = |l: &[GlyphLayer]| l.windows(2).all(|w| can_interpolate(&w[0], &w[1]));
    // Points that are in the way.
    let contours = layers[0].all_contours().len();
    for ci in 0..contours {
        // Points already taken out must stay near the line as well, or a round row of short
        // lines would be flattened step by step.
        let mut gone: Vec<Vec<Pt>> = vec![Vec::new(); layers.len()];
        let mut i = 0;
        while layers[0].all_contours().get(ci).is_some_and(|c| i < c.nodes.len()) {
            let all = |test: &dyn Fn(&Contour) -> bool| layers.iter().all(|l| l.all_contours().get(ci).is_some_and(|c| c.closed && c.nodes.get(i).is_some_and(|n| n.name.is_none()) && test(c)));
            let twice = all(&|c| doubled(c, i));
            let spare = !twice && all(&|c| on_line(c, i)) && {
                layers.iter().zip(&gone).all(|(l, gone)| {
                    let c = l.all_contours()[ci];
                    let Some((a, b)) = around(c, i) else { return false };
                    let (a, p, b) = (c.nodes[a].pt, c.nodes[i].pt, c.nodes[b].pt);
                    let from = |q: Pt, a: Pt, b: Pt| {
                        let d = b.sub(a);
                        let t = (((q.x - a.x) * d.x + (q.y - a.y) * d.y) / (d.x * d.x + d.y * d.y).max(1e-6)).clamp(0.0, 1.0);
                        q.dist(a.lerp(b, t))
                    };
                    gone.iter().filter(|q| from(**q, a, p).min(from(**q, p, b)) <= ON_LINE + 0.01).all(|q| from(*q, a, b) <= ON_LINE)
                })
            };
            let line = !twice && !spare && all(&|c| runs(c).iter().any(|r| r.from == i && folded(c, r)));
            if !(twice || spare || line) {
                i += 1;
                continue;
            }
            let n = layers[0].all_contours()[ci].nodes.len();
            let nodes = if line { vec![(i + 1) % n, (i + 2) % n] } else { vec![i] };
            let mut next = layers.clone();
            if remove(&mut next, ci, &nodes) && fits(&next) {
                if spare {
                    layers.iter().zip(&mut gone).for_each(|(l, g)| g.push(l.all_contours()[ci].nodes[i].pt));
                }
                *layers = next;
                done += 1;
                i = i.saturating_sub(1);
            } else {
                i += 1;
            }
        }
    }
    // Points at the extremes. A split moves the later ones on, so each search starts again.
    for ci in 0..contours {
        let mut run = 0;
        let mut tries = 0;
        while tries < 400 {
            tries += 1;
            let curves: Vec<Contour> = layers.iter().filter_map(|l| l.all_contours().get(ci).map(|c| (*c).clone())).collect();
            let each: Vec<Vec<Run>> = curves.iter().map(runs).collect();
            if each.len() < layers.len() || each.iter().any(|r| run >= r.len()) || curves.iter().any(|c| !c.closed) {
                break;
            }
            let found = (0..2).find_map(|axis| {
                let of: Vec<Vec<(f32, Pt, f32)>> = curves.iter().zip(&each).map(|(c, r)| turns(c, &r[run], axis)).collect();
                let t = of.iter().flatten().find(|t| t.2 > BEYOND)?.0;
                // Every master is split at its own extreme, or at the same place when it has none.
                Some(of.iter().map(|o| o.iter().map(|x| x.0).filter(|x| (x - t).abs() < 0.35).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t)).collect::<Vec<f32>>())
            });
            let Some(places) = found else {
                run += 1;
                continue;
            };
            let mut next = layers.clone();
            let ok = next.iter_mut().zip(&places).all(|(l, t)| editable(l, ci).is_some() && insert_point(l, ci, run, *t).is_ok());
            if ok && fits(&next) {
                *layers = next;
                done += 1;
            } else {
                run += 1;
            }
        }
    }
    done
}

/// Level handles and straighten smooth points. No point comes or goes.
fn fix_handles(layer: &mut GlyphLayer) -> usize {
    let mut done = 0;
    for ci in 0..layer.all_contours().len() {
        let Some(c) = editable(layer, ci) else { continue };
        for i in 0..c.nodes.len() {
            if !c.nodes[i].is_on_curve() {
                continue;
            }
            let p = c.nodes[i].pt;
            if let Some((axis, off, true)) = levelling(c, i) {
                for j in off {
                    if axis == 1 { c.nodes[j].pt.y = p.y } else { c.nodes[j].pt.x = p.x }
                }
                done += 1;
            }
            if let Some((moves, far)) = straighten(c, i) {
                if far <= SHIFT && levelling(c, i).is_none() {
                    moves.into_iter().for_each(|(j, to)| c.nodes[j].pt = to);
                    done += 1;
                }
            }
        }
    }
    done
}

/// Make the safe repairs in every master. Masters that interpolate go on doing so. Gives how many
/// repairs were made and how many findings are left.
pub fn fix(g: &mut Glyph) -> (usize, usize) {
    let mut layers: Vec<GlyphLayer> = g.layers.values().cloned().collect();
    let together = layers.windows(2).all(|w| can_interpolate(&w[0], &w[1]));
    let mut done = 0;
    if together && !layers.is_empty() {
        done += fix_together(&mut layers);
    } else {
        for l in &mut layers {
            let mut one = vec![l.clone()];
            done += fix_together(&mut one);
            *l = one.remove(0);
        }
    }
    done += layers.iter_mut().map(fix_handles).sum::<usize>();
    let left = layers.iter().map(|l| marks(l).len()).sum();
    if done > 0 {
        g.layers.values_mut().zip(layers).for_each(|(old, new)| *old = new);
    }
    (done, left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::filled_area;
    use crate::contour_ops::parse_path;
    use crate::model::SigmaTrajectory;

    fn layer(name: &str, path: &str) -> GlyphLayer {
        GlyphLayer::new(name, 600.0, vec![Element::outline("o", parse_path(path).unwrap())])
    }

    fn codes(l: &GlyphLayer) -> Vec<(&'static str, bool)> {
        marks(l).iter().map(|m| (m.code, m.safe)).collect()
    }

    fn glyph(layers: &[GlyphLayer]) -> Glyph {
        let mut g = Glyph::new("a", None);
        g.layers = layers.iter().map(|l| (l.master_name.clone(), l.clone())).collect();
        g
    }

    fn area(l: &GlyphLayer) -> f64 {
        filled_area(&l.elements[0].contours, 0.5)
    }

    #[test]
    fn each_test_finds_its_fault_and_a_clean_outline_has_none() {
        for (path, want) in [
            ("M 0 0 L 0 500 L 400 500 L 400 0 Z", vec![]),
            ("M 0 0 C 0 200 400 200 400 0 Z", vec![("MISSING_EXTREME", true)]),
            ("M 0 0 L 0 500 L 200 500 L 400 500 L 400 0 Z", vec![("COLLINEAR", true)]),
            ("M 0 0 L 0 500 L 400 501 L 400 0 Z", vec![("NEAR_LEVEL_LINE", false)]),
            ("M 0 0 L 0 500 L 400 500 L 402 499 L 402 0 Z", vec![("TINY_SEGMENT", false)]),
            // A top point whose handles stand one unit off level.
            ("M 0 0 C 0 110 90 199 200 200 C 310 201 400 110 400 0 Z", vec![("NEAR_LEVEL_HANDLE", true)]),
            ("M 0 0 L 300 0 L 300 200 L 200 200 L 200 -100 L 100 -100 L 100 100 L 0 100 Z", vec![("OVERLAP", false)]),
            ("M 0 0 L 0 500 L 400 500 L 400 0 Z M 300 100 L 300 200 L 600 200 L 600 100 Z", vec![("OVERLAP", false)]),
            ("M 0 0 L 0 500 L 400 500 L 400 0 Z M 0 500 L 400 500 L 400 0 L 0 0 Z", vec![("OVERLAP", false)]),
        ] {
            assert_eq!(codes(&layer("Regular", path)), want, "{path}");
        }
        // A smooth point that bends: a little is repaired, a lot is left to the designer.
        for (y, safe) in [(106.0, true), (130.0, false)] {
            let mut l = layer("Regular", &format!("M 0 0 C 0 40 50 80 100 100 C 120 {y} 200 140 300 140 L 300 0 Z"));
            l.elements[0].contours[0].nodes[3].kind = NodeKind::Smooth;
            assert!(codes(&l).contains(&("KINK", safe)), "{:?}", codes(&l));
        }
    }

    #[test]
    fn safe_repairs_keep_the_shape_and_are_done_once() {
        let l = layer("Regular", "M 0 0 L 0 250 L 0 500 C 0 700 400 700 400 500 L 400 0 L 200 0 Z M 100 100 C 100 100 300 100 300 100 L 300 101 L 300 300 Z");
        let mut g = glyph(&[l.clone()]);
        let (done, _) = fix(&mut g);
        let now = &g.layers["Regular"];
        assert!(done >= 4, "{done}");
        assert!((area(now) - area(&l)).abs() < area(&l) * 0.001, "{} {}", area(now), area(&l));
        assert!(marks(now).iter().all(|m| !m.safe), "{:?}", marks(now));
        assert_eq!(fix(&mut g).0, 0);
        // A locked element stays as it is, and its marks say so.
        let mut held = l.clone();
        held.elements[0].locked = true;
        assert!(marks(&held).len() == marks(&l).len() && marks(&held).iter().all(|m| !m.safe));
        assert_eq!(fix(&mut glyph(&[held])).0, 0);
    }

    #[test]
    fn crossings_are_found_among_thousands_of_lines() {
        let ring = |x: f32, r: f32| (0..3000).map(|i| (i as f32 * 0.12).to_radians()).map(|a| Pt::new(x + r * a.cos(), r * a.sin())).collect::<Vec<Pt>>();
        let (a, b, inside, far) = (ring(0.0, 500.0), ring(600.0, 500.0), ring(0.0, 400.0), ring(3000.0, 500.0));
        let at = crossing(&a, Some(&b)).unwrap();
        assert!((at.x - 300.0).abs() < 1.0 && (at.y.abs() - 400.0).abs() < 1.0, "{at:?}");
        assert_eq!((crossing(&a, Some(&inside)), crossing(&a, Some(&far)), crossing(&a, None)), (None, None, None));
        let eight: Vec<Pt> = (0..3000).map(|i| (i as f32 * 0.12 + 0.03).to_radians()).map(|a| Pt::new(500.0 * a.sin(), 300.0 * (2.0 * a).sin())).collect();
        assert!(crossing(&eight, None).unwrap().len() < 1.0);
    }

    #[test]
    fn masters_get_and_lose_points_together() {
        // The light arch has its top in the middle, the bold one leans; only one has the point
        // on the left side in a straight line.
        let light = layer("Light", "M 0 0 L 0 100 L 0 200 C 0 400 400 400 400 200 L 400 0 Z");
        let bold = layer("Bold", "M 0 0 L 30 100 L 0 200 C 0 500 400 420 400 200 L 400 0 Z");
        let mut g = glyph(&[light.clone(), bold.clone()]);
        let (done, left) = fix(&mut g);
        assert_eq!((done, left), (1, 1), "{:?}", g.layers.values().map(marks).collect::<Vec<_>>());
        let l: Vec<&GlyphLayer> = g.layers.values().collect();
        assert!(can_interpolate(l[0], l[1]));
        for (now, old) in [(&g.layers["Light"], &light), (&g.layers["Bold"], &bold)] {
            assert_eq!(now.elements[0].contours[0].nodes.len(), old.elements[0].contours[0].nodes.len() + 3);
            assert!((area(now) - area(old)).abs() < area(old) * 0.001);
        }
        // Each at its own height.
        let top = |l: &GlyphLayer| l.elements[0].contours[0].nodes.iter().filter(|n| n.is_on_curve()).map(|n| n.pt).fold(Pt::new(0.0, 0.0), |a, b| if b.y > a.y { b } else { a });
        assert!((top(&g.layers["Light"]).x - 200.0).abs() < 1.0);
        assert!(marks(&g.layers["Bold"]).iter().all(|m| m.code != "MISSING_EXTREME"));
    }

    #[test]
    fn a_round_row_of_lines_is_not_flattened_and_curved_paths_follow() {
        let ring: String = (0..240).map(|i| (i as f32 * 1.5).to_radians()).enumerate().map(|(i, a)| format!("{} {} {} ", if i == 0 { "M" } else { "L" }, 300.0 + 300.0 * a.cos(), 300.0 + 300.0 * a.sin())).collect();
        let l = layer("Regular", &(ring + "Z"));
        let mut g = glyph(&[l.clone()]);
        assert!(fix(&mut g).0 > 0);
        for p in &l.elements[0].contours[0].nodes {
            let now = &g.layers["Regular"].elements[0].contours[0].nodes;
            let near = (0..now.len()).map(|i| (now[i].pt, now[(i + 1) % now.len()].pt)).map(|(a, b)| {
                let d = b.sub(a);
                let t = (((p.pt.x - a.x) * d.x + (p.pt.y - a.y) * d.y) / (d.x * d.x + d.y * d.y)).clamp(0.0, 1.0);
                p.pt.dist(a.lerp(b, t))
            });
            assert!(near.fold(f32::MAX, f32::min) <= 0.51);
        }

        let mut l = layer("Regular", "M 0 0 L 0 250 L 0 500 L 400 500 L 400 0 Z");
        l.sigma_trajectories.push(SigmaTrajectory { contour_idx: 0, node_idx: 3, ctrl1_delta: Pt::new(1.0, 1.0), ctrl2_delta: None });
        let mut g = glyph(&[l]);
        assert_eq!(fix(&mut g), (1, 0));
        let l = &g.layers["Regular"];
        assert_eq!(l.elements[0].contours[0].nodes[l.sigma_trajectories[0].node_idx].pt, Pt::new(400.0, 500.0));
    }

    #[test]
    fn the_action_repairs_and_a_script_lists_the_rest() {
        let mut p = crate::model::new_blank_font("T", &["a".into()]);
        p.glyphs.get_mut("a").unwrap().layers.insert("Regular".into(), layer("Regular", "M 0 0 L 0 250 L 0 500 L 400 501 L 400 0 Z"));
        let r = crate::codemode::execute_script(&mut p, "select(a)\naudit(a)\naction(\"audit_fix\")\naudit(a)");
        let said = r.logs.join("\n");
        assert!(r.ok && said.contains("2 findings, 1 safe") && said.contains("1 repairs in 1 glyph(s); 1 left") && said.contains("1 findings, 0 safe"), "{said}");
    }
}
