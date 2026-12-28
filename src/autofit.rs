//! Automatic spacing and kerning of a whole font, worked out from the outlines: composed glyphs
//! follow their base, and kerning is written for groups of glyphs that share a side.

use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::flatten_contour;
use crate::connected::Connected;
use crate::joining::joining_type;
use crate::kern_groups::Directions;
use crate::kerning::{classify_optical_shape, side_room, OpticalShapeClass, SpacingAlgorithm};
use crate::model::{FontProject, GlyphLayer, Pt};

fn drawn(p: &FontProject, layer: &GlyphLayer) -> GlyphLayer {
    crate::ttf_compiler::flatten_layer_components(p, layer, &layer.master_name)
}

/// Marks take no sidebearings and no kerning.
/// Whether a glyph sits on others: what the font says, what its code point and anchors say, and
/// a drawing without a width.
pub(crate) fn is_mark(p: &FontProject, name: &str) -> bool {
    let Some(g) = p.glyphs.get(name) else { return false };
    let flat = !g.layers.is_empty() && g.layers.values().all(|l| l.advance_width == 0.0) && g.layers.values().any(|l| !l.elements.is_empty());
    if flat || p.layout.glyph_class.get(name) == Some(&3) {
        return true;
    }
    let attaches = g.layers.values().any(|l| l.anchors.iter().any(|a| a.name.starts_with('_')));
    let combining = g.unicode.is_some_and(|c| matches!(c, 0x300..=0x36F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0x591..=0x5C7 | 0x64B..=0x65F));
    combining || attaches && g.layers.values().all(|l| l.advance_width == 0.0 || l.anchors.iter().all(|a| a.name.starts_with('_')))
}

/// The base glyphs of a composed glyph, from left to right.
fn bases(p: &FontProject, layer: &GlyphLayer) -> Vec<String> {
    if layer.elements.iter().any(|e| !e.contours.is_empty()) {
        return Vec::new();
    }
    let mut out: Vec<(f32, String)> = layer
        .elements
        .iter()
        .filter_map(|e| e.component_ref.as_ref().map(|n| (e, n)))
        .filter(|(_, n)| p.glyphs.contains_key(*n) && !is_mark(p, n))
        .map(|(e, n)| (e.offset.x, n.clone()))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|o| o.1).collect()
}

/// How far one glyph moved and by how much its advance changed.
#[derive(Clone, Copy, Default)]
struct Move {
    dx: f32,
    wider: f32,
}

struct Spacing {
    master: String,
    target: f32,
    algo: SpacingAlgorithm,
    done: BTreeMap<String, Move>,
    spaced: usize,
    joined: Connected,
}

impl Spacing {
    fn glyph(&mut self, p: &mut FontProject, name: &str) -> Move {
        if let Some(m) = self.done.get(name) {
            return *m;
        }
        // Also the answer of a glyph that holds itself.
        self.done.insert(name.to_string(), Move::default());
        let Some(layer) = p.glyphs.get(name).and_then(|g| g.layers.get(&self.master)) else { return Move::default() };
        let before = layer.clone();
        let parts: Vec<String> = before.elements.iter().filter_map(|e| e.component_ref.clone()).collect();
        let moved: BTreeMap<String, Move> = parts.iter().map(|n| (n.clone(), self.glyph(p, n))).collect();
        let base = bases(p, &before);
        let mark = is_mark(p, name);
        let [left_joins, right_joins] = self.joined.sides(name);
        // What a component refers to has moved: put it back, so this glyph looks as before.
        let mut layer = before.clone();
        for e in &mut layer.elements {
            if let Some(m) = e.component_ref.as_ref().and_then(|n| moved.get(n)) {
                e.offset.x -= m.dx * e.scale.x;
            }
        }
        let found = if mark || left_joins && right_joins {
            None
        } else if let (Some(left), Some(right), false) = (base.first(), base.last(), left_joins || right_joins) {
            let (l, r) = (moved[left], moved[right]);
            Some(Move { dx: l.dx, wider: l.dx + r.wider - r.dx })
        } else {
            drawn(p, &before).bounds().map(|_| {
                let flat = crate::links::upright(p, drawn(p, &before), &self.master);
                let share = match classify_optical_shape(name) {
                    OpticalShapeClass::Straight => 1.0,
                    OpticalShapeClass::Round => 0.78,
                    OpticalShapeClass::Diagonal => 0.62,
                    OpticalShapeClass::Overhang => 0.72,
                    OpticalShapeClass::TamilCurved => 0.88,
                    OpticalShapeClass::Punctuation => 0.55,
                };
                let (dx, width) = side_room(&flat, self.target * share, self.algo).unwrap_or((0.0, before.advance_width));
                // A side that joins the next letter stays where it is.
                match (left_joins, right_joins) {
                    (true, _) => Move { dx: 0.0, wider: width - dx - before.advance_width },
                    (_, true) => Move { dx, wider: dx },
                    _ => Move { dx, wider: width - before.advance_width },
                }
            })
        };
        let m = found.unwrap_or_default();
        if found.is_some() {
            self.spaced += 1;
            shift(&mut layer, m.dx);
            layer.advance_width += m.wider;
        }
        if let Some(g) = p.glyphs.get_mut(name) {
            if let Some(l) = g.layers.get_mut(&self.master) {
                *l = layer;
            }
            // Drawings of this master on the glyph's own axes move with it.
            let own = format!("{}{}", self.master, crate::smart::AT);
            for (_, l) in g.layers.iter_mut().filter(|(k, _)| k.starts_with(&own)) {
                shift(l, m.dx);
                l.advance_width += m.wider;
            }
        }
        self.done.insert(name.to_string(), m);
        m
    }
}

