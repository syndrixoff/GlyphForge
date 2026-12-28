//! `.designspace` documents: a set of UFO masters placed on design axes.
//! Import reads every source UFO as one master; export writes one UFO per master next to
//! the document. Each condition set of a rule becomes a bracket layer.

use crate::model::{DesignAxis, FontProject, MasterDef};
use crate::stat::{Stat, StatKind, StatValue};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// One XML start tag: its name, attributes, and whether it is a closing tag.
struct Tag {
    name: String,
    attrs: BTreeMap<String, String>,
    close: bool,
    /// `<a/>`: no closing tag follows.
    empty: bool,
}

/// Style names on axes that the document itself does not have, such as the slope of an upright font.
const STAT_KEY: &str = "com.glyphforge.stat";

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn tags(xml: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        if rest.starts_with("!--") {
            rest = rest.find("-->").map(|e| &rest[e + 3..]).unwrap_or("");
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let body = &rest[..end];
        rest = &rest[end + 1..];
        if body.starts_with('?') || body.starts_with('!') {
            continue;
        }
        let (close, empty) = (body.starts_with('/'), body.ends_with('/'));
        let body = body.trim_start_matches('/').trim_end_matches('/');
        let name_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
        let mut attrs = BTreeMap::new();
        let mut a = &body[name_end..];
        while let Some(eq) = a.find('=') {
            let key = a[..eq].trim().to_string();
            let after = a[eq + 1..].trim_start();
            let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
            let Some(close_q) = after[1..].find(quote) else { break };
            attrs.insert(key, unescape(&after[1..1 + close_q]));
            a = &after[close_q + 2..];
        }
        out.push(Tag { name: body[..name_end].to_string(), attrs, close, empty });
    }
    out
}

/// The UFO and layer that hold `master`, as a `.designspace` names them.
pub(crate) fn source_of(path: &Path, master: &str) -> Result<(PathBuf, Option<String>), String> {
    let xml = fs::read_to_string(path).map_err(|e| format!("read {}: {}", path.display(), e))?;
    // Instances have no `filename` among the sources' tags: stop at them.
    let all: Vec<Tag> = tags(&xml).into_iter().take_while(|t| t.name != "instances" || t.close).filter(|t| t.name == "source" && !t.close).collect();
    let dir = path.parent().unwrap_or(Path::new("."));
    // A source without a name of its own has that of its UFO, as on import.
    let name_of = |t: &Tag| {
        t.attrs.get("stylename").or_else(|| t.attrs.get("name")).cloned().or_else(|| {
            let info = fs::read_to_string(dir.join(t.attrs.get("filename")?).join("fontinfo.plist")).ok()?;
            crate::formats_io::xml_plist(&info).str("styleName").map(String::from)
        }).unwrap_or_else(|| "Regular".into())
    };
    // As on import: whole UFOs come before layers, and a name taken already gets a ` 2`.
    let mut all = all;
    all.sort_by_key(|t| t.attrs.contains_key("layer"));
    let mut names: Vec<String> = Vec::new();
    for t in &all {
        let mut name = name_of(t);
        // Which of two whole UFOs of one name came first depends on their places: do not guess.
        if name == master && !t.attrs.contains_key("layer") && names.iter().any(|n| n == master) {
            return Err(format!("the designspace names two sources `{master}`: open the history from its UFO"));
        }
        while names.contains(&name) {
            name.push_str(" 2");
        }
        names.push(name);
    }
    let found = all.iter().zip(&names).find(|(_, n)| *n == master).map(|(t, _)| t);
    let t = found.or_else(|| all.first().filter(|_| all.len() == 1)).ok_or_else(|| format!("the designspace names no source `{master}`: it has {}", names.join(", ")))?;
    let file = t.attrs.get("filename").ok_or("a <source> has no filename")?;
    Ok((dir.join(file), t.attrs.get("layer").cloned()))
}

/// Value of a piecewise-linear map, straight on outside it. `inverse` goes from output to input.
pub(crate) fn mapped(map: &[(f32, f32)], v: f32, inverse: bool) -> f32 {
    let at = |p: &(f32, f32)| if inverse { (p.1, p.0) } else { *p };
    let Some(i) = map.iter().map(at).position(|p| v <= p.0) else {
        return map.last().map_or(v, |p| v - at(p).0 + at(p).1);
    };
    let b = at(&map[i]);
    if i == 0 {
        return v - b.0 + b.1;
    }
    let a = at(&map[i - 1]);
    if b.0 == a.0 { b.1 } else { a.1 + (v - a.0) / (b.0 - a.0) * (b.1 - a.1) }
}

/// -1..1 position of `v` on an axis.
pub(crate) fn normal(v: f32, min: f32, default: f32, max: f32) -> f32 {
    if v >= default {
        if max > default { (v - default) / (max - default) } else { 0.0 }
    } else if default > min {
        (v - default) / (default - min)
    } else {
        0.0
    }
}

/// `(user, design)` pairs of an axis as the normalized map (`avar`) of the project.
pub(crate) fn axis_map(a: &DesignAxis, m: &[(f32, f32)]) -> Option<Vec<(f32, f32)>> {
    let design = |v: f32| mapped(m, v, false);
    let mut all: Vec<(f32, f32)> = m.iter().map(|p| (normal(p.0, a.min, a.default, a.max), normal(p.1, design(a.min), design(a.default), design(a.max)))).collect();
    if all.iter().all(|p| (p.0 - p.1).abs() <= 1e-4) {
        return None;
    }
    all.extend([(-1.0, -1.0), (0.0, 0.0), (1.0, 1.0)]);
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4);
    Some(all)
}

/// Design value of a user value: bent by the axis map, on the same scale.
pub(crate) fn bend(project: &FontProject, a: &DesignAxis, v: f32) -> f32 {
    let Some(map) = project.axis_maps.get(&a.tag) else { return v };
    let n = crate::gvar_import::apply_map(map, normal(v, a.min, a.default, a.max), false);
    (spread(a, n) * 1000.0).round() / 1000.0
}

