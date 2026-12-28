//! Axes that belong to one glyph: smart components in Glyphs, glyph axes in Fontra. The glyph is
//! drawn again at places on its axes; a component of it gives a value for each axis. These drawings
//! are layers of the glyph next to those of the masters, so every tool works on them. Exports
//! resolve such components to the outline they have in each master.

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::instances::{factors_of, mixed_layer, Location};
use crate::model::{Contour, FontProject, Glyph, GlyphLayer, MasterDef};
use crate::ttf_compiler::{build_variation_model, support_scalar, with_supports, VarMaster};

#[derive(Debug, Clone, PartialEq)]
pub struct GlyphAxis {
    pub name: String,
    pub min: f32,
    /// Where the layers of the masters are drawn.
    pub default: f32,
    pub max: f32,
}

/// A value for every axis of a glyph, by axis name.
pub type Place = BTreeMap<String, f32>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Smart {
    pub axes: Vec<GlyphAxis>,
    /// The layers that are drawn away from the default place.
    pub places: BTreeMap<String, Place>,
}

/// Between the master and the place in the name of a layer.
pub(crate) const AT: &str = " @ ";

impl GlyphAxis {
    /// -1 to 1 with the default at 0. Values off the axis go on beyond that.
    fn normal(&self, v: f32) -> f32 {
        let (down, up) = (self.default - self.min, self.max - self.default);
        // An axis with one side only goes on in a straight line past its default.
        let side = if (v < self.default && down > 0.0) || up <= 0.0 { down } else { up };
        if side > 0.0 { (v - self.default) / side } else { 0.0 }
    }
}

/// A name as it is typed in a list of values.
fn word(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join("_")
}

/// `width=80 Crotch_Depth=-20`.
pub fn place_text(at: &Place) -> String {
    at.iter().map(|(n, v)| format!("{}={}", word(n), v)).collect::<Vec<_>>().join(" ")
}

impl Smart {
    pub fn axis(&self, typed: &str) -> Option<&GlyphAxis> {
        self.axes.iter().find(|a| a.name == typed).or_else(|| self.axes.iter().find(|a| word(&a.name) == typed))
    }

    pub fn default_place(&self) -> Place {
        self.axes.iter().map(|a| (a.name.clone(), a.default)).collect()
    }

    /// `at` with the default for every axis it does not name, and nothing else.
    pub fn full(&self, at: &Place) -> Place {
        self.axes.iter().map(|a| (a.name.clone(), at.get(&a.name).copied().unwrap_or(a.default))).collect()
    }

    /// The name of the layer for a master at a place: only what differs from the default is in it.
    pub fn key(&self, master: &str, at: &Place) -> String {
        let off: Place = at.iter().filter(|(n, v)| self.axis(n).is_some_and(|a| a.default != **v)).map(|(n, v)| (n.clone(), *v)).collect();
        if off.is_empty() { master.to_string() } else { format!("{}{}{}", master, AT, place_text(&off)) }
    }

    fn normal(&self, at: &Place) -> Vec<f32> {
        self.axes.iter().map(|a| a.normal(at.get(&a.name).copied().unwrap_or(a.default))).collect()
    }

    /// Read typed values. With `within`, they must lie on the axis.
    pub fn parse(&self, words: &[&str], within: bool) -> Result<Place, String> {
        let mut at = self.default_place();
        for w in words {
            let (name, v) = w.split_once('=').ok_or_else(|| format!("`{}` is not axis=value", w))?;
            let a = self.axis(name).ok_or_else(|| format!("the glyph has no axis `{}`", name))?;
            let v = v.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("`{}` is not a number", v))?;
            if within && !(a.min..=a.max).contains(&v) {
                return Err(format!("{}={} is outside the axis, which runs from {} to {}", name, v, a.min, a.max));
            }
            at.insert(a.name.clone(), v);
        }
        Ok(at)
    }

    pub fn axis_line(&self, a: &GlyphAxis) -> String {
        format!("axis {} from {} to {}, default {}", word(&a.name), a.min, a.max, a.default)
    }
}

/// The master a layer belongs to, also when it is drawn at a place on the glyph's own axes.
pub fn home<'a>(project: &'a FontProject, layer: &'a str) -> &'a str {
    if project.masters.iter().any(|m| m.name == layer) {
        return layer;
    }
    let of = project.masters.iter().map(|m| m.name.as_str()).filter(|m| layer.strip_prefix(m).is_some_and(|r| r.starts_with(AT)));
    of.max_by_key(|m| m.len()).unwrap_or(layer)
}

