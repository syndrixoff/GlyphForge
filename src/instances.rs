//! Static designs from a variable one: any location between the masters, as a glyph layer, a new
//! master or a whole single-master project.

use std::collections::BTreeMap;

use crate::color_fonts::ColorData;
use crate::color_paint::Part;
use crate::model::{Element, FontProject, Glyph, GlyphLayer, MasterDef, Pt};
use crate::ttf_compiler::{build_variation_model, flatten_layer_components, support_scalar, VariationModel};
use crate::variations::{check_master_compatibility, interpolate_glyph_at_weight, MasterMatchStatus};

/// Axis tag -> value in user units.
pub type Location = BTreeMap<String, f32>;

/// `wght=550 wdth=90 Semi Bold`: axis values and the words between them.
pub fn parse_location(text: &str) -> Result<(Location, String), String> {
    let (mut at, mut name) = (Location::new(), Vec::new());
    for w in text.split_whitespace() {
        match w.split_once('=') {
            Some((tag, v)) => {
                let v: f32 = v.parse().ok().filter(|v: &f32| v.is_finite()).ok_or_else(|| format!("`{}` is not a number", v))?;
                at.insert(tag.to_string(), v);
            }
            None => name.push(w),
        }
    }
    Ok((at, name.join(" ")))
}

pub fn location_text(at: &Location) -> String {
    at.iter().map(|(t, v)| format!("{}={}", t, v)).collect::<Vec<_>>().join(" ")
}

/// How much each master counts at one location.
pub struct Mixer {
    default: String,
    location: Location,
    /// Master name and factor of `master - default`.
    weights: Vec<(String, f32)>,
    /// The same for what belongs to the whole font: partial masters do not count.
    wide: Vec<(String, f32)>,
    model: Option<VariationModel>,
}

impl Mixer {
    /// The design at a location on the axes.
    pub fn new(project: &FontProject, at: &Location) -> Result<Self, String> {
        Self::build(project, at, true)
    }

    /// `on_axes`: `at` is what a user sets, not the place of a master. Only `avar` version 2
    /// makes these differ.
    fn build(project: &FontProject, at: &Location, on_axes: bool) -> Result<Self, String> {
        let default = project.default_master_name();
        let home = project.masters.iter().find(|m| m.name == default).ok_or("the font has no masters")?;
        let mut location = Location::new();
        for a in &project.axes {
            let v = at.get(&a.tag).copied().unwrap_or_else(|| home.location.get(&a.tag).copied().unwrap_or(a.default));
            // A master can be where `avar` version 2 leads and no slider goes.
            if !on_axes && project.avar2.is_some() {
                location.insert(a.tag.clone(), v);
                continue;
            }
            // Outside the axis, the font has no design to give: say so rather than clamp it silently.
            if at.get(&a.tag).is_some_and(|w| *w < a.min - 0.01 || *w > a.max + 0.01) {
                return Err(outside_text(a, v));
            }
            location.insert(a.tag.clone(), v.clamp(a.min.min(a.default), a.max.max(a.default)));
        }
        if let Some(t) = at.keys().find(|t| !project.axes.iter().any(|a| a.tag == **t)) {
            return Err(format!("the font has no axis `{}`", t));
        }
        let Ok(model) = build_variation_model(project) else {
            // One master, or none that differs: every location looks the same.
            return Ok(Mixer { default, location, weights: Vec::new(), wide: Vec::new(), model: None });
        };
        if on_axes {
            model.place(&mut location);
        }
        Ok(Mixer { weights: factors(&model, &location), wide: factors(&model.font_wide(project), &location), default: model.default_master.clone(), location, model: Some(model) })
    }

    /// The factors for a glyph, from the masters that have it.
    fn weights_of(&self, g: &Glyph) -> Vec<(String, f32)> {
        let Some(model) = &self.model else { return Vec::new() };
        let have: Vec<bool> = model.masters.iter().map(|m| g.layers.contains_key(&m.name)).collect();
        if have.iter().all(|h| *h) { self.weights.clone() } else { factors(&model.only(&have), &self.location) }
    }

    /// Mix one list of numbers per master; `None` from `get` leaves that master out.
    fn mix(weights: &[(String, f32)], base: Vec<f32>, get: impl Fn(&str) -> Option<Vec<f32>>) -> Vec<f32> {
        let mut out = base.clone();
        for (name, k) in weights.iter().filter(|w| w.1 != 0.0) {
            if let Some(v) = get(name).filter(|v| v.len() == base.len()) {
                out.iter_mut().zip(&base).zip(v).for_each(|((o, b), v)| *o += (v - b) * k);
            }
        }
        out
    }

    /// The glyph at this location. Components stay components while all masters agree on them.
    pub fn glyph(&self, project: &FontProject, g: &Glyph) -> Option<GlyphLayer> {
        let mut out = self.drawn(project, g)?;
        if g.layers.values().any(|l| l.vertical.is_some()) {
            let at = |m: &str| {
                let (height, origin) = project.vertical_of(g, m);
                vec![height, origin]
            };
            let v = Self::mix(&self.weights_of(g), at(&self.default), |m| g.layers.contains_key(m).then(|| at(m)));
            out.vertical = Some((v[0].round(), v[1].round()));
        }
        Some(out)
    }

    fn drawn(&self, project: &FontProject, g: &Glyph) -> Option<GlyphLayer> {
        let (base_key, base) = g.layers.get_key_value(&self.default).or_else(|| g.layers.iter().next())?;
        if let Some(b) = base.bracket_layers.iter().find(|b| b.covers(&self.location)) {
            return self.swapped(project, g, base_key, b);
        }
        if let (Some(w), true) = (self.location.get("wght"), g.layers.values().any(|l| !l.sigma_trajectories.is_empty())) {
            return interpolate_glyph_at_weight(g, *w);
        }
        let weights = self.weights_of(g);
        mixed_layer(project, g, base_key, &weights)
    }
}