/// Move everything drawn in a layer sideways.
pub fn shift(layer: &mut GlyphLayer, dx: f32) {
    if dx == 0.0 {
        return;
    }
    let by = [1.0, 0.0, 0.0, 1.0, dx, 0.0];
    crate::actions::transform(layer, by);
    for b in &mut layer.bracket_layers {
        for e in &mut b.elements {
            e.contours.iter_mut().flat_map(|c| c.nodes.iter_mut()).for_each(|n| n.pt.x += dx);
            if e.component_ref.is_some() {
                e.offset.x += dx;
            }
        }
    }
}

/// Space every glyph of a master. Composed glyphs take the sidebearings of their bases; marks
/// stay, and so do sides that join the next letter. Returns the number of glyphs spaced.
pub fn auto_space_font(p: &mut FontProject, master: &str, target: f32, algo: SpacingAlgorithm) -> usize {
    p.push_undo();
    let mut run = Spacing { master: master.to_string(), target, algo, done: BTreeMap::new(), spaced: 0, joined: Connected::new(p) };
    let names: Vec<String> = p.glyphs.keys().cloned().collect();
    for name in &names {
        run.glyph(p, name);
    }
    run.spaced
}

const SLICES: usize = 48;

/// Room between each side of a glyph and its advance, in slices of the height of the font.
#[derive(Clone)]
struct Sides {
    left: [Option<f32>; SLICES],
    right: [Option<f32>; SLICES],
}

fn sides(flat: &GlyphLayer, low: f32, high: f32) -> Sides {
    let mut s = Sides { left: [None; SLICES], right: [None; SLICES] };
    let lines: Vec<Vec<Pt>> = flat.all_contours().into_iter().filter(|c| c.closed).map(|c| flatten_contour(c, 10)).collect();
    for i in 0..SLICES {
        let y = low + (high - low) * (i as f32 + 0.5) / SLICES as f32;
        for l in &lines {
            for k in 0..l.len() {
                let (a, b) = (l[k], l[(k + 1) % l.len()]);
                if (a.y > y) != (b.y > y) {
                    let x = a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
                    s.left[i] = Some(s.left[i].map_or(x, |v: f32| v.min(x)));
                    let room = flat.advance_width - x;
                    s.right[i] = Some(s.right[i].map_or(room, |v: f32| v.min(room)));
                }
            }
        }
    }
    s
}