impl FontProject {
    /// The master behind a layer name.
    pub fn master(&self, layer: &str) -> Option<&MasterDef> {
        let name = home(self, layer);
        self.masters.iter().find(|m| m.name == name)
    }
}

thread_local!(static DEPTH: Cell<u32> = const { Cell::new(0) });

/// Parts of parts, unless a damaged file nests them for ever.
fn nested<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    if DEPTH.get() >= 8 {
        return None;
    }
    DEPTH.set(DEPTH.get() + 1);
    let out = f();
    DEPTH.set(DEPTH.get() - 1);
    out
}

/// The glyph at a location of the font and a place on its own axes. `master` is the layer to
/// start from when the font has no axes.
pub fn shape_at(project: &FontProject, g: &Glyph, master: &str, at: &Location, place: &Place) -> Option<GlyphLayer> {
    nested(|| shape(project, g, master, at, place))
}

fn shape(project: &FontProject, g: &Glyph, master: &str, at: &Location, place: &Place) -> Option<GlyphLayer> {
    let model = build_variation_model(project).ok();
    let fonts = model.as_ref().map_or(0, |m| m.axes.len());
    let default = model.as_ref().map_or(master, |m| m.default_master.as_str());
    let mut masters: Vec<(&str, Vec<f32>)> = vec![(default, vec![0.0; fonts])];
    masters.extend(model.iter().flat_map(|m| &m.masters).map(|m| (m.name.as_str(), m.loc.clone())));
    let own = g.smart.axes.len();
    // Every drawing with its place: the axes of the font, then those of the glyph.
    let mut drawn: Vec<VarMaster> = Vec::new();
    for (name, loc) in &masters {
        if g.layers.contains_key(*name) {
            drawn.push(VarMaster { name: name.to_string(), loc: [&loc[..], &vec![0.0; own]].concat(), support: Vec::new() });
        }
    }
    for (key, p) in g.smart.places.iter().filter(|(k, _)| g.layers.contains_key(*k)) {
        let of = home(project, key);
        if let Some((_, loc)) = masters.iter().find(|m| m.0 == of) {
            drawn.push(VarMaster { name: key.clone(), loc: [&loc[..], &g.smart.normal(p)].concat(), support: Vec::new() });
        }
    }
    let mut want: Vec<f32> = model.iter().flat_map(|m| m.axes.iter().enumerate().map(|(i, a)| m.normalize(i, at.get(&a.tag).copied().unwrap_or(a.default)))).collect();
    want.extend(g.smart.normal(place));
    // Past the last drawing of an axis nothing changes, but past its end the shape goes on.
    for a in fonts..want.len() {
        let (lo, hi) = drawn.iter().map(|d| d.loc[a]).fold((0.0f32, 0.0f32), |r, v| (r.0.min(v), r.1.max(v)));
        want[a] = want[a].clamp(if lo <= -1.0 { f32::MIN } else { lo }, if hi >= 1.0 { f32::MAX } else { hi });
    }
    if let Some(d) = drawn.iter().find(|d| d.loc.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-5)) {
        return g.layers.get(&d.name).cloned();
    }
    let base = drawn.iter().find(|d| d.loc.iter().all(|v| *v == 0.0)).or(drawn.first())?.name.clone();
    drawn.retain(|d| d.loc.iter().any(|v| *v != 0.0));
    let drawn = with_supports(drawn, want.len());
    let k = factors_of(&drawn, |m| {
        let font = support_scalar(&want[..fonts], &m.support[..fonts]);
        (fonts..want.len()).fold(font, |k, a| k * past_end(want[a], m.support[a]))
    });
    mixed_layer(project, g, &base, &k)
}

/// How much of a drawing counts at `v` on one axis of a glyph, in a straight line past its end.
fn past_end(v: f32, (lower, peak, upper): (f32, f32, f32)) -> f32 {
    if peak == 0.0 || v.abs() <= 1.0 {
        return support_scalar(&[v], &[(lower, peak, upper)]);
    }
    if (v > 0.0) != (peak > 0.0) {
        return 0.0;
    }
    let (inner, outer) = if peak > 0.0 { (lower, upper) } else { (upper, lower) };
    if peak == outer {
        (v - inner) / (peak - inner)
    } else if outer.abs() == 1.0 {
        (v - outer) / (peak - outer)
    } else {
        0.0
    }
}

