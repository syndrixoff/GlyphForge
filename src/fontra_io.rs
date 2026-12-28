//! Fontra `.fontra` folders: `font-data.json`, `glyph-info.csv`, `kerning.csv`, `features.txt` and
//! one JSON file per glyph. Images are not read.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::importers::{JsonParser, JsonVal};
use crate::model::{Anchor, Contour, DesignAxis, Element, FontMetrics, FontProject, Glyph, GlyphLayer, MasterDef, Node, NodeKind, Pt};
use crate::smart::{GlyphAxis, Place};

fn json(path: &Path) -> Result<JsonVal, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {}", path.display(), e))?;
    JsonParser::new(&text).parse_val().map_err(|e| format!("{}: {}", path.display(), e))
}

fn str_at<'a>(v: &'a JsonVal, k: &str) -> &'a str {
    v.get(k).and_then(JsonVal::as_str).unwrap_or("")
}

fn num(v: &JsonVal, k: &str) -> Option<f32> {
    v.get(k).and_then(JsonVal::as_f64).map(|n| n as f32).filter(|n| n.is_finite())
}

fn list<'a>(v: &'a JsonVal, k: &str) -> &'a [JsonVal] {
    v.get(k).and_then(JsonVal::as_arr).unwrap_or(&[])
}

fn entries<'a>(v: &'a JsonVal, k: &str) -> &'a [(String, JsonVal)] {
    v.get(k).and_then(JsonVal::as_obj).unwrap_or(&[])
}

/// Keys in the font's `customData` for what Fontra has no place for.
const COLOR: &str = "glyphforge.color";
const INSTANCES: &str = "glyphforge.instances";

/// The class a kerning group of one side is kept as.
fn class_of(side: &str, group: &str) -> String {
    if group.starts_with(side) { group.to_string() } else { format!("{side}{group}") }
}

/// Key of a glyph's custom data: its metrics formulas and recipe.
const LINKS: &str = "glyphforge.links";
const TT_COMMANDS: &str = "glyphforge.ttCommands";