/// A normalized position on the scale of the axis.
fn spread(a: &DesignAxis, n: f32) -> f32 {
    if n >= 0.0 { a.default + n * (a.max - a.default) } else { a.default + n * (a.default - a.min) }
}

/// The axis map as `(user, design)` pairs.
pub(crate) fn design_pairs(project: &FontProject, a: &DesignAxis) -> Vec<(f32, f32)> {
    let map = project.axis_maps.get(&a.tag);
    map.into_iter().flatten().map(|&(n, _)| (spread(a, n) * 1000.0).round() / 1000.0).map(|v| (v, bend(project, a, v))).collect()
}

/// The conditions (axis name, minimum, maximum in design values) of a rule that must all hold, as
/// ranges by axis tag in user values. `None` when no place meets them, and the name of an axis
/// that is not there as the error.
pub(crate) fn design_ranges(axes: &[DesignAxis], maps: &[Vec<(f32, f32)>], set: &[(String, f32, f32)]) -> Result<Option<Vec<(String, f32, f32)>>, String> {
    let mut ranges: BTreeMap<usize, (f32, f32)> = BTreeMap::new();
    for (n, lo, hi) in set {
        let i = axes.iter().position(|a| a.name == *n).ok_or_else(|| n.clone())?;
        // Conditions on the same axis narrow it.
        let r = ranges.entry(i).or_insert((axes[i].min, axes[i].max));
        let user = |v: f32| (mapped(&maps[i], v.clamp(-1e6, 1e6), true) * 1000.0).round() / 1000.0;
        *r = (r.0.max(user(*lo)), r.1.min(user(*hi)));
    }
    if ranges.values().any(|r| r.0 > r.1) || axes.is_empty() {
        return Ok(None);
    }
    // A condition that covers a whole axis says nothing; without any other the swap is everywhere.
    ranges.retain(|&i, r| r.0 > axes[i].min || r.1 < axes[i].max);
    if ranges.is_empty() {
        ranges.insert(0, (axes[0].min, axes[0].max));
    }
    Ok(Some(ranges.into_iter().map(|(i, r)| (axes[i].tag.clone(), r.0, r.1)).collect()))
}