/// The values of a component: those on axes of the font, and those on axes of its glyph.
pub fn split(project: &FontProject, part: &Glyph, own: &Location) -> (Location, Place) {
    let glyph = |n: &str| part.smart.axes.iter().any(|a| a.name == n);
    let (place, font): (Place, Location) = own.iter().map(|(n, v)| (n.clone(), *v)).partition(|(n, _)| glyph(n));
    (font.into_iter().filter(|(t, _)| project.axes.iter().any(|a| a.tag == *t)).collect(), place)
}

/// Does a component of this layer have values on the axes of its glyph?
pub fn uses(project: &FontProject, l: &GlyphLayer) -> bool {
    l.elements.iter().any(|e| !e.location.is_empty() && e.component_ref.as_ref().and_then(|r| project.glyphs.get(r)).is_some_and(|g| !split(project, g, &e.location).1.is_empty()))
}

/// The outline of a glyph anywhere: at a location of the font, which its parts follow, and a
/// place on its own axes.
pub fn outline_at(project: &FontProject, g: &Glyph, master: &str, at: &Location, place: &Place) -> Vec<Contour> {
    let all = nested(|| {
        let l = shape(project, g, master, at, place)?;
        let mut out = Vec::new();
        for e in l.elements.iter().filter(|e| e.visible) {
            out.extend(e.contours.iter().cloned());
            let Some(part) = e.component_ref.as_ref().and_then(|r| project.glyphs.get(r)) else { continue };
            let (font, place) = split(project, part, &e.location);
            let mut there = at.clone();
            there.extend(font);
            let m = [e.scale.x, 0.0, 0.0, e.scale.y, e.offset.x, e.offset.y];
            out.extend(outline_at(project, part, master, &there, &place).iter().map(|c| crate::importers::transform_contour(c, &m)));
        }
        Some(out)
    });
    all.unwrap_or_default()
}

/// Give every component of a smart glyph a value for each of its axes when any layer has one, so
/// that the layers can be mixed. Values for axes that are not there go; their number is returned.
pub fn fill(project: &mut FontProject, name: &str) -> usize {
    let Some(g) = project.glyphs.get(name) else { return 0 };
    let parts: Vec<(String, bool)> = g.layers.values().flat_map(|l| &l.elements).filter_map(|e| Some((e.component_ref.clone()?, !e.location.is_empty()))).collect();
    let mut known: BTreeMap<String, (Smart, Vec<String>)> = BTreeMap::new();
    for (part, _) in parts.iter().filter(|p| p.1) {
        let smart = project.glyphs.get(part).map(|g| g.smart.clone()).unwrap_or_default();
        known.insert(part.clone(), (smart, project.axes.iter().map(|a| a.tag.clone()).collect()));
    }
    let mut lost = 0;
    let Some(g) = project.glyphs.get_mut(name).filter(|_| !known.is_empty()) else { return 0 };
    let mut on_own: std::collections::BTreeSet<String> = Default::default();
    for e in g.layers.values_mut().flat_map(|l| &mut l.elements) {
        let Some((part, (smart, tags))) = e.component_ref.as_ref().and_then(|r| known.get_key_value(r)) else { continue };
        let before = e.location.len();
        e.location.retain(|n, _| tags.contains(n) || smart.axes.iter().any(|a| a.name == *n));
        lost += before - e.location.len();
        if e.location.keys().any(|n| smart.axes.iter().any(|a| a.name == *n)) {
            on_own.insert(part.clone());
        }
    }
    for e in g.layers.values_mut().flat_map(|l| &mut l.elements) {
        if let Some(r) = e.component_ref.as_ref().filter(|r| on_own.contains(*r)) {
            let full = known[r].0.full(&e.location);
            e.location.extend(full);
        }
    }
    lost
}

/// [`fill`] for the whole font after an import.
pub fn fill_all(project: &mut FontProject) {
    let names: Vec<String> = project.glyphs.iter().filter(|(_, g)| g.layers.values().flat_map(|l| &l.elements).any(|e| !e.location.is_empty())).map(|(n, _)| n.clone()).collect();
    let lost: usize = names.iter().map(|n| fill(project, n)).sum();
    if lost > 0 {
        project.notes.push(format!("{} value(s) of components are for axes that are not there: left out", lost));
    }
}

/// Take the drawings of a master away.
pub fn forget_master(project: &FontProject, name: &str, master: &str) -> Vec<String> {
    project.glyphs.get(name).map_or_else(Vec::new, |g| g.smart.places.keys().filter(|k| home(project, k) == master).cloned().collect())
}

pub fn drop_layers(g: &mut Glyph, keys: &[String]) {
    keys.iter().for_each(|k| {
        g.smart.places.remove(k);
        g.layers.remove(k);
    });
}