pub fn import_fontra(dir: &Path) -> Result<FontProject, String> {
    let data = json(&dir.join("font-data.json"))?;
    let empty = JsonVal::Null;
    let info = data.get("fontInfo").unwrap_or(&empty);
    let upm = num(&data, "unitsPerEm").unwrap_or(1000.0);
    let family = Some(str_at(info, "familyName")).filter(|s| !s.is_empty()).map_or_else(|| dir.file_stem().and_then(|s| s.to_str()).unwrap_or("Font").to_string(), String::from);
    let mut project = FontProject::new(family);
    project.glyphs.clear();
    project.font_guides.clear();
    project.kerning_pairs.clear();
    project.kerning_classes.clear();
    project.designer = str_at(info, "designer").to_string();
    project.version = crate::font_info::version_from(num(info, "versionMajor").unwrap_or(1.0).max(0.0) as u32, num(info, "versionMinor").unwrap_or(0.0).max(0.0) as u32);
    for f in crate::font_info::FIELDS {
        project.info.set_name(f.name_id, str_at(info, f.fontra));
    }
    project.info.set_vendor(str_at(info, "vendorID"));
    // The rest is under the names UFO has for it.
    let more = info.get("customData").unwrap_or(&empty);
    if let Some(v) = Some(str_at(more, "openTypeNameVersion")).filter(|v| !v.trim().is_empty()) {
        project.version = crate::font_info::version_text(v);
    }
    let bits = |k: &str| more.get(k).map(|_| crate::font_info::from_bits(list(more, k).iter().filter_map(|b| b.as_f64()).map(|b| b as f32)));
    project.info.fs_type = bits("openTypeOS2Type");
    project.info.typo_metrics = bits("openTypeOS2Selection").map(|b| b & 0x80 != 0);
    project.info.wws = bits("openTypeOS2Selection").is_some_and(|b| b & 0x100 != 0);
    let class = |k: &str, most: f32| num(more, k).filter(|v| (1.0..=most).contains(v)).map(|v| v as u16);
    (project.info.weight_class, project.info.width_class) = (class("openTypeOS2WeightClass", 1000.0), class("openTypeOS2WidthClass", 9.0));

    // Axes are given in user values with a map to the values sources are placed at.
    let (mut axes, mut maps, mut names) = (Vec::new(), Vec::new(), Vec::new());
    for a in data.get("axes").map_or(&[][..], |a| list(a, "axes")) {
        let default = num(a, "defaultValue").unwrap_or(0.0);
        let steps: Vec<f32> = list(a, "values").iter().filter_map(|v| v.as_f64().map(|n| n as f32)).collect();
        axes.push(DesignAxis {
            tag: str_at(a, "tag").to_string(),
            name: str_at(a, "name").to_string(),
            min: num(a, "minValue").unwrap_or_else(|| steps.iter().copied().fold(default, f32::min)),
            default,
            max: num(a, "maxValue").unwrap_or_else(|| steps.iter().copied().fold(default, f32::max)),
        });
        let mut map: Vec<(f32, f32)> = list(a, "mapping").iter().filter_map(|p| p.as_arr()).filter_map(|p| Some((p.first()?.as_f64()? as f32, p.get(1)?.as_f64()? as f32))).collect();
        map.sort_by(|a, b| a.0.total_cmp(&b.0));
        maps.push(map);
        names.push(str_at(a, "name").to_string());
    }
    let user = |at: &JsonVal, i: usize| num(at, &names[i]).map(|v| (crate::designspace_io::mapped(&maps[i], v, true) * 1000.0).round() / 1000.0);

    // Sources become masters, the one at the default place first.
    let mut masters: Vec<(String, MasterDef)> = Vec::new();
    for (id, s) in entries(&data, "sources") {
        let partial = matches!(s.get("isSparse"), Some(JsonVal::Bool(true)));
        let at = s.get("location").unwrap_or(&empty);
        let lines = s.get("lineMetricsHorizontalLayout").unwrap_or(&empty);
        let own = |k: &str| s.get("customData").and_then(|c| num(c, k));
        let line = |k: &str| lines.get(k).and_then(|l| num(l, "value"));
        let asc = line("ascender").unwrap_or(upm * 0.8);
        let desc = line("descender").unwrap_or(-upm * 0.2);
        if let Some(l) = s.get("lineMetricsVerticalLayout").filter(|_| project.vhea.is_none() || axes.iter().enumerate().all(|(i, a)| user(at, i).is_none_or(|v| (v - a.default).abs() < 0.01))) {
            project.vhea = FontProject::vhea_from(upm, ["ascender", "descender", "lineGap"].map(|k| l.get(k).and_then(|v| num(v, "value")))).or(project.vhea);
        }
        let metrics = FontMetrics {
            upm,
            ascender: asc,
            descender: desc,
            cap_height: line("capHeight").unwrap_or(upm * 0.7),
            x_height: line("xHeight").unwrap_or(upm * 0.5),
            italic_angle: num(s, "italicAngle").unwrap_or(0.0),
            typo_ascender: own("openTypeOS2TypoAscender").unwrap_or(asc),
            typo_descender: own("openTypeOS2TypoDescender").unwrap_or(desc),
            typo_line_gap: own("openTypeOS2TypoLineGap").unwrap_or(0.0),
            hhea_ascender: own("openTypeHheaAscender"),
            hhea_descender: own("openTypeHheaDescender"),
            hhea_line_gap: own("openTypeHheaLineGap"),
            win_ascent: own("openTypeOS2WinAscent"),
            win_descent: own("openTypeOS2WinDescent"),
        };
        project.underline = project.underline.or(own("postscriptUnderlinePosition").zip(own("postscriptUnderlineThickness")));
        let mut name = Some(str_at(s, "name")).filter(|n| !n.is_empty()).unwrap_or(id).to_string();
        while masters.iter().any(|m| m.1.name == name) {
            name.push_str(" 2");
        }
        let location = axes.iter().enumerate().map(|(i, a)| (a.tag.clone(), user(at, i).unwrap_or(a.default))).collect();
        project.font_guides.extend(guides_of(s).into_iter().map(|g| crate::model::Guide { is_font_guide: true, master: Some(name.clone()), ..g }));
        masters.push((id.clone(), MasterDef { name, location, metrics, partial }));
    }
    // A font may name no source at all; it then has one, at the default place.
    if masters.iter().all(|m| m.1.partial) {
        let location = axes.iter().map(|a| (a.tag.clone(), a.default)).collect();
        let metrics = FontMetrics::for_upm(upm);
        masters.push((String::new(), MasterDef { name: "Regular".into(), location, metrics, partial: false }));
    }
    let at_default = |m: &MasterDef| axes.iter().all(|a| (m.location.get(&a.tag).copied().unwrap_or(a.default) - a.default).abs() < 0.01);
    masters.sort_by_key(|m| (!at_default(&m.1), m.1.partial));
    for (a, m) in axes.iter().zip(&maps) {
        if let Some(m) = crate::designspace_io::axis_map(a, m) {
            project.axis_maps.insert(a.tag.clone(), m);
        }
    }

    let codes: BTreeMap<String, Vec<u32>> = fs::read_to_string(dir.join("glyph-info.csv")).unwrap_or_default().lines().skip(1).filter_map(|l| {
        let mut cells = l.split(';');
        let name = cells.next()?.to_string();
        let codes = cells.next().unwrap_or("").split(',').filter_map(|c| u32::from_str_radix(c.trim().trim_start_matches("U+"), 16).ok()).collect();
        Some((name, codes))
    }).collect();

    let mut files: Vec<_> = fs::read_dir(dir.join("glyphs")).map_err(|e| format!("read glyphs: {e}"))?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    // Rotated or skewed parts, to draw once every glyph is read: glyph, master, part, matrix.
    let mut turned: Vec<(String, String, Element, [f32; 6])> = Vec::new();
    for file in files {
        let g = json(&file)?;
        let name = str_at(&g, "name").to_string();
        if name.is_empty() {
            return Err(format!("{}: the glyph has no name", file.display()));
        }
        let unis = codes.get(&name).cloned().unwrap_or_default();
        let mut glyph = Glyph::new(name.clone(), unis.first().copied());
        glyph.extra_unicodes = unis.iter().skip(1).copied().collect();
        glyph.links = crate::links::Links::from_text(g.get("customData").map_or("", |c| str_at(c, LINKS)));
        glyph.tt_commands = crate::tt_commands::Commands::from_text(g.get("customData").map_or("", |c| str_at(c, TT_COMMANDS)));
        glyph.smart.axes = list(&g, "axes").iter().map(|a| {
            let default = num(a, "defaultValue").unwrap_or(0.0);
            GlyphAxis { name: str_at(a, "name").to_string(), min: num(a, "minValue").unwrap_or(default).min(default), default, max: num(a, "maxValue").unwrap_or(default).max(default) }
        }).filter(|a| !a.name.is_empty() && a.min < a.max).collect();
        glyph.snapshots = crate::project_io::snapshots_from_text(&name, g.get("customData").map_or("", |c| str_at(c, crate::project_io::SNAPSHOTS)), &mut project.notes);
        glyph.tags = g.get("customData").map_or(&[][..], |c| list(c, crate::filters::TAGS)).iter().filter_map(|t| t.as_str().map(String::from)).collect();
        let layers = g.get("layers").unwrap_or(&empty);
        for source in list(&g, "sources") {
            if matches!(source.get("inactive"), Some(JsonVal::Bool(true))) {
                continue;
            }
            let Some(whole) = layers.get(str_at(source, "layerName")) else { continue };
            let Some(drawn) = whole.get("glyph") else { continue };
            // Where it is on the axes of the font and on those of the glyph.
            let own = source.get("location").unwrap_or(&empty);
            let base = str_at(source, "locationBase");
            let at_base = masters.iter().find(|m| m.0 == base).map(|m| m.1.location.clone());
            if at_base.is_none() && !base.is_empty() {
                continue;
            }
            let place: Place = glyph.smart.axes.iter().map(|a| (a.name.clone(), num(own, &a.name).unwrap_or(a.default).clamp(a.min, a.max))).collect();
            let moved = |i: usize| user(own, i).filter(|_| !glyph.smart.axes.iter().any(|a| a.name == names[i]));
            let at: BTreeMap<String, f32> = axes.iter().enumerate().map(|(i, a)| (a.tag.clone(), moved(i).or_else(|| at_base.as_ref()?.get(&a.tag).copied()).unwrap_or(a.default).clamp(a.min.min(a.max), a.max))).collect();
            let there = |m: &(String, MasterDef)| axes.iter().all(|a| (m.1.location[&a.tag] - at[&a.tag]).abs() < 0.01);
            // A place between the masters is a master for a few glyphs.
            let i = masters.iter().position(|m| m.0 == base && there(m)).or_else(|| masters.iter().position(there)).unwrap_or_else(|| {
                let name = format!("{{{}}}", at.iter().map(|(t, v)| format!("{t} {v}")).collect::<Vec<_>>().join(", "));
                let metrics = masters[0].1.metrics.clone();
                masters.push((name.clone(), MasterDef { name, location: at, metrics, partial: true }));
                masters.len() - 1
            });
            let m = &masters[i].1;
            let key = glyph.smart.key(&m.name, &place);
            if glyph.layers.contains_key(&key) {
                continue;
            }
            let mut layer = GlyphLayer::new(key.clone(), num(drawn, "xAdvance").unwrap_or(0.0), Vec::new());
            let contours: Vec<Contour> = drawn.get("path").map_or(&[][..], |p| list(p, "contours")).iter().map(|c| {
                let nodes = list(c, "points").iter().map(|p| {
                    let kind = match str_at(p, "type") {
                        "cubic" => NodeKind::OffCurveCubic,
                        "quad" => NodeKind::OffCurveQuad,
                        _ if matches!(p.get("smooth"), Some(JsonVal::Bool(true))) => NodeKind::Smooth,
                        _ => NodeKind::Corner,
                    };
                    Node::on(num(p, "x").unwrap_or(0.0), num(p, "y").unwrap_or(0.0), kind)
                }).collect();
                Contour::new(nodes, !matches!(c.get("isClosed"), Some(JsonVal::Bool(false))))
            }).collect();
            if !contours.is_empty() {
                layer.elements.push(Element::outline("Fontra Outlines", contours));
            }
            for part in list(drawn, "components") {
                let target = str_at(part, "name").to_string();
                let t = part.get("transformation").unwrap_or(&empty);
                let mut e = Element::component(target.clone(), target, Pt::new(num(t, "translateX").unwrap_or(0.0), num(t, "translateY").unwrap_or(0.0)));
                e.scale = Pt::new(num(t, "scaleX").unwrap_or(1.0), num(t, "scaleY").unwrap_or(1.0));
                // Under the names of the file until every glyph and its axes are read.
                e.location = entries(part, "location").iter().filter_map(|(n, v)| Some((n.clone(), v.as_f64()? as f32))).collect();
                if ["rotation", "skewX", "skewY"].iter().any(|k| num(t, k).is_some_and(|v| v != 0.0)) {
                    turned.push((name.clone(), key.clone(), e, matrix(t)));
                    continue;
                }
                layer.elements.push(e);
            }
            for a in list(drawn, "anchors") {
                layer.anchors.push(Anchor { name: str_at(a, "name").to_string(), pt: Pt::new(num(a, "x").unwrap_or(0.0), num(a, "y").unwrap_or(0.0)) });
            }
            layer.guides = guides_of(drawn);
            let (height, origin) = (num(drawn, "yAdvance"), num(drawn, "verticalOrigin"));
            if height.is_some() || origin.is_some() {
                let usual = m.metrics.usual_vertical();
                layer.vertical = Some((height.unwrap_or(usual.0), origin.unwrap_or(usual.1)));
            }
            crate::effects::set_layer_text(&mut layer, whole.get("customData").map_or("", |c| str_at(c, crate::effects::KEY)));
            crate::shapes::restore(&mut layer, whole.get("customData").map_or("", |c| str_at(c, crate::shapes::KEY)));
            glyph.layers.insert(key.clone(), layer);
            if key != m.name {
                glyph.smart.places.insert(key, place);
            }
        }
        project.glyphs.insert(name, glyph);
    }
    project.axes = axes;
    project.masters = masters.iter().map(|m| m.1.clone()).collect();
    let defs = project.masters.clone();
    project.glyphs.values_mut().for_each(|g| g.settle_vertical(&defs, &defs[0].name));
    // An axis of the part goes before one of the font with the same name.
    let own: BTreeMap<String, Vec<GlyphAxis>> = project.glyphs.iter().filter(|(_, g)| !g.smart.axes.is_empty()).map(|(n, g)| (n.clone(), g.smart.axes.clone())).collect();
    let tags: Vec<String> = project.axes.iter().map(|a| a.tag.clone()).collect();
    let settle = |e: &mut Element| {
        let axes = e.component_ref.as_ref().and_then(|r| own.get(r)).map_or(&[][..], |a| a);
        e.location = std::mem::take(&mut e.location).into_iter().map(|(n, v)| match (axes.iter().find(|a| a.name == n), names.iter().position(|x| *x == n)) {
            // Fontra stops at the end of an axis.
            (Some(a), _) => (n, v.clamp(a.min, a.max)),
            (_, Some(i)) => (tags[i].clone(), (crate::designspace_io::mapped(&maps[i], v, true) * 1000.0).round() / 1000.0),
            _ => (n, v),
        }).collect();
    };
    project.glyphs.values_mut().flat_map(|g| g.layers.values_mut()).flat_map(|l| &mut l.elements).for_each(&settle);
    crate::smart::fill_all(&mut project);
    for (name, key, mut part, m) in turned {
        settle(&mut part);
        // The matrix has the offset and the scale in it.
        (part.offset, part.scale) = (Pt::new(0.0, 0.0), Pt::new(1.0, 1.0));
        let title = part.name.clone();
        let alone = crate::effects::drawn(&GlyphLayer::new(key.clone(), 0.0, vec![part]));
        let drawn = crate::ttf_compiler::resolved_layer_contours(&project, &alone, &key, 0).iter().map(|c| crate::importers::transform_contour(c, &m)).collect();
        if let Some(l) = project.glyphs.get_mut(&name).and_then(|g| g.layers.get_mut(&key)) {
            l.elements.push(Element::outline(title, drawn));
        }
    }
    // Glyph swaps are placed in the values of the sources.
    for rule in data.get("conditionalSubstitutions").map_or(&[][..], |s| list(s, "rules")) {
        for set in list(rule, "conditionSets") {
            let set: Vec<(String, f32, f32)> = list(set, "conditions").iter().map(|c| (str_at(c, "name").to_string(), num(c, "minValue").unwrap_or(f32::MIN), num(c, "maxValue").unwrap_or(f32::MAX))).collect();
            let ranges = match crate::designspace_io::design_ranges(&project.axes, &maps, &set) {
                Ok(Some(r)) => r,
                Ok(None) => continue,
                Err(axis) => {
                    project.notes.push(format!("a glyph swap names the axis `{}`, which is not there: left out", axis));
                    continue;
                }
            };
            for (from, to) in entries(rule, "substitutions") {
                if let Err(e) = crate::actions::add_swap(&mut project, from, &ranges, to.as_str().unwrap_or("")) {
                    project.notes.push(format!("a glyph swap was left out: {}", e));
                }
            }
        }
    }
    let custom = data.get("customData").unwrap_or(&empty);
    project.color = crate::color_fonts::from_text(str_at(custom, COLOR));
    project.info.grid = crate::grid::parse(str_at(custom, crate::grid::KEY));
    project.filters = crate::filters::from_text(str_at(custom, crate::filters::FILTERS));
    project.profiles = crate::export::from_text(str_at(custom, crate::export::PROFILES), &mut project.notes);
    for i in list(custom, INSTANCES) {
        let at = i.get("location").unwrap_or(&empty);
        project.instances.push((str_at(i, "name").to_string(), project.axes.iter().map(|a| (a.tag.clone(), num(at, &a.tag).unwrap_or(a.default))).collect()));
    }
    read_kerning(&mut project, &fs::read_to_string(dir.join("kerning.csv")).unwrap_or_default(), &masters);
    project.opentype_fea = fs::read_to_string(dir.join("features.txt")).unwrap_or_default();
    crate::guides::join_masters(&mut project);
    Ok(project)
}

