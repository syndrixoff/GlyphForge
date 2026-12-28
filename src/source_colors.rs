//! Colours in source files. UFO keeps palettes and paints in `lib.plist`, under the keys that
//! ufo2ft and fontc read. Glyphs keeps a palette in the font and colour layers in each glyph;
//! what those layers cannot say travels next to them in `userData`.

use crate::color_fonts::{ColorData, TEXT_COLOR};
use crate::color_paint::{apply, compose, linear, Affine, BlendMode, Extend, Fill, Gradient, Ink, Part, Shape, IDENTITY};
use crate::glyphs_io::{layer_from, n, path_text, q, Plist};
use crate::model::{Contour, Element, FontProject, Glyph, GlyphLayer};
use std::collections::BTreeMap;

type Layers = BTreeMap<String, Vec<Part>>;

/// Keys of a UFO's `lib.plist` that belong to the colours.
pub(crate) const UFO_KEYS: [&str; 3] = [PALETTES, LAYERS, MASTERS];
const PALETTES: &str = "com.github.googlei18n.ufo2ft.colorPalettes";
const LAYERS: &str = "com.github.googlei18n.ufo2ft.colorLayers";
/// Paints of masters that are layers of the default UFO: master name -> colour layers.
const MASTERS: &str = "glyphforge.colorMasters";
/// In the `userData` of a glyph: one line for every colour layer.
pub(crate) const LINES: &str = "glyphforge.color";

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn number(v: f32) -> String {
    if v.fract() == 0.0 { format!("<integer>{}</integer>", v as i64) } else { format!("<real>{}</real>", v) }
}

fn array(items: impl IntoIterator<Item = String>) -> String {
    format!("<array>\n{}\n</array>", items.into_iter().collect::<Vec<_>>().join("\n"))
}

fn dict<'a>(items: impl IntoIterator<Item = (&'a str, String)>) -> String {
    let body: String = items.into_iter().map(|(k, v)| format!("<key>{}</key>\n{}\n", xml(k), v)).collect();
    format!("<dict>\n{}</dict>", body)
}

fn string(s: &str) -> String {
    format!("<string>{}</string>", xml(s))
}

/// `Format` and numbers.
fn paint(format: u8, more: Vec<(&'static str, String)>) -> String {
    dict(std::iter::once(("Format", number(format as f32))).chain(more))
}

fn moved(m: &Affine, of: String) -> String {
    if *m == IDENTITY {
        of
    } else if m[..4] == IDENTITY[..4] && m[4].fract() == 0.0 && m[5].fract() == 0.0 {
        paint(14, vec![("Paint", of), ("dx", number(m[4])), ("dy", number(m[5]))])
    } else {
        paint(12, vec![("Paint", of), ("Transform", array(m.iter().map(|v| number(*v))))])
    }
}

fn ink(i: &Ink) -> Vec<(&'static str, String)> {
    vec![("PaletteIndex", number(i.entry as f32)), ("Alpha", number(i.alpha))]
}

fn fill_xml(f: &Fill) -> String {
    let g = match f {
        Fill::Solid(i) => return paint(2, ink(i)),
        Fill::Gradient(g) => g,
    };
    let stops = g.stops.iter().map(|(at, i)| dict([("StopOffset", number(*at))].into_iter().chain(ink(i))));
    let line = dict([("ColorStop", array(stops)), ("Extend", string(g.extend.name()))]);
    let (format, numbers) = match g.shape {
        Shape::Linear { from, to } => (4, vec![("x0", from.0), ("y0", from.1), ("x1", to.0), ("y1", to.1), ("x2", from.0 - (to.1 - from.1)), ("y2", from.1 + (to.0 - from.0))]),
        Shape::Radial { from, r0, to, r1 } => (6, vec![("x0", from.0), ("y0", from.1), ("r0", r0), ("x1", to.0), ("y1", to.1), ("r1", r1)]),
        Shape::Sweep { center, start, end } => (8, vec![("centerX", center.0), ("centerY", center.1), ("startAngle", start), ("endAngle", end)]),
    };
    // Whole units, but for angles: that is how the font stores them.
    let numbers = numbers.into_iter().map(|(k, v)| (k, number(if k.ends_with("Angle") { v } else { v.round() })));
    moved(&g.warp, paint(format, std::iter::once(("ColorLine", line)).chain(numbers).collect()))
}

fn layers_xml(layers: &Layers) -> String {
    let glyph = |parts: &Vec<Part>| {
        if let Some(plain) = parts.iter().map(|p| Some((p, p.plain()?))).collect::<Option<Vec<_>>>() {
            return array(plain.into_iter().map(|(p, e)| array([string(&p.glyph), number(e as f32)])));
        }
        let mut list = Vec::new();
        for same in parts.chunk_by(|a, b| a.group == b.group) {
            let own = same.iter().map(|p| moved(&p.place, paint(10, vec![("Glyph", string(&p.glyph)), ("Paint", fill_xml(&p.fill))])));
            let over = |source: String, mode: &str, under: String| paint(32, vec![("SourcePaint", source), ("CompositeMode", string(mode)), ("BackdropPaint", under)]);
            let clear = |alpha: f32| fill_xml(&Fill::Solid(Ink { entry: TEXT_COLOR, alpha }));
            let sources: Vec<String> = if same[0].group == 0 { own.collect() } else { vec![over(paint(1, vec![("Layers", array(own))]), "src_in", clear(same[0].opacity))] };
            for (source, p) in sources.into_iter().zip(same) {
                if p.blend == BlendMode::SrcOver {
                    list.push(source);
                    continue;
                }
                let under = match list.len() {
                    0 => clear(0.0),
                    1 => list.remove(0),
                    _ => paint(1, vec![("Layers", array(std::mem::take(&mut list)))]),
                };
                list.push(over(source, p.blend.file_name(), under));
            }
        }
        if list.len() == 1 { list.remove(0) } else { paint(1, vec![("Layers", array(list))]) }
    };
    dict(layers.iter().map(|(g, parts)| (g.as_str(), glyph(parts))))
}

/// The colours for a UFO's `lib.plist`. `masters` has the paints of the masters that are layers
/// of this UFO.
pub fn ufo_lib(c: &ColorData, masters: &BTreeMap<String, Layers>) -> String {
    let mut out = String::new();
    if !c.palettes.is_empty() {
        let color = |v: &[u8; 4]| array(v.iter().map(|v| number(*v as f32 / 255.0)));
        let palettes = array(c.palettes.iter().map(|p| array((0..c.entries()).map(|e| color(p.get(e).unwrap_or(&[0, 0, 0, 255]))))));
        out += &format!("<key>{}</key>\n{}\n", PALETTES, palettes);
    }
    if !c.layers.is_empty() {
        out += &format!("<key>{}</key>\n{}\n", LAYERS, layers_xml(&c.layers));
    }
    if !masters.is_empty() {
        out += &format!("<key>{}</key>\n{}\n", MASTERS, dict(masters.iter().map(|(m, l)| (m.as_str(), layers_xml(l)))));
    }
    out
}

/// Paints of a UFO's `lib.plist`, to be turned into layers.
struct Paints<'a> {
    all: &'a Plist,
}

