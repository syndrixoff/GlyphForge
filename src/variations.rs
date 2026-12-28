//! Variable Font Interpolation, **Sigma** Non-Linear Trajectories & **Bracket Layers** (FontLab 9).

use crate::geometry::{eval_cubic, eval_quad};
use crate::model::{Contour, Element, FontProject, Glyph, GlyphLayer, Node, NodeKind, Pt, SigmaTrajectory};

/// FontLab 9 Layers & Masters compatibility badge color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterMatchStatus {
    /// Identical contour count, node count, and node types — interpolates cleanly.
    GreenCompatible,
    /// Same contour count, minor node-kind mismatch (smooth/corner) — interpolatable with warning.
    YellowMinorMismatch,
    /// Incompatible contour or node counts — requires Match Masters or Bracket Layer.
    RedIncompatible,
}

/// One glyph drawn as another where every range (axis tag, minimum, maximum) holds.
pub type Swap = (String, String, Vec<(String, f32, f32)>);

/// The bracket layers of the font as glyph swaps. A shape that is not that of a glyph in the
/// font (any more) comes with a new glyph for it.
pub fn swaps(project: &FontProject) -> (Vec<Swap>, Vec<Glyph>) {
    let home = project.default_master_name();
    let (mut out, mut extra): (Vec<Swap>, Vec<Glyph>) = Default::default();
    for (name, g) in &project.glyphs {
        for (i, b) in g.layers.get(&home).into_iter().flat_map(|l| &l.bracket_layers).enumerate() {
            let own = |l: &GlyphLayer| l.bracket_layers.get(i).cloned();
            let same = project.glyphs.get(&b.name).is_some_and(|src| {
                g.layers.iter().all(|(m, l)| match (own(l), src.layers.get(m)) {
                    (None, None) => true,
                    (b2, Some(s)) => {
                        let b = b2.as_ref().unwrap_or(b);
                        s.elements == b.elements && s.advance_width == b.advance_width && s.filters == l.filters
                    }
                    _ => false,
                })
            });
            if same {
                out.push((name.clone(), b.name.clone(), b.ranges()));
                continue;
            }
            let taken = |n: &String| project.glyphs.contains_key(n) || extra.iter().any(|g| g.name == *n);
            let to = (i + 1..).map(|k| format!("{}.bracket{}", name, k)).find(|n| !taken(n)).unwrap_or_default();
            let mut alt = Glyph::new(to.clone(), None);
            for (m, l) in g.layers.iter().filter(|(m, _)| !g.smart.places.contains_key(*m)) {
                // A master without a bracket layer of its own takes the default one; one that
                // holds only some glyphs does without.
                let partial = project.masters.iter().any(|d| d.partial && d.name == *m);
                let Some(b) = own(l).or_else(|| (!partial).then(|| b.clone())) else { continue };
                let mut layer = GlyphLayer::new(m.clone(), b.advance_width, b.elements);
                layer.anchors = l.anchors.clone();
                layer.filters = l.filters.clone();
                alt.layers.insert(m.clone(), layer);
            }
            extra.push(alt);
            out.push((name.clone(), to, b.ranges()));
        }
    }
    (out, extra)
}

/// The font with a glyph for every shape that its [`swaps`] need, and those swaps.
pub fn with_swap_glyphs(project: &FontProject) -> (std::borrow::Cow<'_, FontProject>, Vec<Swap>) {
    let (swaps, extra) = swaps(project);
    if extra.is_empty() {
        return (std::borrow::Cow::Borrowed(project), swaps);
    }
    let mut p = FontProject { undo_stack: Vec::new(), redo_stack: Vec::new(), ..project.clone() };
    p.glyphs.extend(extra.into_iter().map(|g| (g.name.clone(), g)));
    (std::borrow::Cow::Owned(p), swaps)
}