impl Mixer {
    /// The other drawing a glyph takes here, mixed from the masters like any glyph.
    fn swapped(&self, project: &FontProject, g: &Glyph, base: &str, swap: &crate::model::BracketLayer) -> Option<GlyphLayer> {
        let mut other = Glyph::new(g.name.clone(), g.unicode);
        for (master, l) in &g.layers {
            let range = |x: &&crate::model::BracketLayer| (&x.name, &x.axis_tag, x.min_value, x.max_value, &x.more) == (&swap.name, &swap.axis_tag, swap.min_value, swap.max_value, &swap.more);
            if let Some(b) = l.bracket_layers.iter().find(range) {
                let mut drawn = l.clone();
                (drawn.elements, drawn.advance_width) = (b.elements.clone(), b.advance_width);
                drawn.bracket_layers.clear();
                drawn.sigma_trajectories.clear();
                other.layers.insert(master.clone(), drawn);
            }
        }
        let weights = self.weights_of(&other);
        mixed_layer(project, &other, base, &weights)
    }
}

/// The base layer of a glyph with a share of what each other layer differs from it.
pub(crate) fn mixed_layer(project: &FontProject, g: &Glyph, default: &str, weights: &[(String, f32)]) -> Option<GlyphLayer> {
    let base = g.layers.get(default)?;
    let used: Vec<(&GlyphLayer, f32)> = weights.iter().filter(|w| w.1 != 0.0).filter_map(|w| Some((g.layers.get(&w.0)?, w.1))).collect();
    if used.iter().all(|(l, _)| same_structure(base, l)) {
        let mut out = base.clone();
        let v = Mixer::mix(weights, numbers(base), |m| g.layers.get(m).map(numbers));
        set_numbers(&mut out, &v);
        mix_hints(&mut out, &used);
        return Some(out);
    }
    // Different component structure: mix the drawn outlines, of the masters that match.
    let flat = |l: &GlyphLayer, m: &str| {
        let f = flatten_layer_components(project, l, m);
        let contours = f.all_contours().into_iter().cloned().collect();
        GlyphLayer { elements: vec![Element::outline("Outline", contours)], ..f }
    };
    let mut out = flat(base, default);
    let v = Mixer::mix(weights, numbers(&out), |m| {
        let l = flat(g.layers.get(m)?, m);
        (check_master_compatibility(&out, &l) != MasterMatchStatus::RedIncompatible && same_structure(&out, &l)).then(|| numbers(&l))
    });
    set_numbers(&mut out, &v);
    mix_hints(&mut out, &used);
    Some(out)
}

/// Hints set by hand follow the masters when all of them have the same ones; else the
/// glyph goes back to automatic hints.
fn mix_hints(out: &mut GlyphLayer, used: &[(&GlyphLayer, f32)]) {
    let kind = |l: &GlyphLayer| l.hints.iter().map(|h| (h.is_vertical, h.is_edge().then_some(h.width as i32))).collect::<Vec<_>>();
    if used.iter().any(|(l, _)| kind(l) != kind(out)) {
        out.hints.clear();
        return;
    }
    let base = out.hints.clone();
    for (l, w) in used {
        for ((h, b), o) in out.hints.iter_mut().zip(&base).zip(&l.hints) {
            h.position += (o.position - b.position) * w;
            if !h.is_edge() {
                h.width += (o.width - b.width) * w;
            }
        }
    }
}

impl Mixer {
    /// The paint of a colour layer at this location. Partial masters count where the paint has
    /// numbers for them.
    fn paint(&self, project: &FontProject, part: &Part) -> Part {
        let Some(model) = self.model.as_ref().filter(|_| !part.own.is_empty()) else { return part.in_master(&self.default) };
        let partial = |n: &str| project.masters.iter().any(|m| m.partial && m.name == n);
        let have: Vec<bool> = model.masters.iter().map(|m| part.own.contains_key(&m.name) || !partial(&m.name)).collect();
        let v = Self::mix(&factors(&model.only(&have), &self.location), part.in_master(&self.default).numbers(), |m| Some(part.in_master(m).numbers()));
        part.with_numbers(&v)
    }

    fn paints(&self, project: &FontProject, color: &mut ColorData) {
        color.layers.values_mut().flatten().filter(|p| !p.own.is_empty()).for_each(|p| *p = self.paint(project, p));
    }

    fn master(&self, project: &FontProject, name: &str) -> Option<MasterDef> {
        let home = project.masters.iter().find(|m| m.name == self.default)?;
        let list = |m: &MasterDef| {
            let mut m = m.metrics.clone();
            metric_fields(&mut m).into_iter().map(|v| *v).collect::<Vec<f32>>()
        };
        let v = Self::mix(&self.wide, list(home), |n| project.masters.iter().find(|m| m.name == n).map(list));
        let mut metrics = home.metrics.clone();
        metric_fields(&mut metrics).into_iter().zip(v).for_each(|(f, v)| *f = v.round());
        Some(MasterDef { name: name.to_string(), location: self.location.clone(), metrics, partial: false })
    }
}

fn metric_fields(m: &mut crate::model::FontMetrics) -> Vec<&mut f32> {
    let mut out = vec![&mut m.ascender, &mut m.descender, &mut m.cap_height, &mut m.x_height, &mut m.typo_ascender, &mut m.typo_descender, &mut m.typo_line_gap];
    out.extend([&mut m.hhea_ascender, &mut m.hhea_descender, &mut m.hhea_line_gap, &mut m.win_ascent, &mut m.win_descent].into_iter().flatten());
    out
}

/// Factor of every master at `at`, from the same regions the variable font export writes.
fn factors(model: &VariationModel, at: &Location) -> Vec<(String, f32)> {
    let loc: Vec<f32> = (0..model.axes.len()).map(|a| model.normalize(a, at.get(&model.axes[a].tag).copied().unwrap_or(model.axes[a].default))).collect();
    factors_of(&model.masters, |m| support_scalar(&loc, &m.support))
}

/// The same for any drawings, given how much the region of each one counts.
pub(crate) fn factors_of(masters: &[crate::ttf_compiler::VarMaster], scalar: impl Fn(&crate::ttf_compiler::VarMaster) -> f32) -> Vec<(String, f32)> {
    // delta[i] = master[i] - sum(scalar(j at i) * delta[j]), so work back from the last one.
    let mut k: Vec<f32> = masters.iter().map(scalar).collect();
    for i in (0..k.len()).rev() {
        for j in 0..i {
            k[j] -= k[i] * support_scalar(&masters[i].loc, &masters[j].support);
        }
    }
    masters.iter().map(|m| m.name.clone()).zip(k).collect()
}

