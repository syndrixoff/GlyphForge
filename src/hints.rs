//! **Hints set by hand**: stem and edge hints of a glyph, alignment zones and standard stems
//! of a master. Whatever is not set by hand is measured by [`crate::tt_hinter`] at export.
//!
//! Hints in a layer replace the automatic ones of that glyph. A hint whose edges no longer
//! meet the outline is left out at export, so moving points never leaves a wrong hint behind.

use crate::model::{FontProject, Glyph, GlyphLayer, Hint};
use crate::tt_hinter::{postscript_stems, BlueZone, FontHints, HintGlyph, HintPoint};
use std::collections::BTreeMap;

/// `width` of a hint for a single top edge, as in PostScript.
pub const TOP_EDGE: f32 = -20.0;
/// `width` of a hint for a single bottom edge; its `position` is 21 units above the edge.
pub const BOTTOM_EDGE: f32 = -21.0;
/// PostScript interpreters read 48 numbers at a time, two for each stem.
const MAX_STEMS: usize = 22;

/// Hinting of one master set by hand. Empty parts are measured from the outlines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HintSettings {
    pub zones: Vec<BlueZone>,
    /// Standard thickness of horizontal and of vertical stems, 0 when automatic.
    pub std_h: i16,
    pub std_v: i16,
}

impl HintSettings {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// From the private dictionary of a PostScript font.
    pub fn from_postscript(blues: &[f32], other: &[f32], std_h: f32, std_v: f32) -> Self {
        let r = |v: f32| v.round().clamp(-16000.0, 16000.0) as i16;
        let zone = |z: &[f32], top: bool| {
            let (lo, hi) = (r(z[0].min(z[1])), r(z[0].max(z[1])));
            if top { BlueZone { flat: lo, shoot: hi, top } } else { BlueZone { flat: hi, shoot: lo, top } }
        };
        let mut zones: Vec<BlueZone> = other.chunks_exact(2).map(|z| zone(z, false)).collect();
        // The first pair of `BlueValues` is the baseline, the others are top zones.
        zones.extend(blues.chunks_exact(2).enumerate().map(|(i, z)| zone(z, i > 0)));
        HintSettings { zones, std_h: r(std_h).max(0), std_v: r(std_v).max(0) }
    }

    /// `flat,overshoot` pairs; `t` or `b` follows where the pair alone does not tell the side.
    pub fn zones_text(&self) -> String {
        self.zones.iter().map(zone_text).collect::<Vec<_>>().join(" ")
    }

    pub fn scale(&mut self, k: f32) {
        let s = |v: &mut i16| *v = (*v as f32 * k).round().clamp(-16000.0, 16000.0) as i16;
        self.zones.iter_mut().for_each(|z| {
            s(&mut z.flat);
            s(&mut z.shoot);
        });
        s(&mut self.std_h);
        s(&mut self.std_v);
    }
}

pub fn zone_text(z: &BlueZone) -> String {
    let plain = parse_zone(&format!("{},{}", z.flat, z.shoot));
    let mark = if plain.as_ref() == Ok(z) { "" } else if z.top { "t" } else { "b" };
    format!("{},{}{}", z.flat, z.shoot, mark)
}

/// One zone: `flat,overshoot`, such as `700,712` or `0,-10`. An overshoot above the flat
/// height makes a top zone, one below it a bottom zone.
pub fn parse_zone(word: &str) -> Result<BlueZone, String> {
    let bad = || format!("`{}` is not a zone; write flat,overshoot such as 700,712", word);
    let (body, side) = match word.strip_suffix(['t', 'b']) {
        Some(b) => (b, Some(word.ends_with('t'))),
        None => (word, None),
    };
    let (a, b) = body.split_once(',').ok_or_else(bad)?;
    let n = |s: &str| s.trim().parse::<f32>().ok().filter(|v| v.abs() <= 16000.0).map(|v| v.round() as i16).ok_or_else(bad);
    let (flat, shoot) = (n(a)?, n(b)?);
    Ok(BlueZone { flat, shoot, top: side.unwrap_or(shoot > flat || (shoot == flat && flat > 0)) })
}

