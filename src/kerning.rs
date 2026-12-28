//! FontLab 9 **Superkerning**, **Optical & Neural Auto-Space**, and **Auto-Kern** engine.

use crate::geometry::flatten_contour;
use crate::model::{FontProject, GlyphLayer, Pt};

/// FontLab 9 Superkerning panel display modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuperkerningView {
    /// Compact rows with Left, Value, and Right columns + class badges.
    TableView,
    /// Pair set inside a real word from the pair list without class overlays.
    SimplePreview,
    /// Pair with translucent overlays of other kerning-class members to catch accent/terminal collisions.
    DetailedPreview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpacingAlgorithm {
    Optical,
    NeuralHeuristic,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KerningRow {
    pub left: String,
    pub right: String,
    pub value: i32,
    pub sample_word: String,
    pub left_class: Option<String>,
    pub right_class: Option<String>,
    pub is_suggested: bool,
}

/// Compute horizontal envelope profiles (leftmost X and rightmost X per vertical slice)
/// for optical spacing and kerning analysis.
fn horizontal_profile(layer: &GlyphLayer, slices: usize, y_min: f32, y_max: f32) -> (Vec<Option<f32>>, Vec<Option<f32>>) {
    let mut left = vec![None::<f32>; slices];
    let mut right = vec![None::<f32>; slices];
    let span = (y_max - y_min).max(1.0);

    for c in layer.all_contours() {
        let pts = flatten_contour(c, 12);
        for p in pts {
            let idx = (((p.y - y_min) / span) * slices as f32).floor() as isize;
            if idx >= 0 && (idx as usize) < slices {
                let s = idx as usize;
                left[s] = Some(left[s].map(|v| v.min(p.x)).unwrap_or(p.x));
                right[s] = Some(right[s].map(|v| v.max(p.x)).unwrap_or(p.x));
            }
        }
    }
    (left, right)
}

/// Where the outline of a drawn layer should stand: how far to move it and its new advance width,
/// from the white its sides leave open.
pub(crate) fn side_room(flat: &GlyphLayer, target_sidebearing: f32, algo: SpacingAlgorithm) -> Option<(f32, f32)> {
    let (x0, y0, x1, y1) = flat.bounds()?;
    let (lprof, rprof) = horizontal_profile(flat, 16, y0, y1);
    let mut l_open = 0.0f32;
    let mut r_open = 0.0f32;
    let mut cnt = 0.0f32;
    for (l, r) in lprof.iter().zip(rprof.iter()) {
        if let (Some(lx), Some(rx)) = (l, r) {
            l_open += (lx - x0).max(0.0);
            r_open += (x1 - rx).max(0.0);
            cnt += 1.0;
        }
    }
    let avg_l = if cnt > 0.0 { l_open / cnt } else { 0.0 };
    let avg_r = if cnt > 0.0 { r_open / cnt } else { 0.0 };

    // Neural-heuristic applies a smooth non-linear optical damping curve to open sides (like A, V, T, L).
    let factor = match algo {
        SpacingAlgorithm::Optical => 0.35,
        SpacingAlgorithm::NeuralHeuristic => 0.44,
    };
    let new_lsb = (target_sidebearing - avg_l * factor).clamp(target_sidebearing * 0.25, target_sidebearing * 1.2);
    let new_rsb = (target_sidebearing - avg_r * factor).clamp(target_sidebearing * 0.25, target_sidebearing * 1.2);
    Some((new_lsb - x0, (x1 - x0) + new_lsb + new_rsb))
}

/// **Auto Space** of one drawn layer; anchors and components move with the outline.
pub fn auto_space_layer(layer: &mut GlyphLayer, target_sidebearing: f32, algo: SpacingAlgorithm) -> (f32, f32) {
    let Some((dx, width)) = side_room(layer, target_sidebearing, algo) else {
        return (0.0, 0.0);
    };
    crate::autofit::shift(layer, dx);
    layer.advance_width = width;
    let (x0, _, x1, _) = layer.bounds().unwrap_or_default();
    (x0, width - x1)
}

/// FontLab 9 **Auto Kern** (Optical or Neural-Heuristic):
/// computes a suggested kerning value (in UPM) for `(left_layer, right_layer)`.
pub fn suggest_kerning_pair(
    left_layer: &GlyphLayer,
    right_layer: &GlyphLayer,
    target_gap: f32,
    algo: SpacingAlgorithm,
) -> i32 {
    let (Some((_, ly0, _, ly1)), Some((_, ry0, _, ry1))) = (left_layer.bounds(), right_layer.bounds()) else {
        return 0;
    };
    let y0 = ly0.min(ry0);
    let y1 = ly1.max(ry1);
    let (_, l_right) = horizontal_profile(left_layer, 20, y0, y1);
    let (r_left, _) = horizontal_profile(right_layer, 20, y0, y1);

    let mut min_gap = f32::INFINITY;
    let mut sum_gap = 0.0f32;
    let mut count = 0usize;
    for (lr, rl) in l_right.iter().zip(r_left.iter()) {
        if let (Some(rx), Some(lx)) = (lr, rl) {
            let gap = (left_layer.advance_width - rx) + lx;
            min_gap = min_gap.min(gap);
            sum_gap += gap;
            count += 1;
        }
    }
    if count == 0 || !min_gap.is_finite() {
        return 0;
    }
    let avg_gap = sum_gap / count as f32;
    let effective_gap = match algo {
        SpacingAlgorithm::Optical => min_gap * 0.7 + avg_gap * 0.3,
        SpacingAlgorithm::NeuralHeuristic => min_gap * 0.55 + avg_gap * 0.45,
    };
    let raw = (target_gap - effective_gap).round() as i32;
    // Snap to 5-unit grid and ignore tiny noise (< 10u)
    let snapped = (raw / 5) * 5;
    if snapped.abs() < 10 {
        0
    } else {
        snapped.clamp(-240, 120)
    }
}

/// Apply a group relative kerning adjustment across multiple pairs with a single Undo snapshot.
pub fn adjust_kerning_group(project: &mut FontProject, master: &str, pairs: &[(String, String)], delta: i32) {
    project.push_undo();
    for pair in pairs {
        let v = project.kern_value(master, pair) + delta;
        project.set_kern(master, pair.clone(), v);
    }
}

/// Optical shape classification for sidebearing & kerning priors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpticalShapeClass {
    Straight,
    Round,
    Diagonal,
    Overhang,
    TamilCurved,
    Punctuation,
}