fn same_structure(a: &GlyphLayer, b: &GlyphLayer) -> bool {
    a.elements.len() == b.elements.len()
        && a.elements.iter().zip(&b.elements).all(|(x, y)| {
            x.component_ref == y.component_ref
                && x.location.keys().eq(y.location.keys())
                && x.contours.len() == y.contours.len()
                && x.contours.iter().zip(&y.contours).all(|(c, d)| c.nodes.len() == d.nodes.len() && c.nodes.iter().zip(&d.nodes).all(|(m, n)| m.is_on_curve() == n.is_on_curve()))
        })
        && crate::effects::same_filters(a, b)
        && a.anchors.len() == b.anchors.len()
        && a.anchors.iter().zip(&b.anchors).all(|(x, y)| x.name == y.name)
}

fn numbers(l: &GlyphLayer) -> Vec<f32> {
    let mut v = vec![l.advance_width];
    let mut p = |p: Pt| v.extend([p.x, p.y]);
    for e in &l.elements {
        p(e.offset);
        p(e.scale);
        e.location.values().for_each(|v| p(Pt::new(*v, 0.0)));
        e.contours.iter().flat_map(|c| &c.nodes).for_each(|n| p(n.pt));
    }
    l.anchors.iter().for_each(|a| p(a.pt));
    v.extend(crate::effects::numbers(l));
    v
}

fn set_numbers(l: &mut GlyphLayer, v: &[f32]) {
    let mut it = v.iter().copied();
    l.advance_width = it.next().unwrap_or(l.advance_width);
    let mut p = |p: &mut Pt| {
        if let (Some(x), Some(y)) = (it.next(), it.next()) {
            *p = Pt::new(x, y);
        }
    };
    for e in &mut l.elements {
        p(&mut e.offset);
        p(&mut e.scale);
        for v in e.location.values_mut() {
            let mut q = Pt::new(*v, 0.0);
            p(&mut q);
            *v = q.x;
        }
        e.contours.iter_mut().flat_map(|c| &mut c.nodes).for_each(|n| p(&mut n.pt));
    }
    l.anchors.iter_mut().for_each(|a| p(&mut a.pt));
    crate::effects::set_numbers(l, &it.collect::<Vec<_>>());
}

/// A project with one master: the design at `at`.
pub fn instantiate(project: &FontProject, at: &Location, name: &str) -> Result<FontProject, String> {
    let mut one = mixed(project, &Mixer::new(project, at)?, name)?;
    if project.avar2.is_some() {
        // The place asked for says what weight and width the font has, not where that leads.
        one.masters[0].location = Mixer::build(project, at, false)?.location;
    }
    Ok(one)
}

/// Without axes, a component placed on them can only be its outline.
fn fix_parts(project: &FontProject, mixer: &Mixer, l: &mut GlyphLayer) {
    for e in &mut l.elements {
        let Some(part) = e.component_ref.as_ref().and_then(|r| project.glyphs.get(r)) else { continue };
        let (font, on_own) = crate::smart::split(project, part, &e.location);
        if font.is_empty() {
            continue;
        }
        let mut at = mixer.location.clone();
        at.extend(font);
        let m = [e.scale.x, 0.0, 0.0, e.scale.y, e.offset.x, e.offset.y];
        let drawn = crate::smart::outline_at(project, part, &mixer.default, &at, &on_own).iter().map(|c| crate::importers::transform_contour(c, &m)).collect();
        *e = Element { visible: e.visible, ..Element::outline(e.name.clone(), drawn) };
    }
}

fn mixed(project: &FontProject, mixer: &Mixer, name: &str) -> Result<FontProject, String> {
    let master = mixer.master(project, name).ok_or("the font has no masters")?;
    let glyphs = project
        .glyphs
        .iter()
        .map(|(n, g)| {
            let mut out = Glyph { layers: BTreeMap::new(), ..g.clone() };
            // Its own axes stay, with one drawing for each place.
            for at in std::mem::take(&mut out.smart.places).into_values() {
                let key = g.smart.key(name, &at);
                if out.smart.places.contains_key(&key) {
                    continue;
                }
                if let Some(mut l) = crate::smart::shape_at(project, g, &mixer.default, &mixer.location, &at) {
                    l.master_name = key.clone();
                    fix_parts(project, mixer, &mut l);
                    out.layers.insert(key.clone(), l);
                    out.smart.places.insert(key, at);
                }
            }
            if let Some(mut l) = mixer.glyph(project, g) {
                l.master_name = name.to_string();
                fix_parts(project, mixer, &mut l);
                out.vertical = l.vertical.take().or(g.vertical);
                l.bracket_layers.clear();
                l.sigma_trajectories.clear();
                out.layers.insert(name.to_string(), l);
            }
            (n.clone(), out)
        })
        .collect();
    let hinting = crate::hints::mix(project, &mixer.default, &mixer.wide).map(|h| (name.to_string(), h)).into_iter().collect();
    let mut out = FontProject {
        glyphs,
        hinting,
        masters: vec![master],
        axes: Vec::new(),
        axis_maps: BTreeMap::new(),
        avar2: None,
        instances: Vec::new(),
        info: crate::font_info::FontInfo { ufo: BTreeMap::new(), ..project.info.clone() },
        notes: Vec::new(),
        read_files: Vec::new(),
        stat: None,
        undo_stack: Vec::new(),
        redo_stack: Vec::new(),
        ..project.clone()
    };
    if let Some(f) = &mut out.instructions {
        (f.cvt, f.masters) = (f.mixed(&mixer.wide), BTreeMap::new());
    }
    crate::gpos::mix_positioning(&mut out, &mixer.wide);
    mixer.paints(project, &mut out.color);
    Ok(out)
}

fn outside_text(a: &crate::model::DesignAxis, v: f32) -> String {
    format!("{}={} is outside the axis, which runs from {} to {}", a.tag, v, a.min, a.max)
}