/// The white between two glyphs: its mean, with deep openings cut off, and its narrowest place.
fn gap(before: &[Option<f32>; SLICES], after: &[Option<f32>; SLICES], deep: f32) -> Option<(f32, f32)> {
    let least = |s: &[Option<f32>; SLICES]| s.iter().flatten().copied().fold(f32::INFINITY, f32::min);
    let (lb, la) = (least(before), least(after));
    let mut narrow = f32::INFINITY;
    let (mut sum, mut n) = (0.0, 0);
    // Only the heights both reach: an ascender beside a short letter is not white between them.
    let span = |s: &[Option<f32>; SLICES]| Some((s.iter().position(Option::is_some)?, s.iter().rposition(Option::is_some)?));
    let ((b0, b1), (a0, a1)) = (span(before)?, span(after)?);
    for i in b0.max(a0)..(b1.min(a1) + 1).max(b0.max(a0)) {
        if before[i].is_none() && after[i].is_none() {
            continue;
        }
        sum += before[i].map_or(lb + deep, |v| v.min(lb + deep)) + after[i].map_or(la + deep, |v| v.min(la + deep));
        n += 1;
        // Neighbouring slices too, so that slanted edges do not pass each other unseen.
        for j in i.saturating_sub(1)..(i + 2).min(SLICES) {
            if let (Some(a), Some(b)) = (before[i], after[j]) {
                narrow = narrow.min(a + b);
            }
        }
    }
    (narrow.is_finite() && n > 0).then(|| (sum / n as f32, narrow))
}

/// Which letters stand next to each other: the script, and `None` for digits and punctuation.
/// Writing that is not kerned, symbols, accents on their own and private codes are left out.
fn script(c: u32) -> Option<Option<u32>> {
    let ch = char::from_u32(c)?;
    let block = || match c {
        0x41..=0x24F | 0x1E00..=0x1EFF => Some(0),
        0x370..=0x3FF | 0x1F00..=0x1FFF => Some(1),
        0x400..=0x52F => Some(2),
        0x600..=0x6FF | 0x750..=0x77F => Some(3),
        _ => Some(c >> 7),
    };
    match c {
        0x2B0..=0x36F | 0x1D2C..=0x1D7F | 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xE000.. => None,
        0x30..=0x39 => Some(None),
        0x21 | 0x22 | 0x27..=0x2A | 0x2C..=0x2F | 0x3A | 0x3B | 0x3F | 0x5B | 0x5D | 0x7B | 0x7D => Some(None),
        0xA1 | 0xAB | 0xB7 | 0xBB | 0xBF | 0x2010..=0x2015 | 0x2018..=0x201F | 0x2026 | 0x2039 | 0x203A => Some(None),
        0x60C | 0x61B | 0x61F | 0x6D4 => Some(block()),
        _ => (ch.is_alphabetic() || c >= 0x530 && ch.is_numeric()).then(block),
    }
}

struct Cluster {
    /// Name used in a pair: the glyph itself or a group.
    key: String,
    members: Vec<String>,
    /// The first member as drawn, and each of the others.
    main: Sides,
    others: Vec<(String, Sides)>,
    script: Option<u32>,
    upper: Option<bool>,
    rtl: Option<bool>,
    /// How common its first member is: the pairs of common letters are written first.
    rank: u8,
    digits: bool,
}