/// Classify a glyph name into an optical spacing shape class.
pub fn classify_optical_shape(name: &str) -> OpticalShapeClass {
    match name {
        "O" | "Q" | "C" | "G" | "D" | "o" | "c" | "e" | "d" | "q" | "b" | "p" | "zero" => {
            OpticalShapeClass::Round
        }
        "A" | "V" | "W" | "X" | "Y" | "K" | "v" | "w" | "x" | "y" => OpticalShapeClass::Diagonal,
        "T" | "F" | "P" | "L" | "r" | "f" => OpticalShapeClass::Overhang,
        "period" | "comma" | "colon" | "semicolon" | "hyphen" | "quoteleft" | "quoteright" => {
            OpticalShapeClass::Punctuation
        }
        n if n.starts_with("uni0B") || n == "kssa" => OpticalShapeClass::TamilCurved,
        _ => OpticalShapeClass::Straight,
    }
}

/// The outline of a glyph as closed lines, components drawn in, with its advance width.
struct Shape {
    lines: Vec<Vec<Pt>>,
    advance: f32,
}

fn to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let d = b.sub(a);
    let t = (((p.x - a.x) * d.x + (p.y - a.y) * d.y) / (d.x * d.x + d.y * d.y).max(1e-9)).clamp(0.0, 1.0);
    p.dist(a.lerp(b, t))
}