/// Check interpolation compatibility between two glyph layers.
pub fn check_master_compatibility(a: &GlyphLayer, b: &GlyphLayer) -> MasterMatchStatus {
    let ca = a.all_contours();
    let cb = b.all_contours();
    if ca.len() != cb.len() {
        return MasterMatchStatus::RedIncompatible;
    }
    let mut minor = false;
    for (c1, c2) in ca.iter().zip(cb.iter()) {
        // An open path is left out of the outlines, a closed one is not.
        if c1.nodes.len() != c2.nodes.len() || c1.closed != c2.closed {
            return MasterMatchStatus::RedIncompatible;
        }
        for (n1, n2) in c1.nodes.iter().zip(c2.nodes.iter()) {
            if n1.is_on_curve() != n2.is_on_curve() {
                return MasterMatchStatus::RedIncompatible;
            }
            if n1.kind != n2.kind {
                minor = true;
            }
        }
    }
    if minor {
        MasterMatchStatus::YellowMinorMismatch
    } else {
        MasterMatchStatus::GreenCompatible
    }
}

/// Glyphs whose masters cannot be interpolated: a variable export keeps them still.
pub fn unmatched(project: &crate::model::FontProject) -> Vec<&str> {
    let apart = |g: &&crate::model::Glyph| {
        let layers: Vec<&GlyphLayer> = g.layers.values().collect();
        layers.windows(2).any(|w| !crate::effects::compatible(project, w[0], w[1]))
    };
    project.glyphs.values().filter(apart).map(|g| g.name.as_str()).collect()
}

/// Can the points of two masters be interpolated? Whether a node is smooth or a corner does not
/// matter for that, but the kind of curve does.
pub fn can_interpolate(a: &GlyphLayer, b: &GlyphLayer) -> bool {
    let off = |l: &GlyphLayer| l.all_contours().iter().flat_map(|c| &c.nodes).filter(|n| !n.is_on_curve()).map(|n| n.kind).collect::<Vec<_>>();
    check_master_compatibility(a, b) != MasterMatchStatus::RedIncompatible && off(a) == off(b)
}

/// Evaluate one corresponding point between master `p0` and master `p1` at `t in [0, 1]`,
/// optionally following a FontLab 9 **Sigma** quadratic or cubic non-linear trajectory.
pub fn interpolate_point_sigma(p0: Pt, p1: Pt, t: f32, sigma: Option<&SigmaTrajectory>) -> Pt {
    let t = t.clamp(0.0, 1.0);
    let Some(sig) = sigma else {
        return p0.lerp(p1, t);
    };
    let mid = p0.lerp(p1, 0.5);
    match sig.ctrl2_delta {
        None => {
            // Quadratic Sigma trajectory
            let c1 = mid.add(sig.ctrl1_delta);
            eval_quad(p0, c1, p1, t)
        }
        Some(d2) => {
            // Cubic Sigma trajectory
            let c1 = p0.lerp(p1, 0.333).add(sig.ctrl1_delta);
            let c2 = p0.lerp(p1, 0.666).add(d2);
            eval_cubic(p0, c1, c2, p1, t)
        }
    }
}