/// The glyphs that take the same kerning on one side: those of a group of that side, and composed
/// glyphs whose sides are those of their base.
fn clusters(
    p: &FontProject,
    master: &str,
    first: bool,
    low: f32,
    high: f32,
    near: f32,
    dirs: &Directions,
    joined: &Connected,
    seen: &mut BTreeMap<String, Sides>,
) -> Vec<Cluster> {
    // The group of each glyph on this side: one that pairs use there, or that no pair uses.
    let used: [BTreeSet<&str>; 2] = [p.kerning_pairs.keys().map(|k| k.0.as_str()).collect(), p.kerning_pairs.keys().map(|k| k.1.as_str()).collect()];
    let mut groups: BTreeMap<&str, (&String, &Vec<String>)> = BTreeMap::new();
    for (k, m) in &p.kerning_classes {
        let key = format!("@{}", k);
        let used = [used[0].contains(key.as_str()) || k.starts_with("L_"), used[1].contains(key.as_str()) || k.starts_with("R_")];
        if used[usize::from(!first)] || used == [false; 2] {
            m.iter().for_each(|n| {
                groups.entry(n.as_str()).or_insert((k, m));
            });
        }
    }
    let group_of = |name: &str| groups.get(name).copied();
    let mut side_of = |name: &str| -> Option<Sides> {
        let layer = p.glyphs.get(name)?.layers.get(master)?;
        Some(seen.entry(name.to_string()).or_insert_with(|| sides(&drawn(p, layer), low, high)).clone())
    };
    let coded = p.glyphs.iter().filter_map(|(n, g)| g.unicode.map(|c| (n, c)));
    // Forms that begin or end a run of joined letters.
    let forms = joined.iter().filter_map(|(n, j)| j.code.filter(|_| p.glyphs.get(n).is_some_and(|g| g.unicode.is_none())).map(|c| (n, c)));
    // Letters that join are only kerned over a gap: before it stands one that never joins the next.
    let meets = |n: &str, c: u32| {
        let j = joined.get(n);
        if first { !j.after && !matches!(joining_type(c), Some('D' | 'L' | 'C')) } else { !j.before }
    };
    let mut wanted: Vec<(&String, u32)> = coded.chain(forms).filter(|(n, c)| script(*c).is_some() && !is_mark(p, n) && meets(n, *c)).collect();
    // Basic letters first, so that they give their group its name.
    wanted.sort_by_key(|(n, c)| (*c, (*n).clone()));
    let mut out: Vec<Cluster> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    for (name, code) in wanted {
        let Some(own) = side_of(name) else { continue };
        if own.left.iter().all(Option::is_none) {
            continue;
        }
        let ch = char::from_u32(code).unwrap_or(' ');
        // A composed glyph goes with its base while their sides agree where the base has ink.
        let mut base = name.clone();
        for _ in 0..4 {
            let b = p.glyphs[&base].layers.get(master).map(|l| bases(p, l)).unwrap_or_default();
            let [one] = b.as_slice() else { break };
            base = one.clone();
        }
        let room = |s: &Sides| [s.left, s.right].map(|side| side.iter().flatten().copied().fold(f32::INFINITY, f32::min));
        if base != *name && !side_of(&base).is_some_and(|b| room(&b).iter().zip(room(&own)).all(|(a, b)| (a - b).abs() <= near)) {
            base = name.clone();
        }
        let group = group_of(name).or_else(|| group_of(&base));
        let group = group.filter(|(_, m)| m.iter().any(|m| m == name));
        let lead = group.map_or(base.clone(), |(k, _)| format!("@{}", k));
        let i = *at.entry(lead.clone()).or_insert_with(|| {
            let main = group.and_then(|(_, m)| m.iter().find_map(|m| side_of(m))).unwrap_or_else(|| own.clone());
            out.push(Cluster {
                key: lead.clone(),
                members: Vec::new(),
                others: Vec::new(),
                main,
                script: script(code).flatten(),
                upper: ch.is_alphabetic().then(|| ch.is_uppercase()).filter(|_| ch.is_uppercase() || ch.is_lowercase()),
                rtl: dirs.glyph(name),
                rank: match code {
                    0..=0x7E | 0x391..=0x3C9 | 0x410..=0x44F | 0x5D0..=0x5EA | 0x621..=0x64A | 0x2010..=0x2026 => 0,
                    0x7F..=0x24F => 1,
                    _ => 2,
                },
                digits: ch.is_numeric(),
            });
            out.len() - 1
        });
        let c = &mut out[i];
        c.members.push(name.clone());
        c.others.push((name.clone(), own));
    }
    out
}

/// What [`auto_kern`] did.
#[derive(Debug, Default, PartialEq)]
pub struct Kerned {
    pub written: usize,
    /// Pairs that had a value already and kept it.
    pub kept: usize,
    pub groups: usize,
    /// Weaker pairs past the most that are written.
    pub left_out: usize,
}

/// A font with more kerning than this is slow to edit and seldom better. Common letters come first.
const MOST: usize = 12_000;

