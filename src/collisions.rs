//! Marks and dots that run into other ink in shaped text: a mark with its base, with another
//! mark or with a neighbour, and the dot of one letter with the letter beside it.

use crate::geometry::flatten_contour;
use crate::model::{FontProject, Pt};
use crate::proof::{ShapeOptions, Shaper, Spot};
use crate::shape_steps::Shaping;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// Outlines as polygons.
pub(crate) type Shape = Vec<Vec<Pt>>;
type Box4 = (f32, f32, f32, f32);

pub(crate) fn shape(project: &FontProject, master: &str, name: &str) -> Shape {
    crate::proof::contours(project, master, name).iter().filter(|c| c.closed).map(|c| flatten_contour(c, 12)).filter(|p| p.len() > 2).collect()
}

fn bounds<'a>(pts: impl Iterator<Item = &'a Pt>) -> Box4 {
    pts.fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y)))
}

/// Where a straight line runs through ink: at height `at`, or at that x when `upright`.
pub(crate) fn spans(shape: &[Vec<Pt>], at: f32, upright: bool) -> Vec<(f32, f32)> {
    let mut hits: Vec<(f32, i32)> = Vec::new();
    for poly in shape {
        for (i, a) in poly.iter().enumerate() {
            let b = poly[(i + 1) % poly.len()];
            let ((a0, a1), (b0, b1)) = if upright { ((a.y, a.x), (b.y, b.x)) } else { ((a.x, a.y), (b.x, b.y)) };
            if (a1 <= at) != (b1 <= at) {
                hits.push((a0 + (at - a1) / (b1 - a1) * (b0 - a0), if b1 > a1 { 1 } else { -1 }));
            }
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut out, mut wind, mut from) = (Vec::new(), 0, 0.0);
    for (x, d) in hits {
        if wind == 0 {
            from = x;
        }
        wind += d;
        if wind == 0 {
            out.push((from, x));
        }
    }
    out
}

/// A connected piece of a glyph with its counters.
struct Piece {
    shape: Shape,
    bounds: Box4,
    /// Small beside the largest piece: a dot, a dieresis.
    dot: bool,
}

struct Known {
    pieces: Vec<Piece>,
    bounds: Box4,
    mark: bool,
    /// Drawn to touch its own base, such as a cedilla.
    attaches: bool,
}

fn inside(p: Pt, poly: &[Pt]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) {
            let x_cross = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if p.x < x_cross {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn pieces(shape: Shape) -> Vec<Piece> {
    let boxes: Vec<Box4> = shape.iter().map(|p| bounds(p.iter())).collect();
    let mut group: Vec<usize> = (0..shape.len()).collect();
    for i in 0..shape.len() {
        for j in 0..i {
            let (a, b) = (boxes[i], boxes[j]);
            let near = a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3;
            if group[i] != group[j] && near && (shape[i].iter().any(|p| inside(*p, &shape[j])) || shape[j].iter().any(|p| inside(*p, &shape[i]))) {
                let (from, to) = (group[i], group[j]);
                group.iter_mut().filter(|g| **g == from).for_each(|g| *g = to);
            }
        }
    }
    let mut by: BTreeMap<usize, Shape> = BTreeMap::new();
    for (g, poly) in group.into_iter().zip(shape) {
        by.entry(g).or_default().push(poly);
    }
    let size = |b: Box4| (b.2 - b.0) * (b.3 - b.1);
    let mut out: Vec<Piece> = by.into_values().map(|shape| Piece { bounds: bounds(shape.iter().flatten()), shape, dot: false }).collect();
    let largest = out.iter().map(|p| size(p.bounds)).fold(0.0, f32::max);
    out.iter_mut().for_each(|p| p.dot = size(p.bounds) < largest * 0.35);
    out
}

/// Marks that are drawn to touch the letter they belong to.
fn attaches(u: u32) -> bool {
    let free_indic = matches!(u, 0xBCD | 0x951..=0x954) || matches!(u & 0x7F, 0x01 | 0x02 | 0x3C);
    matches!(u, 0x31B | 0x321 | 0x322 | 0x327 | 0x328 | 0x334..=0x338 | 0x488 | 0x489 | 0x20D2 | 0x20D3 | 0x20D8..=0x20E0 | 0x20E2..=0x20E6 | 0x20EA | 0x20EB)
        || (0x900..0xE00).contains(&u) && !free_indic
        || matches!(u, 0xF00..=0x109F | 0x1700..=0x17FF | 0x1900..=0x1AAF | 0x1B00..=0x1CCF | 0xA800..=0xABFF | 0x11000..=0x11FFF)
}

/// One place where ink meets.
#[derive(Debug, Clone, PartialEq)]
pub struct Collision {
    /// The mark, or the letter whose dot it is.
    pub glyph: String,
    pub other: String,
    /// The composed glyph when both are parts of one.
    pub within: Option<String>,
    pub dot: bool,
    /// Width and height of the overlap; 0 when the two are only nearer than allowed.
    pub size: (f32, f32),
    /// Free space between them, 0 when they overlap.
    pub gap: f32,
    /// Middle of the overlap, from the origin of `glyph`, or of `within`.
    pub at: (f32, f32),
    pub times: usize,
}

/// What to look for.
#[derive(Debug, Clone, Default)]
pub struct Look {
    pub shape: ShapeOptions,
    /// Report ink that is nearer than this, too.
    pub gap: f32,
    /// Every letter with every mark of its script.
    pub every: bool,
}

impl Look {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut out = Self::default();
        let mut rest = Vec::new();
        for w in text.split_whitespace() {
            if w == "every" {
                out.every = true;
            } else if let Some(v) = w.strip_prefix("gap=") {
                out.gap = v.parse::<f32>().ok().filter(|v| (0.0..=1000.0).contains(v)).ok_or_else(|| format!("`{v}` is not a distance in units"))?;
            } else {
                rest.push(w);
            }
        }
        out.shape = ShapeOptions::parse(&rest.join(" "))?;
        Ok(out)
    }
}

/// Middle, size and distance of the place where two shapes meet or come too near.
fn meet(a: &Shape, b: &Shape, (ax, ay): (f32, f32), (bx, by): (f32, f32), (ba, bb): (Box4, Box4), step: f32, gap: f32) -> Option<((f32, f32), (f32, f32), f32)> {
    let (ba, bb) = ((ba.0 + ax, ba.1 + ay, ba.2 + ax, ba.3 + ay), (bb.0 + bx, bb.1 + by, bb.2 + bx, bb.3 + by));
    if ba.0 > bb.2 + gap || bb.0 > ba.2 + gap || ba.1 > bb.3 + gap || bb.1 > ba.3 + gap {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut y = ba.1.max(bb.1) + step * 0.5;
    while y < ba.3.min(bb.3) {
        let others = spans(b, y - by, false);
        for s in spans(a, y - ay, false) {
            for o in &others {
                let (l, r) = ((s.0 + ax).max(o.0 + bx), (s.1 + ax).min(o.1 + bx));
                if r - l > step {
                    (x0, x1, y0, y1) = (x0.min(l), x1.max(r), y0.min(y - step * 0.5), y1.max(y + step * 0.5));
                }
            }
        }
        y += step;
    }
    if x1 > x0 {
        let (y0, y1) = (y0.max(ba.1).max(bb.1), y1.min(ba.3).min(bb.3));
        // A line of one row is only a touch.
        return (y1 - y0 > step * 1.5).then_some((((x0 + x1) * 0.5, (y0 + y1) * 0.5), (x1 - x0, y1 - y0), 0.0));
    }
    if gap <= 0.0 {
        return None;
    }
    let mut best = (f32::MAX, (0.0, 0.0));
    for (s, so, o, oo) in [(a, (ax, ay), b, (bx, by)), (b, (bx, by), a, (ax, ay))] {
        for p in s.iter().flatten() {
            let p = (p.x + so.0 - oo.0, p.y + so.1 - oo.1);
            for poly in o {
                for (i, e) in poly.iter().enumerate() {
                    let f = poly[(i + 1) % poly.len()];
                    let (dx, dy) = (f.x - e.x, f.y - e.y);
                    let t = (((p.0 - e.x) * dx + (p.1 - e.y) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
                    let q = (e.x + dx * t, e.y + dy * t);
                    let d = (q.0 - p.0).hypot(q.1 - p.1);
                    if d < best.0 {
                        best = (d, ((p.0 + q.0) * 0.5 + oo.0, (p.1 + q.1) * 0.5 + oo.1));
                    }
                }
            }
        }
    }
    (best.0 < gap).then_some((best.1, (0.0, 0.0), best.0))
}

/// Accents and dots that stand for themselves and are used to compose letters.
fn spacing_accent(u: u32) -> bool {
    matches!(u, 0x60 | 0xA8 | 0xAF | 0xB4 | 0x2C6 | 0x2C7 | 0x2C9..=0x2CB | 0x2D8..=0x2DA | 0x2DC | 0x2DD | 0x384 | 0x385 | 0x1FBD..=0x1FC1 | 0x1FCD..=0x1FCF | 0x1FDD..=0x1FDF | 0x1FED..=0x1FEF | 0x1FFD | 0x1FFE | 0xFBB2..=0xFBC1)
}

/// Marks that run into other parts of the glyph they are composed into.
fn inside_glyph(project: &FontProject, master: &str, name: &str, steps: &Shaping, step: f32, gap: f32) -> Vec<Collision> {
    if project.glyphs.get(name).is_none_or(|g| !g.layers.values().any(|l| l.elements.iter().filter(|e| e.visible).count() > 1 && l.elements.iter().any(|e| e.component_ref.is_some()))) {
        return Vec::new();
    }
    let Some(layer) = crate::instances::layer_at(project, name, master) else { return Vec::new() };
    let code = |n: &str| project.glyphs.get(n).and_then(|g| g.unicode);
    let mark = |n: &str| {
        let u = code(n).or_else(|| n.split_once('.').and_then(|s| code(s.0))).or_else(|| crate::glyph_db::unicode_for_name(n));
        u.map_or_else(|| steps.is_mark(n), |u| (crate::shape_steps::is_mark(u) || spacing_accent(u)) && !attaches(u))
    };
    let parts: Vec<(String, bool, Shape, Box4)> = layer
        .elements
        .iter()
        .filter(|e| e.visible)
        .map(|e| {
            let mut one = (*layer).clone();
            one.elements = vec![e.clone()];
            let shape: Shape = crate::ttf_compiler::resolved_layer_contours(project, &one, master, 0).iter().filter(|c| c.closed).map(|c| flatten_contour(c, 12)).filter(|p| p.len() > 2).collect();
            let bounds = bounds(shape.iter().flatten());
            (e.component_ref.clone().unwrap_or_else(|| "the outline".into()), e.component_ref.as_deref().is_some_and(mark), shape, bounds)
        })
        .collect();
    let mut out = Vec::new();
    for (i, a) in parts.iter().enumerate().filter(|p| p.1 .1) {
        for (_, b) in parts.iter().enumerate().filter(|(j, b)| *j != i && (!b.1 || *j < i)) {
            if let Some((at, size, gap)) = meet(&a.2, &b.2, (0.0, 0.0), (0.0, 0.0), (a.3, b.3), step, gap) {
                out.push(Collision { glyph: a.0.clone(), other: b.0.clone(), within: Some(name.to_string()), dot: false, size, gap, at, times: 1 });
            }
        }
    }
    out
}

/// Two glyphs and how the second stands to the first.
fn place(g: &Spot, o: &Spot) -> (String, String, i32, i32) {
    (g.name.clone(), o.name.clone(), (o.x - g.x).round() as i32, (o.y - g.y).round() as i32)
}

/// Look through shaped text; the same pair in the same place is counted, not repeated.
///
/// With `every`, pairs without anchors for each other are left out when the font has anchors.
pub fn find(project: &FontProject, master: &str, text: &str, look: &Look) -> Result<Vec<Collision>, String> {
    let shaper = Shaper::new(project, master);
    let steps = Shaping::new(project, master);
    let texts: Vec<String> = if look.every { every(project)? } else { look.shape.text_for(project, text)?.0.split(['\n', '|']).map(str::to_string).collect() };
    let step = (project.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm) / 1000.0).max(0.25);
    let anchored = if look.every { steps.anchored() } else { Default::default() };
    let mut known: HashMap<(String, bool, bool), Rc<Known>> = HashMap::new();
    let mut found: Vec<Collision> = Vec::new();
    let mut seen: HashMap<(String, String, i32, i32), Option<usize>> = HashMap::new();
    // What one letter is made of touches as it was drawn: a ring on a leg, a stroke through a bowl.
    let mut own: HashSet<(String, String, i32, i32)> = HashSet::new();
    let singles: BTreeSet<char> = texts.iter().filter_map(|t| crate::shape_steps::typed(project, t).ok()).flat_map(|t| t.chars().collect::<Vec<_>>()).collect();
    for c in singles {
        let line = shaper.spots(project, master, &c.to_string(), &look.shape);
        for g in &line {
            own.extend(line.iter().map(|o| place(g, o)));
        }
    }
    // Parts of composed glyphs: those of the text, or all of the font.
    let mut composed: HashMap<String, Vec<Collision>> = HashMap::new();
    if look.every {
        composed.extend(project.glyphs.keys().map(|n| (n.clone(), inside_glyph(project, master, n, &steps, step, look.gap))));
    }
    for text in texts {
        let line = shaper.spots(project, master, &text, &look.shape);
        for g in line.iter().filter(|_| !look.every) {
            match composed.entry(g.name.clone()) {
                Entry::Occupied(mut e) => e.get_mut().iter_mut().for_each(|c| c.times += 1),
                Entry::Vacant(e) => {
                    e.insert(inside_glyph(project, master, &g.name, &steps, step, look.gap));
                }
            }
        }
        let typed = crate::shape_steps::typed(project, &text).unwrap_or_default();
        let clusters: BTreeSet<usize> = line.iter().map(|g| g.cluster).collect();
        // Another form of a sign that touches its letter does so, too.
        let near = |g: &Spot| {
            let end = clusters.range(g.cluster + 1..).next().copied().unwrap_or(typed.len());
            typed.get(g.cluster..end).is_some_and(|t| t.chars().any(|c| attaches(c as u32) && crate::shape_steps::is_mark(c as u32)))
        };
        let info: Vec<Rc<Known>> = line
            .iter()
            .map(|g| {
                let near = near(g);
                known.entry((g.name.clone(), near, g.width == 0.0)).or_insert_with(|| {
                    let code = |n: &str| project.glyphs.get(n).and_then(|g| g.unicode);
                    let u = code(&g.name).or_else(|| code(g.name.split('.').next().unwrap_or("")));
                    let shape = shape(project, master, &g.name);
                    let bounds = bounds(shape.iter().flatten());
                    // Signs that take room of their own stand beside the letter like another letter.
                    let mark = g.width == 0.0 && (steps.is_mark(&g.name) || code(&g.name).is_some_and(crate::shape_steps::is_mark));
                    Rc::new(Known { pieces: pieces(shape), bounds, mark, attaches: u.map_or(near, attaches) })
                }).clone()
            })
            .collect();
        // Only glyphs whose boxes reach each other can meet; the widest glyph limits the search.
        let mut order: Vec<usize> = (0..line.len()).filter(|i| !info[*i].pieces.is_empty()).collect();
        order.sort_by(|a, b| (line[*a].x + info[*a].bounds.0).total_cmp(&(line[*b].x + info[*b].bounds.0)));
        for (k, &i) in order.iter().enumerate() {
            let end = line[i].x + info[i].bounds.2 + look.gap;
            for &j in order[k + 1..].iter().take_while(|j| line[**j].x + info[**j].bounds.0 <= end) {
                // The mark comes first, then the glyph with the dot.
                for (i, j) in [(i, j), (j, i)] {
                    let (a, b) = (&info[i], &info[j]);
                    if b.mark && (!a.mark || j < i) || a.mark && !b.mark && a.attaches && line[i].cluster == line[j].cluster {
                        continue;
                    }
                    if a.mark && b.mark && line[i].cluster == line[j].cluster && (a.attaches || b.attaches) {
                        continue;
                    }
                    let (g, o): (&Spot, &Spot) = (&line[i], &line[j]);
                    if !anchored.is_empty() && !anchored.contains(&(o.name.as_str(), g.name.as_str())) {
                        continue;
                    }
                    let (dx, dy) = (o.x - g.x, o.y - g.y);
                    let key = place(g, o);
                    if g.cluster == o.cluster && own.contains(&key) {
                        continue;
                    }
                    if let Some(old) = seen.get(&key) {
                        if let Some(n) = old {
                            found[*n].times += 1;
                        }
                        continue;
                    }
                    let mut worst: Option<Collision> = None;
                    for p in a.pieces.iter().filter(|p| a.mark || p.dot) {
                        // Between two letters the dot of either may be the cause; the bodies may touch.
                        for q in b.pieces.iter().filter(|q| a.mark || !q.dot || i < j) {
                            if let Some((at, size, gap)) = meet(&p.shape, &q.shape, (0.0, 0.0), (dx, dy), (p.bounds, q.bounds), step, look.gap) {
                                let c = Collision { glyph: g.name.clone(), other: o.name.clone(), within: None, dot: !a.mark, size, gap, at, times: 1 };
                                if worst.as_ref().is_none_or(|w| (size.0 * size.1, -gap) > (w.size.0 * w.size.1, -w.gap)) {
                                    worst = Some(c);
                                }
                            }
                        }
                    }
                    seen.insert(key, worst.is_some().then_some(found.len()));
                    found.extend(worst);
                }
            }
        }
    }
    found.extend(composed.into_values().flatten());
    found.sort_by(|a, b| (b.size.0 * b.size.1).total_cmp(&(a.size.0 * a.size.1)).then(a.gap.total_cmp(&b.gap)).then_with(|| (&a.glyph, &a.within, &a.other).cmp(&(&b.glyph, &b.within, &b.other))));
    Ok(found)
}

/// Each letter of the font followed by each mark of its script.
fn every(project: &FontProject) -> Result<Vec<String>, String> {
    let codes: BTreeSet<u32> = project.glyphs.values().flat_map(|g| g.all_unicodes()).collect();
    let script = |u: u32| crate::shape_steps::script_of(u);
    let marks: Vec<u32> = codes.iter().copied().filter(|u| crate::shape_steps::is_mark(*u)).collect();
    let mut out = Vec::new();
    for u in &codes {
        let Some(c) = char::from_u32(*u).filter(|c| c.is_alphabetic() && !marks.contains(u)) else { continue };
        let Some(s) = script(*u) else { continue };
        let line: String = marks
            .iter()
            .filter(|m| match script(**m) {
                Some(t) => t == s,
                None => match **m { 0x64B..=0x670 => matches!(s, "arab" | "syrc"), 0x951..=0x954 => false, _ => matches!(s, "latn" | "grek" | "cyrl") },
            })
            .filter_map(|m| char::from_u32(*m))
            .flat_map(|m| [c, m, ' ', ' '])
            .collect();
        if !line.is_empty() {
            out.push(line);
        }
    }
    if out.is_empty() { Err("the font has no marks for its letters".into()) } else { Ok(out) }
}

/// The findings as text, the largest overlap first; with `every`, one line per mark.
pub fn lines(found: &[Collision], look: &Look, most: usize) -> Vec<String> {
    let n = |v: f32| v.round() as i32;
    let how = |c: &Collision| if c.size.0 > 0.0 { format!("{} x {}", n(c.size.0), n(c.size.1)) } else { format!("{} apart", n(c.gap)) };
    let mut out: Vec<String> = Vec::new();
    if look.every {
        let mut by: Vec<(&str, Vec<&Collision>)> = Vec::new();
        for c in found {
            match by.iter_mut().find(|b| b.0 == c.glyph) {
                Some(b) => b.1.push(c),
                None => by.push((&c.glyph, vec![c])),
            }
        }
        for (g, list) in by {
            let shown: Vec<String> = list.iter().take(12).map(|c| format!("{} {}", c.within.as_ref().map_or_else(|| c.other.clone(), |w| format!("{} in {w}", c.other)), how(c))).collect();
            let more = if list.len() > 12 { format!(" and {} more", list.len() - 12) } else { String::new() };
            out.push(format!("{g} with {}{more}", shown.join(", ")));
        }
    } else {
        for c in found {
            let what = if c.dot { format!("dot of {}", c.glyph) } else { c.glyph.clone() };
            let verb = if c.size.0 > 0.0 { "overlaps" } else { "is close to" };
            let times = if c.times > 1 { format!(", {} times", c.times) } else { String::new() };
            let inside = c.within.as_ref().map_or(String::new(), |w| format!(" inside {w}"));
            out.push(format!("{what} {verb} {}{inside}: {} at {},{} from the origin of {}{times}", c.other, how(c), n(c.at.0), n(c.at.1), c.within.as_ref().unwrap_or(&c.glyph)));
        }
    }
    if out.len() > most {
        let more = out.len() - most;
        out.truncate(most);
        out.push(format!("and {more} more"));
    }
    out
}

/// The sample texts of the font's scripts, for the release checks.
pub fn check(project: &FontProject) -> Option<String> {
    let look = Look::default();
    let found = find(project, &project.default_master_name(), "", &look).ok()?;
    let shown: Vec<String> = found.iter().take(6).map(|c| format!("{}{} with {}{} ({} x {})", if c.dot { "dot of " } else { "" }, c.glyph, c.other, c.within.as_ref().map_or(String::new(), |w| format!(" in {w}")), c.size.0.round(), c.size.1.round())).collect();
    let more = if found.len() > 6 { format!(" and {} more", found.len() - 6) } else { String::new() };
    (!found.is_empty()).then(|| format!("marks or dots run into other ink in the sample texts: {}{more}: see `collisions`", shown.join(", ")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{Contour, Element, Glyph, GlyphLayer};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Contour {
        Contour::rect(x, y, x + w, y + h)
    }

    pub(crate) fn font() -> FontProject {
        let mut p = FontProject::new("Dots");
        let mut add = |name: &str, u: u32, width: f32, rects: Vec<Contour>| {
            let mut g = Glyph::new(name, Some(u));
            g.layers.insert("Regular".into(), GlyphLayer::new("Regular", width, vec![Element::outline("o", rects)]));
            p.glyphs.insert(name.into(), g);
        };
        add("space", 32, 300.0, vec![]);
        add("a", 0x61, 400.0, vec![rect(50.0, 0.0, 300.0, 500.0)]);
        // An arm that reaches over the next letter, and a dot on a stem.
        add("f", 0x66, 300.0, vec![rect(50.0, 0.0, 80.0, 700.0), rect(50.0, 620.0, 330.0, 80.0)]);
        add("i", 0x69, 200.0, vec![rect(60.0, 0.0, 80.0, 500.0), rect(60.0, 600.0, 80.0, 80.0)]);
        add("acutecomb", 0x301, 0.0, vec![rect(50.0, 480.0, 80.0, 100.0)]);
        add("cedillacomb", 0x327, 0.0, vec![rect(50.0, -100.0, 80.0, 150.0)]);
        let code = "markClass acutecomb <anchor 90 480> @top; markClass cedillacomb <anchor 90 0> @low; feature mark { pos base a <anchor 200 480> mark @top <anchor 200 0> mark @low; pos base i <anchor 100 560> mark @top <anchor 100 0> mark @low; } mark;";
        assert!(crate::codemode::execute_script(&mut p, &format!("set_features(\"{code}\")")).ok);
        p
    }

    fn see(p: &FontProject, text: &str, look: &str) -> Vec<Collision> {
        find(p, "Regular", text, &Look::parse(look).unwrap()).unwrap()
    }

    #[test]
    fn marks_and_dots_that_overlap_are_found_with_their_place() {
        let p = font();
        // The mark goes 20 into the letter, from 480 to 500; twice in the same place is one line.
        let c = see(&p, "a\u{301} a\u{301}", "");
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!((c[0].glyph.as_str(), c[0].other.as_str(), c[0].size, c[0].at, c[0].times, c[0].dot), ("acutecomb", "a", (80.0, 20.0), (90.0, 490.0), 2, false));
        // The dot of i under the arm of f, and the mark on it.
        let c = see(&p, "fi", "");
        assert_eq!((c.len(), c[0].glyph.as_str(), c[0].other.as_str(), c[0].dot), (1, "i", "f", true));
        // Heights are measured row by row, a thousandth of the em apart.
        assert!((c[0].size.0 - 20.0).abs() < 0.1 && (c[0].size.1 - 60.0).abs() <= 1.0, "{c:?}");
        assert!(see(&p, "i\u{301}", "").iter().any(|c| c.glyph == "acutecomb" && c.other == "i"));
        // Letters that touch each other and a cedilla on its letter are drawn so.
        assert_eq!(see(&p, "fa a\u{327}", ""), []);
    }

    #[test]
    fn a_mark_inside_a_composed_letter_is_looked_at_too() {
        let mut p = font();
        let mut add = |name: &str, u: u32, mark: &str, dy: f32| {
            let mut g = Glyph::new(name, Some(u));
            let parts = vec![Element::component("a", "a", Pt::new(0.0, 0.0)), Element::component("m", mark, Pt::new(110.0, dy))];
            g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 400.0, parts));
            p.glyphs.insert(name.into(), g);
        };
        add("aacute", 0xE1, "acutecomb", -10.0);
        add("agrave", 0xE0, "acutecomb", 40.0);
        add("aogonek", 0x105, "cedillacomb", 0.0);
        let c = see(&p, "á ą à á", "");
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!((c[0].glyph.as_str(), c[0].other.as_str(), c[0].within.as_deref(), c[0].times), ("acutecomb", "a", Some("aacute"), 2));
        assert!((c[0].size.1 - 30.0).abs() <= 1.0, "{c:?}");
        assert!(lines(&c, &Look::default(), 9)[0].contains("overlaps a inside aacute: 80 x 30 at 200,485 from the origin of aacute, 2 times"), "{:?}", lines(&c, &Look::default(), 9));
        // All composed letters, and those that are only near.
        assert_eq!(see(&p, "", "every").iter().filter(|c| c.within.is_some()).count(), 1);
        assert_eq!(see(&p, "à", "gap=30").len(), 1);
    }

    #[test]
    fn near_misses_and_every_pair_can_be_asked_for() {
        let p = font();
        assert_eq!(see(&p, "ai", ""), []);
        let c = see(&p, "ii", "gap=200");
        assert!(c.iter().any(|c| c.dot && c.gap == 120.0), "{c:?}");
        let c = see(&p, "", "every");
        let text = lines(&c, &Look::parse("every").unwrap(), 9).join("|");
        assert!(text.contains("acutecomb with") && text.contains("a 80 x 20") && !text.contains("cedillacomb"), "{text}");
        assert!(Look::parse("gap=x").is_err());
    }

    #[test]
    fn the_release_checks_look_at_the_sample_text() {
        let mut p = font();
        assert!(!crate::checks::check(&p).iter().any(|l| l.contains("run into")));
        for c in (' '..='~').filter(|c| *c > ' ' && !p.glyphs.values().any(|g| g.unicode == Some(*c as u32))).collect::<Vec<_>>() {
            let mut g = Glyph::new(format!("g{}", c as u32), Some(c as u32));
            let parts = vec![Element::component("a", "a", Pt::new(0.0, 0.0)), Element::component("m", "acutecomb", Pt::new(110.0, 0.0))];
            g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 400.0, parts));
            p.glyphs.insert(g.name.clone(), g);
        }
        let said = crate::checks::check(&p);
        assert!(said.iter().any(|l| l.starts_with("warn: marks or dots run into") && l.contains("acutecomb with a in g")), "{said:?}");
    }
}