/// Interpolate a glyph at weight coordinate `wght` (`100.0..=900.0`),
/// honoring **Bracket Layers** (FontLab 9 conditional construction switches) and
/// **Sigma** non-linear point trajectories.
pub fn interpolate_glyph_at_weight(glyph: &Glyph, wght: f32) -> Option<GlyphLayer> {
    let reg = glyph.layers.get("Regular")?;

    // 1. Check FontLab 9 Bracket Layers first — switches glyph construction at axis thresholds!
    for bl in &reg.bracket_layers {
        if bl.covers(&[("wght".to_string(), wght)].into()) {
            return Some(GlyphLayer {
                filters: reg.filters.clone(),
                ..GlyphLayer::new(format!("Bracket[{}={:.0}]", bl.axis_tag, wght), bl.advance_width, bl.elements.clone())
            });
        }
    }

    // 2. Pick enclosing master pair (Thin 100 <-> Regular 400 <-> Black 900)
    let (m0, m1, t) = if wght <= 400.0 {
        let thin = glyph.layers.get("Thin").unwrap_or(reg);
        let t = ((wght - 100.0) / 300.0).clamp(0.0, 1.0);
        (thin, reg, t)
    } else {
        let blk = glyph.layers.get("Black").unwrap_or(reg);
        let t = ((wght - 400.0) / 500.0).clamp(0.0, 1.0);
        (reg, blk, t)
    };

    if check_master_compatibility(m0, m1) == MasterMatchStatus::RedIncompatible {
        return Some(if t < 0.5 { m0.clone() } else { m1.clone() });
    }

    let ca = m0.all_contours();
    let cb = m1.all_contours();
    let mut out_contours = Vec::with_capacity(ca.len());

    for (ci, (c0, c1)) in ca.iter().zip(cb.iter()).enumerate() {
        let mut nodes = Vec::with_capacity(c0.nodes.len());
        for (ni, (n0, n1)) in c0.nodes.iter().zip(c1.nodes.iter()).enumerate() {
            let sig = m0
                .sigma_trajectories
                .iter()
                .find(|s| s.contour_idx == ci && s.node_idx == ni);
            let pt = interpolate_point_sigma(n0.pt, n1.pt, t, sig);
            nodes.push(Node {
                pt,
                kind: n0.kind,
                selected: false,
                name: n0.name.clone(),
            });
        }
        out_contours.push(Contour::new(nodes, c0.closed));
    }

    let adv = m0.advance_width + (m1.advance_width - m0.advance_width) * t;
    // Live filters stay on their elements, with numbers between those of the two masters.
    if crate::effects::has_filters(m0) {
        let mut out = m0.clone();
        let mut drawn = out_contours.into_iter();
        out.elements.iter_mut().filter(|e| e.visible).flat_map(|e| &mut e.contours).for_each(|c| *c = drawn.next().unwrap_or_else(|| c.clone()));
        if crate::effects::same_filters(m0, m1) {
            let (a, b) = (crate::effects::numbers(m0), crate::effects::numbers(m1));
            crate::effects::set_numbers(&mut out, &a.iter().zip(&b).map(|(a, b)| a + (b - a) * t).collect::<Vec<_>>());
        }
        out.master_name = format!("Instance({:.0})", wght);
        out.advance_width = adv;
        return Some(out);
    }
    let el = Element::outline(format!("Interpolated wght={:.0}", wght), out_contours);
    Some(GlyphLayer::new(format!("Instance({:.0})", wght), adv, vec![el]))
}

/// 'n' on the curve, 'c' and 'q' for the two kinds of handles.
pub(crate) fn kind_letter(n: &Node) -> char {
    match n.kind {
        NodeKind::OffCurveCubic => 'c',
        NodeKind::OffCurveQuad => 'q',
        _ => 'n',
    }
}

fn kind_name(letter: char) -> &'static str {
    match letter {
        'c' => "cubic handle",
        'q' => "quadratic handle",
        _ => "on-curve",
    }
}

pub(crate) fn signed_area(c: &Contour) -> f32 {
    let n = c.nodes.len();
    (0..n).map(|i| (c.nodes[i].pt, c.nodes[(i + 1) % n].pt)).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>() / 2.0
}

/// The nodes placed within the box of their contour, 0 to 1 each way.
pub(crate) fn in_box(c: &Contour) -> Vec<Pt> {
    let (x0, y0, x1, y1) = c.bounds().unwrap_or((0.0, 0.0, 1.0, 1.0));
    c.nodes.iter().map(|n| Pt::new((n.pt.x - x0) / (x1 - x0).max(1.0), (n.pt.y - y0) / (y1 - y0).max(1.0))).collect()
}

/// The node of `b` that node 0 of `a` clearly belongs with, if that is not node 0.
pub(crate) fn other_start(a: &Contour, b: &Contour) -> Option<usize> {
    let n = a.nodes.len();
    if n < 3 || n != b.nodes.len() || !a.closed || !b.closed {
        return None;
    }
    let (ka, kb): (Vec<char>, Vec<char>) = (a.nodes.iter().map(kind_letter).collect(), b.nodes.iter().map(kind_letter).collect());
    let (pa, pb) = (in_box(a), in_box(b));
    let cost = |r: usize| (0..n).map(|i| pa[i].dist(pb[(i + r) % n]).powi(2)).sum::<f32>();
    let fits = |r: &usize| (0..n).all(|i| ka[i] == kb[(i + r) % n]);
    let best = (0..n).filter(fits).min_by(|x, y| cost(*x).total_cmp(&cost(*y)))?;
    // The kinds may only line up with the shape turned round, when each has a point the other lacks.
    let nearest = (0..n).map(cost).fold(f32::INFINITY, f32::min);
    if cost(best) > nearest * 4.0 + n as f32 * 0.01 {
        return None;
    }
    (best != 0 && (!fits(&0) || cost(best) < cost(0) * 0.25)).then_some(best)
}