/// The matrix of a decomposed transformation: skew, then scale, then rotation, about its centre.
fn matrix(t: &JsonVal) -> [f32; 6] {
    let n = |k: &str, usual: f32| num(t, k).unwrap_or(usual);
    let (sin, cos) = n("rotation", 0.0).to_radians().sin_cos();
    let (kx, ky) = ((-n("skewX", 0.0)).to_radians().tan(), n("skewY", 0.0).to_radians().tan());
    let (sx, sy) = (n("scaleX", 1.0), n("scaleY", 1.0));
    let (a, b) = (cos * sx - sin * sy * ky, sin * sx + cos * sy * ky);
    let (c, d) = (cos * sx * kx - sin * sy, sin * sx * kx + cos * sy);
    let (cx, cy) = (n("tCenterX", 0.0), n("tCenterY", 0.0));
    [a, b, c, d, n("translateX", 0.0) + cx - a * cx - c * cy, n("translateY", 0.0) + cy - b * cx - d * cy]
}

/// The `kern` table of `kerning.csv`: groups of both sides, then a column of values per source.
fn read_kerning(project: &mut FontProject, text: &str, masters: &[(String, MasterDef)]) {
    let (mut kind, mut part, mut sources) = (String::new(), String::new(), Vec::new());
    let mut lines = text.lines().map(str::trim_end);
    while let Some(line) = lines.next() {
        let cells: Vec<&str> = line.split(';').collect();
        match cells[0] {
            "" if cells.len() == 1 => part.clear(),
            "TYPE" => kind = lines.next().unwrap_or("").trim().to_string(),
            "GROUPS1" | "GROUPS2" | "VALUES" => {
                part = cells[0].to_string();
                if part == "VALUES" {
                    sources = lines.next().unwrap_or("").split(';').skip(2).map(|s| s.to_string()).collect::<Vec<_>>();
                }
            }
            _ if kind != "kern" => {}
            name if part.starts_with("GROUPS") => {
                let side = if part == "GROUPS1" { "L_" } else { "R_" };
                project.kerning_classes.insert(class_of(side, name), cells[1..].iter().filter(|c| !c.is_empty()).map(|c| c.to_string()).collect());
            }
            left if part == "VALUES" && cells.len() > 2 => {
                let key = |s: &str, side: &str| s.strip_prefix('@').map_or_else(|| s.to_string(), |g| format!("@{}", class_of(side, g)));
                let pair = (key(left, "L_"), key(cells[1], "R_"));
                let value = |m: &str| sources.iter().position(|s| s == m).and_then(|i| cells.get(i + 2)).and_then(|v| v.parse::<f32>().ok()).map(|v| v.round() as i32);
                let home = value(&masters[0].0).unwrap_or(0);
                project.kerning_pairs.insert(pair.clone(), home);
                for (id, m) in &masters[1..] {
                    if let Some(v) = value(id).filter(|v| *v != home) {
                        project.master_kerning.entry(m.name.clone()).or_default().insert(pair.clone(), v);
                    }
                }
            }
            _ => {}
        }
    }
}