/// Why no design can be made at `at`: a value past the end of its axis, as in the instances
/// some sources keep to extrapolate.
pub fn outside(project: &FontProject, at: &Location) -> Option<String> {
    project.axes.iter().find_map(|a| at.get(&a.tag).filter(|v| **v < a.min - 0.01 || **v > a.max + 0.01).map(|v| outside_text(a, *v)))
}

/// A line for each named instance that no export or sheet can make.
pub fn left_out(project: &FontProject) -> Vec<String> {
    project.instances.iter().filter_map(|(n, at)| outside(project, at).map(|why| format!("instance `{n}` is left out: {why}"))).collect()
}

/// Write one location as a hinted `.ttf`, as `.otf` when the path says so,
/// or as a WOFF 1.0 (`.woff`) or WOFF2 (`.woff2`) file wrapping the hinted TrueType.
pub fn export_static(project: &FontProject, at: &Location, name: &str, path: &std::path::Path) -> Result<usize, String> {
    // A location that is a named instance takes its name; any other gets its location as the name.
    let named = project.instances.iter().find(|(_, l)| l.len() == at.len() && l.iter().all(|(t, v)| at.get(t).is_some_and(|w| (w - v).abs() < 0.01))).map(|(n, _)| n.clone());
    let name = if !name.is_empty() { name.to_string() } else { named.unwrap_or_else(|| location_text(at).replace('=', "")) };
    write_static(&instantiate(project, at, &name)?, &name, path)
}

fn write_static(one: &FontProject, name: &str, path: &std::path::Path) -> Result<usize, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let bytes = match ext.as_str() {
        "otf" => crate::otf_cff::compile_static_otf(one, name),
        "woff2" => crate::woff::encode_woff2(&crate::ttf_compiler::compile_static_ttf_hinted(one, name))?,
        "woff" => crate::woff::encode_woff1(&crate::ttf_compiler::compile_static_ttf_hinted(one, name))?,
        _ => crate::ttf_compiler::compile_static_ttf_hinted(one, name),
    };
    crate::export::write_file(path, &bytes)
}

/// A project with the one design of a master or an instance.
pub(crate) fn design(project: &FontProject, name: &str, at: &Location, master: bool) -> Result<FontProject, String> {
    let at = at.iter().filter(|(t, _)| project.axes.iter().any(|a| a.tag == **t)).map(|(t, v)| (t.clone(), *v)).collect();
    // A master stands where it is, which `avar` version 2 would move.
    if master { mixed(project, &Mixer::build(project, &at, false)?, name) } else { instantiate(project, &at, name) }
}

/// Write every named instance (or every master when there are none) as a static font.
/// The files take their places when all of them are made.
pub fn export_all(project: &FontProject, dir: &std::path::Path) -> Result<Vec<(String, usize)>, String> {
    let list: Vec<(String, Location)> = if project.instances.is_empty() {
        project.masters.iter().map(|m| (m.name.clone(), m.location.clone())).collect()
    } else {
        project.instances.iter().filter(|(_, at)| outside(project, at).is_none()).cloned().collect()
    };
    if list.is_empty() {
        return Err(left_out(project).join("; "));
    }
    let clean = |s: &str| s.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect::<String>();
    let (mut batch, mut seen) = (crate::export::Batch::default(), Vec::new());
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
    for (name, at) in &list {
        let file = format!("{}-{}.ttf", clean(&project.family_name), clean(name));
        if seen.contains(&file.to_lowercase()) {
            return Err(format!("two designs would be written as {}: rename one", file));
        }
        seen.push(file.to_lowercase());
        let one = design(project, name, at, project.instances.is_empty())?;
        batch.add(&dir.join(file), &crate::ttf_compiler::compile_static_ttf_hinted(&one, name))?;
    }
    Ok(batch.finish()?.into_iter().map(|(p, n)| (p.to_string_lossy().to_string(), n)).collect())
}

/// Add a master holding the present design at `at`, ready to be redrawn.
/// A `partial` one starts without glyphs.
pub fn add_master(project: &mut FontProject, at: &Location, name: &str, partial: bool) -> Result<(), String> {
    if name.is_empty() {
        return Err("give the master a name, such as: Medium wght=500".into());
    }
    if project.masters.iter().any(|m| m.name == name) {
        return Err(format!("there is already a master named `{}`", name));
    }
    let mixer = Mixer::new(project, at)?;
    let mut master = mixer.master(project, name).ok_or("the font has no masters")?;
    let same = |m: &MasterDef| project.axes.iter().all(|a| m.location.get(&a.tag).copied().unwrap_or(a.default) == master.location[&a.tag]);
    if let Some(m) = project.masters.iter().find(|m| same(m)) {
        return Err(format!("the master `{}` is already at {}", m.name, location_text(&master.location)));
    }
    if partial {
        master.partial = true;
        project.masters.push(master);
        return Ok(());
    }
    let layers: Vec<(String, GlyphLayer)> = project.glyphs.iter().filter_map(|(n, g)| Some((n.clone(), mixer.glyph(project, g)?))).collect();
    for (n, mut l) in layers {
        l.master_name = name.to_string();
        if let Some(g) = project.glyphs.get_mut(&n) {
            g.layers.insert(name.to_string(), l);
        }
    }
    own_positioning(project, &mixer, name);
    project.masters.push(master);
    Ok(())
}