fn at(v: &Plist, k: &str) -> f32 {
    v.num(k).filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn ink_of(v: &Plist) -> Option<Ink> {
    Some(Ink { entry: v.num("PaletteIndex")? as u16, alpha: v.num("Alpha").unwrap_or(1.0).clamp(0.0, 1.0) })
}

fn matrix_of(v: &Plist, format: i32) -> Option<Affine> {
    let half = |k: &str| at(v, k).to_radians();
    let m = match format {
        12 | 13 => {
            let named = v.get("Transform")?;
            let list: Vec<f32> = match named {
                Plist::Arr(a) => a.iter().filter_map(|v| v.as_num()).collect(),
                _ => ["xx", "yx", "xy", "yy", "dx", "dy"].iter().filter_map(|k| named.num(k)).collect(),
            };
            return <Affine>::try_from(list).ok();
        }
        14 | 15 => return Some([1.0, 0.0, 0.0, 1.0, at(v, "dx"), at(v, "dy")]),
        16..=19 => [at(v, "scaleX"), 0.0, 0.0, at(v, "scaleY"), 0.0, 0.0],
        20..=23 => [at(v, "scale"), 0.0, 0.0, at(v, "scale"), 0.0, 0.0],
        24..=27 => {
            let (s, c) = half("angle").sin_cos();
            [c, s, -s, c, 0.0, 0.0]
        }
        28..=31 => [1.0, half("ySkewAngle").tan(), -half("xSkewAngle").tan(), 1.0, 0.0, 0.0],
        _ => return None,
    };
    let (x, y) = (at(v, "centerX"), at(v, "centerY"));
    Some(compose(&[1.0, 0.0, 0.0, 1.0, x, y], &compose(&m, &[1.0, 0.0, 0.0, 1.0, -x, -y])))
}

fn fill_of(v: &Plist, depth: u32) -> Option<Fill> {
    let format = v.num("Format").filter(|_| depth < 32)? as i32;
    let p = |x: &str, y: &str| (at(v, x), at(v, y));
    let shape = match format {
        2 | 3 => return Some(Fill::Solid(ink_of(v)?)),
        4 | 5 => linear(p("x0", "y0"), p("x1", "y1"), p("x2", "y2")),
        6 | 7 => Shape::Radial { from: p("x0", "y0"), r0: at(v, "r0"), to: p("x1", "y1"), r1: at(v, "r1") },
        8 | 9 => Shape::Sweep { center: p("centerX", "centerY"), start: at(v, "startAngle"), end: at(v, "endAngle") },
        _ => {
            let m = matrix_of(v, format)?;
            return Some(match fill_of(v.get("Paint")?, depth + 1)? {
                Fill::Gradient(g) => Fill::Gradient(g.moved(&m)),
                solid => solid,
            });
        }
    };
    let line = v.get("ColorLine")?;
    let list = if let Plist::Arr(a) = line { a } else { line.arr("ColorStop") };
    let mut stops: Vec<(f32, Ink)> = list
        .iter()
        .map(|s| match s {
            // A short form: offset, palette entry and perhaps opacity.
            Plist::Arr(a) => Some((a.first()?.as_num()?, Ink { entry: a.get(1)?.as_num()? as u16, alpha: a.get(2).and_then(|v| v.as_num()).unwrap_or(1.0) })),
            _ => Some((s.num("StopOffset")?, ink_of(s)?)),
        })
        .collect::<Option<_>>()?;
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let extend = match line.str("Extend").unwrap_or("pad").to_lowercase().as_str() {
        "1" | "repeat" => Extend::Repeat,
        "2" | "reflect" => Extend::Reflect,
        _ => Extend::Pad,
    };
    (!stops.is_empty()).then_some(Fill::Gradient(Gradient { shape, extend, stops, warp: IDENTITY }))
}

impl Paints<'_> {
    /// `None` for what a list of layers cannot say.
    fn layers(&self, v: &Plist, m: &Affine, group: u32, out: &mut Vec<Part>, depth: u32) -> Option<()> {
        if let Plist::Arr(list) = v {
            for l in list {
                let Plist::Arr(l) = l else { return None };
                out.push(Part::solid(l.first()?.as_str()?, l.get(1)?.as_num()? as u16));
            }
            return Some(());
        }
        let format = v.num("Format").filter(|_| depth < 32 && out.len() < 100_000)? as i32;
        match format {
            1 => v.arr("Layers").iter().try_for_each(|l| self.layers(l, m, group, out, depth + 1))?,
            10 => out.push(Part { place: *m, group, ..Part::new(v.str("Glyph")?, fill_of(v.get("Paint")?, depth + 1)?) }),
            11 => self.layers(self.all.get(v.str("Glyph")?)?, m, group, out, depth + 1)?,
            12..=31 => self.layers(v.get("Paint")?, &compose(m, &matrix_of(v, format)?), group, out, depth + 1)?,
            32 => {
                let (source, under) = (v.get("SourcePaint")?, v.get("BackdropPaint")?);
                match v.str("CompositeMode")?.to_lowercase().as_str() {
                    "3" | "src_over" => {
                        self.layers(under, m, group, out, depth + 1)?;
                        self.layers(source, m, group, out, depth + 1)?;
                    }
                    "5" | "src_in" if group == 0 => {
                        let Fill::Solid(i) = fill_of(under, depth + 1)? else { return None };
                        let (id, from) = (out.iter().map(|p| p.group).max().unwrap_or(0) + 1, out.len());
                        self.layers(source, m, id, out, depth + 1)?;
                        out[from..].iter_mut().for_each(|p| p.opacity = i.alpha);
                    }
                    other if group == 0 && out.is_empty() => {
                        let blend = BlendMode::from_file_name(other)?;
                        if !matches!(fill_of(under, depth + 1), Some(Fill::Solid(i)) if i.alpha == 0.0) {
                            self.layers(under, m, 0, out, depth + 1)?;
                        }
                        let mut above = Vec::new();
                        self.layers(source, m, 0, &mut above, depth + 1)?;
                        crate::color_paint::add_blended(out, above, blend)?;
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn read(&self) -> Layers {
        let Plist::Dict(all) = self.all else { return Layers::new() };
        let one = |v: &Plist| {
            let mut out = Vec::new();
            self.layers(v, &IDENTITY, 0, &mut out, 0)?;
            Some(out).filter(|o| !o.is_empty())
        };
        all.iter().filter_map(|(g, v)| Some((g.clone(), one(v)?))).collect()
    }
}

/// Take over what is the same paint with other numbers, as the version of one master.
pub fn add_versions(layers: &mut Layers, there: Layers, master: &str) {
    for (g, parts) in there {
        let Some(own) = layers.get_mut(&g).filter(|l| l.len() == parts.len() && l.iter().zip(&parts).all(|(a, b)| a.same_kind(b))) else { continue };
        own.iter_mut().zip(parts).for_each(|(p, t)| drop(p.own.insert(master.to_string(), t.numbers())));
    }
}

/// Read the colours of a UFO's `lib.plist`.
pub fn read_ufo_lib(lib: &Plist) -> ColorData {
    let mut c = ColorData::default();
    for p in lib.arr(PALETTES) {
        let Plist::Arr(p) = p else { continue };
        let color = |v: &Plist| if let Plist::Arr(v) = v { rgba(v.iter().map(|v| v.as_num().unwrap_or(0.0) * 255.0).collect()) } else { [0, 0, 0, 255] };
        c.palettes.push(p.iter().map(color).collect());
    }
    if let Some(all) = lib.get(LAYERS) {
        c.layers = Paints { all }.read();
    }
    if let Some(Plist::Dict(masters)) = lib.get(MASTERS) {
        for (m, all) in masters {
            add_versions(&mut c.layers, Paints { all }.read(), m);
        }
    }
    c
}

/// Red, green, blue and opacity from 0 to 255; also grey and opacity, or CMYK and opacity.
fn rgba(v: Vec<f32>) -> [u8; 4] {
    let r = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    match v[..] {
        [r0, g, b, a] => [r(r0), r(g), r(b), r(a)],
        [r0, g, b] => [r(r0), r(g), r(b), 255],
        [grey, a] => [r(grey), r(grey), r(grey), r(a)],
        [c, m, y, k, a] => {
            let ink = |v: f32| r((255.0 - v) * (255.0 - k) / 255.0);
            [ink(c), ink(m), ink(y), r(a)]
        }
        _ => [0, 0, 0, 255],
    }
}

/// `Color Palettes` for the custom parameters of a Glyphs file.
pub fn glyphs_palettes(c: &ColorData) -> String {
    if c.palettes.is_empty() {
        return String::new();
    }
    let palette = |p: &Vec<[u8; 4]>| format!("(\n{}\n)", p.iter().map(|c| format!("({},{},{},{})", c[0], c[1], c[2], c[3])).collect::<Vec<_>>().join(",\n"));
    format!("{{\nname = \"Color Palettes\";\nvalue = (\n{}\n);\n}}", c.palettes.iter().map(palette).collect::<Vec<_>>().join(",\n"))
}

fn outline(project: &FontProject, glyph: &str, master: &str) -> Vec<Contour> {
    let Some(l) = crate::instances::layer_at(project, glyph, master) else { return Vec::new() };
    crate::ttf_compiler::resolved_layer_contours(project, &l, master, 0)
}

fn bounds(contours: &[Contour]) -> Option<(f32, f32, f32, f32)> {
    contours.iter().filter_map(|c| c.bounds()).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))).filter(|b| b.2 > b.0 && b.3 > b.1)
}

/// The colour layers of a glyph in a Glyphs file, for every full master.
pub fn glyphs_layers(project: &FontProject, name: &str, ids: &[(String, String)]) -> String {
    let Some(parts) = project.color.layers.get(name) else { return String::new() };
    let mut out = String::new();
    for (id, master) in ids.iter().filter(|i| !project.masters.iter().any(|m| m.partial && m.name == i.1)) {
        let width = crate::instances::layer_at(project, name, master).map_or(0.0, |l| l.advance_width);
        let mut layer = |i: usize, attr: String, shapes: String| {
            out += &format!("{{\nassociatedMasterId = {};\nattr = {{\n{}}};\nlayerId = {};\nshapes = (\n{});\nwidth = {};\n}},\n", q(id), attr, q(&format!("{}.{}.color{}", id, name, i)), shapes, n(width));
        };
        if let Some(plain) = parts.iter().map(|p| Some((p, p.plain()?))).collect::<Option<Vec<_>>>() {
            for (i, (p, e)) in plain.into_iter().enumerate() {
                let color = if e == TEXT_COLOR { "\"*\"".to_string() } else { e.to_string() };
                layer(i, format!("colorPalette = {};\n", color), format!("{{\nref = {};\n}},\n", q(&p.glyph)));
            }
            continue;
        }
        let there = crate::instances::colors_at(project, name, master).unwrap_or_default();
        let shapes: String = there.iter().map(|p| painted_paths(project, p, master)).collect();
        layer(0, "color = 1;\n".into(), shapes);
    }
    out
}

/// A colour layer as paths with the nearest paint that Glyphs has.
fn painted_paths(project: &FontProject, p: &Part, master: &str) -> String {
    let contours: Vec<Contour> = outline(project, &p.glyph, master).iter().map(|c| crate::importers::transform_contour(c, &p.place)).collect();
    let Some(b) = bounds(&contours) else { return String::new() };
    let color = |i: &Ink| {
        let c = project.color.rgba(0, i.entry).unwrap_or([0, 0, 0, 255]);
        format!("({},{},{},{})", c[0], c[1], c[2], (c[3] as f32 * i.alpha * p.opacity).round())
    };
    let share = |at: (f32, f32)| format!("({},{})", n((at.0 - b.0) / (b.2 - b.0)), n((at.1 - b.1) / (b.3 - b.1)));
    let attr = match &p.fill {
        Fill::Gradient(g) if !matches!(g.shape, Shape::Sweep { .. }) => {
            let m = compose(&p.place, &g.warp);
            let (start, end, kind) = match g.shape {
                Shape::Linear { from, to } => (from, to, ""),
                Shape::Radial { to, r1, .. } => (to, (to.0 + r1, to.1), "type = circle;\n"),
                Shape::Sweep { .. } => return String::new(),
            };
            let stops: Vec<String> = g.stops.iter().map(|(at, i)| format!("(\n{},\n{}\n)", color(i), n(*at))).collect();
            format!("gradient = {{\ncolors = (\n{}\n);\nend = {};\nstart = {};\n{}}};\n", stops.join(",\n"), share(apply(&m, end)), share(apply(&m, start)), kind)
        }
        f => format!("fillColor = {};\n", color(&f.inks()[0])),
    };
    contours.iter().filter(|c| !c.nodes.is_empty()).map(|c| path_text(c, &attr)).collect()
}

/// `userData` of a glyph whose paints say more than colour layers of Glyphs can.
pub fn glyphs_user_data(project: &FontProject, name: &str) -> String {
    let recipe = project.glyphs.get(name).and_then(|g| g.links.recipe.as_ref()).map_or(String::new(), |r| format!("{} = {};\n", crate::glyphs_io::RECIPE, q(r)));
    let commands = project.glyphs.get(name).map_or(String::new(), |g| crate::tt_commands::file_text(project, g, &project.default_master_name()));
    let commands = if commands.is_empty() { commands } else { format!("{} = {};\n", crate::glyphs_io::TT_COMMANDS, q(&commands)) };
    let own = [
        (crate::project_io::SNAPSHOTS, project.glyphs.get(name).map_or(String::new(), |g| crate::project_io::snapshots_to_text(g, None))),
        (crate::color_fonts::PICTURES, crate::color_fonts::pictures_text(&project.color, name)),
    ];
    let own: String = own.iter().filter(|o| !o.1.is_empty()).map(|(k, v)| format!("{} = {};\n", q(k), q(v))).collect();
    let recipe = recipe + &commands + &own;
    let wrap = |s: String| if s.is_empty() { s } else { format!("userData = {{\n{}}};\n", s) };
    let Some(parts) = project.color.layers.get(name).filter(|l| l.iter().any(|p| p.plain().is_none())) else { return wrap(recipe) };
    // A master for a few glyphs is known by its place in these files.
    let line = |p: &Part| {
        let mut p = p.clone();
        for m in project.masters.iter().filter(|m| m.partial) {
            if let Some(own) = p.own.remove(&m.name) {
                p.own.insert(crate::glyphs_io::brace_name(project, m), own);
            }
        }
        format!("{} {}", p.glyph, p.text())
    };
    let lines: Vec<String> = parts.iter().map(line).collect();
    wrap(format!("{} = {};\n{}", LINES, q(&lines.join("\n")), recipe))
}

/// Read the palettes and colour layers of a Glyphs file into `project`, which has all its
/// glyphs. `ids` are the ids and names of the masters, the default one being `home`.
pub fn read_glyphs(root: &Plist, project: &mut FontProject, ids: &[(String, String)], home: usize) {
    let mut color = ColorData::default();
    let own = root.arr("fontMaster").iter().flat_map(|m| m.arr("customParameters"));
    if let Some(p) = root.arr("customParameters").iter().chain(own).find(|p| p.str("name") == Some("Color Palettes")) {
        for p in p.arr("value") {
            let Plist::Arr(p) = p else { continue };
            let one = |v: &Plist| if let Plist::Arr(v) = v { rgba(v.iter().filter_map(|v| v.as_num()).collect()) } else { [0, 0, 0, 255] };
            color.palettes.push(p.iter().map(one).collect());
        }
    }
    let Some((home_id, home_name)) = ids.get(home).cloned() else { return };
    for g in root.arr("glyphs") {
        let Some(name) = g.str("glyphname") else { continue };
        if let Some(text) = g.get("userData").and_then(|u| u.str(crate::color_fonts::PICTURES)) {
            crate::color_fonts::read_pictures(&mut color, name, text);
        }
        if let Some(text) = g.get("userData").and_then(|u| u.str(LINES)) {
            let line = |l: &str| {
                let words: Vec<&str> = l.split(' ').collect();
                Part::from_words(words.first().filter(|n| project.glyphs.contains_key(**n))?, &words[1..]).ok()
            };
            let parts: Vec<Part> = text.lines().filter_map(line).collect();
            if !parts.is_empty() {
                color.layers.insert(name.to_string(), parts);
            }
            continue;
        }
        let runs: Vec<(&str, Vec<Run>)> = ids.iter().map(|(id, m)| (m.as_str(), color_runs(g, id))).collect();
        let Some(first) = ids.iter().position(|i| i.0 == home_id).map(|i| &runs[i].1).filter(|r| !r.is_empty()) else { continue };
        let mut parts = Vec::new();
        for (i, run) in first.iter().enumerate() {
            let (glyph, place) = match run.only_part(project) {
                Some(p) => p,
                None => (add_layer_glyph(project, name, i, &runs), IDENTITY),
            };
            let place_in = |r: &Run| r.only_part(project).filter(|p| p.0 == glyph).map_or(place, |p| p.1);
            let make = |m: &str, r: &Run, color: &mut ColorData| Some(Part { place: place_in(r), ..Part::new(glyph.clone(), r.fill(project, &glyph, m, color)?) });
            let Some(mut part) = make(&home_name, run, &mut color) else { continue };
            for (m, r) in &runs {
                if let Some(there) = r.get(i).filter(|_| *m != home_name).and_then(|r| make(m, r, &mut color)).filter(|t| part.same_kind(t)) {
                    part.own.insert(m.to_string(), there.numbers());
                }
            }
            parts.push(part);
        }
        if !parts.is_empty() {
            color.layers.insert(name.to_string(), parts);
        }
    }
    project.color = color;
    crate::instances::drop_plain_paints(project);
}

/// Shapes of a colour layer that are painted together.
struct Run<'a> {
    /// Palette entry; without one the shapes have an `attr` of their own.
    entry: Option<u16>,
    attr: Option<&'a Plist>,
    shapes: Vec<Plist>,
}

/// The colour layers of a glyph for one master, bottom first.
fn color_runs<'a>(g: &'a Plist, id: &str) -> Vec<Run<'a>> {
    let mut out = Vec::new();
    for l in g.arr("layers") {
        let own = l.str("layerId") == Some(id);
        if !own && l.str("associatedMasterId") != Some(id) {
            continue;
        }
        let attr = |k: &str| l.get("attr").and_then(|a| a.str(k));
        let entry = |s: &str| if s == "*" { Some(TEXT_COLOR) } else { s.trim().parse().ok() };
        // Format 2 puts the entry into the name of the layer.
        let entry = attr("colorPalette").and_then(entry).or_else(|| l.str("name").and_then(|s| entry(s.strip_prefix("Color ")?)).filter(|_| !own));
        let shapes = || l.arr("shapes").iter().chain(l.arr("paths")).chain(l.arr("components"));
        if entry.is_some() {
            out.push(Run { entry, attr: None, shapes: shapes().cloned().collect() });
        } else if attr("color") == Some("1") || (l.str("name") == Some("Color") && !own) {
            for s in shapes() {
                let a = s.get("attr");
                match out.last_mut() {
                    Some(Run { entry: None, attr, shapes }) if *attr == a => shapes.push(s.clone()),
                    _ => out.push(Run { entry: None, attr: a, shapes: vec![s.clone()] }),
                }
            }
        }
    }
    out
}