fn cross(a: Pt, b: Pt, c: Pt) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn is_inside(lines: &[Vec<Pt>], p: Pt) -> bool {
    let mut wind = 0;
    for l in lines {
        for (a, b) in l.iter().zip(l.iter().cycle().skip(1)) {
            if (a.y <= p.y) != (b.y <= p.y) && a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) > p.x {
                wind += if b.y > a.y { 1 } else { -1 };
            }
        }
    }
    wind != 0
}

/// Shortest distance between two outlines, the second moved right by `dx`; 0 where they touch.
fn shape_distance(left: &Shape, right: &Shape, dx: f32) -> f32 {
    let moved: Vec<Vec<Pt>> = right.lines.iter().map(|l| l.iter().map(|p| Pt::new(p.x + dx, p.y)).collect()).collect();
    let starts_in = |a: &[Vec<Pt>], b: &[Vec<Pt>]| a.iter().filter_map(|l| l.first()).any(|p| is_inside(b, *p));
    if starts_in(&left.lines, &moved) || starts_in(&moved, &left.lines) {
        return 0.0;
    }
    let mut best = f32::INFINITY;
    for l in &left.lines {
        for (a, b) in l.iter().zip(l.iter().cycle().skip(1)) {
            for m in &moved {
                for (c, d) in m.iter().zip(m.iter().cycle().skip(1)) {
                    // Too far apart sideways to beat the best so far.
                    if c.x.min(d.x) - a.x.max(b.x) >= best {
                        continue;
                    }
                    if cross(*a, *b, *c) * cross(*a, *b, *d) < 0.0 && cross(*c, *d, *a) * cross(*c, *d, *b) < 0.0 {
                        return 0.0;
                    }
                    best = best.min(to_segment(*a, *c, *d)).min(to_segment(*b, *c, *d)).min(to_segment(*c, *a, *b)).min(to_segment(*d, *a, *b));
                }
            }
        }
    }
    best
}