/// Give a master the kerning, positioning and hinting that the others have at its place.
fn own_positioning(project: &mut FontProject, mixer: &Mixer, name: &str) {
    let mut here = FontProject { glyphs: BTreeMap::new(), undo_stack: Vec::new(), redo_stack: Vec::new(), ..project.clone() };
    crate::gpos::mix_positioning(&mut here, &mixer.wide);
    let own: BTreeMap<_, _> = here.kerning_pairs.into_iter().filter(|(p, v)| project.kerning_pairs.get(p) != Some(v)).collect();
    let differ: BTreeMap<_, _> = here.layout.pos_lookups.into_iter().enumerate().filter(|(i, l)| project.layout.pos_lookups[*i] != *l).collect();
    let untouched = crate::gpos::kern_hash(project) == project.layout.kern_hash;
    if !own.is_empty() {
        project.master_kerning.insert(name.to_string(), own);
    }
    if !differ.is_empty() {
        project.layout.pos_masters.insert(name.to_string(), differ);
    }
    if untouched {
        project.layout.kern_hash = crate::gpos::kern_hash(project);
    }
    if let Some(h) = crate::hints::mix(project, &mixer.default, &mixer.wide).filter(|h| !h.is_empty()) {
        project.hinting.insert(name.to_string(), h);
    }
    if let Some(f) = project.instructions.as_mut().filter(|f| !f.masters.is_empty()) {
        let here = f.mixed(&mixer.wide);
        f.masters.insert(name.to_string(), here);
    }
    let mut color = std::mem::take(&mut project.color);
    for p in color.layers.values_mut().flatten().filter(|p| !p.own.is_empty()) {
        p.own.insert(name.to_string(), mixer.paint(project, p).numbers());
    }
    project.color = color;
}

/// Where a master is, on the axes the font has.
fn place(project: &FontProject, master: &str) -> Option<Location> {
    let m = project.masters.iter().find(|m| m.name == master)?;
    Some(m.location.iter().filter(|(t, _)| project.axes.iter().any(|a| a.tag == **t)).map(|(t, v)| (t.clone(), *v)).collect())
}

fn mixer_at(project: &FontProject, master: &str) -> Option<Mixer> {
    Mixer::build(project, &place(project, master)?, false).ok()
}

/// The shape a glyph has at the place of a master it is not drawn in.
pub fn shape_between(project: &FontProject, glyph: &str, master: &str) -> Option<GlyphLayer> {
    thread_local!(static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
    let g = project.glyphs.get(glyph).filter(|g| !g.layers.contains_key(master))?;
    // The parts of a composite can lack the master too; a damaged file could nest them for ever.
    if DEPTH.get() >= 8 {
        return None;
    }
    DEPTH.set(DEPTH.get() + 1);
    let l = mixer_at(project, master).and_then(|m| m.glyph(project, g));
    DEPTH.set(DEPTH.get() - 1);
    l.map(|l| GlyphLayer { master_name: master.to_string(), ..l })
}

/// The colour layers of a glyph with the paint they have in a master.
pub fn colors_at<'a>(project: &'a FontProject, glyph: &str, master: &str) -> Option<std::borrow::Cow<'a, [Part]>> {
    let layers = project.color.layers.get(glyph)?;
    if layers.iter().all(|p| p.own.is_empty()) {
        return Some(layers.into());
    }
    let partial = project.masters.iter().any(|m| m.partial && m.name == master);
    let mixer = if partial { mixer_at(project, master) } else { None };
    let at = |p: &Part| match &mixer {
        Some(m) if !p.own.contains_key(master) => m.paint(project, p),
        _ => p.in_master(master),
    };
    Some(layers.iter().map(at).collect::<Vec<_>>().into())
}

/// Forget the paints of imported masters that say nothing: they are as in the default master,
/// or, in a partial one, as in between the others.
pub fn drop_plain_paints(project: &mut FontProject) {
    for m in project.masters.clone() {
        let mixer = if m.partial { mixer_at(project, &m.name) } else { None };
        let mut color = std::mem::take(&mut project.color);
        for p in color.layers.values_mut().flatten() {
            let Some(own) = p.own.remove(&m.name) else { continue };
            let without = mixer.as_ref().map_or_else(|| p.in_master(&m.name), |x| x.paint(project, p)).numbers();
            if own.iter().zip(without).any(|(a, b)| (a - b).abs() > 0.002 * (1.0 + a.abs())) {
                p.own.insert(m.name.clone(), own);
            }
        }
        project.color = color;
    }
}

/// A glyph used as a component that sits elsewhere on some axes than the glyph holding it.
pub(crate) fn part_at(project: &FontProject, part: &Glyph, master: &str, own: &Location) -> Option<GlyphLayer> {
    let mut at = place(project, master)?;
    let (font, on_own) = crate::smart::split(project, part, own);
    at.extend(font);
    if !on_own.is_empty() {
        return crate::smart::shape_at(project, part, master, &at, &on_own);
    }
    Mixer::build(project, &at, false).ok()?.glyph(project, part)
}

/// How a glyph looks in a master: as drawn there, or else its shape between the other masters.
pub fn layer_at<'a>(project: &'a FontProject, glyph: &str, master: &str) -> Option<std::borrow::Cow<'a, GlyphLayer>> {
    use std::borrow::Cow;
    let g = project.glyphs.get(glyph)?;
    let own = g.layers.get(master).map(Cow::Borrowed);
    // A place on the axes of another glyph is nothing to this one.
    let master = crate::smart::home(project, master);
    let own = own.or_else(|| g.layers.get(master).map(Cow::Borrowed));
    own.or_else(|| shape_between(project, glyph, master).map(Cow::Owned)).or_else(|| g.layers.values().next().map(Cow::Borrowed))
}