fn guides_of(v: &JsonVal) -> Vec<crate::model::Guide> {
    list(v, "guidelines").iter().map(|g| {
        let line = crate::model::Guide::line(str_at(g, "name"), Pt::new(num(g, "x").unwrap_or(0.0), num(g, "y").unwrap_or(0.0)), num(g, "angle").unwrap_or(0.0));
        crate::model::Guide { locked: matches!(g.get("locked"), Some(JsonVal::Bool(true))), ..line }
    }).collect()
}

fn guides_json<'a>(guides: impl Iterator<Item = &'a crate::model::Guide>) -> String {
    let all: Vec<String> = guides.map(|g| format!("{{\"name\": {}, \"x\": {}, \"y\": {}, \"angle\": {}, \"locked\": {}}}", quoted(&g.name), g.origin.x, g.origin.y, g.angle_deg, g.locked)).collect();
    format!("\"guidelines\": [{}]", all.join(", "))
}

fn quoted(s: &str) -> String {
    let body: String = s.chars().map(|c| match c {
        '"' => "\\\"".to_string(),
        '\\' => "\\\\".to_string(),
        c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32),
        c => c.to_string(),
    }).collect();
    format!("\"{body}\"")
}

/// The file name Fontra gives a glyph: reserved characters as `%XX`, and a code for the capitals
/// so that names differing in case keep apart.
fn file_name(name: &str) -> String {
    const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUV";
    let mut code: Vec<usize> = name.chars().collect::<Vec<_>>().chunks(5).map(|c| c.iter().enumerate().filter(|(_, c)| c.is_uppercase()).fold(0, |a, (i, _)| a | 1 << i)).collect();
    while code.last() == Some(&0) {
        code.pop();
    }
    let mut out: String = name.chars().map(|c| if "\"%*+/:<>?[\\]|^".contains(c) || (c as u32) < 32 || c == '\u{7f}' { format!("%{:02X}", c as u32) } else { c.to_string() }).collect();
    if let Some(rest) = out.strip_prefix('.') {
        out = format!("%2E{rest}");
    }
    let reserved = |n: &str| ["con", "prn", "aux", "clock$", "nul", "com1", "com2", "com3", "com4", "lpt1", "lpt2", "lpt3"].contains(&n.to_ascii_lowercase().as_str());
    match out.split_once('.') {
        Some((base, rest)) if reserved(base) => out = format!("{base}%2E{rest}"),
        None if code.is_empty() && reserved(&out) => code = vec![0],
        _ => {}
    }
    if !code.is_empty() {
        out.push('^');
        out.extend(code.iter().map(|&d| DIGITS[d] as char));
    }
    out + ".json"
}