impl Run<'_> {
    fn layer(&self, master: &str) -> GlyphLayer {
        layer_from(&Plist::Dict(vec![("shapes".into(), Plist::Arr(self.shapes.iter().map(as_shape).collect()))]), master)
    }

    /// The glyph and its place, when a component of it is all there is.
    fn only_part(&self, project: &FontProject) -> Option<(String, Affine)> {
        let l = self.layer("");
        match &l.elements[..] {
            [Element { component_ref: Some(n), offset, scale, .. }] if project.glyphs.contains_key(n) => Some((n.clone(), [scale.x, 0.0, 0.0, scale.y, offset.x, offset.y])),
            _ => None,
        }
    }

    fn fill(&self, project: &FontProject, glyph: &str, master: &str, color: &mut ColorData) -> Option<Fill> {
        if let Some(e) = self.entry {
            return Some(Fill::Solid(Ink::new(e)));
        }
        let mut ink = |v: &[Plist]| -> Option<Ink> {
            let c = rgba(v.iter().filter_map(|v| v.as_num()).collect());
            // One palette entry for the same colour, however see-through.
            let full = [c[0], c[1], c[2], 255];
            let known = |x: [u8; 4]| color.palettes.first().and_then(|p| p.iter().position(|e| *e == x));
            if let Some(i) = known(c) {
                return Some(Ink::new(i as u16));
            }
            let entry = match known(full) {
                Some(i) => i as u16,
                None => color.add_entry(full).ok()?,
            };
            Some(Ink { entry, alpha: c[3] as f32 / 255.0 })
        };
        let Some(attr) = self.attr else { return Some(Fill::Solid(Ink::new(TEXT_COLOR))) };
        let fill = attr.arr("fillColor");
        if !fill.is_empty() {
            return Some(Fill::Solid(ink(fill)?));
        }
        let Some(g) = attr.get("gradient") else { return Some(Fill::Solid(Ink::new(TEXT_COLOR))) };
        let b = bounds(&outline(project, glyph, master))?;
        let point = |k: &str| {
            let v = g.arr(k);
            let v = |i: usize| v.get(i).and_then(|v| v.as_num()).unwrap_or(0.5);
            ((b.0 + v(0) * (b.2 - b.0)).round(), (b.1 + v(1) * (b.3 - b.1)).round())
        };
        let mut stops = Vec::new();
        for s in g.arr("colors") {
            let Plist::Arr(s) = s else { return None };
            let [Plist::Arr(c), at] = &s[..] else { return None };
            stops.push((at.as_num()?, ink(c)?));
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (from, to) = (point("start"), point("end"));
        let shape = if g.str("type") == Some("circle") {
            // It reaches the farthest corner.
            let r = [(b.0, b.1), (b.0, b.3), (b.2, b.1), (b.2, b.3)].iter().map(|c| (c.0 - from.0).hypot(c.1 - from.1)).fold(0.0, f32::max);
            Shape::Radial { from, r0: 0.0, to: from, r1: r.round() }
        } else {
            Shape::Linear { from, to }
        };
        (!stops.is_empty()).then_some(Fill::Gradient(Gradient { shape, extend: Extend::Pad, stops, warp: IDENTITY }))
    }
}