/// Check a list of zones the way PostScript needs it: up to 7 from the baseline up, up to 5
/// below it, and all of them apart. The result is sorted.
pub fn check_zones(mut zones: Vec<BlueZone>) -> Result<Vec<BlueZone>, String> {
    let range = |z: &BlueZone| (z.flat.min(z.shoot), z.flat.max(z.shoot));
    zones.sort_by_key(range);
    if let Some(w) = zones.windows(2).find(|w| range(&w[1]).0 as i32 - (range(&w[0]).1 as i32) < 3) {
        return Err(format!("the zones {} and {} must be at least 3 units apart", zone_text(&w[0]), zone_text(&w[1])));
    }
    let bottoms = zones.iter().filter(|z| !z.top).count();
    if bottoms > 6 || zones.len() - bottoms > 6 {
        return Err("a font has at most 6 top zones and 6 bottom zones".into());
    }
    Ok(zones)
}

impl Hint {
    pub fn new(is_vertical: bool, position: f32, width: f32) -> Self {
        Hint { is_vertical, position, width }
    }

    /// The hint for a single edge.
    pub fn edge(is_vertical: bool, at: f32, top: bool) -> Self {
        if top { Hint::new(is_vertical, at, TOP_EDGE) } else { Hint::new(is_vertical, at - BOTTOM_EDGE, BOTTOM_EDGE) }
    }

    /// Lower and upper edge; an edge hint has only one of them.
    pub fn edges(&self) -> (Option<f32>, Option<f32>) {
        if self.width == TOP_EDGE {
            (None, Some(self.position))
        } else if self.width == BOTTOM_EDGE {
            (Some(self.position + self.width), None)
        } else {
            let (a, b) = (self.position, self.position + self.width);
            (Some(a.min(b)), Some(a.max(b)))
        }
    }

    pub fn is_edge(&self) -> bool {
        self.width == TOP_EDGE || self.width == BOTTOM_EDGE
    }

    /// Move an edge (`upper` or lower) to `to`. A stem keeps at least one unit.
    pub fn set_edge(&mut self, upper: bool, to: f32) {
        *self = match self.edges() {
            (Some(lo), Some(_)) if upper => Hint::new(self.is_vertical, lo, (to - lo).max(1.0)),
            (Some(_), Some(hi)) => {
                let lo = to.min(hi - 1.0);
                Hint::new(self.is_vertical, lo, hi - lo)
            }
            (lo, _) => Hint::edge(self.is_vertical, to, lo.is_none()),
        };
    }

    /// Apply `v' = k v + d` to the edges.
    pub fn transform(&mut self, k: f32, d: f32) {
        let f = |v: f32| v * k + d;
        *self = match self.edges() {
            (Some(a), Some(b)) => Hint::new(self.is_vertical, f(a).min(f(b)), (f(b) - f(a)).abs()),
            (Some(a), _) => Hint::edge(self.is_vertical, f(a), k < 0.0),
            (_, Some(b)) => Hint::edge(self.is_vertical, f(b), k > 0.0),
            _ => return,
        };
    }

    /// `h 0 80`, `v 100 90`, `h 700 top`, `h 0 bottom`.
    pub fn text(&self) -> String {
        let dir = if self.is_vertical { "v" } else { "h" };
        let n = |v: f32| format!("{}", (v * 100.0).round() / 100.0);
        match self.edges() {
            (Some(a), None) => format!("{} {} bottom", dir, n(a)),
            (None, Some(b)) => format!("{} {} top", dir, n(b)),
            _ => format!("{} {} {}", dir, n(self.position), n(self.width)),
        }
    }

    /// Does every edge of the hint still meet a point of the outline?
    pub fn is_live(&self, contours: &[Vec<HintPoint>], upm: f32) -> bool {
        let reach = (upm / 100.0).max(1.0);
        let met = |e: Option<f32>| e.is_none_or(|e| contours.iter().flatten().any(|p| ((if self.is_vertical { p.0 } else { p.1 }) as f32 - e).abs() <= reach));
        met(self.edges().0) && met(self.edges().1)
    }
}