/// Draw a glyph in a master, starting from the shape it has there anyway.
pub fn add_layer(project: &mut FontProject, glyph: &str, master: &str) -> Result<(), String> {
    let g = project.glyphs.get(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    if !project.masters.iter().any(|m| m.name == master) {
        return Err(format!("no master named `{}`", master));
    }
    if g.layers.contains_key(master) {
        return Err(format!("{} is already drawn in {}", glyph, master));
    }
    let l = shape_between(project, glyph, master).unwrap_or_else(|| GlyphLayer::new(master, 600.0, Vec::new()));
    if let Some(g) = project.glyphs.get_mut(glyph) {
        g.layers.insert(master.to_string(), l);
    }
    Ok(())
}

/// Take a glyph out of a master: there it follows the other masters again.
pub fn remove_layer(project: &mut FontProject, glyph: &str, master: &str) -> Result<(), String> {
    if master == project.default_master_name() {
        return Err(format!("{} is the default master, every glyph is drawn there", master));
    }
    let on_axes = crate::smart::forget_master(project, glyph, master);
    let g = project.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    crate::smart::drop_layers(g, &on_axes);
    g.layers.remove(master).map(|_| ()).ok_or_else(|| format!("{} is not drawn in {}", glyph, master))
}

/// Kerning of a pair at the place of a partial master.
pub fn kern_between(project: &FontProject, master: &str, pair: &(String, String)) -> i32 {
    let base = project.kerning_pairs.get(pair).copied().unwrap_or(0) as f32;
    if !project.master_kerning.values().any(|m| m.contains_key(pair)) {
        return base as i32;
    }
    let Some(m) = mixer_at(project, master) else { return base as i32 };
    let own = |name: &str| project.master_kerning.get(name).and_then(|k| k.get(pair)).map(|v| *v as f32 - base);
    m.wide.iter().filter_map(|(name, k)| Some(own(name)? * k)).fold(base, |a, d| a + d).round() as i32
}

/// Metrics of the partial masters, from the full ones around them.
pub fn refresh_partial(project: &mut FontProject) {
    let names: Vec<String> = project.masters.iter().filter(|m| m.partial).map(|m| m.name.clone()).collect();
    for name in names {
        let Some(now) = mixer_at(project, &name).and_then(|m| m.master(project, &name)) else { continue };
        if let Some(m) = project.masters.iter_mut().find(|m| m.name == name) {
            m.metrics = now.metrics;
        }
    }
}

/// Let a partial master count for the whole font. Nothing changes until its values are edited.
pub fn make_full(project: &mut FontProject, master: &str) {
    let Some(i) = project.masters.iter().position(|m| m.partial && m.name == master) else { return };
    refresh_partial(project);
    if let Some(mixer) = mixer_at(project, master) {
        own_positioning(project, &mixer, master);
    }
    project.masters[i].partial = false;
}

/// Leave metrics, kerning and hinting at the place of this master to the other ones.
pub fn make_partial(project: &mut FontProject, master: &str) -> Result<(), String> {
    if master == project.default_master_name() {
        return Err(format!("{} is the default master, it counts for the whole font", master));
    }
    let m = project.masters.iter_mut().find(|m| m.name == master).ok_or_else(|| format!("no master named `{}`", master))?;
    m.partial = true;
    let untouched = crate::gpos::kern_hash(project) == project.layout.kern_hash;
    project.master_kerning.remove(master);
    project.hinting.remove(master);
    project.instructions.iter_mut().for_each(|f| drop(f.masters.remove(master)));
    project.layout.pos_masters.remove(master);
    if untouched {
        project.layout.kern_hash = crate::gpos::kern_hash(project);
    }
    refresh_partial(project);
    Ok(())
}

/// The font as one master shows it: its kerning and anchors, and the shape in between for each
/// glyph it does not hold. Borrowed when there is nothing to work out.
pub(crate) fn view<'a>(project: &'a FontProject, master: &str) -> std::borrow::Cow<'a, FontProject> {
    view_of(project, master, true)
}

/// The same for the outlines alone, without copying a font only for its kerning or colours.
pub(crate) fn outline_view<'a>(project: &'a FontProject, master: &str) -> std::borrow::Cow<'a, FontProject> {
    view_of(project, master, false)
}