/// A component of format 2 as a shape of format 3.
fn as_shape(v: &Plist) -> Plist {
    match v {
        Plist::Dict(d) if v.get("nodes").is_none() && v.get("ref").is_none() => Plist::Dict(d.iter().map(|(k, v)| (if k == "name" { "ref".into() } else { k.clone() }, v.clone())).collect()),
        v => v.clone(),
    }
}

/// A glyph for the shapes of colour layer `i` of `base`, in every master that has them.
fn add_layer_glyph(project: &mut FontProject, base: &str, i: usize, runs: &[(&str, Vec<Run>)]) -> String {
    let name = (i..).map(|k| format!("{}.color{}", base, k)).find(|n| !project.glyphs.contains_key(n)).unwrap_or_default();
    let mut g = Glyph::new(name.clone(), None);
    // It came with the file, where it is a layer: see `glyphs_keep`.
    g.meta.source_name = name.clone();
    for (m, r) in runs {
        if let Some(r) = r.get(i) {
            let width = project.glyphs.get(base).and_then(|g| g.layers.get(*m)).map_or(0.0, |l| l.advance_width);
            g.layers.insert(m.to_string(), GlyphLayer { advance_width: width, ..r.layer(m) });
        }
    }
    project.glyph_order.push(name.clone());
    project.glyphs.insert(name.clone(), g);
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        p.color = ColorData::default();
        let half = [("wght".to_string(), 650.0)].into();
        crate::instances::add_master(&mut p, &half, "Half", true).unwrap();
        p.masters.iter_mut().find(|m| m.name == "Half").unwrap().partial = true;
        let a = p.glyphs["A"].layers["Regular"].clone();
        p.glyphs.get_mut("A").unwrap().layers.insert("Half".into(), GlyphLayer { master_name: "Half".into(), ..a });
        for g in ["O", "dollar"] {
            p.glyphs.get_mut(g).unwrap().layers.remove("Half");
        }
        for (glyph, id, text) in [
            ("A", "color_add", "O linear #ff0000 #00ff0080 #0000ff from=100,0 to=100,700"),
            ("A", "color_vary", "0 from=0,0 to=600,700 stops=0,0.25,1 alphas=1,0.5,1 place=1,0.5,0,3,20,-10 in=Black"),
            ("A", "color_vary", "0 from=40,0 in=Half"),
            ("A", "color_add", "O sweep #ff0000 #00ff00 center=300,350 start=0 end=90"),
            ("A", "color_add", "dollar radial #ff0000 text to=300,250 r1=250"),
            ("A", "color_group", "1 2 50"),
            ("dollar", "color_add", "O #ff0000"),
            ("dollar", "color_add", "A text"),
            ("A", "zones", "0,-10 500,510 700,712 -200,-212"),
            ("A", "zones", "Black 0,-14 700,716"),
            ("A", "stems", "80 90"),
            ("A", "add_hint", "h 0 80 Regular"),
            ("A", "add_hint", "h 700 top Regular"),
            ("A", "add_hint", "h 120 bottom Black"),
            ("A", "add_hint", "v 60 90"),
            ("A", "sketch_line", "0 M 10 20 L 30 40 in=Half"),
            ("A", "sketch_line", "40 M 100 0 C 100 300 400 400 400 700 in=Half"),
            ("A", "sketch_line", "7 M 0 0 L 30 40 in=Black"),
        ] {
            crate::actions::run(&mut p, id, text, &[glyph.to_string()]).unwrap_or_else(|e| panic!("{} {}: {}", id, text, e));
        }
        p
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("gf-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Paints, hints, zones, stems and sketches of every master are the same.
    fn same(p: &FontProject, q: &FontProject, masters: &[(&str, &str)]) {
        assert_eq!(p.color.palettes, q.color.palettes);
        for (a, b) in masters {
            for g in ["A", "dollar"] {
                let at = |p: &FontProject, m: &str| crate::instances::colors_at(p, g, m).unwrap().into_owned();
                let (x, y) = (at(p, a), at(q, b));
                assert_eq!(x.len(), y.len(), "{}", g);
                for (x, y) in x.iter().zip(&y) {
                    assert!(x.glyph == y.glyph && x.group == y.group && x.same_kind(y) && x.numbers().iter().zip(y.numbers()).all(|(v, w)| (v - w).abs() < 0.01), "{} {}: {} / {}", g, a, x.text(), y.text());
                }
            }
            let (x, y) = (&p.glyphs["A"].layers[*a], &q.glyphs["A"].layers[*b]);
            assert_eq!((&x.hints, &x.sketch), (&y.hints, &y.sketch), "{}", a);
            let sorted = |p: &FontProject, m: &str| {
                let mut h = p.hinting.get(m).cloned().unwrap_or_default();
                h.zones.sort_by_key(|z| z.flat);
                h
            };
            if *a != "Half" {
                assert_eq!(sorted(p, a), sorted(q, b), "{}", a);
            }
        }
    }

    #[test]
    fn source_files_keep_colours_hints_and_sketches() {
        let (p, dir) = (painted(), folder("sources"));
        let doc = dir.join("Demo.designspace");
        crate::designspace_io::export_designspace(&p, &doc).unwrap();
        same(&p, &crate::designspace_io::import_designspace(&doc).unwrap(), &[("Thin", "Thin"), ("Regular", "Regular"), ("Half", "Half"), ("Black", "Black")]);
        for m in ["Regular", "Black"] {
            let ufo = dir.join(format!("{}.ufo", m));
            crate::formats_io::export_ufo_v3(&p, m, &ufo).unwrap();
            same(&p, &crate::formats_io::import_ufo_v3(&ufo).unwrap(), &[(m, m)]);
        }
        let q = crate::glyphs_io::import_glyphs_text(&crate::glyphs_io::export_glyphs_text(&p)).unwrap();
        let half = q.masters.iter().find(|m| m.partial).unwrap().name.clone();
        same(&p, &q, &[("Thin", "Thin"), ("Regular", "Regular"), ("Half", &half), ("Black", "Black")]);
        assert_eq!(p.glyphs.len(), q.glyphs.len());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn colour_layers_drawn_in_glyphs_become_glyphs() {
        let src = r#"{ .formatVersion = 3; familyName = T; unitsPerEm = 1000;
            customParameters = ({ name = "Color Palettes"; value = (((255,0,0,255),(128,255)),((0,0,255,255),(0,255))); });
            fontMaster = ({ id = m1; name = Regular; });
            glyphs = ({ glyphname = A; layers = (
              { layerId = m1; width = 600; shapes = ({ closed = 1; nodes = ((0,0,l),(100,0,l),(100,200,l)); }); },
              { layerId = c0; associatedMasterId = m1; attr = { colorPalette = 1; }; width = 600; shapes = ({ closed = 1; nodes = ((0,0,l),(50,0,l),(50,50,l)); }); },
              { layerId = c1; associatedMasterId = m1; attr = { color = 1; }; width = 600; shapes = (
                { closed = 1; attr = { gradient = { type = circle; start = (0.5,0.5); end = (1,1); colors = (((255,0,0,255),0),((9,8,7,51),1)); }; }; nodes = ((0,0,l),(60,0,l),(60,80,l)); }); }); }); }"#;
        let p = crate::glyphs_io::import_glyphs_text(src).unwrap();
        assert_eq!(p.color.palettes, vec![vec![[255, 0, 0, 255], [128, 128, 128, 255], [9, 8, 7, 255]], vec![[0, 0, 255, 255], [0, 0, 0, 255], [9, 8, 7, 255]]]);
        let words: Vec<String> = p.color.layers["A"].iter().map(|l| format!("{} {}", l.glyph, l.text())).collect();
        assert_eq!(words, ["A.color0 1", "A.color1 radial from=30,40 r0=0 to=30,40 r1=50 0@0 2/0.2@1"]);
        assert_eq!(p.glyphs["A.color1"].layers["Regular"].advance_width, 600.0);
    }
}