/// The outline of a layer with the hints that count for it: its own, or those of its parts
/// when every part has some.
pub fn outline(project: &FontProject, unicodes: Vec<u32>, layer: &GlyphLayer, master: &str, upm: f32) -> HintGlyph {
    let flat = crate::ttf_compiler::flatten_layer_components(project, layer, master);
    let mut g = crate::ttf_compiler::hint_outline(unicodes, &flat);
    g.manual = live(&flat.hints, &g.contours, upm);
    g
}

/// The hints that still meet the outline, without repeats.
pub fn live(hints: &[Hint], contours: &[Vec<HintPoint>], upm: f32) -> Vec<Hint> {
    let mut out: Vec<Hint> = Vec::new();
    for h in hints {
        if !out.contains(h) && h.is_live(contours, upm) {
            out.push(h.clone());
        }
    }
    out
}

/// Zones and standard stems of a master: what is set by hand, the rest measured.
pub fn font_hints(project: &FontProject, master: &str) -> FontHints {
    let metrics = master_metrics(project, master);
    let outlines: Vec<HintGlyph> = project
        .glyphs
        .values()
        .filter_map(|g| Some(outline(project, g.all_unicodes(), layer_of(g, master)?, master, metrics.upm)))
        .collect();
    measure(project, master, &outlines)
}

pub fn measure(project: &FontProject, master: &str, outlines: &[HintGlyph]) -> FontHints {
    let mut h = FontHints::measure(outlines, &master_metrics(project, master));
    if let Some(s) = project.hinting.get(master) {
        if !s.zones.is_empty() {
            (h.zones, h.exact) = (s.zones.clone(), true);
        }
        if s.std_h > 0 {
            h.std_stem = s.std_h;
        }
        h.std_v = s.std_v;
    }
    if project.glyphs.values().any(|g| g.tt_commands.list.iter().any(|c| c.across)) {
        h.upright = if h.std_v > 0 { h.std_v } else { FontHints::measure_upright(outlines, h.upm) };
    }
    h
}

fn master_metrics(project: &FontProject, master: &str) -> crate::model::FontMetrics {
    let m = project.masters.iter().find(|m| m.name == master).or_else(|| project.masters.first());
    m.map(|m| m.metrics.clone()).unwrap_or_default()
}

fn layer_of<'a>(g: &'a Glyph, master: &str) -> Option<&'a GlyphLayer> {
    g.layers.get(master).or_else(|| g.layers.values().next())
}

/// The automatic hints of a layer, ready to be edited.
pub fn automatic(project: &FontProject, layer: &GlyphLayer, master: &str, font: &FontHints) -> Vec<Hint> {
    let mut g = outline(project, Vec::new(), layer, master, font.upm as f32);
    g.manual.clear();
    let (hs, vs) = stems(&g, font);
    let of = |list: Vec<(i16, i16)>, vertical: bool| list.into_iter().map(move |(p, w)| Hint::new(vertical, p as f32, w as f32));
    of(hs, false).chain(of(vs, true)).collect()
}

/// Horizontal and vertical stems `(position, width)` for a PostScript export, ascending.
/// Hints set by hand may overlap.
pub fn stems(g: &HintGlyph, font: &FontHints) -> (Vec<(i16, i16)>, Vec<(i16, i16)>) {
    if g.manual.is_empty() {
        return postscript_stems(&g.contours, font);
    }
    let pick = |vertical: bool| {
        let r = |v: f32| v.round().clamp(-16000.0, 16000.0) as i16;
        let mut v: Vec<(i16, i16)> = g.manual.iter().filter(|h| h.is_vertical == vertical).map(|h| (r(h.position), r(h.width))).collect();
        v.truncate(MAX_STEMS);
        v.sort_unstable();
        v.dedup();
        v
    };
    (pick(false), pick(true))
}

/// Do two stems share some height? Touching counts.
pub fn overlap(a: (i16, i16), b: (i16, i16)) -> bool {
    let span = |s: (i16, i16)| (s.0.min(s.0 + s.1), s.0.max(s.0 + s.1));
    let ((a0, a1), (b0, b1)) = (span(a), span(b));
    a0 <= b1 && b0 <= a1
}