/// Suspicious kerning of a master, worst first: unknown glyphs, pairs that collide, gaps far from
/// the median, and exceptions that repeat the value of their class. A class is measured by its
/// first drawn member.
pub fn kern_audit(project: &FontProject, master: &str) -> Vec<String> {
    let mut pairs: Vec<&(String, String)> = project.kerning_pairs.keys().collect();
    pairs.extend(project.master_kerning.get(master).into_iter().flat_map(|m| m.keys()).filter(|p| !project.kerning_pairs.contains_key(*p)));
    let known = |side: &str| if side.starts_with('@') { project.kerning_class(side).is_some() } else { project.glyphs.contains_key(side) };
    let mut found: Vec<(u8, f32, String)> = Vec::new();
    for (class, members) in &project.kerning_classes {
        let lost: Vec<&str> = members.iter().map(|m| m.as_str()).filter(|m| !project.glyphs.contains_key(*m)).collect();
        if let Some(first) = lost.first() {
            found.push((0, 0.0, format!("unknown glyph {} in class {}{}", first, class, if lost.len() > 1 { format!(" and {} more", lost.len() - 1) } else { String::new() })));
        }
    }
    let mut shapes: std::collections::BTreeMap<&str, Option<Shape>> = Default::default();
    let mut gaps: Vec<(f32, String)> = Vec::new();
    let dirs = crate::kern_groups::Directions::new(project);
    let classes = project.classes_of();
    let all_masters: Vec<&str> = project.masters.iter().map(|m| m.name.as_str()).collect();
    for pair in pairs {
        let (l, r) = (pair.0.as_str(), pair.1.as_str());
        if let Some(side) = [l, r].into_iter().find(|s| !known(s)) {
            found.push((0, 0.0, format!("unknown {} in {} {}", side, l, r)));
            continue;
        }
        let value = project.kern_value(master, pair);
        for side in [l, r] {
            shapes.entry(side).or_insert_with(|| {
                let one = [side.to_string()];
                let members = project.kerning_class(side).map_or(&one[..], |m| m);
                members.iter().find_map(|m| {
                    let layer = project.glyphs.get(m)?.layers.get(master)?;
                    let flat = crate::ttf_compiler::flatten_layer_components(project, layer, master);
                    let lines: Vec<Vec<Pt>> = flat.all_contours().into_iter().map(|c| flatten_contour(c, 6)).filter(|l| l.len() > 1).collect();
                    (!lines.is_empty()).then_some(Shape { lines, advance: flat.advance_width })
                })
            });
        }
        if let (Some(Some(a)), Some(Some(b))) = (shapes.get(l), shapes.get(r)) {
            let (a, b) = if dirs.pair(project, l, r) { (b, a) } else { (a, b) };
            gaps.push((shape_distance(a, b, a.advance + value as f32), format!("{} {} {}", l, r, value)));
        }
        // An exception is only idle when it says the same as its class in every master.
        let same = |m: &str| {
            let through = std::cell::Cell::new(false);
            let v = crate::model::pair_through_classes(pair, &classes, |p| {
                let known = p != pair && (project.kerning_pairs.contains_key(p) || project.master_kerning.get(m).is_some_and(|k| k.contains_key(p)));
                through.set(through.get() || known);
                known.then(|| project.kern_value(m, p))
            });
            through.get() && v == project.kern_value(m, pair)
        };
        if all_masters.iter().all(|m| same(m)) {
            found.push((4, 0.0, format!("same as class: {} {} {}", l, r, value)));
        }
    }
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let median = gaps.get(gaps.len() / 2).map_or(0.0, |g| g.0);
    // With a few pairs there is no usual gap to compare with. Letters of a joined script all touch.
    let enough = gaps.len() >= 5;
    for (gap, what) in &gaps {
        if *gap <= 0.0 && (median > 0.0 || !enough) {
            found.push((1, 0.0, format!("collide: {}", what)));
        } else if enough && *gap < median * 0.4 {
            found.push((2, *gap, format!("tight: {} gap {:.0}", what, gap)));
        } else if enough && median > 0.0 && *gap > median * 2.5 {
            found.push((3, -gap, format!("wide: {} gap {:.0}", what, gap)));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let total = found.len();
    let mut out = vec![format!("kern_audit {}: {} pairs measured, median gap {:.0}, {} suspicious", master, gaps.len(), median, total)];
    out.extend(found.into_iter().take(20).map(|f| f.2));
    if total > 20 {
        out.push(format!("and {} more", total - 20));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Element, Glyph};

    #[test]
    fn suspicious_pairs_are_listed_worst_first() {
        let mut p = crate::opentype::seed_demo_project();
        let master = p.default_master_name();
        p.masters.retain(|m| m.name == master);
        p.kerning_pairs.clear();
        p.master_kerning.clear();
        p.kerning_classes.clear();
        let like = p.glyphs.values().next().unwrap().clone();
        for name in ["a", "b", "c"] {
            let mut g = Glyph { name: name.into(), ..like.clone() };
            g.layers.clear();
            g.layers.insert(master.clone(), GlyphLayer::new(master.clone(), 200.0, vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, 150.0, 500.0)])]));
            p.glyphs.insert(name.into(), g);
        }
        p.kerning_classes.insert("L".into(), vec!["a".into()]);
        for (l, r, v) in [("a", "a", 0), ("a", "b", 10), ("@L", "b", 10), ("b", "a", 0), ("b", "b", -120), ("b", "c", -80), ("c", "a", 300), ("c", "nope", 5), ("c", "b", 0)] {
            p.kerning_pairs.insert((l.into(), r.into()), v);
        }
        let out = kern_audit(&p, &master);
        assert_eq!(out[1..], ["unknown nope in c nope", "collide: b b -120", "tight: b c -80 gap 20", "wide: c a 300 gap 400", "same as class: a b 10"]);
        assert!(out[0].contains("median gap 100"));
        p.kerning_pairs.insert(("a".into(), "b".into()), 12);
        assert!(!kern_audit(&p, &master).iter().any(|l| l.starts_with("same as class")));
    }
}