fn layer_json(project: &FontProject, g: &Glyph, layer: &GlyphLayer, design: &dyn Fn(&str, f32) -> String) -> String {
    let mut fields = Vec::new();
    let contours: Vec<String> = layer.elements.iter().filter(|e| e.visible && e.component_ref.is_none()).flat_map(|e| &e.contours).map(|c| {
        let points: Vec<String> = c.nodes.iter().map(|n| {
            let extra = match n.kind {
                NodeKind::OffCurveCubic => ", \"type\": \"cubic\"",
                NodeKind::OffCurveQuad => ", \"type\": \"quad\"",
                NodeKind::Smooth | NodeKind::Genius => ", \"smooth\": true",
                NodeKind::Corner => "",
            };
            format!("{{\"x\": {}, \"y\": {}{}}}", n.pt.x, n.pt.y, extra)
        }).collect();
        format!("{{\"points\": [{}], \"isClosed\": {}}}", points.join(", "), c.closed)
    }).collect();
    if !contours.is_empty() {
        fields.push(format!("\"path\": {{\"contours\": [{}]}}", contours.join(",\n")));
    }
    let of_part = |part: &str, axis: &str| project.glyphs.get(part).is_some_and(|g| g.smart.axes.iter().any(|a| a.name == axis));
    let parts: Vec<String> = layer.elements.iter().filter(|e| e.visible).filter_map(|e| Some((e, e.component_ref.as_ref().filter(|r| project.glyphs.contains_key(*r))?))).map(|(e, r)| {
        let at: Vec<String> = e.location.iter().filter_map(|(t, v)| Some(if of_part(r, t) { format!("{}: {v}", quoted(t)) } else { design(t, *v) }).filter(|s| !s.is_empty())).collect();
        let at = if at.is_empty() { String::new() } else { format!(", \"location\": {{{}}}", at.join(", ")) };
        format!("{{\"name\": {}, \"transformation\": {{\"translateX\": {}, \"translateY\": {}, \"scaleX\": {}, \"scaleY\": {}}}{}}}", quoted(r), e.offset.x, e.offset.y, e.scale.x, e.scale.y, at)
    }).collect();
    if !parts.is_empty() {
        fields.push(format!("\"components\": [{}]", parts.join(", ")));
    }
    if !layer.anchors.is_empty() {
        let all: Vec<String> = layer.anchors.iter().map(|a| format!("{{\"name\": {}, \"x\": {}, \"y\": {}}}", quoted(&a.name), a.pt.x, a.pt.y)).collect();
        fields.push(format!("\"anchors\": [{}]", all.join(", ")));
    }
    if !layer.guides.is_empty() {
        fields.push(guides_json(layer.guides.iter()));
    }
    fields.push(format!("\"xAdvance\": {}", layer.advance_width));
    if let Some((height, origin)) = layer.vertical.or(g.vertical) {
        fields.push(format!("\"yAdvance\": {height}, \"verticalOrigin\": {origin}"));
    }
    let own: Vec<String> = [(crate::effects::KEY, crate::effects::layer_text(layer)), (crate::shapes::KEY, crate::shapes::file_text(layer))].iter().filter(|o| !o.1.is_empty()).map(|(k, v)| format!("{}: {}", quoted(k), quoted(v))).collect();
    let own = if own.is_empty() { String::new() } else { format!(", \"customData\": {{{}}}", own.join(", ")) };
    format!("{{\"glyph\": {{{}}}{}}}", fields.join(",\n"), own)
}

/// `fontInfo`: names, version and licence; what Fontra has no field for goes by its UFO name.
fn font_info_json(project: &FontProject) -> String {
    let info = &project.info;
    let (major, minor) = crate::font_info::version_parts(&project.version);
    let mut fields = vec![format!("\"familyName\": {}", quoted(&project.family_name)), format!("\"versionMajor\": {major}, \"versionMinor\": {minor}")];
    let mut put = |k: &str, v: &str| fields.extend(Some(format!("\"{k}\": {}", quoted(v))).filter(|_| !v.trim().is_empty()));
    put("designer", &project.designer);
    crate::font_info::FIELDS.iter().for_each(|f| put(f.fontra, info.names.get(&f.name_id).map_or("", |s| s)));
    put("vendorID", &info.vendor_id);

    let mut more = Vec::new();
    more.extend(crate::font_info::version_more(&project.version).map(|v| format!("\"openTypeNameVersion\": {}", quoted(&v))));
    more.extend(info.fs_type.map(|v| format!("\"openTypeOS2Type\": {:?}", crate::font_info::bits(v))));
    let selection = (info.typo_metrics == Some(true)) as u16 * 0x80 | info.wws as u16 * 0x100;
    more.extend((info.typo_metrics.is_some() || info.wws).then(|| format!("\"openTypeOS2Selection\": {:?}", crate::font_info::bits(selection))));
    // Where no axis tells them.
    let style = crate::ttf_compiler::Style::of(project, &project.default_master_name());
    for (tag, key, class, usual) in [("wght", "WeightClass", style.weight_class, 400), ("wdth", "WidthClass", style.width_class, 5)] {
        if class != usual && !project.axes.iter().any(|a| a.tag == tag) {
            more.push(format!("\"openTypeOS2{key}\": {class}"));
        }
    }
    if !more.is_empty() {
        fields.push(format!("\"customData\": {{{}}}", more.join(", ")));
    }
    format!("{{{}}}", fields.join(",\n"))
}