/// Names of layers follow their places.
fn name_again(project: &FontProject, g: &mut Glyph) {
    for (key, at) in std::mem::take(&mut g.smart.places) {
        let master = home(project, &key).to_string();
        let new = g.smart.key(&master, &at);
        let Some(mut l) = g.layers.remove(&key) else { continue };
        l.master_name = new.clone();
        if g.smart.axes.iter().all(|a| at[&a.name] == a.default) {
            continue;
        }
        g.layers.insert(new.clone(), l);
        g.smart.places.insert(new, at);
    }
}

pub const ACTIONS: [&str; 5] = ["glyph_axis", "rename_glyph_axis", "remove_glyph_axis", "glyph_place", "remove_glyph_place"];

/// Take `in=master` off the end of typed values.
fn in_master<'a>(p: &FontProject, words: &[&'a str]) -> Result<(Vec<&'a str>, Option<String>), String> {
    let Some(i) = words.iter().position(|w| w.starts_with("in=")) else { return Ok((words.to_vec(), None)) };
    let name = words[i..].join(" ")[3..].to_string();
    let m = p.masters.iter().find(|m| m.name == name || word(&m.name) == name).ok_or_else(|| format!("no master named `{}`", name))?;
    Ok((words[..i].to_vec(), Some(m.name.clone())))
}

/// The actions for the axes of one glyph.
pub fn run_action(p: &mut FontProject, id: &str, name: &str, words: &[&str]) -> Result<String, String> {
    let mut g = p.glyphs.get(name).ok_or_else(|| format!("no glyph named `{}`", name))?.clone();
    let (words, only) = in_master(p, words)?;
    let first = *words.first().ok_or("a value is missing")?;
    let known = |g: &Glyph| g.smart.axis(first).map(|a| a.name.clone()).ok_or_else(|| format!("{} has no axis `{}`", name, first));
    // What the axis is called now, for the components that use it.
    let mut renamed: Option<(String, Option<String>)> = None;
    let said = match id {
        "glyph_axis" => {
            let n = |i: usize| words.get(i).and_then(|w| w.parse::<f32>().ok()).filter(|v| v.is_finite()).ok_or("needs a name, then minimum, default and maximum");
            let (min, default, max) = (n(1)?, n(2)?, n(3)?);
            if !(min <= default && default <= max && min < max) {
                return Err("the values must go up: minimum, default, maximum".into());
            }
            if first.contains('=') {
                return Err("the name of an axis has no `=` in it".into());
            }
            let old = g.smart.axis(first).cloned();
            let title = old.as_ref().map_or_else(|| first.to_string(), |a| a.name.clone());
            if p.axes.iter().any(|a| a.tag == title) {
                return Err(format!("`{}` is an axis of the font; choose another name", title));
            }
            if old.as_ref().is_some_and(|a| a.default != default) && g.smart.places.values().any(|at| at[&title] != old.as_ref().map_or(default, |a| a.default)) {
                return Err("the masters are drawn at the default, and there are drawings elsewhere: remove those first to move it".into());
            }
            if g.smart.places.values().any(|at| !(min..=max).contains(&at[&title]) && old.is_some()) {
                return Err("there is a drawing outside this range: remove it first".into());
            }
            let axis = GlyphAxis { name: title.clone(), min, default, max };
            match g.smart.axes.iter_mut().find(|a| a.name == title) {
                Some(a) => *a = axis,
                None => g.smart.axes.push(axis),
            }
            g.smart.places.values_mut().for_each(|at| {
                let v = at.entry(title.clone()).or_insert(default);
                if old.as_ref().is_some_and(|a| a.default == *v) {
                    *v = default;
                }
            });
            name_again(p, &mut g);
            format!("{}: axis {} runs from {} to {}, the masters are at {}", name, title, min, max, default)
        }
        "rename_glyph_axis" => {
            let (old, new) = (known(&g)?, words.get(1).ok_or("needs the old and the new name")?.to_string());
            if g.smart.axis(&new).is_some() || p.axes.iter().any(|a| a.tag == new) || new.contains('=') {
                return Err(format!("`{}` cannot be used: it is taken or has a `=` in it", new));
            }
            g.smart.axes.iter_mut().filter(|a| a.name == old).for_each(|a| a.name = new.clone());
            for at in g.smart.places.values_mut() {
                let v = at.remove(&old);
                at.extend(v.map(|v| (new.clone(), v)));
            }
            name_again(p, &mut g);
            renamed = Some((old.clone(), Some(new.clone())));
            format!("{}: axis {} is now {}", name, old, new)
        }
        "remove_glyph_axis" => {
            let old = known(&g)?;
            let default = g.smart.axis(&old).map_or(0.0, |a| a.default);
            let gone: Vec<String> = g.smart.places.iter().filter(|(_, at)| at[&old] != default).map(|(k, _)| k.clone()).collect();
            drop_layers(&mut g, &gone);
            g.smart.axes.retain(|a| a.name != old);
            g.smart.places.values_mut().for_each(|at| {
                at.remove(&old);
            });
            name_again(p, &mut g);
            renamed = Some((old.clone(), None));
            format!("{}: axis {} removed with {} drawing(s)", name, old, gone.len())
        }
        "glyph_place" => {
            let at = g.smart.parse(&words, true)?;
            if at == g.smart.default_place() {
                return Err("that is the default place, where the masters are drawn".into());
            }
            let masters: Vec<&MasterDef> = p.masters.iter().filter(|m| only.as_ref().map_or(!m.partial, |o| *o == m.name) && g.layers.contains_key(&m.name)).collect();
            let mut made = Vec::new();
            for m in masters {
                let key = g.smart.key(&m.name, &at);
                if g.layers.contains_key(&key) {
                    continue;
                }
                let Some(mut l) = shape_at(p, &p.glyphs[name], &m.name, &m.location, &at) else { continue };
                l.master_name = key.clone();
                l.bracket_layers.clear();
                l.sigma_trajectories.clear();
                l.sketch.clear();
                made.push((key, l));
            }
            if made.is_empty() {
                return Err(format!("needs a new place: {} is drawn there already", name));
            }
            let names: Vec<String> = made.iter().map(|m| format!("`{}`", m.0)).collect();
            for (key, l) in made {
                g.smart.places.insert(key.clone(), at.clone());
                g.layers.insert(key, l);
            }
            format!("{} can be drawn in {}", name, names.join(", "))
        }
        _ => {
            let at = g.smart.parse(&words, false)?;
            let gone: Vec<String> = g.smart.places.iter().filter(|(k, v)| **v == at && only.as_ref().is_none_or(|m| home(p, k) == m)).map(|(k, _)| k.clone()).collect();
            if gone.is_empty() {
                return Err(format!("{} has no drawing at {}", name, place_text(&at)));
            }
            drop_layers(&mut g, &gone);
            format!("{}: {} drawing(s) removed", name, gone.len())
        }
    };
    p.glyphs.insert(name.to_string(), g);
    if let Some((old, new)) = renamed {
        for e in p.glyphs.values_mut().flat_map(|g| g.layers.values_mut()).flat_map(|l| &mut l.elements).filter(|e| e.component_ref.as_deref() == Some(name)) {
            let v = e.location.remove(&old);
            e.location.extend(v.zip(new.clone()).map(|(v, n)| (n, v)));
        }
    }
    Ok(said)
}