/// Import a `.designspace` file and the UFO sources it names.
pub fn import_designspace(path: &Path) -> Result<FontProject, String> {
    let xml = fs::read_to_string(path).map_err(|e| format!("read {}: {}", path.display(), e))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut axes: Vec<DesignAxis> = Vec::new();
    // (file, style name, location by axis name)
    let mut sources: Vec<(String, String, BTreeMap<String, f32>, Option<String>)> = Vec::new();
    let mut instances: Vec<(String, BTreeMap<String, f32>)> = Vec::new();
    let mut section = "";
    // Instance values given in user units, and instances with a second value on an axis.
    let mut user: Vec<(usize, String, f32)> = Vec::new();
    let mut anisotropic: Vec<String> = Vec::new();
    // User value -> design value, per axis.
    let mut maps: Vec<Vec<(f32, f32)>> = Vec::new();
    // Name, sets of conditions (axis name, minimum, maximum) and substitutions of each rule.
    type Conditions = Vec<(String, f32, f32)>;
    let mut rules: Vec<(String, Vec<Conditions>, Vec<(String, String)>)> = Vec::new();
    // Style names of the axes and of places on several of them (`STAT`).
    let mut stat = Stat::default();
    let mut on_axis = false;
    let num = |t: &Tag, k: &str| t.attrs.get(k).and_then(|v| v.trim().parse::<f32>().ok());
    for t in tags(&xml) {
        match (t.name.as_str(), t.close) {
            ("sources", false) => section = "sources",
            ("instances", false) => section = "instances",
            ("sources" | "instances", true) => section = "",
            ("map", false) => {
                if let (Some(m), Some(a), Some(b)) = (maps.last_mut(), num(&t, "input"), num(&t, "output")) {
                    m.push((a, b));
                }
            }
            ("rule", false) => rules.push((t.attrs.get("name").cloned().unwrap_or_default(), Vec::new(), Vec::new())),
            ("conditionset", false) => {
                if let Some(r) = rules.last_mut() {
                    r.1.push(Vec::new());
                }
            }
            ("condition", false) => {
                if let (Some(r), Some(n)) = (rules.last_mut(), t.attrs.get("name")) {
                    if r.1.is_empty() {
                        r.1.push(Vec::new()); // old files have no sets
                    }
                    let set = r.1.last_mut().expect("a set");
                    set.push((n.clone(), num(&t, "minimum").unwrap_or(f32::MIN), num(&t, "maximum").unwrap_or(f32::MAX)));
                }
            }
            ("sub", false) => {
                if let (Some(r), Some(a), Some(b)) = (rules.last_mut(), t.attrs.get("name"), t.attrs.get("with")) {
                    r.2.push((a.clone(), b.clone()));
                }
            }
            ("axis", true) => on_axis = false,
            ("labels", false) if on_axis => {
                if let (Some(a), Some(n)) = (stat.axes.last_mut(), num(&t, "ordering")) {
                    a.2 = n as u16;
                }
            }
            ("labels", false) => stat.fallback = t.attrs.get("elidedfallbackname").cloned().unwrap_or_default(),
            ("label", false) => {
                let Some(name) = t.attrs.get("name").cloned() else { continue };
                let says = |k: &str| t.attrs.get(k).is_some_and(|v| v == "true" || v == "1");
                let kind = match (num(&t, "userminimum"), num(&t, "usermaximum"), num(&t, "linkeduservalue")) {
                    (None, None, None) => StatKind::Point,
                    (None, None, Some(v)) => StatKind::Linked(v),
                    (lo, hi, _) => StatKind::Range(lo.unwrap_or(-32768.0), hi.unwrap_or(32768.0)),
                };
                let at = if on_axis { num(&t, "uservalue").map(|v| (stat.axes.len() - 1, v)).into_iter().collect() } else { Vec::new() };
                stat.values.push(StatValue { name, flags: says("oldersibling") as u16 | (says("elidable") as u16) << 1, at, kind });
                section = if on_axis { "" } else { "label" };
            }
            ("label", true) => section = "",
            ("dimension", false) if section == "label" => {
                let axis = t.attrs.get("name").and_then(|n| axes.iter().position(|a| a.name == *n));
                if let (Some(v), Some(a), Some(at)) = (stat.values.last_mut(), axis, num(&t, "uservalue")) {
                    v.at.push((a, at));
                }
            }
            ("axis", false) => {
                on_axis = !t.empty;
                maps.push(Vec::new());
                let name = t.attrs.get("name").cloned().unwrap_or_default();
                let default = num(&t, "default").unwrap_or(0.0);
                axes.push(DesignAxis {
                    tag: t.attrs.get("tag").cloned().unwrap_or_else(|| name.chars().take(4).collect()),
                    name,
                    min: num(&t, "minimum").unwrap_or(default),
                    default,
                    max: num(&t, "maximum").unwrap_or(default),
                });
                if let Some(a) = axes.last() {
                    stat.axes.push((a.tag.clone(), a.name.clone(), axes.len() as u16 - 1));
                }
            }
            ("source", false) if section == "sources" => {
                let file = t.attrs.get("filename").cloned().ok_or("A <source> has no filename")?;
                let style = t.attrs.get("stylename").or_else(|| t.attrs.get("name")).cloned().unwrap_or_default();
                sources.push((file, style, BTreeMap::new(), t.attrs.get("layer").cloned()));
            }
            ("instance", false) if section == "instances" => {
                let name = t.attrs.get("stylename").or_else(|| t.attrs.get("name")).cloned().unwrap_or_default();
                instances.push((name, BTreeMap::new()));
            }
            ("dimension", false) => {
                let Some(name) = t.attrs.get("name") else { continue };
                if section == "instances" && t.attrs.contains_key("yvalue") {
                    let of = instances.last().map_or("", |i| i.0.as_str());
                    anisotropic.push(format!("instance `{of}` has two values on the axis `{name}`: only the first is kept"));
                }
                // Format 5 may give a user value in place of a design value.
                let Some(v) = num(&t, "xvalue") else {
                    if let (Some(v), "instances") = (num(&t, "uservalue"), section) {
                        user.push((instances.len().wrapping_sub(1), name.clone(), v));
                    }
                    continue;
                };
                match section {
                    "sources" => {
                        if let Some(s) = sources.last_mut() {
                            s.2.insert(name.clone(), v);
                        }
                    }
                    "instances" => {
                        if let Some(i) = instances.last_mut() {
                            i.1.insert(name.clone(), v);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if sources.is_empty() {
        return Err("This designspace names no sources".to_string());
    }
    // Sources and instances are placed in design values; the project uses user values.
    for m in &mut maps {
        m.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let to_user = |loc: &mut BTreeMap<String, f32>| {
        for (a, m) in axes.iter().zip(&maps) {
            if let Some(v) = loc.get_mut(&a.name) {
                *v = (mapped(m, *v, true) * 1000.0).round() / 1000.0;
            }
        }
    };
    sources.iter_mut().for_each(|s| to_user(&mut s.2));
    instances.iter_mut().for_each(|i| to_user(&mut i.1));
    for (i, name, v) in user {
        if let Some(i) = instances.get_mut(i) {
            i.1.insert(name, v);
        }
    }
    let by_tag = |loc: &BTreeMap<String, f32>| -> BTreeMap<String, f32> {
        axes.iter().map(|a| (a.tag.clone(), loc.get(&a.name).copied().unwrap_or(a.default))).collect()
    };
    // The source at the default location leads: its kerning, features and info are the project's.
    let at_default = |loc: &BTreeMap<String, f32>| axes.iter().all(|a| (loc.get(&a.name).copied().unwrap_or(a.default) - a.default).abs() < 0.01);
    for (file, _, _, layer) in &mut sources {
        if let Some(l) = layer.take() {
            *layer = crate::formats_io::ufo_layer_folder(&dir.join(&*file), &l)?;
        }
    }
    // Sources that are one layer of a UFO hold a few glyphs; they come after the full ones.
    sources.sort_by_key(|s| (s.3.is_some(), !at_default(&s.2)));

    let mut project: Option<FontProject> = None;
    let mut notes: Vec<String> = Vec::new();
    // Hinting and colours each source has.
    let mut paints: Vec<(String, BTreeMap<String, Vec<crate::color_paint::Part>>)> = Vec::new();
    for (file, style, loc, layer) in &sources {
        let mut ufo = crate::formats_io::import_ufo_layer(&dir.join(file), layer.as_deref().unwrap_or("glyphs")).map_err(|e| format!("{}: {}", file, e))?;
        // Each source has its own anchors and kerning in its feature code.
        // Files shared by the sources are often beside them, in the folder of the designspace.
        let home = std::fs::canonicalize(if dir.as_os_str().is_empty() { Path::new(".") } else { dir }).ok().filter(|d| std::fs::canonicalize(dir.join(file)).is_ok_and(|f| f.starts_with(d)));
        crate::fea::adopt_from(&mut ufo, &dir.join(file), home.as_deref());
        for n in std::mem::take(&mut ufo.notes) {
            notes.push(format!("{}: {}", file, n));
        }
        let kept = ufo.info.ufo.pop_first().map(|(_, u)| u);
        let Some(src_master) = ufo.masters.first().cloned() else { continue };
        let mut name = if style.is_empty() { src_master.name.clone() } else { style.clone() };
        if let Some(p) = &project {
            while p.masters.iter().any(|m| m.name == name) {
                name.push_str(" 2");
            }
        }
        let mut location = by_tag(loc);
        if axes.is_empty() {
            location = src_master.location.clone();
        }
        let mut master = MasterDef { name: name.clone(), location, metrics: src_master.metrics.clone(), partial: false };
        // What only the UFO knows goes with the master, without the layers that are masters themselves.
        let kept = kept.map(|mut u| {
            let own = std::sync::Arc::make_mut(&mut u);
            own.named.1 = name.clone();
            own.layers.retain(|l| !sources.iter().any(|s| s.0 == *file && s.3.as_ref() == Some(&l.folder)));
            u
        });
        ufo.font_guides.iter_mut().for_each(|g| g.master = Some(name.clone()));
        match &mut project {
            None => {
                let mut p = ufo;
                for g in p.glyphs.values_mut() {
                    if let Some(mut l) = g.layers.remove(&src_master.name) {
                        l.master_name = name.clone();
                        l.vertical = g.vertical;
                        g.layers.insert(name.clone(), l);
                    }
                    g.snapshots.iter_mut().for_each(|s| s.layer.master_name = name.clone());
                    if let Some(k) = g.links.own.remove(&src_master.name) {
                        g.links.own.insert(name.clone(), k);
                    }
                }
                p.masters = vec![master];
                if let Some(h) = p.hinting.remove(&src_master.name) {
                    p.hinting.insert(name.clone(), h);
                }
                p.axes = axes.clone();
                for (a, m) in axes.iter().zip(&maps) {
                    if let Some(m) = axis_map(a, m) {
                        p.axis_maps.insert(a.tag.clone(), m);
                    }
                }
                p.info.ufo.extend(kept.map(|u| (name.clone(), u)));
                project = Some(p);
            }
            Some(p) => {
                p.info.ufo.extend(kept.map(|u| (name.clone(), u)));
                if layer.is_some() {
                    // A layer has no metrics and kerning of its own.
                    master.partial = true;
                } else {
                    p.font_guides.append(&mut ufo.font_guides);
                    crate::gpos::add_master(p, &name, &ufo);
                    if let Some(h) = ufo.hinting.remove(&src_master.name) {
                        p.hinting.insert(name.clone(), h);
                    }
                    paints.push((name.clone(), std::mem::take(&mut ufo.color.layers)));
                }
                for (gname, mut g) in ufo.glyphs {
                    if let (Some(k), Some(target)) = (g.links.own.remove(&src_master.name), p.glyphs.get_mut(&gname)) {
                        target.links.own.insert(name.clone(), k);
                    }
                    if let Some(target) = p.glyphs.get_mut(&gname) {
                        target.snapshots.extend(g.snapshots.drain(..).map(|mut s| {
                            s.layer.master_name = name.clone();
                            s
                        }));
                    }
                    let Some(mut l) = g.layers.into_iter().next().map(|(_, l)| l) else { continue };
                    l.master_name = name.clone();
                    l.vertical = g.vertical;
                    if let Some(target) = p.glyphs.get_mut(&gname) {
                        target.layers.insert(name.clone(), l);
                    }
                }
                p.masters.push(master);
            }
        }
    }
    let mut project = project.ok_or("No source could be read")?;
    notes.append(&mut anisotropic);
    project.notes = notes;
    let (masters, home) = (project.masters.clone(), project.default_master_name());
    project.glyphs.values_mut().for_each(|g| g.settle_vertical(&masters, &home));
    crate::instances::refresh_partial(&mut project);
    crate::guides::join_masters(&mut project);
    for (master, layers) in paints {
        crate::source_colors::add_versions(&mut project.color.layers, layers, &master);
    }
    crate::instances::drop_plain_paints(&mut project);
    crate::formats_io::settle_proposals(&mut project);
    crate::formats_io::read_glyph_meta(&mut project, &dir.join(&sources[0].0));
    // The `lib` of the document itself follows its instances.
    let after = xml.rsplit_once("</instances>").map_or(xml.as_str(), |x| x.1);
    if let Some((lib, _)) = after.split_once("<lib>").and_then(|x| x.1.split_once("</lib>")) {
        crate::glyph_meta::read_lib(&mut project, &crate::formats_io::xml_plist(lib));
    }
    for (rule, sets, subs) in rules {
        // The rule applies where any of its sets does: each set is a bracket layer of its own.
        for set in sets {
            let ranges = match design_ranges(&axes, &maps, &set) {
                Ok(Some(r)) => r,
                Ok(None) => continue,
                Err(axis) => {
                    project.notes.push(format!("rule `{}` names the axis `{}`, which is not there: left out", rule, axis));
                    continue;
                }
            };
            for (name, with) in &subs {
                if let Err(e) = crate::actions::add_swap(&mut project, name, &ranges, with) {
                    project.notes.push(format!("rule `{}` left out: {}", rule, e));
                }
            }
        }
    }
    project.notes.dedup();
    let kept = xml.split_once(&format!("<key>{}</key>", STAT_KEY)).and_then(|r| r.1.split_once("<string>")).and_then(|r| r.1.split_once("</string>"));
    if let Some(more) = kept.and_then(|r| crate::stat::from_text(&unescape(r.0))) {
        stat.add_other_axes(more);
    }
    stat.values.retain(|v| !v.at.is_empty());
    if !stat.values.is_empty() {
        if stat.fallback.is_empty() {
            stat.fallback = "Regular".into();
        }
        project.stat = Some(stat);
    }
    project.instances = instances.into_iter().map(|(n, loc)| (n, by_tag(&loc))).collect();
    Ok(project)
}

/// Write `path` and one UFO per master beside it. Returns the number of masters written.
pub fn export_designspace(project: &FontProject, path: &Path) -> Result<usize, String> {
    // Every shape a glyph switches to is a glyph.
    let (whole, swaps) = crate::variations::with_swap_glyphs(project);
    let project = &*whole;
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("create {}: {}", dir.display(), e))?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Font").to_string();
    let default_master = project.default_master_name();
    let names = project.stat.as_ref().filter(|s| !s.values.is_empty());
    // Style names stand in format 5 only.
    let format = if names.is_some() { "5.0" } else { "4.1" };
    let mut xml = format!("<?xml version='1.0' encoding='UTF-8'?>\n<designspace format=\"{}\">\n  <axes>\n", format);
    let flags = |v: &StatValue| [(1, " oldersibling=\"true\""), (2, " elidable=\"true\"")].iter().filter(|f| v.flags & f.0 != 0).map(|f| f.1).collect::<String>();
    let labels = |tag: &str| -> String {
        let Some((s, i)) = names.and_then(|s| Some((s, s.axes.iter().position(|a| a.0 == tag)?))) else { return String::new() };
        let mut out = format!("      <labels ordering=\"{}\">\n", s.axes[i].2);
        for v in s.values.iter().filter(|v| v.at.len() == 1 && v.at[0].0 == i) {
            let kind = match v.kind {
                StatKind::Point => String::new(),
                StatKind::Range(a, b) => format!(" userminimum=\"{}\" usermaximum=\"{}\"", a, b),
                StatKind::Linked(a) => format!(" linkeduservalue=\"{}\"", a),
            };
            out.push_str(&format!("        <label uservalue=\"{}\"{} name=\"{}\"{}/>\n", v.at[0].1, kind, escape(&v.name), flags(v)));
        }
        out + "      </labels>\n"
    };
    let bend = |a: &DesignAxis, v: f32| bend(project, a, v);
    for a in &project.axes {
        let map: String = design_pairs(project, a).iter().map(|(u, d)| format!("      <map input=\"{}\" output=\"{}\"/>\n", u, d)).collect();
        let map = map + &labels(&a.tag);
        xml.push_str(&format!(
            "    <axis tag=\"{}\" name=\"{}\" minimum=\"{}\" maximum=\"{}\" default=\"{}\"{}\n",
            escape(&a.tag),
            escape(&a.name),
            a.min,
            a.max,
            a.default,
            if map.is_empty() { "/>".to_string() } else { format!(">\n{}    </axis>", map) }
        ));
    }
    xml.push_str("  </axes>\n");
    if let Some(s) = names {
        xml.push_str(&format!("  <labels elidedfallbackname=\"{}\">\n", escape(&s.fallback)));
        let known = |a: usize| project.axes.iter().any(|x| x.tag == s.axes[a].0);
        for v in s.values.iter().filter(|v| v.at.len() > 1 && v.at.iter().all(|p| known(p.0))) {
            let at: String = v.at.iter().map(|(a, x)| format!("        <dimension name=\"{}\" uservalue=\"{}\"/>\n", escape(&s.axes[*a].1), x)).collect();
            xml.push_str(&format!("    <label name=\"{}\"{}>\n      <location>\n{}      </location>\n    </label>\n", escape(&v.name), flags(v), at));
        }
        xml.push_str("  </labels>\n");
    }
    let mut rules = String::new();
    for (from, to, ranges) in &swaps {
        let conditions: String = ranges
            .iter()
            .filter_map(|(tag, lo, hi)| Some((project.axes.iter().find(|a| a.tag == *tag)?, lo, hi)))
            .map(|(a, lo, hi)| format!("        <condition name=\"{}\" minimum=\"{}\" maximum=\"{}\"/>\n", escape(&a.name), bend(a, *lo), bend(a, *hi)))
            .collect();
        rules.push_str(&format!("    <rule name=\"{0}.{1}\">\n      <conditionset>\n{2}      </conditionset>\n      <sub name=\"{0}\" with=\"{1}\"/>\n    </rule>\n", escape(from), escape(to), conditions));
    }
    if !rules.is_empty() {
        xml.push_str(&format!("  <rules>\n{}  </rules>\n", rules));
    }
    xml.push_str("  <sources>\n");
    let location = |loc: &BTreeMap<String, f32>, indent: &str| -> String {
        // Without axes there is no place on them.
        if project.axes.is_empty() {
            return String::new();
        }
        let mut s = format!("{}<location>\n", indent);
        for a in &project.axes {
            s.push_str(&format!("{}  <dimension name=\"{}\" xvalue=\"{}\"/>\n", indent, escape(&a.name), bend(a, loc.get(&a.tag).copied().unwrap_or(a.default))));
        }
        s.push_str(&format!("{}</location>\n", indent));
        s
    };
    let family = escape(&project.family_name);
    let file_of = |name: &str| {
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        format!("{}-{}.ufo", stem, safe)
    };
    // Partial masters are layers of the default UFO, the way other tools keep them.
    let layers: Vec<&str> = project.masters.iter().filter(|m| m.partial).map(|m| m.name.as_str()).collect();
    for m in &project.masters {
        let file = file_of(if m.partial { &default_master } else { &m.name });
        if !m.partial {
            crate::formats_io::export_ufo_source(project, &m.name, if m.name == default_master { &layers } else { &[] }, &dir.join(&file))?;
        }
        let layer = if m.partial { format!(" layer=\"{}\"", escape(&m.name)) } else { String::new() };
        xml.push_str(&format!("    <source filename=\"{}\" name=\"{}\" familyname=\"{}\" stylename=\"{}\"{}>\n", escape(&file), escape(&m.name), family, escape(&m.name), layer));
        if m.name == default_master {
            xml.push_str("      <lib copy=\"1\"/>\n      <groups copy=\"1\"/>\n      <features copy=\"1\"/>\n      <info copy=\"1\"/>\n");
        }
        xml.push_str(&location(&m.location, "      "));
        xml.push_str("    </source>\n");
    }
    xml.push_str("  </sources>\n");
    if !project.instances.is_empty() {
        xml.push_str("  <instances>\n");
        for (name, loc) in &project.instances {
            xml.push_str(&format!("    <instance name=\"{} {}\" familyname=\"{}\" stylename=\"{}\">\n", family, escape(name), family, escape(name)));
            xml.push_str(&location(loc, "      "));
            xml.push_str("    </instance>\n");
        }
        xml.push_str("  </instances>\n");
    }
    if let Some(s) = names.filter(|s| s.axes.iter().any(|a| !project.axes.iter().any(|x| x.tag == a.0))) {
        xml.push_str(&format!("  <lib>\n    <dict>\n      <key>{}</key>\n      <string>{}</string>\n    </dict>\n  </lib>\n", STAT_KEY, escape(&crate::stat::to_text(&Some(s.clone())))));
    }
    xml.push_str("</designspace>\n");
    crate::export::write_file(path, xml.as_bytes())?;
    Ok(project.masters.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Element, FontMetrics, Glyph, GlyphLayer};

    #[test]
    fn style_names_stay() {
        let mut p = crate::opentype::seed_demo_project();
        let value = |name: &str, flags, at: Vec<(usize, f32)>, kind| StatValue { name: name.into(), flags, at, kind };
        let names = Stat {
            axes: p.axes.iter().enumerate().map(|(i, a)| (a.tag.clone(), a.name.clone(), 1 - i as u16)).collect(),
            values: vec![
                value("Book", 2, vec![(0, 400.0)], StatKind::Linked(700.0)),
                value("Fat & Bold", 1, vec![(0, 900.0)], StatKind::Range(800.0, 900.0)),
                value("Wide", 0, vec![(1, 125.0)], StatKind::Point),
                value("Poster", 0, vec![(0, 900.0), (1, 125.0)], StatKind::Point),
            ],
            fallback: "Book".into(),
        };
        p.stat = Some(names.clone());
        let dir = std::env::temp_dir().join(format!("gf-designspace-stat-{}", std::process::id()));
        let doc = dir.join("Names.designspace");
        export_designspace(&p, &doc).unwrap();
        let q = import_designspace(&doc).unwrap();
        // An axis that the font does not vary on.
        let mut more = names.clone();
        more.axes.push(("ital".into(), "Italic".into(), 2));
        more.values.push(value("Roman", 2, vec![(2, 0.0)], StatKind::Linked(1.0)));
        more.values.push(value("Loud <Roman>", 0, vec![(0, 900.0), (2, 0.0)], StatKind::Point));
        p.stat = Some(more.clone());
        export_designspace(&p, &doc).unwrap();
        let wider = import_designspace(&doc).unwrap();
        assert_eq!(wider.stat, Some(more));
        // Without style names there are none afterwards.
        p.stat = None;
        export_designspace(&p, &doc).unwrap();
        let bare = import_designspace(&doc).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(q.stat.map(|s| (s.axes, s.values, s.fallback)), Some((names.axes, names.values, names.fallback)));
        assert_eq!(bare.stat, None);
    }

    #[test]
    fn instances_in_user_values_are_read_and_second_values_are_named() {
        let p = crate::opentype::seed_demo_project();
        let dir = std::env::temp_dir().join(format!("gf-designspace-user-{}", std::process::id()));
        let doc = dir.join("User.designspace");
        export_designspace(&p, &doc).unwrap();
        let name = &p.axes[0].name;
        let more = format!("<instances><instance stylename=\"By user\"><location><dimension name=\"{name}\" uservalue=\"650\"/></location></instance><instance stylename=\"Two\"><location><dimension name=\"{name}\" xvalue=\"700\" yvalue=\"800\"/></location></instance></instances></designspace>");
        let text = fs::read_to_string(&doc).unwrap();
        fs::write(&doc, text.replace("</designspace>", &more)).unwrap();
        let q = import_designspace(&doc).unwrap();
        let _ = fs::remove_dir_all(&dir);
        let at = |n: &str| q.instances.iter().find(|i| i.0 == n).map(|i| i.1[&p.axes[0].tag]);
        assert_eq!(at("By user"), Some(650.0));
        assert!(q.notes.iter().any(|n| n.contains("instance `Two` has two values")), "{:?}", q.notes);
    }

    #[test]
    fn the_source_of_a_master_is_found_as_the_import_names_it() {
        let dir = std::env::temp_dir().join(format!("gf-source-of-{}", std::process::id()));
        fs::create_dir_all(dir.join("c.ufo")).unwrap();
        fs::write(dir.join("c.ufo/fontinfo.plist"), "<plist><dict><key>styleName</key><string>Wide</string></dict></plist>").unwrap();
        let doc = dir.join("a.designspace");
        // A layer listed before the whole UFO of the same name, and a source without a name.
        fs::write(&doc, "<designspace><sources><source filename=\"b.ufo\" stylename=\"Light\" layer=\"support\"/><source filename=\"a.ufo\" stylename=\"Light\"/><source filename=\"c.ufo\"/></sources></designspace>").unwrap();
        let of = |m: &str| source_of(&doc, m).map(|(p, l)| (p.file_name().unwrap().to_string_lossy().into_owned(), l));
        assert_eq!(of("Light").unwrap(), ("a.ufo".into(), None));
        assert_eq!(of("Light 2").unwrap(), ("b.ufo".into(), Some("support".into())));
        assert_eq!(of("Wide").unwrap(), ("c.ufo".into(), None));
        assert!(of("Bold").unwrap_err().contains("Light, Wide, Light 2"));
        fs::write(&doc, "<designspace><sources><source filename=\"a.ufo\" stylename=\"Light\"/><source filename=\"b.ufo\" stylename=\"Light\"/></sources></designspace>").unwrap();
        assert!(of("Light").unwrap_err().contains("two sources"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn designspace_round_trip_keeps_masters_axes_and_instances() {
        let mut p = FontProject::new("Space & Co");
        p.axes = vec![DesignAxis { tag: "wght".into(), name: "Weight".into(), min: 300.0, default: 400.0, max: 800.0 }];
        p.masters.clear();
        p.glyphs.clear();
        let mut g = Glyph::new("box", Some(0x25A1));
        for (name, wght, w) in [("Light", 300.0f32, 400.0f32), ("Regular", 400.0, 500.0), ("Extra Bold", 800.0, 700.0)] {
            p.masters.push(MasterDef { name: name.into(), location: [("wght".to_string(), wght)].into_iter().collect(), metrics: FontMetrics { x_height: w, ..Default::default() }, partial: false });
            g.layers.insert(name.into(), GlyphLayer::new(name, w + 100.0, vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, w, 700.0)])]));
        }
        p.glyphs.insert("box".into(), g);
        p.kerning_pairs.insert(("box".into(), "box".into()), -20);
        p.master_kerning.insert("Extra Bold".into(), [(("box".to_string(), "box".to_string()), -45)].into_iter().collect());
        p.axis_maps.insert("wght".into(), vec![(-1.0, -1.0), (0.0, 0.0), (0.5, 0.25), (1.0, 1.0)]);
        p.instances.push(("Medium".into(), [("wght".to_string(), 500.0)].into_iter().collect()));

        let dir = std::env::temp_dir().join(format!("gf-designspace-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let doc = dir.join("Space.designspace");
        assert_eq!(export_designspace(&p, &doc).unwrap(), 3);
        assert!(dir.join("Space-Extra_Bold.ufo").is_dir());
        let q = import_designspace(&doc).expect("import");
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(q.axes, p.axes);
        assert_eq!(q.default_master_name(), "Regular");
        assert_eq!(q.masters.len(), 3);
        assert_eq!(q.instances, p.instances);
        assert_eq!(q.kerning_pairs, p.kerning_pairs);
        assert_eq!(q.master_kerning, p.master_kerning);
        assert_eq!(q.axis_maps, p.axis_maps);
        assert_eq!(q.glyphs["box"].layers["Regular"].bracket_layers, p.glyphs["box"].layers["Regular"].bracket_layers);
        for m in &p.masters {
            let back = q.masters.iter().find(|x| x.name == m.name).expect("master");
            assert_eq!(back.location, m.location);
            assert_eq!(back.metrics.x_height, m.metrics.x_height);
            assert_eq!(q.glyphs["box"].layers[&m.name].advance_width, p.glyphs["box"].layers[&m.name].advance_width);
            assert_eq!(q.glyphs["box"].layers[&m.name].master_name, m.name);
        }
    }

    #[test]
    fn a_source_can_be_one_layer_of_a_ufo() {
        let mut p = FontProject::new("Layer");
        p.axes = vec![DesignAxis { tag: "wght".into(), name: "Weight".into(), min: 400.0, default: 400.0, max: 800.0 }];
        p.masters.clear();
        p.glyphs.clear();
        for (name, wght, w) in [("Regular", 400.0f32, 100.0f32), ("Bold", 800.0, 300.0)] {
            p.masters.push(MasterDef { name: name.into(), location: [("wght".to_string(), wght)].into(), metrics: FontMetrics { x_height: w, ..Default::default() }, partial: false });
            for g in ["box", "bar"] {
                let layer = GlyphLayer::new(name, w + 100.0, vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, w, 700.0)])]);
                p.glyphs.entry(g.into()).or_insert_with(|| Glyph::new(g, None)).layers.insert(name.into(), layer);
            }
        }
        p.kerning_pairs.insert(("box".into(), "bar".into()), -20);
        p.master_kerning.insert("Bold".into(), [(("box".to_string(), "bar".to_string()), -60)].into());

        let dir = std::env::temp_dir().join(format!("gf-layer-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let doc = dir.join("Layer.designspace");
        export_designspace(&p, &doc).unwrap();
        // The layer `mid` draws the box like the bold does, halfway.
        let ufo = dir.join("Layer-Regular.ufo");
        fs::create_dir_all(ufo.join("glyphs.mid")).unwrap();
        fs::copy(dir.join("Layer-Bold.ufo/glyphs/box.glif"), ufo.join("glyphs.mid/box.glif")).unwrap();
        fs::write(ufo.join("layercontents.plist"), "<plist><array><array><string>public.default</string><string>glyphs</string></array><array><string>mid</string><string>glyphs.mid</string></array><array><string>out</string><string>glyphs./../..</string></array></array></plist>").unwrap();
        let xml = fs::read_to_string(&doc).unwrap();
        let with = |layer: &str| xml.replace("</sources>", &format!("<source filename=\"Layer-Regular.ufo\" stylename=\"Mid\" layer=\"{}\"><location><dimension name=\"Weight\" xvalue=\"600\"/></location></source></sources>", layer));
        fs::write(&doc, with("mid")).unwrap();
        let q = import_designspace(&doc);
        fs::write(&doc, with("out")).unwrap();
        let outside = import_designspace(&doc);
        let _ = fs::remove_dir_all(&dir);

        let q = q.expect("import");
        assert!(outside.is_err());
        assert_eq!(q.glyphs["box"].layers["Mid"].advance_width, 400.0);
        assert!(!q.glyphs["bar"].layers.contains_key("Mid"));
        // Metrics and kerning are what the two full masters give there.
        assert_eq!(q.masters.iter().find(|m| m.name == "Mid").unwrap().metrics.x_height, 200.0);
        assert_eq!(q.kern_value("Mid", &("box".to_string(), "bar".to_string())), -40);
        let at = |v: f32| crate::instances::instantiate(&q, &[("wght".to_string(), v)].into(), "x").unwrap();
        assert_eq!(at(600.0).glyphs["bar"].layers["x"].advance_width, 300.0);
        assert_eq!(at(500.0).glyphs["bar"].layers["x"].advance_width, 250.0);
        assert_eq!(at(500.0).glyphs["box"].layers["x"].advance_width, 300.0);
    }

    #[test]
    fn every_condition_set_of_a_rule_is_kept_or_named() {
        let axis = |tag: &str, name: &str, min, default, max| DesignAxis { tag: tag.into(), name: name.into(), min, default, max };
        let mut p = FontProject::new("Rules");
        p.axes = vec![axis("wght", "Weight", 400.0, 400.0, 900.0), axis("wdth", "Width", 50.0, 100.0, 100.0)];
        p.masters.clear();
        p.glyphs.clear();
        for (name, wght, wdth) in [("Regular", 400.0f32, 100.0f32), ("Bold", 900.0, 100.0), ("Narrow", 400.0, 50.0)] {
            p.masters.push(MasterDef { name: name.into(), location: [("wght".to_string(), wght), ("wdth".to_string(), wdth)].into(), metrics: FontMetrics::default(), partial: false });
            for (g, w) in [("a", 300.0), ("a.alt", 200.0)] {
                let layer = GlyphLayer::new(name, 500.0 + (wght - 400.0) / 5.0 + (wdth - 100.0), vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, w, 700.0)])]);
                p.glyphs.entry(g.into()).or_insert_with(|| Glyph::new(g, None)).layers.insert(name.into(), layer);
            }
        }
        let dir = std::env::temp_dir().join(format!("gf-rules-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let doc = dir.join("Rules.designspace");
        export_designspace(&p, &doc).unwrap();
        let xml = fs::read_to_string(&doc).unwrap();
        let read = |sets: &str| {
            fs::write(&doc, xml.replace("  <sources>", &format!("<rules><rule name=\"R\">{}<sub name=\"a\" with=\"a.alt\"/></rule></rules>\n  <sources>", sets))).unwrap();
            let q = import_designspace(&doc).unwrap();
            let ranges: Vec<(String, f32, f32)> = q.glyphs["a"].layers["Regular"].bracket_layers.iter().map(|b| (b.axis_tag.clone(), b.min_value, b.max_value)).collect();
            (q, ranges)
        };
        let weight = "<condition name=\"Weight\" minimum=\"700\"/>";
        let width = "<condition name=\"Width\" maximum=\"70\"/>";
        let set = |c: &str| format!("<conditionset>{}</conditionset>", c);

        // Either set is enough, so both are kept, in the exported document and font too.
        let (either, ranges) = read(&(set(weight) + &set(width)));
        assert_eq!(ranges, [("wght".to_string(), 700.0, 900.0), ("wdth".to_string(), 50.0, 70.0)]);
        assert!(either.notes.is_empty());
        export_designspace(&either, &doc).unwrap();
        assert_eq!(import_designspace(&doc).unwrap().glyphs["a"], either.glyphs["a"]);
        assert!(crate::ttf_compiler::try_compile_variable_ttf(&either).is_ok());
        // Two conditions on one axis are one range.
        let (_, ranges) = read(&set(&(weight.to_string() + "<condition name=\"Weight\" maximum=\"800\"/>")));
        assert_eq!(ranges, [("wght".to_string(), 700.0, 800.0)]);
        // Two axes at once, in every format that has a place for them.
        let (both, ranges) = read(&(set(&(weight.to_string() + width)) + &set(width)));
        assert_eq!(ranges, [("wght".to_string(), 700.0, 900.0), ("wdth".to_string(), 50.0, 70.0)]);
        let more = |p: &FontProject| p.glyphs["a"].layers["Regular"].bracket_layers.iter().map(|b| b.ranges()).collect::<Vec<_>>();
        let two = vec![("wght".to_string(), 700.0, 900.0), ("wdth".to_string(), 50.0, 70.0)];
        assert_eq!(more(&both), [two.clone(), vec![two[1].clone()]]);
        export_designspace(&both, &doc).unwrap();
        assert_eq!(import_designspace(&doc).unwrap().glyphs["a"], both.glyphs["a"]);
        // A font keeps both ranges too.
        let (alone, _) = read(&set(&(weight.to_string() + width)));
        let font = crate::importers::import_ttf_bytes(&crate::ttf_compiler::try_compile_variable_ttf(&alone).unwrap()).unwrap();
        let b = &font.glyphs["a"].layers.values().next().unwrap().bracket_layers;
        assert_eq!(b.len(), 1);
        assert_eq!(b.len(), 1);
        assert!(b[0].ranges().iter().zip(&two).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 0.1 && (a.2 - b.2).abs() < 0.1), "{:?}", b[0].ranges());
        // The swap happens only where both hold.
        let at = |w: f32, d: f32| {
            let s = crate::instances::instantiate(&alone, &[("wght".to_string(), w), ("wdth".to_string(), d)].into(), "x").unwrap();
            s.glyphs["a"].layers["x"].bounds().unwrap().2
        };
        assert_eq!([at(800.0, 60.0), at(800.0, 100.0), at(400.0, 60.0)], [200.0, 300.0, 300.0]);
        // An axis that is not there cannot be kept, and is named.
        let (lost, ranges) = read(&set("<condition name=\"Slant\" minimum=\"5\"/>"));
        assert!(ranges.is_empty());
        assert_eq!(lost.notes, ["rule `R` names the axis `Slant`, which is not there: left out"]);
        // A shape of no glyph gets one.
        let mut drawn = either.clone();
        drawn.glyphs.get_mut("a").unwrap().layers.values_mut().for_each(|l| l.bracket_layers[0].advance_width = 123.0);
        export_designspace(&drawn, &doc).unwrap();
        let back = import_designspace(&doc).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(back.glyphs["a.bracket1"].layers["Bold"].advance_width, 123.0);
        assert_eq!(back.glyphs["a"].layers["Bold"].bracket_layers.len(), 2);
    }

    #[test]
    fn tags_read_attributes_with_either_quote_and_skip_comments() {
        let t = tags("<?xml version='1.0'?><!-- <axis/> --><axis tag='wght' name=\"A &amp; B\" default=\"400\"/></axes>");
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].name.as_str(), t[0].attrs["name"].as_str(), t[0].close), ("axis", "A & B", false));
        assert!(t[1].close);
    }
}