/// Kern the letters, digits and punctuation of each script against each other. The room asked
/// between two glyphs is `target`, or with 0 the usual room between two of the same glyph in this
/// font. Values that are there are not changed.
pub fn auto_kern(p: &mut FontProject, master: &str, target: f32, algo: SpacingAlgorithm) -> Kerned {
    p.push_undo();
    let m = p.master(master).map(|m| m.metrics.clone()).unwrap_or_default();
    let (low, high) = (m.descender.min(-0.2 * m.upm), m.ascender.max(0.8 * m.upm));
    let deep = m.upm * 0.25;
    let narrow_share = match algo {
        SpacingAlgorithm::Optical => 0.45,
        SpacingAlgorithm::NeuralHeuristic => 0.3,
    };
    let near = m.upm * 0.01;
    let dirs = Directions::new(p);
    let joined = Connected::new(p);
    let mut seen: BTreeMap<String, Sides> = BTreeMap::new();
    let firsts = clusters(p, master, true, low, high, near, &dirs, &joined, &mut seen);
    let seconds = clusters(p, master, false, low, high, near, &dirs, &joined, &mut seen);
    let dirs_of = |a: &Cluster, b: &Cluster| a.rtl == Some(true) || b.rtl == Some(true);
    // The white between `a` and `b` as they read, from the sides that face each other.
    let white = |a: &Sides, b: &Sides, rtl: bool| if rtl { gap(&b.right, &a.left, deep) } else { gap(&a.right, &b.left, deep) };
    let measure = |g: (f32, f32)| g.0 * (1.0 - narrow_share) + g.1 * narrow_share;
    // The room between two of the same letter, for each script and case.
    let mut own: BTreeMap<(Option<u32>, Option<bool>), Vec<f32>> = BTreeMap::new();
    for c in &firsts {
        if let Some(g) = white(&c.main, &c.main, c.rtl == Some(true)) {
            own.entry((c.script, c.upper)).or_default().push(measure(g));
        }
    }
    let targets: BTreeMap<_, f32> = own
        .into_iter()
        .map(|(k, mut all)| {
            all.sort_by(f32::total_cmp);
            (k, if target > 0.0 { target } else { all[(all.len() - 1) / 2] })
        })
        .collect();
    let step = (m.upm / 200.0).round().max(1.0);
    let default = p.default_master_name();
    let mut found: Vec<(usize, usize, i32, f32)> = Vec::new();
    for (i, a) in firsts.iter().enumerate() {
        for (j, b) in seconds.iter().enumerate() {
            // Digits and punctuation meet every script of their direction, letters their own.
            let Some(with) = (match (a.script, b.script) {
                (Some(x), Some(y)) => (x == y).then_some(Some(x)),
                (x, y) => Some(x.or(y)),
            }) else {
                continue;
            };
            let latin_like = with.is_some_and(|s| s <= 2);
            let across = (a.script.is_none() || b.script.is_none()) && with.is_some() && a.rtl.or(b.rtl) == Some(true) && latin_like;
            // Figures of one width each must stay so.
            if across || (a.digits && b.digits) || (a.upper == Some(false) && b.upper == Some(true)) {
                continue;
            }
            let rtl = dirs_of(a, b);
            // Digits and punctuation take the room of the letter they meet.
            let wants = [a, b].map(|c| c.script.and(targets.get(&(c.script, c.upper))).copied());
            let Some(want) = (match wants {
                [Some(x), Some(y)] => Some((x + y) * 0.5),
                [x, y] => x.or(y).or_else(|| targets.get(&(with, None)).copied()),
            }) else {
                continue;
            };
            let Some(seen) = white(&a.main, &b.main, rtl) else { continue };
            // Only tightening, and never closer than a part of the usual room.
            let value = (want - measure(seen)).max(want * 0.4 - seen.1).clamp(-0.15 * m.upm, 0.0);
            let value = (value / step).round() * step;
            if value <= -0.03 * m.upm {
                found.push((i, j, value as i32, want * 0.25));
            }
        }
    }
    let mut done = Kerned::default();
    if found.len() > MOST {
        found.sort_by_key(|f| (firsts[f.0].rank.max(seconds[f.1].rank), f.2, f.0, f.1));
        done.left_out = found.len() - MOST;
        found.truncate(MOST);
    }
    let mut named: [BTreeMap<usize, String>; 2] = Default::default();
    let mut new_groups = BTreeSet::new();
    let mut key = |p: &mut FontProject, c: &Cluster, side: usize, i: usize| {
        named[side]
            .entry(i)
            .or_insert_with(|| {
                if c.key.starts_with('@') || c.members.len() < 2 {
                    return if c.key.starts_with('@') { c.key.clone() } else { c.members[0].clone() };
                }
                let stem = format!("{}_{}", ["L", "R"][side], c.key);
                let mut name = stem.clone();
                let mut n = 1;
                while p.kerning_classes.contains_key(&name) {
                    n += 1;
                    name = format!("{}.{}", stem, n);
                }
                p.kerning_classes.insert(name.clone(), c.members.clone());
                new_groups.insert(name.clone());
                format!("@{}", name)
            })
            .clone()
    };
    let write = |p: &mut FontProject, done: &mut Kerned, pair: (String, String), value: i32| {
        let own = if master == default { p.kerning_pairs.get(&pair).filter(|v| **v != 0) } else { p.master_kerning.get(master).and_then(|k| k.get(&pair)) };
        if own.is_some() {
            done.kept += 1;
            return;
        }
        p.set_kern(master, pair, value);
        done.written += 1;
    };
    for (i, j, value, floor) in found {
        let (a, b) = (&firsts[i], &seconds[j]);
        let pair = (key(p, a, 0, i), key(p, b, 1, j));
        write(p, &mut done, pair.clone(), value);
        // A member that would run into the other side, such as with its accent, gets its own value.
        let rtl = dirs_of(a, b);
        let mine = a.others.iter().map(|(n, s)| ((n.clone(), pair.1.clone()), white(s, &b.main, rtl)));
        let theirs = b.others.iter().map(|(n, s)| ((pair.0.clone(), n.clone()), white(&a.main, s, rtl)));
        for (own_pair, seen) in mine.chain(theirs) {
            let Some(seen) = seen.filter(|g| g.1 + (value as f32) < floor) else { continue };
            let apart = ((floor - seen.1) / step).ceil() * step;
            write(p, &mut done, own_pair, apart.min(0.0) as i32);
        }
    }
    done.groups = new_groups.len();
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Anchor, Contour, Element, Glyph};

    fn shape(points: &[(f32, f32)]) -> Element {
        let mut c = Contour::rect(0.0, 0.0, 1.0, 1.0);
        let proto = c.nodes[0].clone();
        c.nodes = points.iter().map(|(x, y)| { let mut n = proto.clone(); n.pt = Pt::new(*x, *y); n }).collect();
        Element::outline("o", vec![c])
    }

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Element {
        shape(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    }

    fn part(of: &str, dx: f32) -> Element {
        let mut e = Element::outline("c", Vec::new());
        (e.kind, e.component_ref, e.offset) = (crate::model::ElementKind::Component, Some(of.into()), Pt::new(dx, 0.0));
        e
    }

    fn font() -> FontProject {
        let mut p = FontProject::new("Test");
        p.glyphs.clear();
        let mut add = |name: &str, code: u32, width: f32, elements: Vec<Element>| {
            let mut g = Glyph::new(name, Some(code));
            for m in p.masters.clone() {
                g.layers.insert(m.name.clone(), GlyphLayer::new(&m.name, width, elements.clone()));
            }
            p.glyphs.insert(name.into(), g);
        };
        add("H", 0x48, 1100.0, vec![rect(100.0, 0.0, 300.0, 1400.0), rect(300.0, 600.0, 800.0, 800.0), rect(800.0, 0.0, 1000.0, 1400.0)]);
        add("I", 0x49, 400.0, vec![rect(100.0, 0.0, 300.0, 1400.0)]);
        add("T", 0x54, 1200.0, vec![rect(100.0, 1200.0, 1100.0, 1400.0), rect(500.0, 0.0, 700.0, 1200.0)]);
        add("L", 0x4C, 900.0, vec![rect(100.0, 0.0, 300.0, 1400.0), rect(300.0, 0.0, 800.0, 200.0)]);
        add("o", 0x6F, 1000.0, vec![rect(100.0, 0.0, 900.0, 900.0)]);
        add("acute", 0x301, 0.0, vec![rect(-100.0, 1050.0, 50.0, 1300.0)]);
        add("oacute", 0xF3, 1000.0, vec![part("o", 0.0), part("acute", 500.0)]);
        p
    }

    #[test]
    fn dots_without_a_width_are_not_spaced_and_joined_sides_stay() {
        let mut p = font();
        let m = p.default_master_name();
        let mut add = |name: &str, code: Option<u32>, width: f32, e: Element| {
            let mut g = Glyph::new(name, code);
            for m in p.masters.clone() {
                g.layers.insert(m.name.clone(), GlyphLayer::new(&m.name, width, vec![e.clone()]));
            }
            p.glyphs.insert(name.into(), g);
        };
        add("dot.part", None, 0.0, rect(0.0, -300.0, 140.0, -160.0));
        add("spacing", None, 600.0, rect(200.0, 500.0, 300.0, 700.0));
        add("comb", Some(0x301), 0.0, part("spacing", -500.0));
        add("beh", Some(0x628), 900.0, rect(300.0, 0.0, 600.0, 500.0));
        add("beh.init", None, 700.0, rect(0.0, 0.0, 300.0, 500.0));
        add("beh.medi.thin", None, 700.0, rect(0.0, 0.0, 700.0, 500.0));
        add("beh.fina", None, 1500.0, rect(800.0, 0.0, 1500.0, 500.0));
        auto_space_font(&mut p, &m, 90.0, SpacingAlgorithm::Optical);
        let at = |n: &str| {
            let l = &p.glyphs[n].layers[&m];
            let b = l.bounds().unwrap();
            (b.0, l.advance_width - b.2, l.advance_width)
        };
        assert_eq!((at("dot.part").0, at("dot.part").2), (0.0, 0.0));
        assert_ne!(at("spacing").0, 200.0);
        let comb = &p.glyphs["comb"].layers[&m];
        assert_eq!((comb.advance_width, drawn(&p, comb).bounds().unwrap().0), (0.0, -300.0), "a mark made of a letter stays");
        assert_eq!(at("beh.medi.thin"), (0.0, 0.0, 700.0));
        assert!(at("beh.init").0 == 0.0 && at("beh.init").1 != 400.0, "{:?}", at("beh.init"));
        assert!(at("beh.fina").1 == 0.0 && at("beh.fina").0 != 800.0, "{:?}", at("beh.fina"));
        assert_ne!(at("beh").0, 300.0);
    }

    #[test]
    fn spacing_takes_anchors_and_composed_glyphs_along() {
        let mut p = font();
        let a = Anchor { name: "top".into(), pt: Pt::new(500.0, 1000.0) };
        p.glyphs.get_mut("o").unwrap().layers.get_mut("Regular").unwrap().anchors.push(a);
        let ink = |p: &FontProject, n: &str| drawn(p, &p.glyphs[n].layers["Regular"]).bounds().unwrap();
        let (o0, both0, mark0) = (ink(&p, "o"), ink(&p, "oacute"), p.glyphs["acute"].layers["Regular"].clone());
        assert!(auto_space_font(&mut p, "Regular", 90.0, SpacingAlgorithm::Optical) >= 6);
        let o = &p.glyphs["o"].layers["Regular"];
        let dx = ink(&p, "o").0 - o0.0;
        assert!(dx != 0.0);
        assert_eq!(o.anchors[0].pt.x, 500.0 + dx);
        let both = &p.glyphs["oacute"].layers["Regular"];
        assert_eq!(both.advance_width, o.advance_width);
        assert_eq!(ink(&p, "oacute").0, ink(&p, "o").0);
        assert_eq!(ink(&p, "oacute").2 - ink(&p, "oacute").0, both0.2 - both0.0, "the accent stays over its base");
        assert_eq!(&p.glyphs["acute"].layers["Regular"], &mark0);
    }

    #[test]
    fn kerning_is_found_from_the_shapes_and_written_for_groups() {
        let mut p = font();
        let done = auto_kern(&mut p, "Regular", 0.0, SpacingAlgorithm::Optical);
        assert!(done.written > 0 && done.groups > 0, "{done:?}");
        let k = |p: &FontProject, a: &str, b: &str| p.kern_shown("Regular", a, b);
        assert!(k(&p, "T", "o") < -60, "T o {}", k(&p, "T", "o"));
        assert_eq!(k(&p, "T", "oacute"), k(&p, "T", "o"));
        assert!(k(&p, "L", "T") < -60, "L T {}", k(&p, "L", "T"));
        assert_eq!((k(&p, "H", "H"), k(&p, "H", "I"), k(&p, "o", "H")), (0, 0, 0));
        // A second run keeps what is there.
        let mut again = p.clone();
        let second = auto_kern(&mut again, "Regular", 0.0, SpacingAlgorithm::Optical);
        assert_eq!((second.written, second.groups, second.kept), (0, 0, done.written), "{second:?}");
        assert_eq!(again.kerning_pairs, p.kerning_pairs);
    }

    #[test]
    fn kerning_of_another_master_leaves_the_default_alone() {
        let mut p = font();
        assert!(auto_kern(&mut p, "Black", 0.0, SpacingAlgorithm::Optical).written > 0);
        assert!(p.kern_shown("Black", "T", "o") < 0);
        assert_eq!(p.kern_shown("Regular", "T", "o"), 0);
    }
}