/// `component_location`: place the components of `base` on axes of the font or of `base`.
pub fn place_component(p: &mut FontProject, name: &str, words: &[&str]) -> Result<String, String> {
    let (words, only) = in_master(p, words)?;
    let typed = *words.first().ok_or("a value is missing")?;
    // `stem#2` is the second component of `stem`.
    let (base, nth) = match typed.rsplit_once('#').filter(|_| !p.glyphs.contains_key(typed)).map(|(b, n)| (b, n.parse::<usize>())) {
        Some((b, Ok(n))) if n > 0 => (b.to_string(), Some(n - 1)),
        _ => (typed.to_string(), None),
    };
    let part = p.glyphs.get(&base).map(|g| g.smart.clone()).unwrap_or_default();
    let mut at = Location::new();
    for w in &words[1..] {
        let (axis, v) = w.split_once('=').ok_or_else(|| format!("`{}` is not axis=value", w))?;
        let axis = match part.axis(axis) {
            Some(a) => a.name.clone(),
            None if p.axes.iter().any(|a| a.tag == axis) => axis.to_string(),
            None => return Err(format!("neither the font nor {} has an axis `{}`", base, axis)),
        };
        at.insert(axis, v.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("`{}` is not a number", v))?);
    }
    if only.is_some() && at.keys().any(|k| part.axis(k).is_none()) {
        return Err("places on the axes of the font are the same in every master".into());
    }
    let masters = p.masters.clone();
    let of = |key: &str| masters.iter().any(|m| m.name == *key && only.as_ref().is_none_or(|o| o == key)) || only.is_none();
    let g = p.glyphs.get_mut(name).ok_or("no such glyph")?;
    let mut n = 0;
    for (_, l) in g.layers.iter_mut().filter(|(k, _)| of(k)) {
        for e in l.elements.iter_mut().filter(|e| e.component_ref.as_deref() == Some(base.as_str())).enumerate().filter(|(i, _)| nth.is_none_or(|n| n == *i)).map(|x| x.1) {
            // One master leaves the font axes, which are common to all, as they are.
            if only.is_some() {
                e.location.retain(|k, _| part.axis(k).is_none());
                e.location.extend(at.clone());
            } else {
                e.location = at.clone();
            }
            n += 1;
        }
    }
    if n == 0 {
        return Err(format!("needs a component of `{}` in {}", typed, name));
    }
    fill(p, name);
    let place = if only.is_some() { format!("is placed in {}", only.unwrap_or_default()) } else if at.is_empty() { "follows the glyph".into() } else { "is placed".into() };
    Ok(format!("{}: the component of {} {}", name, typed, place))
}