pub fn any_overlap(list: &[(i16, i16)]) -> bool {
    (0..list.len()).any(|i| list[i + 1..].iter().any(|b| overlap(list[i], *b)))
}

/// The stems that can work together, those `wanted` first. The answer has one flag per stem.
pub fn compatible(list: &[(i16, i16)], wanted: impl Fn((i16, i16)) -> bool) -> Vec<bool> {
    let mut on = vec![false; list.len()];
    for first in [true, false] {
        for i in 0..list.len() {
            if wanted(list[i]) == first && !(0..list.len()).any(|j| on[j] && overlap(list[i], list[j])) {
                on[i] = true;
            }
        }
    }
    on
}

/// Settings of a mix of masters; zones only when all masters have the same ones.
pub fn mix(project: &FontProject, default: &str, weights: &[(String, f32)]) -> Option<HintSettings> {
    let base = project.hinting.get(default)?;
    let used: Vec<(&HintSettings, f32)> = weights.iter().filter(|w| w.1 != 0.0).map(|w| project.hinting.get(&w.0).map(|s| (s, w.1))).collect::<Option<_>>()?;
    let sides = |s: &HintSettings| s.zones.iter().map(|z| z.top).collect::<Vec<_>>();
    let at = |get: &dyn Fn(&HintSettings) -> i16| {
        let b = get(base) as f32;
        used.iter().fold(b, |v, (s, k)| v + (get(s) as f32 - b) * k).round() as i16
    };
    let zones = if used.iter().all(|(s, _)| sides(s) == sides(base)) {
        (0..base.zones.len()).map(|i| BlueZone { flat: at(&|s| s.zones[i].flat), shoot: at(&|s| s.zones[i].shoot), top: base.zones[i].top }).collect()
    } else {
        Vec::new()
    };
    let std = |get: &dyn Fn(&HintSettings) -> i16| if get(base) > 0 && used.iter().all(|(s, _)| get(s) > 0) { at(get).max(1) } else { 0 };
    Some(HintSettings { zones, std_h: std(&|s| s.std_h), std_v: std(&|s| s.std_v) })
}

/// Zones of a master the way they are measured, made fit for editing.
pub fn measured_zones(project: &FontProject, master: &str) -> Vec<BlueZone> {
    let mut p = project.clone();
    p.undo_stack.clear();
    if let Some(s) = p.hinting.get_mut(master) {
        s.zones.clear();
    }
    let mut out: Vec<BlueZone> = Vec::new();
    for z in font_hints(&p, master).zones {
        out.push(z);
        out = check_zones(out.clone()).unwrap_or_else(|_| {
            out.pop();
            std::mem::take(&mut out)
        });
    }
    out
}