/// Which contour of `b` belongs with each one of `a`, when that is clearly not the present order.
pub(crate) fn better_order(a: &[&Contour], b: &[&Contour]) -> Option<Vec<usize>> {
    let n = a.len();
    if n < 2 || n != b.len() {
        return None;
    }
    // Middle and size of every contour, within the box around all of them.
    let boxes = |l: &[&Contour]| -> Vec<(Pt, Pt)> {
        let all: Vec<_> = l.iter().map(|c| c.bounds().unwrap_or((0.0, 0.0, 0.0, 0.0))).collect();
        let r = all.iter().fold((f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY), |r, b| (r.0.min(b.0), r.1.min(b.1), r.2.max(b.2), r.3.max(b.3)));
        let (w, h) = ((r.2 - r.0).max(1.0), (r.3 - r.1).max(1.0));
        all.iter().map(|b| (Pt::new(((b.0 + b.2) / 2.0 - r.0) / w, ((b.1 + b.3) / 2.0 - r.1) / h), Pt::new((b.2 - b.0) / w, (b.3 - b.1) / h))).collect()
    };
    let (ba, bb) = (boxes(a), boxes(b));
    // In how many others each one lies: a counter hardly differs in size from the ring around it.
    let depths = |l: &[(Pt, Pt)]| -> Vec<usize> {
        let within = |p: &(Pt, Pt), q: &(Pt, Pt)| p.1.x < q.1.x && p.1.y < q.1.y && (p.0.x - q.0.x).abs() * 2.0 <= q.1.x - p.1.x && (p.0.y - q.0.y).abs() * 2.0 <= q.1.y - p.1.y;
        l.iter().map(|p| l.iter().filter(|q| within(p, q)).count()).collect()
    };
    let (da, db) = (depths(&ba), depths(&bb));
    let cost = |i: usize, j: usize| {
        let turned = if signed_area(a[i]) * signed_area(b[j]) < 0.0 { 0.05 } else { 0.0 };
        let nested = if da[i] != db[j] { 0.2 } else { 0.0 };
        ba[i].0.dist(bb[j].0).powi(2) + ba[i].1.dist(bb[j].1).powi(2) + turned + nested
    };
    let total = |o: &[usize]| o.iter().enumerate().map(|(i, j)| cost(i, *j)).sum::<f32>();
    let same: Vec<usize> = (0..n).collect();
    let now = total(&same);
    // Swap pairs while that helps.
    let settle = |mut order: Vec<usize>| {
        for _ in 0..n {
            let mut better = false;
            for i in 0..n {
                for j in i + 1..n {
                    if cost(i, order[j]) + cost(j, order[i]) < cost(i, order[i]) + cost(j, order[j]) - 1e-5 {
                        order.swap(i, j);
                        better = true;
                    }
                }
            }
            if !better {
                break;
            }
        }
        order
    };
    // From the present order and from the nearest one of each, as swaps alone can get stuck.
    let mut left = same.clone();
    let nearest: Vec<usize> = (0..n).map(|i| left.remove((0..left.len()).min_by(|x, y| cost(i, left[*x]).total_cmp(&cost(i, left[*y]))).unwrap_or(0))).collect();
    let (order, other) = (settle(same), settle(nearest));
    let order = if total(&other) < total(&order) - 1e-5 { other } else { order };
    let best = total(&order);
    (best < now * 0.5 && now - best > 0.03).then_some(order)
}

/// Why the masters of a glyph do not match the default one, a line per difference. Contours and
/// nodes count from 0. Empty when nothing is wrong.
pub fn why_incompatible(project: &FontProject, glyph: &Glyph) -> Vec<String> {
    why_incompatible_with(project, glyph, &project.default_master_name())
}