/// Can the drawings of a glyph be kept in a Glyphs file? There an axis has a drawing at each of
/// its two ends, for the masters.
pub fn fits_glyphs(p: &FontProject, g: &Glyph) -> bool {
    let end = |a: &GlyphAxis, v: f32| v == a.min || v == a.max;
    !g.smart.axes.is_empty()
        && g.smart.axes.iter().all(|a| end(a, a.default))
        && g.smart.places.iter().all(|(k, at)| p.master(k).is_some_and(|m| !m.partial) && g.smart.axes.iter().all(|a| end(a, at[&a.name])))
}

/// What saving in a format loses of the axes of glyphs.
pub fn not_kept(p: &FontProject, ext: &str) -> Vec<String> {
    let with = |f: &dyn Fn(&Glyph) -> bool| p.glyphs.values().filter(|g| !g.smart.axes.is_empty() && f(g)).count();
    let mut out = Vec::new();
    let mut say = |n: usize, what: &str| out.extend((n > 0).then(|| format!("{} of {} glyph(s)", what, n)));
    match ext {
        "ufo" | "designspace" | "vfj" | "pfb" | "pfa" => say(with(&|_| true), "the glyph axes (components are written as outlines)"),
        "glyphs" | "glyphspackage" => say(with(&|g| !fits_glyphs(p, g)), "glyph axes with drawings elsewhere than at their two ends (components are written as outlines)"),
        "fontra" => {
            let past = |g: &Glyph| {
                g.layers.values().flat_map(|l| &l.elements).any(|e| {
                    let part = e.component_ref.as_ref().and_then(|r| p.glyphs.get(r));
                    part.is_some_and(|q| q.smart.axes.iter().any(|a| e.location.get(&a.name).is_some_and(|v| !(a.min..=a.max).contains(v))))
                })
            };
            say(p.glyphs.values().filter(|g| past(g)).count(), "component values beyond the end of their axis (Fontra stops at the end)");
        }
        _ => {}
    }
    out
}

/// Names and values for project files, whatever is in the names.
pub(crate) fn encoded(at: &Place) -> String {
    let safe = |n: &str| n.chars().map(|c| if c.is_whitespace() || c == '=' || c == '%' { c.to_string().bytes().map(|b| format!("%{:02X}", b)).collect() } else { c.to_string() }).collect::<String>();
    at.iter().map(|(n, v)| format!("{}={}", safe(n), v)).collect::<Vec<_>>().join(" ")
}