fn json_val_to_string(v: &JsonVal) -> String {
    match v {
        JsonVal::Null => "null".into(),
        JsonVal::Bool(b) => if *b { "true" } else { "false" }.into(),
        JsonVal::Num(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                format!("{}", n)
            }
        }
        JsonVal::Str(s) => quoted(s),
        JsonVal::Arr(a) => format!("[{}]", a.iter().map(json_val_to_string).collect::<Vec<_>>().join(", ")),
        JsonVal::Obj(m) => {
            let items: Vec<String> = m.iter().map(|(k, v)| format!("{}: {}", quoted(k), json_val_to_string(v))).collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

fn merge_obj_vec(dst: &mut Vec<(String, JsonVal)>, src: Vec<(String, JsonVal)>) {
    for (k, v) in src {
        if !dst.iter().any(|(dk, _)| dk == &k) {
            dst.push((k, v));
        }
    }
}

/// Everything GlyphForge writes at the top of these files: what is missing in the new text was
/// taken out of the font.
const OURS: [&str; 7] = ["unitsPerEm", "fontInfo", "axes", "sources", "conditionalSubstitutions", "name", "layers"];

/// Put what GlyphForge does not know from the file on disk into the new text: other top-level
/// keys, `customData` of other programs, and layers that belong to no source.
fn merge_fontra_json(existing_path: &Path, new_text: String) -> String {
    let Ok(JsonVal::Obj(old)) = json(existing_path) else {
        return new_text;
    };
    let Ok(JsonVal::Obj(mut new)) = JsonParser::new(&new_text).parse_val() else {
        return new_text;
    };
    let sources: Vec<String> = match old.iter().find(|(k, _)| k == "sources") {
        Some((_, JsonVal::Arr(all))) => all.iter().filter_map(|s| s.get("layerName")?.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    let mine = [COLOR, INSTANCES, LINKS, TT_COMMANDS, crate::grid::KEY, crate::filters::FILTERS, crate::filters::TAGS, crate::export::PROFILES, crate::project_io::SNAPSHOTS];
    let keep = |new: &mut Vec<(String, JsonVal)>, key: &str, more: Vec<(String, JsonVal)>| match new.iter_mut().find(|(k, _)| k == key) {
        _ if more.is_empty() => {}
        Some((_, JsonVal::Obj(there))) => merge_obj_vec(there, more),
        Some(_) => {}
        None => new.push((key.to_string(), JsonVal::Obj(more))),
    };
    for (k, v) in old {
        match (k.as_str(), v) {
            ("customData", JsonVal::Obj(all)) => keep(&mut new, "customData", all.into_iter().filter(|(k, _)| !k.starts_with("glyphforge.") && !mine.contains(&k.as_str())).collect()),
            ("layers", JsonVal::Obj(all)) => keep(&mut new, "layers", all.into_iter().filter(|(k, _)| !sources.contains(k)).collect()),
            (k, v) if !OURS.contains(&k) => {
                if !new.iter().any(|(n, _)| n == k) {
                    new.push((k.to_string(), v));
                }
            }
            _ => {}
        }
    }
    format!("{}\n", json_val_to_string(&JsonVal::Obj(new)))
}

/// Write the folder. Returns the number of glyphs.
pub fn export_fontra(project: &FontProject, dir: &Path) -> Result<usize, String> {
    let glyphs = dir.join("glyphs");
    let fail = |e: std::io::Error| format!("write {}: {}", dir.display(), e);
    if dir.exists() && !dir.join("font-data.json").exists() && fs::read_dir(dir).map_err(fail)?.next().is_some() {
        return Err(format!("{} is not a Fontra font; choose another name", dir.display()));
    }
    let old: Vec<_> = fs::read_dir(&glyphs).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    fs::create_dir_all(&glyphs).map_err(fail)?;
    // Every shape a glyph switches to is a glyph.
    let whole = crate::variations::with_swap_glyphs(project);
    let (project, swaps) = (&*whole.0, &whole.1);
    let axis_of = |tag: &str| project.axes.iter().find(|a| a.tag == tag);
    let design = |tag: &str, v: f32| axis_of(tag).map_or(String::new(), |a| format!("{}: {}", quoted(&a.name), crate::designspace_io::bend(project, a, v)));

    let axes: Vec<String> = project.axes.iter().map(|a| {
        let map: Vec<String> = crate::designspace_io::design_pairs(project, a).iter().map(|(u, d)| format!("[{u}, {d}]")).collect();
        let map = if map.is_empty() { String::new() } else { format!(", \"mapping\": [{}]", map.join(", ")) };
        format!("{{\"name\": {}, \"label\": {}, \"tag\": {}, \"minValue\": {}, \"defaultValue\": {}, \"maxValue\": {}{}}}", quoted(&a.name), quoted(&a.name), quoted(&a.tag), a.min, a.default, a.max, map)
    }).collect();
    let upright = project.vhea.map_or(String::new(), |(a, d, g)| format!(", \"lineMetricsVerticalLayout\": {{\"ascender\": {{\"value\": {a}}}, \"descender\": {{\"value\": {d}}}, \"lineGap\": {{\"value\": {g}}}}}"));
    let sources: Vec<String> = project.masters.iter().map(|m| {
        let at: Vec<String> = m.location.iter().map(|(t, v)| design(t, *v)).filter(|s| !s.is_empty()).collect();
        let f = &m.metrics;
        let lines: Vec<String> = [("ascender", f.ascender), ("capHeight", f.cap_height), ("xHeight", f.x_height), ("descender", f.descender), ("baseline", 0.0)].iter().map(|(k, v)| format!("\"{k}\": {{\"value\": {v}}}")).collect();
        let own = [
            ("openTypeOS2TypoAscender", Some(f.typo_ascender)),
            ("openTypeOS2TypoDescender", Some(f.typo_descender)),
            ("openTypeOS2TypoLineGap", Some(f.typo_line_gap)),
            ("openTypeHheaAscender", f.hhea_ascender),
            ("openTypeHheaDescender", f.hhea_descender),
            ("openTypeHheaLineGap", f.hhea_line_gap),
            ("openTypeOS2WinAscent", f.win_ascent),
            ("openTypeOS2WinDescent", f.win_descent),
            ("postscriptUnderlinePosition", project.underline.map(|u| u.0)),
            ("postscriptUnderlineThickness", project.underline.map(|u| u.1)),
        ];
        let own: Vec<String> = own.iter().filter_map(|(k, v)| Some(format!("\"{k}\": {}", (*v)?))).collect();
        format!("{}: {{\"name\": {}, \"isSparse\": {}, \"location\": {{{}}}, \"italicAngle\": {}, \"lineMetricsHorizontalLayout\": {{{}}}{}, {}, \"customData\": {{{}}}}}", quoted(&m.name), quoted(&m.name), m.partial, at.join(", "), f.italic_angle, lines.join(", "), upright, guides_json(crate::guides::of_master(project, &m.name)), own.join(", "))
    }).collect();
    let mut more = String::new();
    if !swaps.is_empty() {
        let rules: Vec<String> = swaps.iter().map(|(from, to, ranges)| {
            let limits: Vec<String> = ranges.iter().filter_map(|(tag, lo, hi)| {
                let a = axis_of(tag)?;
                let v = |v: f32| crate::designspace_io::bend(project, a, v);
                Some(format!("{{\"name\": {}, \"minValue\": {}, \"maxValue\": {}}}", quoted(&a.name), v(*lo), v(*hi)))
            }).collect();
            format!("{{\"name\": {}, \"conditionSets\": [{{\"conditions\": [{}]}}], \"substitutions\": {{{}: {}}}}}", quoted(&format!("{from}.{to}")), limits.join(", "), quoted(from), quoted(to))
        }).collect();
        more.push_str(&format!(",\n\"conditionalSubstitutions\": {{\"featureTags\": [\"rvrn\"], \"rules\": [\n{}\n]}}", rules.join(",\n")));
    }
    let mut custom = Vec::new();
    if !project.color.is_empty() {
        custom.push(format!("{}: {}", quoted(COLOR), quoted(&crate::color_fonts::to_text(&project.color))));
    }
    for (key, text) in [(crate::filters::FILTERS, crate::filters::to_text(&project.filters)), (crate::export::PROFILES, crate::export::to_text(&project.profiles))] {
        if !text.is_empty() {
            custom.push(format!("{}: {}", quoted(key), quoted(&text)));
        }
    }
    if !project.instances.is_empty() {
        let all: Vec<String> = project.instances.iter().map(|(name, at)| {
            let at: Vec<String> = at.iter().map(|(t, v)| format!("{}: {v}", quoted(t))).collect();
            format!("{{\"name\": {}, \"location\": {{{}}}}}", quoted(name), at.join(", "))
        }).collect();
        custom.push(format!("{}: [\n{}\n]", quoted(INSTANCES), all.join(",\n")));
    }
    if let Some(g) = project.info.grid {
        custom.push(format!("{}: {}", quoted(crate::grid::KEY), quoted(&g.text())));
    }
    if !custom.is_empty() {
        more.push_str(&format!(",\n\"customData\": {{{}}}", custom.join(",\n")));
    }
    let font_info = font_info_json(project);
    let upm = project.masters.first().map_or(1000.0, |m| m.metrics.upm);
    let data = format!("{{\n\"unitsPerEm\": {},\n\"fontInfo\": {},\n\"axes\": {{\"axes\": [{}]}},\n\"sources\": {{{}}}{}\n}}\n",
        upm, font_info, axes.join(", "), sources.join(",\n"), more);
    let font_data_path = dir.join("font-data.json");
    let data = merge_fontra_json(&font_data_path, data);
    fs::write(&font_data_path, data).map_err(fail)?;

    let mut info = "glyph name;code points\n".to_string();
    let mut written = Vec::new();
    for (name, g) in &project.glyphs {
        let codes: Vec<String> = g.all_unicodes().iter().map(|u| format!("U+{u:04X}")).collect();
        info.push_str(&format!("{};{}\n", name, codes.join(",")));
        let have: Vec<&MasterDef> = project.masters.iter().filter(|m| g.layers.contains_key(&m.name)).collect();
        let numbers = |at: &Place| at.iter().map(|(n, v)| format!("{}: {v}", quoted(n))).collect::<Vec<_>>().join(", ");
        let places: Vec<(&String, &Place, &GlyphLayer, &str)> = g.smart.places.iter().filter_map(|(k, at)| Some((k, at, g.layers.get(k)?, crate::smart::home(project, k)))).collect();
        let axes: Vec<String> = g.smart.axes.iter().map(|a| format!("{{\"name\": {}, \"minValue\": {}, \"defaultValue\": {}, \"maxValue\": {}}}", quoted(&a.name), a.min, a.default, a.max)).collect();
        let axes = if axes.is_empty() { String::new() } else { format!("\"axes\": [{}],\n", axes.join(", ")) };
        let mut sources: Vec<String> = have.iter().map(|m| format!("{{\"name\": \"\", \"layerName\": {0}, \"locationBase\": {0}}}", quoted(&m.name))).collect();
        sources.extend(places.iter().map(|(k, at, _, m)| format!("{{\"name\": {0}, \"layerName\": {0}, \"location\": {{{1}}}, \"locationBase\": {2}}}", quoted(k), numbers(at), quoted(m))));
        let mut layers: Vec<String> = have.iter().map(|m| format!("{}: {}", quoted(&m.name), layer_json(project, g, &g.layers[&m.name], &design))).collect();
        layers.extend(places.iter().map(|(k, _, l, _)| format!("{}: {}", quoted(k), layer_json(project, g, l, &design))));
        let data = [(LINKS, if g.links.is_empty() { String::new() } else { g.links.to_text() }), (TT_COMMANDS, crate::tt_commands::file_text(project, g, &project.default_master_name())), (crate::project_io::SNAPSHOTS, crate::project_io::snapshots_to_text(g, None))];
        let mut data: Vec<String> = data.iter().filter(|d| !d.1.is_empty()).map(|(k, v)| format!("{}: {}", quoted(k), quoted(v))).collect();
        if !g.tags.is_empty() {
            data.push(format!("{}: [{}]", quoted(crate::filters::TAGS), g.tags.iter().map(|t| quoted(t)).collect::<Vec<_>>().join(", ")));
        }
        let custom = if data.is_empty() { String::new() } else { format!(",\n\"customData\": {{{}}}", data.join(", ")) };
        let file = glyphs.join(file_name(name));
        let g_json = format!("{{\n\"name\": {},\n{}\"sources\": [{}],\n\"layers\": {{{}}}{}\n}}\n", quoted(name), axes, sources.join(", "), layers.join(",\n"), custom);
        let g_json = merge_fontra_json(&file, g_json);
        fs::write(&file, g_json).map_err(fail)?;
        written.push(file);
    }
    // Glyphs the font no longer has.
    for f in old.iter().filter(|f| !written.contains(f)) {
        fs::remove_file(f).map_err(fail)?;
    }
    fs::write(dir.join("glyph-info.csv"), info).map_err(fail)?;

    let mut kerning = String::new();
    if !project.kerning_pairs.is_empty() || !project.master_kerning.is_empty() {
        kerning.push_str("TYPE\nkern\n\n");
        for (title, side) in [("GROUPS1", 0), ("GROUPS2", 1)] {
            kerning.push_str(&format!("{title}\n"));
            let used: std::collections::BTreeSet<&str> = project.kerning_pairs.keys().filter_map(|p| if side == 0 { &p.0 } else { &p.1 }.strip_prefix('@')).collect();
            for class in used {
                if let Some(members) = project.kerning_class(&format!("@{class}")) {
                    kerning.push_str(&format!("{};{}\n", class, members.join(";")));
                }
            }
            kerning.push('\n');
        }
        let names: Vec<&str> = project.masters.iter().map(|m| m.name.as_str()).collect();
        kerning.push_str(&format!("VALUES\nside1;side2;{}\n", names.join(";")));
        for (pair, value) in &project.kerning_pairs {
            let row: Vec<String> = names.iter().map(|m| project.master_kerning.get(*m).and_then(|k| k.get(pair)).unwrap_or(value).to_string()).collect();
            kerning.push_str(&format!("{};{};{}\n", pair.0, pair.1, row.join(";")));
        }
    }
    let features = crate::fea::source_text(project, true);
    for (file, text) in [("kerning.csv", kerning), ("features.txt", features)] {
        let path = dir.join(file);
        if !text.trim().is_empty() {
            fs::write(path, text).map_err(fail)?;
        } else if path.exists() {
            fs::remove_file(path).map_err(fail)?;
        }
    }
    Ok(written.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fontra_folder_keeps_outlines_axes_and_kerning() {
        assert_eq!((file_name("A"), file_name("IJ"), file_name("a.sc"), file_name(".notdef")), ("A^1.json".into(), "IJ^3.json".into(), "a.sc.json".into(), "%2Enotdef.json".into()));
        let mut p = crate::opentype::seed_demo_project();
        p.glyphs.get_mut("A").unwrap().vertical = Some((1000.0, 880.0));
        let dir = std::env::temp_dir().join(format!("gf-fontra-{}.fontra", std::process::id()));
        export_fontra(&p, &dir).unwrap();
        let back = import_fontra(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.masters.len(), p.masters.len());
        // The shape `dollar` switches to is no glyph of the font, so it gets one.
        assert_eq!(back.glyphs.len(), p.glyphs.len() + 1);
        for (name, g) in &p.glyphs {
            for (m, l) in &g.layers {
                let other = &back.glyphs[name].layers[m];
                let points = |l: &GlyphLayer| l.all_contours().iter().flat_map(|c| c.nodes.iter().map(|n| (n.pt.x, n.pt.y, n.is_on_curve()))).collect::<Vec<_>>();
                assert_eq!((points(other), other.advance_width), (points(l), l.advance_width), "{name} {m}");
            }
        }
        assert_eq!(back.glyphs["A"].vertical, Some((1000.0, 880.0)));
        for pair in p.kerning_pairs.keys() {
            assert_eq!(back.kerning_pairs.len(), p.kerning_pairs.len(), "{pair:?}");
        }
    }

    #[test]
    fn a_fontra_folder_keeps_the_axes_of_glyphs() {
        let mut p = crate::smart::tests::font();
        crate::actions::run(&mut p, "add_partial_master", "Half wght=250", &[]).unwrap();
        crate::instances::add_layer(&mut p, "n", "Half").unwrap();
        let dir = std::env::temp_dir().join(format!("gf-fontra-smart-{}.fontra", std::process::id()));
        for _ in 0..2 {
            export_fontra(&p, &dir).unwrap();
        }
        let back = import_fontra(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(back.masters.iter().any(|m| m.partial && m.name == "Half"));
        assert_eq!(back.glyphs["part"].smart, p.glyphs["part"].smart);
        for (m, l) in &p.glyphs["n"].layers {
            let other = &back.glyphs["n"].layers[m];
            assert_eq!(l.elements.iter().map(|e| (&e.location, e.offset)).collect::<Vec<_>>(), other.elements.iter().map(|e| (&e.location, e.offset)).collect::<Vec<_>>());
            assert_eq!(crate::smart::tests::right(&back, "n", m), crate::smart::tests::right(&p, "n", m));
        }
    }

    #[test]
    fn a_fontra_folder_keeps_colours_swaps_and_instances() {
        let mut p = crate::opentype::seed_demo_project();
        p.glyphs.values_mut().flat_map(|g| g.layers.values_mut()).for_each(|l| l.bracket_layers.clear());
        p.axis_maps.insert("wght".into(), vec![(-1.0, -1.0), (0.0, 0.0), (0.5, 0.25), (1.0, 1.0)]);
        crate::actions::run(&mut p, "color_add", "O linear #ff0000 #00ff0080 from=100,0 to=100,700", &["A".into()]).unwrap();
        crate::actions::run(&mut p, "color_vary", "0 to=600,700 in=Black", &["A".into()]).unwrap();
        crate::actions::run(&mut p, "bracket", "A wght 600 900 wdth 75 90 O", &[]).unwrap();
        crate::actions::run(&mut p, "add_instance", "Semi \"Bold\" wght=600", &[]).unwrap();
        // A shape of no glyph gets one.
        crate::actions::run(&mut p, "bracket", "dollar wght 100 200 O", &[]).unwrap();
        p.glyphs.get_mut("dollar").unwrap().layers.values_mut().for_each(|l| l.bracket_layers[0].advance_width = 77.0);
        let dir = std::env::temp_dir().join(format!("gf-fontra-more-{}.fontra", std::process::id()));
        export_fontra(&p, &dir).unwrap();
        let back = import_fontra(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!((&back.color, back.instances.len()), (&p.color, p.instances.len()));
        assert_eq!(back.instances.last().unwrap().1["wght"], 600.0);
        let ranges = |p: &FontProject, g: &str| p.glyphs[g].layers["Regular"].bracket_layers.iter().map(|b| (b.ranges(), b.advance_width)).collect::<Vec<_>>();
        assert!(!ranges(&p, "A").is_empty());
        for g in ["A", "dollar"] {
            assert_eq!(ranges(&back, g), ranges(&p, g));
        }
        assert_eq!(back.glyphs["dollar.bracket1"].layers["Regular"].advance_width, 77.0);
    }

    #[test]
    fn fontra_export_preserves_untouched_custom_data_and_extra_layers() {
        let p = crate::opentype::seed_demo_project();
        let dir = std::env::temp_dir().join(format!("gf-fontra-merge-{}.fontra", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        export_fontra(&p, &dir).unwrap();

        // Inject untouched customData & extra top-level metadata into font-data.json and A^1.json
        let fd_path = dir.join("font-data.json");
        let mut fd = fs::read_to_string(&fd_path).unwrap();
        let pos = fd.rfind('}').unwrap();
        fd.insert_str(pos, r#", "vendorNote": "keep-me", "customData": {"thirdParty.flag": true}"#);
        fs::write(&fd_path, fd).unwrap();

        let a_path = dir.join("glyphs").join(file_name("A"));
        let mut ag = fs::read_to_string(&a_path).unwrap();
        let pos = ag.rfind('}').unwrap();
        ag.insert_str(pos, r#", "customData": {"designer.note": "preserve"}, "backgroundImage": {"identifier": "scan01"}"#);
        fs::write(&a_path, ag).unwrap();

        // A layer of nobody stays; the layer of a master that is gone, and a glyph axis, do not.
        let ag = fs::read_to_string(&a_path).unwrap();
        let ag = ag.replacen("\"layers\": {", "\"axes\": [{\"name\": \"old\"}], \"layers\": {\"scribbles\": {\"glyph\": {\"xAdvance\": 5}}, ", 1);
        fs::write(&a_path, ag).unwrap();
        let mut p = p;
        crate::masters::remove(&mut p, "Black").unwrap();

        // Re-export over the existing .fontra folder
        export_fontra(&p, &dir).unwrap();

        let fd_after = json(&fd_path).unwrap();
        assert_eq!(fd_after.get("vendorNote").and_then(JsonVal::as_str), Some("keep-me"));
        assert!(matches!(fd_after.get("customData").and_then(|c| c.get("thirdParty.flag")), Some(JsonVal::Bool(true))));

        let a_after = json(&a_path).unwrap();
        let layers = a_after.get("layers").unwrap();
        assert!(layers.get("scribbles").is_some() && layers.get("Regular").is_some());
        assert!(layers.get("Black").is_none() && a_after.get("axes").is_none());
        assert_eq!(a_after.get("customData").and_then(|c| c.get("designer.note")).and_then(JsonVal::as_str), Some("preserve"));
        assert_eq!(a_after.get("backgroundImage").and_then(|b| b.get("identifier")).and_then(JsonVal::as_str), Some("scan01"));

        let _ = fs::remove_dir_all(&dir);
    }
}