/// The same against any master.
pub fn why_incompatible_with(project: &FontProject, glyph: &Glyph, main: &str) -> Vec<String> {
    let mut layers = project.masters.iter().filter_map(|m| Some((m.name.as_str(), glyph.layers.get(&m.name)?))).collect::<Vec<_>>();
    layers.sort_by_key(|(name, _)| *name != main);
    let Some((&(ref_name, ref_layer), others)) = layers.split_first() else { return Vec::new() };
    let refs = |l: &GlyphLayer| l.elements.iter().filter(|e| e.visible).filter_map(|e| e.component_ref.clone()).collect::<Vec<_>>();
    let mut out = Vec::new();
    for &(name, layer) in others {
        let (ra, rb) = (refs(ref_layer), refs(layer));
        if ra != rb {
            out.push(format!("components {}=[{}] {}=[{}]", ref_name, ra.join(" "), name, rb.join(" ")));
        }
        let (ca, cb) = (ref_layer.all_contours(), layer.all_contours());
        if ca.len() != cb.len() {
            out.push(format!("contour count {}={} {}={}", ref_name, ca.len(), name, cb.len()));
            continue;
        }
        if let Some(order) = better_order(&ca, &cb) {
            let moved: Vec<String> = order.iter().enumerate().filter(|(i, j)| i != *j).map(|(i, j)| format!("{} is {}", i, j)).collect();
            out.push(format!("contour order: of {} in {}, {}", ref_name, name, moved.join(", ")));
            continue;
        }
        for (i, (a, b)) in ca.iter().zip(&cb).enumerate() {
            if a.closed != b.closed {
                let word = |c: &Contour| if c.closed { "closed" } else { "open" };
                out.push(format!("contour {}: {}={} {}={}", i, ref_name, word(a), name, word(b)));
            }
            if a.nodes.len() != b.nodes.len() {
                out.push(format!("contour {}: node count {}={} {}={}", i, ref_name, a.nodes.len(), name, b.nodes.len()));
                continue;
            }
            if a.closed && b.closed && signed_area(a) * signed_area(b) < 0.0 {
                let way = |c: &Contour| if signed_area(c) < 0.0 { "clockwise" } else { "counterclockwise" };
                out.push(format!("contour {}: direction {}={} {}={}", i, ref_name, way(a), name, way(b)));
            } else if let Some(r) = other_start(a, b) {
                out.push(format!("contour {}: start point, node 0 of {} is node {} of {}", i, ref_name, r, name));
            } else if let Some((k, (x, y))) = a.nodes.iter().zip(&b.nodes).map(|(x, y)| (kind_letter(x), kind_letter(y))).enumerate().find(|(_, (x, y))| x != y) {
                out.push(format!("contour {} node {}: kind {}={} {}={}", i, k, ref_name, kind_name(x), name, kind_name(y)));
            }
        }
    }
    if out.is_empty() {
        let apart = others.iter().filter(|(_, l)| !crate::effects::compatible(project, ref_layer, l));
        out.extend(apart.map(|(name, _)| format!("live filters: their results in {} and {} cannot interpolate", ref_name, name)));
    }
    out
}