pub(crate) fn decoded(text: &str) -> Place {
    let plain = |n: &str| {
        let (b, mut out, mut i) = (n.as_bytes(), Vec::new(), 0);
        while i < b.len() {
            let hex = (b[i] == b'%').then(|| n.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
            out.push(hex.unwrap_or(b[i]));
            i += if hex.is_some() { 3 } else { 1 };
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    text.split_whitespace().filter_map(|p| p.split_once('=')).filter_map(|(n, v)| Some((plain(n), v.parse().ok()?))).collect()
}

impl Smart {
    /// One line per axis and per place, for project files.
    pub(crate) fn to_text(&self) -> String {
        let axes = self.axes.iter().map(|a| format!("{} {} {} {}\n", encoded(&[(a.name.clone(), a.min)].into()), a.default, a.max, "axis"));
        axes.chain(self.places.iter().map(|(k, at)| format!("{} @@ {}\n", k, encoded(at)))).collect()
    }

    pub(crate) fn from_text(text: &str) -> Smart {
        let mut out = Smart::default();
        for line in text.lines() {
            if let Some((key, at)) = line.rsplit_once(" @@ ") {
                out.places.insert(key.to_string(), decoded(at));
            } else if let [name, default, max, "axis"] = line.split(' ').collect::<Vec<_>>()[..] {
                let (Some((name, min)), Ok(default), Ok(max)) = (decoded(name).pop_first(), default.parse(), max.parse()) else { continue };
                out.axes.push(GlyphAxis { name, min, default, max });
            }
        }
        // Every place has every axis, whatever the file says.
        let places = std::mem::take(&mut out.places);
        out.places = places.into_iter().map(|(k, at)| (k, out.full(&at))).collect();
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::actions::run;
    use crate::model::{Element, Pt};

    /// `part` is a bar on an axis `Bar Width`; `n` has two of them, with values of their own in Black.
    pub(crate) fn font() -> FontProject {
        let mut p = FontProject::new("Smart");
        p.glyphs.clear();
        let (mut part, mut n) = (Glyph::new("part", None), Glyph::new("n", Some(0x6E)));
        for (m, w) in [("Thin", 50.0), ("Regular", 100.0), ("Black", 200.0)] {
            part.layers.insert(m.into(), GlyphLayer::new(m, 600.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, w, 700.0)])]));
            let parts = [0.0, 400.0].map(|x| Element::component("part", "part", Pt::new(x, 0.0)));
            n.layers.insert(m.into(), GlyphLayer::new(m, 1000.0, parts.to_vec()));
        }
        p.glyphs.insert("part".into(), part);
        p.glyphs.insert("n".into(), n);
        let go = |p: &mut FontProject, id: &str, text: &str, g: &str| run(p, id, text, &[g.into()]).unwrap();
        go(&mut p, "glyph_axis", "Bar 0 0 100", "part");
        go(&mut p, "rename_glyph_axis", "Bar Bar_Width", "part");
        go(&mut p, "glyph_place", "Bar_Width=100", "part");
        for (m, right) in [("Thin", 150.0), ("Regular", 400.0), ("Black", 700.0)] {
            let l = p.glyphs.get_mut("part").unwrap().layers.get_mut(&format!("{m} @ Bar_Width=100")).unwrap();
            l.elements[0].contours[0].nodes.iter_mut().filter(|n| n.pt.x > 0.0).for_each(|n| n.pt.x = right);
        }
        go(&mut p, "component_location", "part Bar_Width=50", "n");
        go(&mut p, "component_location", "part Bar_Width=20 in=Black", "n");
        p
    }

    /// The right edge of a layer with its parts drawn.
    pub(crate) fn right(p: &FontProject, g: &str, layer: &str) -> f32 {
        crate::ttf_compiler::flatten_layer_components(p, &p.glyphs[g].layers[layer], layer).bounds().unwrap().2
    }

    #[test]
    fn a_component_takes_its_place_on_the_axes_of_its_glyph() {
        let mut p = font();
        assert_eq!([right(&p, "n", "Thin"), right(&p, "n", "Regular"), right(&p, "n", "Black")], [500.0, 650.0, 700.0]);
        // Past the end the shape goes on in a straight line, as in Glyphs.
        run(&mut p, "component_location", "part Bar_Width=120", &["n".into()]).unwrap();
        assert_eq!(right(&p, "n", "Regular"), 860.0);
        // A drawing in between bends the way.
        run(&mut p, "glyph_place", "Bar_Width=50 in=Regular", &["part".into()]).unwrap();
        let l = p.glyphs.get_mut("part").unwrap().layers.get_mut("Regular @ Bar_Width=50").unwrap();
        l.elements[0].contours[0].nodes.iter_mut().filter(|n| n.pt.x > 0.0).for_each(|n| n.pt.x = 130.0);
        run(&mut p, "component_location", "part Bar_Width=25", &["n".into()]).unwrap();
        assert_eq!(right(&p, "n", "Regular"), 515.0);
        // One of two components of the same glyph.
        run(&mut p, "component_location", "part#1 Bar_Width=100", &["n".into()]).unwrap();
        let at = |i: usize| p.glyphs["n"].layers["Black"].elements[i].location["Bar_Width"];
        assert_eq!((at(0), at(1)), (100.0, 25.0));
        assert!(run(&mut p.clone(), "component_location", "part#3 Bar_Width=1", &["n".into()]).is_err());
    }

    #[test]
    fn exports_draw_the_parts_where_they_are_placed() {
        let p = font();
        let bytes = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        let back = crate::importers::import_ttf_bytes(&bytes).unwrap();
        for (w, m) in [(100.0, "Thin"), (400.0, "Regular"), (900.0, "Black")] {
            let at: Location = [("wght".to_string(), w)].into();
            let one = crate::instances::instantiate(&back, &at, "X").unwrap();
            assert!((right(&one, "n", "X") - right(&p, "n", m)).abs() < 1.1, "{m}");
            // A static font of the same place, still with its axes.
            let own = crate::instances::instantiate(&p, &at, "X").unwrap();
            assert!((right(&own, "n", "X") - right(&p, "n", m)).abs() < 0.1, "{m}");
            assert_eq!(own.glyphs["part"].smart.places.len(), 1);
        }
        for bytes in [crate::ttf_compiler::compile_static_ttf(&p, "Black"), crate::otf_cff::compile_static_otf(&p, "Black")] {
            let back = crate::importers::import_ttf_bytes(&bytes).unwrap();
            let m = back.masters[0].name.clone();
            assert_eq!(right(&back, "n", &m), 700.0);
        }
    }

    #[test]
    fn a_component_on_an_axis_of_the_font_keeps_its_place_in_a_static_font() {
        let mut p = font();
        run(&mut p, "component_location", "part wght=900 Bar_Width=100", &["n".into()]).unwrap();
        let one = crate::instances::instantiate(&p, &[("wght".to_string(), 250.0)].into(), "X").unwrap();
        assert!((right(&one, "n", "X") - 1100.0).abs() < 0.1);
    }

    #[test]
    fn projects_and_glyphs_files_keep_the_axes() {
        let mut p = font();
        let text = crate::project_io::project_to_string(&p);
        assert_eq!(crate::project_io::project_from_str(&text).unwrap().glyphs, p.glyphs);
        let path = std::env::temp_dir().join(format!("gf-smart-{}.glyphs", std::process::id()));
        crate::glyphs_io::export_glyphs_file(&p, &path).unwrap();
        let back = crate::glyphs_io::import_glyphs_file(&path).unwrap();
        assert_eq!(back.glyphs["part"].smart, p.glyphs["part"].smart);
        assert!(back.glyphs["n"].layers["Black"].elements.iter().all(|e| e.location["Bar_Width"] == 20.0));
        assert!(not_kept(&p, "glyphs").is_empty() && not_kept(&p, "ufo").len() == 1);
        // A drawing in the middle has no place there: the parts are outlines then.
        run(&mut p, "glyph_place", "Bar_Width=50", &["part".into()]).unwrap();
        assert_eq!(not_kept(&p, "glyphs").len(), 1);
        crate::glyphs_io::export_glyphs_file(&p, &path).unwrap();
        let back = crate::glyphs_io::import_glyphs_file(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(right(&back, "n", "Regular"), 650.0);
    }

    #[test]
    fn axes_can_be_changed_and_removed() {
        let mut p = font();
        let part = ["part".to_string()];
        assert!(run(&mut p, "glyph_axis", "Bar_Width 0 100 100", &part).is_err());
        assert!(run(&mut p, "glyph_axis", "Bar_Width 0 0 50", &part).is_err());
        run(&mut p, "glyph_axis", "Bar_Width -100 0 100", &part).unwrap();
        run(&mut p, "rename_glyph_axis", "Bar_Width reach", &part).unwrap();
        assert!(p.glyphs["part"].layers.contains_key("Regular @ reach=100"));
        assert_eq!(right(&p, "n", "Regular"), 650.0);
        run(&mut p, "remove_master", "Black", &[]).unwrap();
        assert_eq!((p.glyphs["part"].layers.len(), p.glyphs["part"].smart.places.len()), (4, 2));
        run(&mut p, "remove_glyph_axis", "reach", &part).unwrap();
        assert_eq!(p.glyphs["part"].layers.len(), 2);
        assert!(p.glyphs["n"].layers.values().flat_map(|l| &l.elements).all(|e| e.location.is_empty()));
        assert_eq!(right(&p, "n", "Regular"), 500.0);
    }

    #[test]
    fn names_with_spaces_and_circles_do_no_harm() {
        let at: Place = [("Top R%=".to_string(), 4.5), ("wght".to_string(), -3.0)].into();
        assert_eq!(decoded(&encoded(&at)), at);
        let mut p = font();
        let round = Element { location: [("Bar_Width".to_string(), 30.0)].into(), ..Element::component("part", "part", Pt::new(1.0, 0.0)) };
        p.glyphs.get_mut("part").unwrap().layers.values_mut().for_each(|l| l.elements.push(round.clone()));
        assert!(right(&p, "n", "Regular") > 0.0);
    }
}