/// Run one of the "Hinting" actions of [`crate::actions`].
pub fn run_action(p: &mut FontProject, id: &str, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    let n = |i: usize| words.get(i).ok_or("a value is missing".to_string()).and_then(|w| w.parse::<f32>().ok().filter(|v| v.abs() <= 16000.0).ok_or_else(|| format!("`{}` is not a number", w)));
    // The master may have spaces in its name; without one all masters are meant.
    let masters = |p: &FontProject, words: &[&str]| -> Result<Vec<String>, String> {
        let name = words.join(" ");
        let all: Vec<String> = p.masters.iter().map(|m| m.name.clone()).filter(|m| name.is_empty() || *m == name).collect();
        if all.is_empty() { Err(format!("no master named `{}`", name)) } else { Ok(all) }
    };
    let vertical = |w: Option<&&str>| match w.copied() {
        Some("h") => Ok(false),
        Some("v") => Ok(true),
        _ => Err("start with h (horizontal) or v (vertical)".to_string()),
    };
    let mut count = 0;
    match id {
        "zones" => {
            let at = words.iter().position(|w| w.contains(',') || matches!(*w, "auto" | "measure")).ok_or("type zones such as 0,-10 700,712, or auto, or measure")?;
            let (names, list) = (masters(p, &words[..at])?, &words[at..]);
            let zones = match list {
                ["auto"] => Some(Vec::new()),
                ["measure"] => None,
                _ => Some(check_zones(list.iter().map(|w| parse_zone(w)).collect::<Result<_, _>>()?)?),
            };
            for m in &names {
                let z = zones.clone().unwrap_or_else(|| measured_zones(p, m));
                p.hinting.entry(m.clone()).or_default().zones = z;
            }
            p.hinting.retain(|_, s| !s.is_empty());
            return Ok(format!("Alignment zones: {}", if list == ["auto"] { "automatic".into() } else { p.hinting.get(&names[0]).map_or(String::new(), |s| s.zones_text()) }));
        }
        "stems" => {
            let auto = words.last() == Some(&"auto");
            let at = words.len().saturating_sub(if auto { 1 } else { 2 });
            let (h, v) = if auto { (0.0, 0.0) } else { (n(at)?, n(at + 1)?) };
            if h < 0.0 || v < 0.0 {
                return Err("a stem cannot be thinner than 0".into());
            }
            for m in masters(p, &words[..at])? {
                let s = p.hinting.entry(m).or_default();
                (s.std_h, s.std_v) = (h.round() as i16, v.round() as i16);
            }
            p.hinting.retain(|_, s| !s.is_empty());
            return Ok(if auto { "Standard stems: automatic".into() } else { format!("Standard stems: {} horizontal, {} vertical", h, v) });
        }
        "autohint" => {
            for m in masters(p, words)? {
                let font = font_hints(p, &m);
                for name in glyphs {
                    let Some(l) = p.glyphs.get(name).and_then(|g| g.layers.get(&m)) else { continue };
                    let hints = automatic(p, l, &m, &font);
                    count += hints.len();
                    if let Some(l) = p.glyphs.get_mut(name).and_then(|g| g.layers.get_mut(&m)) {
                        l.hints = hints;
                    }
                }
            }
            return Ok(format!("Automatic hints: {} hints to edit", count));
        }
        _ => {}
    }
    let (names, edit): (Vec<String>, Box<dyn Fn(&mut Vec<Hint>) -> usize>) = match id {
        "add_hint" => {
            let (v, at) = (vertical(words.first())?, n(1)?);
            let h = match words.get(2).copied() {
                Some("top") => Hint::edge(v, at, true),
                Some("bottom") => Hint::edge(v, at, false),
                _ => Hint::new(v, at, n(2)?),
            };
            if !h.is_edge() && h.width <= 0.0 {
                return Err("the width must be above 0 (or `top` or `bottom` for one edge)".into());
            }
            let add = move |l: &mut Vec<Hint>| {
                let new = !l.contains(&h);
                if new {
                    l.push(h.clone());
                }
                new as usize
            };
            (masters(p, &words[3..])?, Box::new(add))
        }
        "remove_hint" => {
            let (v, at) = (vertical(words.first())?, n(1)?);
            let hit = move |h: &Hint| h.is_vertical == v && [h.edges().0, h.edges().1].into_iter().flatten().any(|e| (e - at).abs() < 0.5);
            let remove = move |l: &mut Vec<Hint>| {
                let before = l.len();
                l.retain(|h| !hit(h));
                before - l.len()
            };
            (masters(p, &words[2..])?, Box::new(remove))
        }
        _ => (masters(p, words)?, Box::new(|l: &mut Vec<Hint>| std::mem::take(l).len())),
    };
    for l in glyphs.iter().flat_map(|g| names.iter().map(move |m| (g, m))) {
        if let Some(layer) = p.glyphs.get_mut(l.0).and_then(|g| g.layers.get_mut(l.1)) {
            count += edit(&mut layer.hints);
        }
    }
    Ok(match id {
        "add_hint" => format!("Added {} hints", count),
        _ => format!("Removed {} hints", count),
    })
}

/// Text form of all settings for the project file: one master per line.
pub fn to_text(all: &BTreeMap<String, HintSettings>) -> String {
    all.iter().filter(|(_, s)| !s.is_empty()).map(|(m, s)| format!("{}\t{} {}\t{}", m, s.std_h, s.std_v, s.zones_text())).collect::<Vec<_>>().join("\n")
}