fn view_of<'a>(project: &'a FontProject, master: &str, whole: bool) -> std::borrow::Cow<'a, FontProject> {
    let def = project.masters.iter().find(|m| m.name == master);
    let partial = def.is_some_and(|m| m.partial);
    let gaps = def.is_some() && project.masters.len() > 1 && project.glyphs.values().any(|g| !g.layers.is_empty() && !g.layers.contains_key(master));
    let painted = project.color.layers.values().flatten().any(|p| !p.own.is_empty());
    let more = whole && (painted || !project.master_kerning.is_empty() || !project.layout.pos_masters.is_empty());
    if !gaps && !partial && !more {
        return std::borrow::Cow::Borrowed(project);
    }
    let mut p = FontProject { undo_stack: Vec::new(), redo_stack: Vec::new(), ..project.clone() };
    if painted {
        for (n, l) in p.color.layers.iter_mut() {
            *l = colors_at(project, n, master).map(|c| c.into_owned()).unwrap_or_default();
        }
    }
    let mut weights = vec![(master.to_string(), 1.0)];
    if let Some(mixer) = if gaps || partial { mixer_at(project, master) } else { None } {
        for (n, g) in p.glyphs.iter_mut().filter(|(_, g)| !g.layers.contains_key(master)) {
            if let Some(mut l) = mixer.glyph(project, &project.glyphs[n]) {
                l.master_name = master.to_string();
                g.layers.insert(master.to_string(), l);
            }
        }
        if partial {
            if let (Some(m), Some(now)) = (p.masters.iter_mut().find(|m| m.name == master), mixer.master(project, master)) {
                m.metrics = now.metrics;
            }
            if let Some(h) = crate::hints::mix(project, &mixer.default, &mixer.wide) {
                p.hinting.insert(master.to_string(), h);
            }
            if let Some(f) = p.instructions.as_mut().filter(|f| !f.masters.is_empty()) {
                let here = f.mixed(&mixer.wide);
                f.masters.insert(master.to_string(), here);
            }
            weights = mixer.wide;
        }
    }
    crate::gpos::mix_positioning(&mut p, &weights);
    std::borrow::Cow::Owned(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_reach_os2_head_and_names() {
        let p = crate::opentype::seed_demo_project();
        let table = |f: &[u8], tag: &[u8]| {
            let r = (12..).step_by(16).find(|r| &f[*r..r + 4] == tag).unwrap();
            let n = |i: usize| u32::from_be_bytes(f[i..i + 4].try_into().unwrap()) as usize;
            f[n(r + 8)..n(r + 8) + n(r + 12)].to_vec()
        };
        let u16_at = |t: &[u8], i: usize| u16::from_be_bytes([t[i], t[i + 1]]);
        let family = p.family_name.clone();
        // Style, wdth, then usWidthClass, fsSelection, macStyle, name 1 after the family, name 2.
        for (style, wdth, class, selection, mac, extra, linked) in [
            ("Regular", 100.0, 5, 0xC0, 0, "", "Regular"),
            ("Bold", 100.0, 5, 0xA0, 1, "", "Bold"),
            ("Italic", 75.0, 3, 0x81, 2, "", "Italic"),
            ("BoldItalic", 63.0, 2, 0xA1, 3, "", "Bold Italic"),
            ("Semi Bold", 200.0, 9, 0xC0, 0, " Semi Bold", "Regular"),
            ("SemiBoldItalic", 50.0, 1, 0x81, 2, " SemiBold", "Italic"),
            ("Condensed Bold", 80.0, 3, 0xA0, 1, " Condensed", "Bold"),
            ("Black", 110.0, 6, 0xC0, 0, " Black", "Regular"),
        ] {
            let mut one = instantiate(&p, &Location::new(), style).unwrap();
            one.masters[0].location.insert("wdth".into(), wdth);
            let fonts = [
                crate::ttf_compiler::compile_static_ttf(&one, style),
                crate::ttf_compiler::compile_static_ttf_hinted(&one, style),
                crate::otf_cff::compile_static_otf(&one, style),
            ];
            for f in &fonts {
                let (os2, head, name) = (table(f, b"OS/2"), table(f, b"head"), table(f, b"name"));
                assert_eq!((u16_at(&os2, 6), u16_at(&os2, 62), u16_at(&head, 44)), (class, selection, mac), "{}", style);
                let text = |id: u16| {
                    let r = (0..u16_at(&name, 2) as usize).map(|i| 6 + i * 12).find(|r| u16_at(&name, r + 6) == id)?;
                    let at = u16_at(&name, 4) as usize + u16_at(&name, r + 10) as usize;
                    let units: Vec<u16> = (0..u16_at(&name, r + 8) as usize / 2).map(|i| u16_at(&name, at + i * 2)).collect();
                    String::from_utf16(&units).ok()
                };
                assert_eq!(text(1), Some(format!("{}{}", family, extra)));
                assert_eq!(text(2).as_deref(), Some(linked));
                let own = !extra.is_empty() || style != linked;
                assert_eq!((text(16), text(17)), (own.then(|| family.clone()), own.then(|| style.to_string())));
            }
        }
    }

    #[test]
    fn instances_match_masters_and_midpoints() {
        let p = crate::opentype::seed_demo_project();
        let at = |w: f32| Location::from([("wght".to_string(), w)]);
        for (w, m) in [(100.0, "Thin"), (400.0, "Regular"), (900.0, "Black")] {
            let i = instantiate(&p, &at(w), "X").unwrap();
            assert_eq!(numbers(&i.glyphs["O"].layers["X"]), numbers(&p.glyphs["O"].layers[m]), "{}", m);
        }
        let mid = instantiate(&p, &at(650.0), "Mid").unwrap();
        let (r, b) = (p.glyphs["O"].layers["Regular"].advance_width, p.glyphs["O"].layers["Black"].advance_width);
        assert!((mid.glyphs["O"].layers["Mid"].advance_width - (r + b) * 0.5).abs() < 0.6);
        assert!(Mixer::new(&p, &Location::from([("ital".to_string(), 1.0)])).is_err());
    }

    #[test]
    fn a_new_master_changes_nothing_until_it_is_edited() {
        let mut p = crate::opentype::seed_demo_project();
        let at = Location::from([("wght".to_string(), 650.0)]);
        let before = instantiate(&p, &Location::from([("wght".to_string(), 780.0)]), "A").unwrap();
        add_master(&mut p, &at, "Bold", false).unwrap();
        assert!(add_master(&mut p, &at, "Again", false).is_err());
        let after = instantiate(&p, &Location::from([("wght".to_string(), 780.0)]), "A").unwrap();
        let (x, y) = (numbers(&before.glyphs["O"].layers["A"]), numbers(&after.glyphs["O"].layers["A"]));
        assert!(x.iter().zip(&y).all(|(a, b)| (a - b).abs() < 0.6));
    }

    #[test]
    fn a_pair_of_one_master_leaves_class_kerning_alone_in_the_others() {
        let mut p = crate::opentype::seed_demo_project();
        p.kerning_pairs.clear();
        p.master_kerning.clear();
        p.kerning_classes = std::collections::BTreeMap::from([("A".to_string(), vec!["A".to_string()]), ("V".to_string(), vec!["V".to_string()])]);
        let (class, pair) = (("@A".to_string(), "@V".to_string()), ("A".to_string(), "V".to_string()));
        p.kerning_pairs.insert(class.clone(), -20);
        p.set_kern("Thin", class.clone(), -10);
        p.set_kern("Black", pair.clone(), -90);
        let all: Vec<i32> = ["Thin", "Regular", "Black"].iter().map(|m| p.kern_value(m, &pair)).collect();
        assert_eq!(all, [-10, -20, -90]);
        // The same when the masters come from files.
        let mut q = p.clone();
        q.master_kerning.clear();
        q.kerning_pairs = std::collections::BTreeMap::from([(class.clone(), -20)]);
        q.add_master_kerning("Thin", &std::collections::BTreeMap::from([(class.clone(), -10)]));
        q.add_master_kerning("Black", &std::collections::BTreeMap::from([(class, -20), (pair.clone(), -90)]));
        assert_eq!(["Thin", "Regular", "Black"].map(|m| q.kern_value(m, &pair)).to_vec(), all);
    }

    #[test]
    fn a_partial_master_holds_only_what_is_drawn_in_it() {
        let mut p = crate::opentype::seed_demo_project();
        let pair = ("A".to_string(), "V".to_string());
        p.set_kern("Regular", pair.clone(), -40);
        p.set_kern("Black", pair.clone(), -80);
        let kern_at = |p: &FontProject, w: f32| instantiate(p, &Location::from([("wght".to_string(), w)]), "I").unwrap().kerning_pairs[&pair];
        let before = (kern_at(&p, 650.0), kern_at(&p, 780.0));
        add_master(&mut p, &Location::from([("wght".to_string(), 650.0)]), "Bold", true).unwrap();
        assert!(p.glyphs.values().all(|g| !g.layers.contains_key("Bold")));

        // Draw one glyph in it and change it there.
        let there = shape_between(&p, "O", "Bold").unwrap().advance_width;
        add_layer(&mut p, "O", "Bold").unwrap();
        assert!(add_layer(&mut p, "O", "Bold").is_err());
        assert!(add_layer(&mut p, "O", "None").is_err());
        p.glyphs.get_mut("O").unwrap().layers.get_mut("Bold").unwrap().advance_width = there + 50.0;
        let at = instantiate(&p, &Location::from([("wght".to_string(), 650.0)]), "I").unwrap();
        assert_eq!(at.glyphs["O"].layers["I"].advance_width, there + 50.0);

        // Kerning does not notice it, and the font still exports.
        assert_eq!((kern_at(&p, 650.0), kern_at(&p, 780.0)), before);
        assert_eq!(p.kern_value("Bold", &pair), before.0);
        assert!(crate::ttf_compiler::try_compile_variable_ttf(&p).is_ok());

        // Its own kerning makes it a full master, with the same shapes.
        p.set_kern("Bold", pair.clone(), -10);
        assert!(!p.masters.iter().any(|m| m.partial));
        assert_eq!(kern_at(&p, 650.0), -10);
        make_partial(&mut p, "Bold").unwrap();
        assert_eq!((kern_at(&p, 650.0), kern_at(&p, 780.0)), before);

        remove_layer(&mut p, "O", "Bold").unwrap();
        assert!(remove_layer(&mut p, "O", "Regular").is_err());
        assert_eq!(shape_between(&p, "O", "Bold").unwrap().advance_width, there);
    }

    #[test]
    fn an_instance_past_an_axis_is_left_out_and_named_not_fatal() {
        let mut p = crate::opentype::seed_demo_project();
        let at = |w: f32| Location::from([("wght".to_string(), w)]);
        p.instances = vec![("Bold".to_string(), at(700.0)), ("Extrapolate".to_string(), at(2000.0))];
        let (_, notes) = crate::study::sheet(&p, "O", "", "", 40.0).unwrap();
        assert!(notes.iter().any(|n| n.starts_with("instance `Extrapolate` is left out")), "{notes:?}");
        assert!(notes[0].contains("Bold") && !notes[0].contains("Extrapolate"), "{notes:?}");
        let dir = std::env::temp_dir().join(format!("gf-left-out-{}", std::process::id()));
        assert_eq!(export_all(&p, &dir).unwrap().len(), 1);
        let font = crate::importers::import_ttf_bytes(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()).unwrap();
        assert_eq!(font.instances.iter().map(|i| i.0.as_str()).collect::<Vec<_>>(), ["Bold"]);
        std::fs::remove_dir_all(&dir).unwrap();
        p.instances.remove(0);
        assert!(export_all(&p, &dir).unwrap_err().contains("Extrapolate"));
        // A profile of all instances has nothing to write then, and says so.
        crate::actions::run(&mut p, "save_profile", "Web = formats:ttf instances:all", &[]).map(|_| ()).unwrap_err();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_swapped_drawing_follows_the_axes() {
        let mut p = crate::opentype::seed_demo_project();
        let width = |p: &mut FontProject, m: &str, w: f32| p.glyphs.get_mut("A").unwrap().layers.get_mut(m).unwrap().advance_width = w;
        width(&mut p, "Regular", 500.0);
        width(&mut p, "Black", 800.0);
        crate::actions::add_swap(&mut p, "O", &[("wght".to_string(), 400.0, 900.0)], "A").unwrap();
        let at = |w: f32| instantiate(&p, &Location::from([("wght".to_string(), w)]), "I").unwrap().glyphs["O"].layers["I"].advance_width;
        assert_eq!((at(400.0), at(650.0), at(900.0)), (500.0, 650.0, 800.0));
    }

    #[test]
    fn a_location_outside_the_axis_is_refused_and_a_named_instance_keeps_its_name() {
        let mut p = crate::opentype::seed_demo_project();
        let at = |w: f32| Location::from([("wght".to_string(), w)]);
        let err = instantiate(&p, &at(1200.0), "X").unwrap_err();
        assert!(err.contains("outside the axis"), "{err}");
        p.instances = vec![("Black".to_string(), at(900.0))];
        let dir = std::env::temp_dir().join(format!("gf-named-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("black.otf");
        export_static(&p, &at(900.0), "", &file).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("Black") && !text.contains("wght900"), "named instance keeps its name");
        // The weight class of an OTF follows the location, as the TrueType one does.
        let table = |tag: &[u8; 4]| -> Option<usize> {
            let n = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
            (0..n).map(|i| 12 + 16 * i).find(|&at| &bytes[at..at + 4] == tag).map(|at| u32::from_be_bytes([bytes[at + 8], bytes[at + 9], bytes[at + 10], bytes[at + 11]]) as usize)
        };
        let os2 = table(b"OS/2").expect("an OS/2 table");
        let weight = u16::from_be_bytes([bytes[os2 + 4], bytes[os2 + 5]]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(weight, 900);
    }

    #[test]
    fn a_woff2_target_is_packed_and_a_ttf_target_stays_plain() {
        let p = crate::opentype::seed_demo_project();
        let at = Location::from([("wght".to_string(), 400.0)]);
        let dir = std::env::temp_dir().join(format!("gf-woff2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let woff2 = dir.join("regular.woff2");
        let woff = dir.join("regular.woff");
        let ttf = dir.join("regular.ttf");
        export_static(&p, &at, "Regular", &woff2).unwrap();
        export_static(&p, &at, "Regular", &woff).unwrap();
        export_static(&p, &at, "Regular", &ttf).unwrap();
        let (w2, w1, plain) = (std::fs::read(&woff2).unwrap(), std::fs::read(&woff).unwrap(), std::fs::read(&ttf).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(&w2[0..4], b"wOF2", "a .woff2 target gets the WOFF2 signature");
        assert_eq!(&w1[0..4], b"wOFF", "a .woff target gets the WOFF 1.0 signature");
        assert_eq!(&plain[0..4], &[0, 1, 0, 0], "a .ttf target keeps the TrueType signature");
        let unpacked = crate::woff::decode(&w2).unwrap();
        assert_eq!(&unpacked[0..4], &[0, 1, 0, 0], "the WOFF2 file unpacks to a TrueType font");
    }
}