/// Split segment `segment` of a contour at `t` without changing its shape. Segments run from one
/// on-curve node to the next and count from 0 at the first on-curve node. Gives the new point.
pub fn insert_point(layer: &mut GlyphLayer, contour: usize, segment: usize, t: f32) -> Result<Pt, String> {
    if !(t > 0.0 && t < 1.0) {
        return Err("t must lie between 0 and 1".into());
    }
    let count = layer.all_contours().len();
    let c = layer.elements.iter_mut().filter(|e| e.visible).flat_map(|e| e.contours.iter_mut()).nth(contour).ok_or_else(|| format!("no contour {}; there are {}", contour, count))?;
    let n = c.nodes.len();
    let on: Vec<usize> = (0..n).filter(|i| c.nodes[*i].is_on_curve()).collect();
    let segments = if c.closed { on.len() } else { on.len().saturating_sub(1) };
    if segment >= segments {
        return Err(format!("no segment {}; contour {} has {}", segment, contour, segments));
    }
    let from = on[segment];
    let to = on[(segment + 1) % on.len()];
    let len = (to + n - from - 1) % n;
    let off: Vec<Node> = (1..=len).map(|k| c.nodes[(from + k) % n].clone()).collect();
    let (p0, p3) = (c.nodes[from].pt, c.nodes[to].pt);
    let (new, at) = match off.as_slice() {
        [] => {
            let p = p0.lerp(p3, t);
            (vec![Node::on(p.x, p.y, NodeKind::Corner)], p)
        }
        [a, b] if a.kind == NodeKind::OffCurveCubic && b.kind == NodeKind::OffCurveCubic => {
            let (l1, m, r2) = (p0.lerp(a.pt, t), a.pt.lerp(b.pt, t), b.pt.lerp(p3, t));
            let (l2, r1) = (l1.lerp(m, t), m.lerp(r2, t));
            let p = l2.lerp(r1, t);
            (vec![Node::off_cubic(l1.x, l1.y), Node::off_cubic(l2.x, l2.y), Node::on(p.x, p.y, NodeKind::Smooth), Node::off_cubic(r1.x, r1.y), Node::off_cubic(r2.x, r2.y)], p)
        }
        run if run.iter().all(|o| o.kind == NodeKind::OffCurveQuad) => {
            // A run of handles is a chain of curves joined halfway between them. The joins beside
            // the split become real points, as moving a handle would move them.
            let along = t * run.len() as f32;
            let k = (along as usize).min(run.len() - 1);
            let u = along - k as f32;
            let start = if k == 0 { p0 } else { run[k - 1].pt.lerp(run[k].pt, 0.5) };
            let end = if k + 1 == run.len() { p3 } else { run[k].pt.lerp(run[k + 1].pt, 0.5) };
            if u <= 0.0 {
                let mut new = run.to_vec();
                new.insert(k, Node::on(start.x, start.y, NodeKind::Smooth));
                (new, start)
            } else {
                let (l, r) = (start.lerp(run[k].pt, u), run[k].pt.lerp(end, u));
                let p = l.lerp(r, u);
                let mut new = run[..k].to_vec();
                if k > 0 {
                    new.push(Node::on(start.x, start.y, NodeKind::Smooth));
                }
                new.extend([Node::off_quad(l.x, l.y), Node::on(p.x, p.y, NodeKind::Smooth), Node::off_quad(r.x, r.y)]);
                if k + 1 < run.len() {
                    new.push(Node::on(end.x, end.y, NodeKind::Smooth));
                }
                new.extend_from_slice(&run[k + 1..]);
                (new, p)
            }
        }
        _ => return Err(format!("segment {} of contour {} mixes kinds of handles", segment, contour)),
    };
    // Rebuild from the first node on, so that node 0 stays node 0 unless the segment runs past it.
    let mut old_at = vec![None; n];
    let mut nodes = Vec::with_capacity(n + new.len());
    let wraps = from + len >= n;
    let (first, last) = if wraps { ((to + n) % n, from) } else { (0, n - 1) };
    for i in first..=last {
        if i > from && i <= from + len {
            continue;
        }
        old_at[i] = Some(nodes.len());
        nodes.push(c.nodes[i].clone());
        if i == from {
            nodes.extend(new.iter().cloned());
        }
    }
    c.nodes = nodes;
    layer.sigma_trajectories.retain_mut(|s| {
        if s.contour_idx != contour {
            return true;
        }
        let now = old_at.get(s.node_idx).copied().flatten();
        s.node_idx = now.unwrap_or(s.node_idx);
        now.is_some()
    });
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(contours: Vec<Contour>) -> GlyphLayer {
        GlyphLayer::new("Regular", 500.0, vec![Element::outline("o", contours)])
    }

    /// Farthest any point of the flattened `a` lies from the lines of `b`.
    fn apart(a: &Contour, b: &Contour) -> f32 {
        let (pa, pb) = (crate::geometry::flatten_contour(a, 512), crate::geometry::flatten_contour(b, 512));
        pa.iter().map(|p| pb.iter().map(|q| p.dist(*q)).fold(f32::INFINITY, f32::min)).fold(0.0, f32::max)
    }

    #[test]
    fn a_split_segment_keeps_its_shape() {
        let cubic = Contour::new(vec![Node::on(0.0, 0.0, NodeKind::Corner), Node::off_cubic(0.0, 60.0), Node::off_cubic(40.0, 100.0), Node::on(100.0, 100.0, NodeKind::Corner)], true);
        let quad = Contour::new(vec![Node::on(0.0, 0.0, NodeKind::Corner), Node::off_quad(0.0, 100.0), Node::on(100.0, 100.0, NodeKind::Corner)], true);
        for c in [cubic, quad] {
            let mut l = layer(vec![c.clone()]);
            l.sigma_trajectories.push(SigmaTrajectory { contour_idx: 0, node_idx: c.nodes.len() - 1, ctrl1_delta: Pt::new(1.0, 1.0), ctrl2_delta: None });
            insert_point(&mut l, 0, 0, 0.3).unwrap();
            let now = l.all_contours()[0].clone();
            assert!(now.nodes.len() > c.nodes.len());
            assert!(apart(&now, &c) < 0.3 && apart(&c, &now) < 0.3);
            assert_eq!(now.nodes[l.sigma_trajectories[0].node_idx].pt, Pt::new(100.0, 100.0));
            // The closing line, past the last node.
            let p = insert_point(&mut l, 0, 2, 0.5).unwrap();
            assert_eq!(p, Pt::new(50.0, 50.0));
            assert_eq!(l.all_contours()[0].nodes.last().unwrap().pt, p);
            assert!(insert_point(&mut l, 0, 9, 0.5).is_err() && insert_point(&mut l, 0, 0, 1.0).is_err());
        }
    }

    #[test]
    fn a_split_run_of_quadratic_handles_keeps_its_joins() {
        let c = Contour::new(vec![Node::on(0.0, 0.0, NodeKind::Corner), Node::off_quad(0.0, 50.0), Node::off_quad(50.0, 100.0), Node::on(100.0, 100.0, NodeKind::Corner)], false);
        let mut l = layer(vec![c.clone()]);
        insert_point(&mut l, 0, 0, 0.75).unwrap();
        let pts: Vec<(f32, f32)> = l.all_contours()[0].nodes.iter().map(|n| (n.pt.x, n.pt.y)).collect();
        assert_eq!(pts, vec![(0.0, 0.0), (0.0, 50.0), (25.0, 75.0), (37.5, 87.5), (56.25, 93.75), (75.0, 100.0), (100.0, 100.0)]);
        let mut l = layer(vec![c]);
        assert_eq!(insert_point(&mut l, 0, 0, 0.5).unwrap(), Pt::new(25.0, 75.0));
        assert_eq!(l.all_contours()[0].nodes.len(), 5);
    }

    #[test]
    fn a_segment_past_the_start_of_the_list_splits() {
        let c = Contour::new(vec![Node::off_cubic(40.0, 100.0), Node::on(100.0, 100.0, NodeKind::Corner), Node::on(0.0, 0.0, NodeKind::Corner), Node::off_cubic(0.0, 60.0)], true);
        let mut l = layer(vec![c]);
        insert_point(&mut l, 0, 1, 0.5).unwrap();
        let kinds: String = l.all_contours()[0].nodes.iter().map(kind_letter).collect();
        assert_eq!(kinds, "nnccncc");
    }

    #[test]
    fn differences_between_masters_are_named() {
        let p = crate::opentype::seed_demo_project();
        let names: Vec<String> = p.masters.iter().map(|m| m.name.clone()).collect();
        let main = p.default_master_name();
        let other = names.iter().find(|n| **n != main).unwrap().clone();
        let base = Contour::new([(0.0, 0.0), (0.0, 700.0), (300.0, 700.0), (300.0, 0.0), (150.0, -90.0)].iter().map(|(x, y)| Node::on(*x, *y, NodeKind::Corner)).collect(), true);
        let say = |contours: Vec<Contour>| {
            let mut g = p.glyphs.values().next().unwrap().clone();
            g.layers.clear();
            g.layers.insert(main.clone(), layer(vec![base.clone()]));
            g.layers.insert(other.clone(), layer(contours));
            why_incompatible(&p, &g).join("|")
        };
        assert_eq!(say(vec![base.clone()]), "");
        assert!(say(vec![]).starts_with("contour count"));
        let mut c = base.clone();
        c.nodes.pop();
        assert!(say(vec![c]).contains("node count"));
        let mut c = base.clone();
        c.nodes[2].kind = NodeKind::OffCurveQuad;
        assert!(say(vec![c]).starts_with("contour 0 node 2: kind"));
        let mut c = base.clone();
        c.nodes.rotate_right(2);
        assert!(say(vec![c]).contains("is node 2 of"));
        let mut c = base.clone();
        c.nodes.reverse();
        assert!(say(vec![c]).contains("direction"));
    }
}