pub fn from_text(text: &str) -> BTreeMap<String, HintSettings> {
    let line = |l: &str| {
        let mut parts = l.split('\t');
        let name = parts.next()?.to_string();
        let (h, v) = parts.next()?.split_once(' ')?;
        let zones = parts.next().unwrap_or("").split_whitespace().filter_map(|w| parse_zone(w).ok()).collect();
        Some((name, HintSettings { zones, std_h: h.parse().ok()?, std_v: v.parse().ok()? }))
    };
    text.lines().filter_map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hint_edges_move_and_turn() {
        let mut h = Hint::new(false, 100.0, 80.0);
        h.set_edge(true, 200.0);
        assert_eq!(h.edges(), (Some(100.0), Some(200.0)));
        h.set_edge(false, 150.0);
        assert_eq!(h.edges(), (Some(150.0), Some(200.0)));
        h.set_edge(false, 500.0);
        assert_eq!(h.edges(), (Some(199.0), Some(200.0)));
        let mut foot = Hint::edge(false, 0.0, false);
        assert_eq!((foot.position, foot.width, foot.text().as_str()), (21.0, -21.0, "h 0 bottom"));
        foot.transform(-1.0, 700.0); // turned upside down: a top edge
        assert_eq!(foot, Hint::edge(false, 700.0, true));
    }

    #[test]
    fn zones_survive_text_and_are_checked() {
        let zones = ["0,-10", "700,712", "500,500", "-200,-200", "-300,-290t"].map(|w| parse_zone(w).unwrap());
        assert_eq!(zones.map(|z| z.top), [false, true, true, false, true]);
        let s = HintSettings { zones: zones.to_vec(), std_h: 80, std_v: 0 };
        let all = BTreeMap::from([("Semi Bold".to_string(), s)]);
        assert_eq!(from_text(&to_text(&all)), all);
        assert!(check_zones(vec![zones[0], parse_zone("1,10").unwrap()]).is_err());
        assert!(parse_zone("700").is_err());
        let ps = HintSettings::from_postscript(&[-10.0, 0.0, 500.0, 512.0], &[-210.0, -200.0], 80.0, 90.0);
        assert_eq!(ps.zones_text(), "-200,-210 0,-10 500,512");
    }

    #[test]
    fn compatible_stems_prefer_the_wanted_ones() {
        let list = [(0, 80), (50, 80), (300, 80)];
        assert!(any_overlap(&list));
        assert_eq!(compatible(&list, |_| true), [true, false, true]);
        assert_eq!(compatible(&list, |s| s.0 == 50), [false, true, true]);
    }

    /// An `E` whose arms and stem carry hints set by hand, two of them overlapping.
    fn hinted() -> FontProject {
        let mut p = FontProject::new("Hinted");
        // The stems overlap on purpose, for the hints of each.
        p.info.keep_overlaps = true;
        p.set_single_master("Regular", 400.0, crate::model::FontMetrics { upm: 1000.0, ..Default::default() });
        let e = vec![crate::model::Contour::rect(100.0, 0.0, 500.0, 80.0), crate::model::Contour::rect(100.0, 40.0, 180.0, 700.0)];
        let mut l = GlyphLayer::new("Regular", 600.0, vec![crate::model::Element::outline("E", e)]);
        l.hints = vec![Hint::new(false, 0.0, 80.0), Hint::new(false, 40.0, 660.0), Hint::edge(false, 700.0, true), Hint::new(true, 100.0, 80.0), Hint::new(true, 100.0, 400.0)];
        let mut g = Glyph::new("E", Some(0x45));
        g.layers.insert("Regular".into(), l);
        p.glyphs.insert("E".into(), g);
        let zones = check_zones(vec![parse_zone("0,-12").unwrap(), parse_zone("700,712").unwrap(), parse_zone("-200,-210").unwrap()]).unwrap();
        p.hinting.insert("Regular".into(), HintSettings { zones, std_h: 81, std_v: 91 });
        p
    }

    #[test]
    fn hints_survive_the_project_file_and_postscript_fonts() {
        let p = hinted();
        let sorted = |p: &FontProject, m: &str| {
            let mut v: Vec<String> = p.glyphs["E"].layers[m].hints.iter().map(Hint::text).collect();
            v.sort();
            v
        };
        let back = crate::project_io::project_from_str(&crate::project_io::project_to_string(&p)).unwrap();
        assert_eq!((&back.hinting, sorted(&back, "Regular")), (&p.hinting, sorted(&p, "Regular")));

        let otf = crate::importers::import_ttf_bytes(&crate::otf_cff::compile_static_otf(&p, "Regular")).unwrap();
        assert_eq!(sorted(&otf, "Regular"), sorted(&p, "Regular"));
        assert_eq!(otf.hinting, p.hinting);

        // Type 1 has no place for stems that overlap: the first of them stays.
        let t1 = crate::postscript::import_type1_bytes(&crate::postscript::compile_type1(&p, "Regular", false).unwrap()).unwrap();
        assert_eq!(t1.hinting.values().next(), p.hinting.values().next());
        assert_eq!(sorted(&t1, t1.masters[0].name.as_str()), ["h 0 80", "h 700 top", "v 100 80"]);
    }

    #[test]
    fn a_moved_outline_leaves_its_hints_out() {
        let mut p = hinted();
        let layer = |p: &FontProject| outline(p, Vec::new(), &p.glyphs["E"].layers["Regular"], "Regular", 1000.0).manual.len();
        assert_eq!(layer(&p), 5);
        p.glyphs.get_mut("E").unwrap().layers.get_mut("Regular").unwrap().elements[0].contours[1] = crate::model::Contour::rect(100.0, 40.0, 180.0, 600.0);
        assert_eq!(layer(&p), 3);
        // TrueType programs follow the hints set by hand.
        let g = outline(&p, Vec::new(), &p.glyphs["E"].layers["Regular"], "Regular", 1000.0);
        let f = font_hints(&p, "Regular");
        assert_eq!((f.std_stem, f.std_v, f.exact), (81, 91, true));
        assert_ne!(crate::tt_hinter::hint_glyph_by_hand(&g.contours, &f, &g.manual, &[]).code, crate::tt_hinter::hint_glyph(&g.contours, &f, &[]).code);
    }

    #[test]
    fn hint_actions() {
        let mut p = hinted();
        let e = ["E".to_string()];
        let mut run = |id: &str, text: &str| crate::actions::run(&mut p, id, text, &e).map(|m| (m, p.clone()));
        let hints = |p: &FontProject| p.glyphs["E"].layers["Regular"].hints.len();
        assert_eq!(hints(&run("clear_hints", "").unwrap().1), 0);
        assert_eq!(hints(&run("add_hint", "h 0 80 Regular").unwrap().1), 1);
        assert_eq!(hints(&run("add_hint", "v 180 top").unwrap().1), 2);
        assert!(run("add_hint", "h 0 80 Nope").is_err());
        assert!(run("add_hint", "x 0 80").is_err());
        // Hints follow the outline; a slant makes vertical ones useless.
        let moved = run("move", "10 20").unwrap().1;
        assert_eq!(moved.glyphs["E"].layers["Regular"].hints.iter().map(Hint::text).collect::<Vec<_>>(), ["h 20 80", "v 190 top"]);
        assert_eq!(hints(&run("slant", "10").unwrap().1), 1);
        assert_eq!(hints(&run("remove_hint", "h 100").unwrap().1), 0);
        assert!(hints(&run("autohint", "").unwrap().1) > 0);
        let z = run("zones", "Regular 700,712 0,-12").unwrap().1;
        assert_eq!(z.hinting["Regular"].zones_text(), "0,-12 700,712");
        assert!(run("zones", "0,-12 1,20").is_err());
        assert_eq!(run("stems", "70 95").unwrap().1.hinting["Regular"].std_v, 95);
        run("stems", "auto").unwrap();
        assert!(run("zones", "auto").unwrap().1.hinting.is_empty());
        assert!(!run("zones", "measure").unwrap().1.hinting["Regular"].zones.is_empty());
    }
}
