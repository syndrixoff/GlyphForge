//! **GlyphForge Industry Format I/O** — Pure-Rust `.ufo` (v3), `.glyphspackage` (Glyphs 3),
//! and `.woff` (WOFF 1.0) / `.woff2` (WOFF 2.0) exporters & importers.

use crate::font_info::{UfoData, UfoLayer};
use crate::glyphs_io::Plist;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::model::{Anchor, Contour, Element, FontProject, Glyph, GlyphLayer, Node, NodeKind, Pt, Stroke};

pub(crate) fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// UFO v3 glyph filename convention (uppercase letters get trailing `_`, `.` -> `_`).
fn ufo_glyph_filename(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            out.push(ch);
            out.push('_');
        } else if ch == '.' || ch == '/' || ch == '\\' || ch == ':' {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    format!("{}.glif", out)
}

// =============================================================================
// 1. Pure-Rust UFO v3 Export & Import (`.ufo` package directory)
// =============================================================================

/// Export a master of `FontProject` to a spec-compliant **UFO v3** (`.ufo`) directory.
pub fn export_ufo_v3(project: &FontProject, master: &str, ufo_dir: &Path) -> Result<usize, String> {
    let project = &*crate::ttf_compiler::static_view(project, master);
    write_ufo(project, master, &[], &BTreeMap::new(), ufo_dir)
}

/// One source of a designspace: only the glyphs this master holds, and other masters as `layers`.
pub(crate) fn export_ufo_source(project: &FontProject, master: &str, layers: &[&str], ufo_dir: &Path) -> Result<usize, String> {
    let mut seen = crate::ttf_compiler::static_view(project, master).into_owned();
    for (n, g) in &mut seen.glyphs {
        g.layers = project.glyphs[n].layers.clone();
    }
    if master != project.default_master_name() {
        seen.glyphs.retain(|_, g| g.layers.contains_key(master));
        // The default source has the proposals, for every master.
        seen.glyphs.values_mut().for_each(|g| g.proposal = None);
    }
    // Paints of the masters that are layers here, where they have some of their own.
    let paints = |m: &str| {
        let own = project.color.layers.iter().filter(|(_, l)| l.iter().any(|p| p.own.contains_key(m)));
        own.filter_map(|(g, _)| Some((g.clone(), crate::instances::colors_at(project, g, m)?.into_owned()))).collect::<BTreeMap<_, _>>()
    };
    let paints = layers.iter().map(|m| (m.to_string(), paints(m))).filter(|(_, l)| !l.is_empty()).collect();
    write_ufo(&seen, master, layers, &paints, ufo_dir)
}

fn write_ufo(project: &FontProject, master: &str, layers: &[&str], paints: &BTreeMap<String, BTreeMap<String, Vec<crate::color_paint::Part>>>, ufo_dir: &Path) -> Result<usize, String> {
    let glyphs_dir = ufo_dir.join("glyphs");
    fs::create_dir_all(&glyphs_dir).map_err(|e| format!("create ufo dirs: {}", e))?;

    // metainfo.plist
    let metainfo = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>creator</key>
  <string>org.glyphforge.studio</string>
  <key>formatVersion</key>
  <integer>3</integer>
</dict>
</plist>
"#;
    fs::write(ufo_dir.join("metainfo.plist"), metainfo).map_err(|e| e.to_string())?;

    // fontinfo.plist
    let metrics = project
        .masters
        .iter()
        .find(|m| m.name == master)
        .or_else(|| project.masters.first())
        .map(|m| m.metrics.clone())
        .unwrap_or_default();
    let none = UfoData::default();
    let kept = project.info.ufo.get(master).map_or(&none, |u| u);
    let fontinfo: String = ufo_info(project, master, &metrics, kept).iter().map(|(k, v)| format!("  <key>{}</key>\n  {}\n", xml_escape(k), v)).collect();
    let fontinfo = format!("{PLIST_HEAD}<dict>\n{fontinfo}</dict>\n</plist>\n");
    fs::write(ufo_dir.join("fontinfo.plist"), fontinfo).map_err(|e| e.to_string())?;

    // layercontents.plist
    let listed = |name: &str, folder: &str| format!("  <array>\n    <string>{}</string>\n    <string>{}</string>\n  </array>\n", xml_escape(name), xml_escape(folder));
    // Layers that are masters or sketches of this project are written from it.
    let drawn = |name: &str| layers.iter().any(|m| name == *m || name.strip_suffix(SKETCH_OF) == Some(m));
    let extra: Vec<&UfoLayer> = kept.layers.iter().filter(|l| l.folder != "glyphs" && l.folder.starts_with("glyphs.") && !drawn(&l.name) && crate::font_info::safe_path(&l.folder) && !l.folder.contains('/')).collect();
    let free = |base: String| {
        let taken = |f: &str| extra.iter().any(|l| l.folder.eq_ignore_ascii_case(f));
        if taken(&base) { (2..).map(|i| format!("{base}{i}")).find(|f| !taken(f)).unwrap_or(base) } else { base }
    };
    let home = kept.layers.iter().find(|l| l.folder == "glyphs");
    let mut layercontents = format!("{PLIST_HEAD}<array>\n{}", listed(home.map_or("public.default", |l| &l.name), "glyphs"));
    for l in home.into_iter().chain(extra.iter().copied()) {
        let dir = ufo_dir.join(&l.folder);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (file, text) in l.files.iter().filter(|f| crate::font_info::safe_path(&f.0) && !f.0.contains('/')) {
            fs::write(dir.join(file), text).map_err(|e| e.to_string())?;
        }
        if l.folder != "glyphs" {
            layercontents.push_str(&listed(&l.name, &l.folder));
        }
    }
    for (file, bytes) in kept.files.iter().filter(|f| crate::font_info::safe_path(&f.0)) {
        let path = ufo_dir.join(file);
        path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::write(&path, bytes)).map_err(|e| format!("write {}: {}", path.display(), e))?;
    }
    for (i, l) in layers.iter().enumerate() {
        let folder = free(format!("glyphs.master{}", i + 1));
        layercontents.push_str(&listed(l, &folder));
        write_glyphs(project, l, true, &ufo_dir.join(&folder))?;
        // Its sketch is a layer too, named after it.
        let back = free(format!("{}.background", folder));
        if write_sketches(project, l, &ufo_dir.join(&back))? {
            layercontents.push_str(&listed(&format!("{l}{SKETCH_OF}"), &back));
        }
    }
    let back = free("glyphs.background".to_string());
    if write_sketches(project, master, &ufo_dir.join(&back))? {
        layercontents.push_str(&listed("public.background", &back));
    }
    layercontents.push_str("</array>\n</plist>\n");
    fs::write(ufo_dir.join("layercontents.plist"), layercontents).map_err(|e| e.to_string())?;

    // groups.plist + kerning.plist use the standard UFO 3 kerning group names:
    // a class used on the left of a pair is `public.kern1.<name>`, on the right
    // `public.kern2.<name>` (a class used on both sides is written as both groups).
    let used_left: std::collections::BTreeSet<&str> = project
        .kerning_pairs
        .keys()
        .filter_map(|(l, _)| l.strip_prefix('@'))
        .collect();
    let used_right: std::collections::BTreeSet<&str> = project
        .kerning_pairs
        .keys()
        .filter_map(|(_, r)| r.strip_prefix('@'))
        .collect();
    let mut groups_xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n",
    );
    for (cname, members) in &project.kerning_classes {
        let left = used_left.contains(cname.as_str());
        let right = used_right.contains(cname.as_str());
        let mut sides = Vec::new();
        if left || (!right && !cname.starts_with("R_")) {
            sides.push("public.kern1.");
        }
        if right || (!left && cname.starts_with("R_")) {
            sides.push("public.kern2.");
        }
        for prefix in sides {
            groups_xml.push_str(&format!("  <key>{}{}</key>\n  <array>\n", prefix, xml_escape(cname)));
            for m in members {
                groups_xml.push_str(&format!("    <string>{}</string>\n", xml_escape(m)));
            }
            groups_xml.push_str("  </array>\n");
        }
    }
    for (name, members) in &kept.groups {
        let members: String = members.iter().map(|m| format!("    <string>{}</string>\n", xml_escape(m))).collect();
        groups_xml.push_str(&format!("  <key>{}</key>\n  <array>\n{}  </array>\n", xml_escape(name), members));
    }
    groups_xml.push_str("</dict>\n</plist>\n");
    fs::write(ufo_dir.join("groups.plist"), groups_xml).map_err(|e| e.to_string())?;

    // kerning.plist
    let kern_key = |key: &str, prefix: &str| match key.strip_prefix('@') {
        Some(cls) => format!("{}{}", prefix, cls),
        None => key.to_string(),
    };
    let mut grouped_kern: BTreeMap<String, Vec<(String, i32)>> = BTreeMap::new();
    for ((l, r), &val) in &project.kerning_pairs {
        grouped_kern
            .entry(kern_key(l, "public.kern1."))
            .or_default()
            .push((kern_key(r, "public.kern2."), val));
    }
    let mut kern_xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n",
    );
    for (l, pairs) in grouped_kern {
        kern_xml.push_str(&format!("  <key>{}</key>\n  <dict>\n", xml_escape(&l)));
        for (r, val) in pairs {
            kern_xml.push_str(&format!(
                "    <key>{}</key>\n    <integer>{}</integer>\n",
                xml_escape(&r),
                val
            ));
        }
        kern_xml.push_str("  </dict>\n");
    }
    kern_xml.push_str("</dict>\n</plist>\n");
    fs::write(ufo_dir.join("kerning.plist"), kern_xml).map_err(|e| e.to_string())?;

    // features.fea
    let fea = crate::fea::source_text(project, true);
    if !fea.trim().is_empty() {
        fs::write(ufo_dir.join("features.fea"), fea)
            .map_err(|e| e.to_string())?;
    }

    // lib.plist: the glyph order
    let mut lib = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n<key>public.glyphOrder</key>\n<array>\n");
    for (gname, _) in project.ordered_glyphs() {
        lib.push_str(&format!("<string>{}</string>\n", xml_escape(gname)));
    }
    lib.push_str("</array>\n");
    lib.push_str(&crate::source_colors::ufo_lib(&project.color, paints));
    if let Some(g) = project.info.grid {
        lib.push_str(&format!("<key>{}</key>\n<string>{}</string>\n", crate::grid::KEY, g.text()));
    }
    for (key, text) in [(crate::filters::FILTERS, crate::filters::to_text(&project.filters)), (crate::export::PROFILES, crate::export::to_text(&project.profiles))] {
        if !text.is_empty() {
            lib.push_str(&format!("<key>{}</key>\n<string>{}</string>\n", key, xml_escape(&text)));
        }
    }
    lib.push_str(&crate::glyph_meta::ufo_lib(project));
    kept.lib.iter().for_each(|(k, v)| lib.push_str(&format!("<key>{}</key>\n{}\n", xml_escape(k), v)));
    lib.push_str("</dict>\n</plist>\n");
    fs::write(ufo_dir.join("lib.plist"), lib).map_err(|e| e.to_string())?;

    write_glyphs(project, master, false, &glyphs_dir)
}

const PLIST_HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
"#;

/// Entries of `fontinfo.plist` that the project has a place for. All others are written back as read.
const INFO_KEYS: &[&str] = &["openTypeVheaVertTypoAscender", "openTypeVheaVertTypoDescender", "openTypeVheaVertTypoLineGap", 
    "openTypeNameDesigner", "openTypeOS2VendorID", "postscriptUnderlinePosition", "postscriptUnderlineThickness",
    "postscriptBlueValues", "postscriptOtherBlues", "postscriptStemSnapH", "postscriptStemSnapV",
    "versionMajor", "versionMinor", "openTypeNameVersion",
];
/// Entries made from the family and style name. They are only true while those stay the same.
const NAMED_KEYS: &[&str] = &[
    "postscriptFontName", "postscriptFullName", "postscriptUniqueID", "openTypeNameUniqueID", "openTypeNameCompatibleFullName",
    "openTypeNamePreferredFamilyName", "openTypeNamePreferredSubfamilyName", "openTypeNameWWSFamilyName",
    "openTypeNameWWSSubfamilyName", "styleMapFamilyName", "styleMapStyleName", "macintoshFONDName",
];

/// The version a UFO gives, if any.
fn ufo_version(tree: &Plist) -> Option<String> {
    let number = |k: &str| tree.num(k).filter(|v| *v >= 0.0).map(|v| v as u32);
    let parts = || Some(crate::font_info::version_from(number("versionMajor").or(number("versionMinor").map(|_| 0))?, number("versionMinor").unwrap_or(0)));
    tree.str("openTypeNameVersion").filter(|v| !v.trim().is_empty()).map(crate::font_info::version_text).or_else(parts)
}

fn ufo_hinting(tree: &Plist) -> crate::hints::HintSettings {
    let list = |k: &str| tree.arr(k).iter().filter_map(|v| v.as_num()).filter(|v| v.is_finite()).collect::<Vec<f32>>();
    let first = |k: &str| list(k).first().copied().unwrap_or(0.0);
    crate::hints::HintSettings::from_postscript(&list("postscriptBlueValues"), &list("postscriptOtherBlues"), first("postscriptStemSnapH"), first("postscriptStemSnapV"))
}

/// `fontinfo.plist` of a master: what the UFO had, with the project's own values over it.
fn ufo_info(project: &FontProject, master: &str, metrics: &crate::model::FontMetrics, kept: &UfoData) -> BTreeMap<String, String> {
    let same_name = kept.named == (project.family_name.clone(), master.to_string());
    let mut out: BTreeMap<String, String> = kept.info.iter().filter(|(k, _)| same_name || !NAMED_KEYS.contains(&k.as_str())).cloned().collect();
    let old = xml_plist(&format!("<dict>{}</dict>", kept.info.iter().map(|(k, v)| format!("<key>{}</key>{}", xml_escape(k), v)).collect::<String>()));
    out.retain(|k, _| !INFO_KEYS.contains(&k.as_str()) && !crate::font_info::FIELDS.iter().any(|f| f.ufo == k));

    let text = |s: &str| format!("<string>{}</string>", xml_escape(s));
    let int = |v: f32| format!("<integer>{}</integer>", v.round() as i32);
    let ints = |v: &[u16]| format!("<array>{}</array>", v.iter().map(|v| format!("<integer>{v}</integer>")).collect::<String>());
    let mut put = |k: &str, v: String| drop(out.insert(k.to_string(), v));
    let (hhea, win) = (metrics.hhea_values(), metrics.win_values());
    put("familyName", text(&project.family_name));
    put("styleName", text(master));
    for (k, v) in [
        ("unitsPerEm", metrics.upm),
        ("ascender", metrics.ascender),
        ("descender", metrics.descender),
        ("capHeight", metrics.cap_height),
        ("xHeight", metrics.x_height),
        ("openTypeOS2TypoAscender", metrics.typo_ascender),
        ("openTypeOS2TypoDescender", metrics.typo_descender),
        ("openTypeOS2TypoLineGap", metrics.typo_line_gap),
        ("openTypeHheaAscender", hhea.0),
        ("openTypeHheaDescender", hhea.1),
        ("openTypeHheaLineGap", hhea.2),
        ("openTypeOS2WinAscent", win.0),
        ("openTypeOS2WinDescent", win.1),
    ] {
        put(k, int(v));
    }
    put("italicAngle", format!("<real>{}</real>", metrics.italic_angle));
    if let Some(v) = crate::guides::ufo_info(crate::guides::of_master(project, master)) {
        put("guidelines", v);
    }
    if let Some((p, t)) = project.underline {
        put("postscriptUnderlinePosition", int(p));
        put("postscriptUnderlineThickness", int(t));
    }
    if let Some((a, d, g)) = project.vhea {
        put("openTypeVheaVertTypoAscender", int(a));
        put("openTypeVheaVertTypoDescender", int(d));
        put("openTypeVheaVertTypoLineGap", int(g));
    }
    let names = crate::font_info::name_records(project);
    for (id, v) in &names {
        let key = crate::font_info::FIELDS.iter().find(|f| f.name_id == *id).map_or("openTypeNameDesigner", |f| f.ufo);
        put(key, text(v));
    }
    let info = &project.info;
    if !info.vendor_id.is_empty() {
        put("openTypeOS2VendorID", text(&info.vendor_id));
    }
    if let Some(v) = info.fs_type {
        put("openTypeOS2Type", ints(&crate::font_info::bits(v)));
    }
    if info.typo_metrics.is_some() || info.wws {
        // Other bits stay as they were.
        let mut bits = crate::font_info::from_bits(old.arr("openTypeOS2Selection").iter().filter_map(|v| v.as_num())) & !0x180;
        bits |= (info.typo_metrics == Some(true)) as u16 * 0x80 | info.wws as u16 * 0x100;
        put("openTypeOS2Selection", ints(&crate::font_info::bits(bits)));
    }
    let at = project.masters.iter().find(|m| m.name == master).map(|m| &m.location);
    let has = |tag: &str| at.is_some_and(|l| l.contains_key(tag));
    let style = crate::ttf_compiler::Style::of(project, master);
    if has("wght") || info.weight_class.is_some() {
        put("openTypeOS2WeightClass", int(style.weight_class as f32));
    }
    if has("wdth") || info.width_class.is_some() {
        put("openTypeOS2WidthClass", int(style.width_class as f32));
    }

    // The version and the hints are written anew only when they changed.
    let mut back = |keys: &[&str]| kept.info.iter().filter(|(k, _)| keys.contains(&k.as_str())).for_each(|(k, v)| drop(out.insert(k.clone(), v.clone())));
    if ufo_version(&old).unwrap_or_else(|| "1.000".into()) == project.version {
        back(&["versionMajor", "versionMinor", "openTypeNameVersion"]);
    } else {
        let (major, minor) = crate::font_info::version_parts(&project.version);
        out.insert("versionMajor".into(), int(major as f32));
        out.insert("versionMinor".into(), int(minor as f32));
        if let Some(v) = crate::font_info::version_more(&project.version) {
            out.insert("openTypeNameVersion".into(), text(&v));
        }
    }
    let hinting = project.hinting.get(master).cloned().unwrap_or_default();
    let mut back = |keys: &[&str]| kept.info.iter().filter(|(k, _)| keys.contains(&k.as_str())).for_each(|(k, v)| drop(out.insert(k.clone(), v.clone())));
    if ufo_hinting(&old) == hinting {
        back(&["postscriptBlueValues", "postscriptOtherBlues", "postscriptStemSnapH", "postscriptStemSnapV"]);
    } else {
        // Alignment zones and standard stems set by hand, in the words of PostScript.
        let mut list = |key: &str, v: &[i16]| {
            if !v.is_empty() {
                out.insert(key.into(), format!("<array>{}</array>", v.iter().map(|v| format!("<integer>{v}</integer>")).collect::<String>()));
            }
        };
        if !hinting.zones.is_empty() {
            let (blues, other) = crate::hints::font_hints(project, master).postscript_blues();
            list("postscriptBlueValues", &blues);
            list("postscriptOtherBlues", &other);
        }
        for (key, v) in [("postscriptStemSnapH", hinting.std_h), ("postscriptStemSnapV", hinting.std_v)] {
            list(key, &[v][..(v > 0) as usize]);
        }
    }
    out
}

/// Text of a file, if there is one.
fn text_of(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

/// Balls of metaball elements in a glyph's `lib`, one element per line.
const METABALLS: &str = "glyphforge.metaballs";
/// A change offered to the designer, in a glyph's `lib` of the default source.
const PROPOSAL: &str = "glyphforge.proposal";
/// Which components of a glyph, counted from 0, do not follow anchors.
const FREE: &str = "glyphforge.freeComponents";

/// The text under a key of a glyph's `lib`.
fn lib_text(xml: &str, key: &str) -> Option<String> {
    let value = xml.split_once(&format!("<key>{}</key>", key))?.1.trim_start().strip_prefix("<string>")?;
    Some(xml_unescape(value.split_once('<')?.0))
}

/// Whether an element has balls and its outline is still what they draw.
fn balls_draw_it(e: &Element) -> bool {
    e.visible && !e.balls.is_empty() && e.offset == Pt::new(0.0, 0.0) && e.scale == Pt::new(1.0, 1.0) && e.contours == crate::metaball::outline(&e.balls)
}

/// Take the contours that these balls draw out of `contours`, as elements that can still be
/// changed. Balls whose outline was changed elsewhere are only counted.
fn take_balls(lines: &str, contours: &mut Vec<Contour>) -> (Vec<Element>, usize) {
    let (mut out, mut lost) = (Vec::new(), 0);
    for line in lines.lines().filter(|l| !l.trim().is_empty()) {
        let balls = crate::metaball::from_text(line);
        let drawn = crate::metaball::outline(&balls);
        let same = |a: &Contour, b: &Contour| a.closed == b.closed && a.nodes.len() == b.nodes.len() && a.nodes.iter().zip(&b.nodes).all(|(a, b)| a.kind == b.kind && (a.pt.x - b.pt.x).abs() < 0.01 && (a.pt.y - b.pt.y).abs() < 0.01);
        let at = (0..=contours.len().saturating_sub(drawn.len())).find(|&i| contours[i..].len() >= drawn.len() && contours[i..].iter().zip(&drawn).all(|(a, b)| same(a, b)));
        match at.filter(|_| !balls.is_empty()) {
            Some(i) => {
                contours.drain(i..i + drawn.len());
                out.push(Element { balls, ..Element::outline("Metaballs", drawn) });
            }
            None => lost += 1,
        }
    }
    (out, lost)
}

/// Proposals speak of the layers as they were in the project. Where the glyph still looks like
/// that, they are made to speak of the layers as they were read.
pub(crate) fn settle_proposals(project: &mut FontProject) {
    let look = |l: &GlyphLayer, m: &str| {
        let points = |c: &Contour| {
            let nodes = if c.closed { crate::importers::explicit_quad_midpoints(c.nodes.clone()) } else { c.nodes.clone() };
            let p: Vec<(i64, i64, bool)> = nodes.iter().map(|n| ((n.pt.x * 100.0).round() as i64, (n.pt.y * 100.0).round() as i64, n.is_on_curve())).collect();
            // A closed contour may start anywhere.
            let turns = if c.closed { p.len().max(1) } else { 1 };
            (c.closed, (0..turns).map(|i| [&p[i.min(p.len())..], &p[..i.min(p.len())]].concat()).min())
        };
        let mut all: Vec<_> = crate::ttf_compiler::resolved_layer_contours(project, l, m, 0).iter().map(points).collect();
        all.sort();
        (l.advance_width, all)
    };
    let mut done = Vec::new();
    for (name, g) in &project.glyphs {
        let Some(mut p) = g.proposal.clone() else { continue };
        p.layers.retain(|m, _| g.layers.contains_key(m));
        p.from.retain(|m, _| g.layers.contains_key(m));
        if p.from.len() == g.layers.len() && p.from.iter().all(|(m, l)| look(l, m) == look(&g.layers[m], m)) {
            p.from = g.layers.clone();
        }
        done.push((name.clone(), Some(p).filter(|p| !p.layers.is_empty())));
    }
    for (name, p) in done {
        if let Some(g) = project.glyphs.get_mut(&name) {
            g.proposal = p;
        }
    }
}

/// Which glyphs are not exported and what they are called in fonts, from `lib.plist`.
pub(crate) fn read_glyph_meta(project: &mut FontProject, ufo_dir: &Path) {
    if let Some(lib) = text_of(&ufo_dir.join("lib.plist")) {
        crate::glyph_meta::read_lib(project, &xml_plist(&lib));
    }
}

/// What the project has no place for: see [`UfoData`]. `glyphs` is filled in glyph by glyph.
fn read_ufo_data(ufo_dir: &Path, folder: &str, named: (String, String), kern_groups: &BTreeMap<String, String>) -> UfoData {
    if folder != "glyphs" {
        return UfoData { named, ..Default::default() };
    }
    let entries = |file: &str| text_of(&ufo_dir.join(file)).map_or(Vec::new(), |x| crate::font_info::plist_entries(&x));
    let ours = |k: &str| k == "public.glyphOrder" || k == crate::grid::KEY || k == crate::filters::FILTERS || k == crate::export::PROFILES || crate::source_colors::UFO_KEYS.contains(&k) || crate::glyph_meta::UFO_KEYS.contains(&k);
    let groups = text_of(&ufo_dir.join("groups.plist")).map_or(Vec::new(), |x| parse_ufo_groups(&x));
    let mut data = UfoData {
        named,
        info: entries("fontinfo.plist"),
        lib: entries("lib.plist").into_iter().filter(|(k, _)| !ours(k)).collect(),
        groups: groups.into_iter().filter(|g| !kern_groups.contains_key(&g.0)).collect(),
        ..Default::default()
    };
    let Plist::Arr(layers) = xml_plist(&text_of(&ufo_dir.join("layercontents.plist")).unwrap_or_default()) else { return data };
    for l in &layers {
        let Plist::Arr(l) = l else { continue };
        let (Some(name), Some(folder)) = (l.first().and_then(|v| v.as_str()), l.get(1).and_then(|v| v.as_str())) else { continue };
        // The background becomes the sketch.
        if name == "public.background" || !crate::font_info::safe_path(folder) || folder.contains('/') {
            continue;
        }
        let mut files: Vec<(String, String)> = Vec::new();
        for f in fs::read_dir(ufo_dir.join(folder)).into_iter().flatten().flatten() {
            let file = f.file_name().to_string_lossy().into_owned();
            if file == "layerinfo.plist" || (folder != "glyphs" && (file == "contents.plist" || file.ends_with(".glif"))) {
                files.extend(text_of(&f.path()).map(|t| (file, t)));
            }
        }
        files.sort();
        data.layers.push(UfoLayer { name: name.to_string(), folder: folder.to_string(), files });
    }
    for d in ["data", "images"] {
        read_files(ufo_dir, d, &mut data.files);
    }
    data.files.sort();
    data
}

/// Every file below `at`, by its path in the UFO. Links are not followed.
fn read_files(root: &Path, at: &str, out: &mut Vec<(String, Vec<u8>)>) {
    for f in fs::read_dir(root.join(at)).into_iter().flatten().flatten() {
        let path = format!("{}/{}", at, f.file_name().to_string_lossy());
        match f.file_type() {
            Ok(t) if t.is_dir() => read_files(root, &path, out),
            Ok(t) if t.is_file() => out.extend(fs::read(f.path()).ok().map(|d| (path, d))),
            _ => {}
        }
    }
}

/// What the layer with the sketch of a master is called after the master's own layer.
const SKETCH_OF: &str = ".background";
/// The name of the point where the hints of a glyph start to count: the first one.
const HINT_TAG: &str = "hr00";

/// The hints set by hand, as `public.postscript.hints` in a glyph's `lib`.
fn glif_hints(l: &GlyphLayer) -> String {
    let stem = |h: &crate::model::Hint| format!("              <string>{}stem {} {}</string>\n", if h.is_vertical { "v" } else { "h" }, h.position, h.width);
    let stems: String = l.hints.iter().map(stem).collect();
    format!(
        "  <lib>\n    <dict>\n      <key>public.postscript.hints</key>\n      <dict>\n        <key>formatVersion</key>\n        <string>1</string>\n        <key>hintSetList</key>\n        <array>\n          <dict>\n            <key>pointTag</key>\n            <string>{}</string>\n            <key>stems</key>\n            <array>\n{}            </array>\n          </dict>\n        </array>\n      </dict>\n    </dict>\n  </lib>\n",
        HINT_TAG, stems
    )
}

/// The hints in a glyph's `lib`, of all sets together.
fn read_glif_hints(xml: &str) -> Vec<crate::model::Hint> {
    let mut out = Vec::new();
    let Some((_, rest)) = xml.split_once("<key>public.postscript.hints</key>") else { return out };
    for t in plist_tokens(rest) {
        let PlistTok::Str(s) = t else { continue };
        let mut words = s.split_whitespace();
        let vertical = match words.next() {
            Some("hstem" | "hstem3") => false,
            Some("vstem" | "vstem3") => true,
            _ => continue,
        };
        let n: Vec<f32> = words.filter_map(|w| w.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
        for w in n.chunks_exact(2) {
            let h = crate::model::Hint::new(vertical, w[0], w[1]);
            if !out.contains(&h) {
                out.push(h);
            }
        }
    }
    out
}

/// An XML property list as a tree, with every value as text.
pub(crate) fn xml_plist(xml: &str) -> Plist {
    fn value(t: &mut std::iter::Peekable<std::vec::IntoIter<PlistTok>>, depth: u32) -> Option<Plist> {
        Some(match t.next()? {
            PlistTok::Str(s) | PlistTok::Key(s) => Plist::Str(s),
            PlistTok::Num(v) => Plist::Str(v.to_string()),
            _ if depth > 64 => return None,
            PlistTok::DictOpen => {
                let mut d = Vec::new();
                while let Some(PlistTok::Key(k)) = t.next() {
                    d.push((k, value(t, depth + 1)?));
                }
                Plist::Dict(d)
            }
            PlistTok::ArrOpen => {
                let mut a = Vec::new();
                while t.peek().is_some_and(|x| *x != PlistTok::ArrClose) {
                    a.push(value(t, depth + 1)?);
                }
                t.next();
                Plist::Arr(a)
            }
            _ => return None,
        })
    }
    value(&mut plist_tokens(xml).into_iter().peekable(), 0).unwrap_or(Plist::Arr(Vec::new()))
}

/// One `<contour>` of a `.glif` file.
fn glif_contour(c: &Contour) -> String {
    let mut out = String::new();
    let n = c.nodes.len();
    if n == 0 {
        return out;
    }
    out.push_str("    <contour>\n");
    for (i, nd) in c.nodes.iter().enumerate() {
        // The segment type of an on-curve point is given by what precedes it.
        let typ = if !nd.is_on_curve() {
            String::new()
        } else {
            let seg = if i == 0 && !c.closed {
                "move"
            } else {
                match c.nodes[(i + n - 1) % n].kind {
                    NodeKind::OffCurveCubic => "curve",
                    NodeKind::OffCurveQuad => "qcurve",
                    _ => "line",
                }
            };
            let smooth = match nd.kind {
                NodeKind::Smooth => " smooth=\"yes\"",
                NodeKind::Genius => " smooth=\"yes\" name=\"genius\"",
                _ => "",
            };
            format!(" type=\"{}\"{}", seg, smooth)
        };
        out.push_str(&format!(
            "      <point x=\"{}\" y=\"{}\"{}/>\n",
            nd.pt.x, nd.pt.y, typ
        ));
    }
    out.push_str("    </contour>\n");
    out
}

/// The sketch layers of a master as the UFO's background layer; the widths of the lines are in
/// the `lib` of each glyph.
fn write_sketches(project: &FontProject, master: &str, dir: &Path) -> Result<bool, String> {
    let drawn: Vec<(&String, &GlyphLayer)> = project.glyphs.iter().filter_map(|(n, g)| Some((n, g.layers.get(master)?))).filter(|(_, l)| !l.sketch.is_empty()).collect();
    if drawn.is_empty() {
        return Ok(false);
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut contents = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n");
    for (name, l) in drawn {
        let file = ufo_glyph_filename(name);
        contents.push_str(&format!("  <key>{}</key>\n  <string>{}</string>\n", xml_escape(name), xml_escape(&file)));
        let lines: String = l.sketch.iter().filter(|s| !s.line.nodes.is_empty()).map(|s| glif_contour(&s.line)).collect();
        let widths: Vec<String> = l.sketch.iter().filter(|s| !s.line.nodes.is_empty()).map(|s| s.width.to_string()).collect();
        let glif = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<glyph name=\"{}\" format=\"2\">\n  <advance width=\"{}\"/>\n  <outline>\n{}  </outline>\n  <lib>\n    <dict>\n      <key>{}</key>\n      <string>{}</string>\n    </dict>\n  </lib>\n</glyph>\n",
            xml_escape(name), l.advance_width, lines, SKETCH_WIDTHS, widths.join(" ")
        );
        fs::write(dir.join(&file), glif).map_err(|e| e.to_string())?;
    }
    contents.push_str("</dict>\n</plist>\n");
    fs::write(dir.join("contents.plist"), contents).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Key in a glyph's `lib`: the widths of its sketch lines.
const SKETCH_WIDTHS: &str = "glyphforge.sketchWidths";

/// Key in a glyph's `lib`: the y coordinate vertical text hangs the glyph from.
const VERTICAL_ORIGIN: &str = "public.verticalOrigin";

/// The `lib` entries of a glyph's links in a master, its formulas under the names glyphsLib uses.
fn glif_links(links: &crate::links::Links, master: &str) -> Vec<(String, String)> {
    let named = |scope: &'static str, keys: &crate::links::Keys| -> Vec<(String, String)> {
        KEY_NAMES.iter().zip(keys).filter_map(|(k, v)| Some((format!("com.schriftgestaltung.{}.{}", scope, k), v.clone()?))).collect()
    };
    let mut out = named("glyph", &links.keys);
    out.extend(links.own.get(master).into_iter().flat_map(|k| named("layer", k)));
    out.extend(links.recipe.iter().map(|r| (crate::glyphs_io::RECIPE.to_string(), r.clone())));
    out
}

const KEY_NAMES: [&str; 3] = ["leftMetricsKey", "rightMetricsKey", "widthMetricsKey"];

fn read_glif_links(xml: &str, master: &str) -> crate::links::Links {
    let mut links = crate::links::Links::default();
    if !xml.contains("MetricsKey") && !xml.contains(crate::glyphs_io::RECIPE) {
        return links;
    }
    let tokens = plist_tokens(xml);
    for w in tokens.windows(2) {
        let (PlistTok::Key(k), PlistTok::Str(v)) = (&w[0], &w[1]) else { continue };
        if k == crate::glyphs_io::RECIPE {
            links.recipe = Some(v.clone());
        }
        let Some((scope, name)) = k.strip_prefix("com.schriftgestaltung.").map(|k| k.rsplit_once('.').unwrap_or(("", k))) else { continue };
        if let Some(i) = KEY_NAMES.iter().position(|n| *n == name).filter(|_| !v.is_empty()) {
            // Older files do not say which: it is the layer's.
            let place = if scope.ends_with("glyph") { "" } else { master };
            if !scope.is_empty() || links.own.get(master).is_none_or(|k| k[i].is_none()) {
                links.set(i, place, Some(v.clone()));
            }
        }
    }
    links
}

fn read_tt_commands(xml: &str) -> crate::tt_commands::Commands {
    let key = crate::glyphs_io::TT_COMMANDS;
    let tokens = if xml.contains(key) { plist_tokens(xml) } else { Vec::new() };
    let text = tokens.windows(2).find_map(|w| match w {
        [PlistTok::Key(k), PlistTok::Str(v)] if k == key => Some(v.as_str()),
        _ => None,
    });
    crate::tt_commands::Commands::from_text(text.unwrap_or(""))
}

/// Key in a glyph's `lib`: the colour of its cell, four numbers from 0 to 1.
const MARK_COLOR: &str = "public.markColor";

fn mark_color(xml: &str) -> Option<[u8; 4]> {
    let v: Vec<f32> = xml.trim_start_matches("<string>").split('<').next()?.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    <[f32; 4]>::try_from(v).ok().map(|v| v.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8))
}

/// `contents.plist` and a `.glif` per glyph; with `own_only` only the glyphs drawn in this master.
fn write_glyphs(project: &FontProject, master: &str, own_only: bool, glyphs_dir: &Path) -> Result<usize, String> {
    fs::create_dir_all(glyphs_dir).map_err(|e| format!("create ufo dirs: {}", e))?;
    let mut contents = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n",
    );
    let mut written = 0usize;
    // The colour of a glyph comes from the default master.
    let home = project.info.ufo.get(&project.default_master_name()).or_else(|| project.info.ufo.get(master));
    let color_in = |name: &str| home?.glyphs.get(name)?.lib.iter().find(|(k, _)| k == MARK_COLOR).and_then(|(_, v)| mark_color(v));
    for (gname, glyph) in &project.glyphs {
        let Some(layer) = glyph
            .layers
            .get(master)
            .or_else(|| glyph.layers.values().next().filter(|_| !own_only))
        else {
            continue;
        };
        let fname = ufo_glyph_filename(gname);
        contents.push_str(&format!(
            "  <key>{}</key>\n  <string>{}</string>\n",
            xml_escape(gname),
            xml_escape(&fname)
        ));

        let mut glif = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<glyph name=\"{}\" format=\"2\">\n",
            xml_escape(gname)
        );
        let vertical = layer.vertical.or(glyph.vertical);
        let height = vertical.map_or(String::new(), |v| format!(" height=\"{}\"", v.0));
        glif.push_str(&format!("  <advance width=\"{}\"{}/>\n", layer.advance_width, height));
        for cp in glyph.all_unicodes() {
            glif.push_str(&format!("  <unicode hex=\"{:04X}\"/>\n", cp));
        }
        let kept = project.info.ufo.get(master).and_then(|u| u.glyphs.get(gname));
        glif.push_str(kept.map_or("", |k| &k.tags));
        layer.guides.iter().for_each(|g| glif.push_str(&format!("  {}\n", crate::guides::ufo_tag(g))));
        for anc in &layer.anchors {
            glif.push_str(&format!(
                "  <anchor x=\"{}\" y=\"{}\" name=\"{}\"/>\n",
                anc.pt.x,
                anc.pt.y,
                xml_escape(&anc.name)
            ));
        }
        // The drawing: filtered points would be filtered again when the file is read.
        // Contours kept in a component element (older projects) are written as the glyph's own.
        let outlines = layer.elements.iter().filter_map(|e| match e.component_ref {
            Some(_) if e.location.is_empty() => (!e.contours.is_empty()).then(|| Element { component_ref: None, ..e.clone() }),
            _ => Some(e.clone()),
        });
        let own = crate::effects::drawn(&GlyphLayer { elements: outlines.collect(), ..layer.clone() });
        let contours = crate::ttf_compiler::resolved_layer_contours(project, &own, master, 0);
        let parts: Vec<&Element> = layer.elements.iter().filter(|e| e.visible && e.location.is_empty() && e.component_ref.as_ref().is_some_and(|r| project.glyphs.contains_key(r))).collect();
        if !contours.is_empty() || !parts.is_empty() {
            glif.push_str("  <outline>\n");
            for e in &parts {
                let mut t = String::new();
                for (k, v, usual) in [("xScale", e.scale.x, 1.0), ("yScale", e.scale.y, 1.0), ("xOffset", e.offset.x, 0.0), ("yOffset", e.offset.y, 0.0)] {
                    if v != usual {
                        t.push_str(&format!(" {}=\"{}\"", k, v));
                    }
                }
                glif.push_str(&format!("    <component base=\"{}\"{}/>\n", xml_escape(e.component_ref.as_deref().unwrap_or("")), t));
            }
            let from = glif.len();
            contours.iter().for_each(|c| glif.push_str(&glif_contour(c)));
            if !layer.hints.is_empty() {
                // The hints count from this point on.
                if let Some(at) = glif[from..].find("/>").map(|i| from + i).filter(|&i| !glif[from..i].contains(" name=")) {
                    glif.insert_str(at, &format!(" name=\"{}\"", HINT_TAG));
                }
            }
            glif.push_str("  </outline>\n");
        }
        let mut more: Vec<(String, String)> = kept.map_or(Vec::new(), |k| k.lib.clone());
        // Links come from the project, never from what the file said before.
        more.retain(|(k, _)| k != crate::glyphs_io::RECIPE && !KEY_NAMES.iter().any(|n| k.ends_with(&format!(".{n}"))));
        more.extend(glif_links(&glyph.links, master).into_iter().map(|(k, v)| (k, format!("<string>{}</string>", xml_escape(&v)))));
        // The colour of the cell, as it was unless it was changed here.
        if color_in(gname) != glyph.mark_color {
            more.retain(|(k, _)| k != MARK_COLOR);
            more.extend(glyph.mark_color.map(|c| (MARK_COLOR.to_string(), format!("<string>{}</string>", c.map(|v| ((v as f32 / 255.0 * 1000.0).round() / 1000.0).to_string()).join(",")))));
        }
        let balls: Vec<String> = layer.elements.iter().filter(|e| balls_draw_it(e)).map(|e| crate::metaball::to_text(&e.balls)).collect();
        let mut texts = Vec::new();
        let free: Vec<String> = parts.iter().enumerate().filter(|p| p.1.free).map(|p| p.0.to_string()).collect();
        if !free.is_empty() {
            texts.push((FREE, free.join(" ")));
        }
        if !balls.is_empty() {
            texts.push((METABALLS, balls.join("\n")));
        }
        if !layer.filters.is_empty() {
            texts.push((crate::effects::KEY, crate::effects::layer_text(layer)));
        }
        let shapes = crate::shapes::file_text(layer);
        if !shapes.is_empty() {
            texts.push((crate::shapes::KEY, shapes));
        }
        if let Some(p) = glyph.proposal.as_ref().filter(|_| !own_only) {
            texts.push((PROPOSAL, crate::project_io::proposal_to_text(p)));
        }
        // Each file keeps the snapshots of its own master.
        let snapshots = crate::project_io::snapshots_to_text(glyph, Some(master));
        if !snapshots.is_empty() {
            texts.push((crate::project_io::SNAPSHOTS, snapshots));
        }
        let pictures = crate::color_fonts::pictures_text(&project.color, gname);
        if !pictures.is_empty() && !own_only {
            texts.push((crate::color_fonts::PICTURES, pictures));
        }
        let commands = crate::tt_commands::file_text(project, glyph, master);
        if !commands.is_empty() {
            texts.push((crate::glyphs_io::TT_COMMANDS, commands));
        }
        more.retain(|(k, _)| k != METABALLS && k != crate::effects::KEY && k != crate::shapes::KEY && k != PROPOSAL && k != FREE && k != crate::glyphs_io::TT_COMMANDS && k != crate::filters::TAGS && k != crate::project_io::SNAPSHOTS && k != crate::color_fonts::PICTURES);
        if !glyph.tags.is_empty() {
            more.push((crate::filters::TAGS.to_string(), format!("<array>{}</array>", glyph.tags.iter().map(|t| format!("<string>{}</string>", xml_escape(t))).collect::<String>())));
        }
        more.extend(texts.into_iter().map(|(k, v)| (k.to_string(), format!("<string>{}</string>", xml_escape(&v)))));
        if !layer.hints.is_empty() || vertical.is_some() || !more.is_empty() {
            let mut lib = if layer.hints.is_empty() { "  <lib>\n    <dict>\n    </dict>\n  </lib>\n".to_string() } else { glif_hints(layer) };
            if let (Some(v), Some(at)) = (vertical, lib.rfind("</dict>")) {
                let at = lib[..at].rfind('\n').map_or(at, |n| n + 1);
                lib.insert_str(at, &format!("      <key>{}</key>\n      <integer>{}</integer>\n", VERTICAL_ORIGIN, v.1.round()));
            }
            if let Some(at) = lib.rfind("</dict>") {
                let at = lib[..at].rfind('\n').map_or(at, |n| n + 1);
                lib.insert_str(at, &more.iter().map(|(k, v)| format!("      <key>{}</key>\n      {}\n", xml_escape(k), v)).collect::<String>());
            }
            glif.push_str(&lib);
        }
        glif.push_str("</glyph>\n");
        fs::write(glyphs_dir.join(&fname), glif).map_err(|e| e.to_string())?;
        written += 1;
    }
    contents.push_str("</dict>\n</plist>\n");
    fs::write(glyphs_dir.join("contents.plist"), contents).map_err(|e| e.to_string())?;
    Ok(written)
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub(crate) fn extract_xml_attr(line: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pat = format!(" {}={}", attr, quote);
        if let Some(pos) = line.find(&pat) {
            let start = pos + pat.len();
            let end = line[start..].find(quote)? + start;
            return Some(xml_unescape(&line[start..end]));
        }
    }
    None
}

/// The pieces of an XML property list that fontinfo / groups / kerning use.
#[derive(Debug, Clone, PartialEq)]
enum PlistTok {
    Key(String),
    Str(String),
    Num(f64),
    DictOpen,
    DictClose,
    ArrOpen,
    ArrClose,
}

fn plist_tokens(xml: &str) -> Vec<PlistTok> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let tag = rest[..gt].trim();
        rest = &rest[gt + 1..];
        let mut body = |name: &str| -> Option<String> {
            let close = format!("</{}>", name);
            let end = rest.find(&close)?;
            let text = xml_unescape(rest[..end].trim());
            rest = &rest[end + close.len()..];
            Some(text)
        };
        match tag {
            "dict" => out.push(PlistTok::DictOpen),
            "/dict" => out.push(PlistTok::DictClose),
            "array" => out.push(PlistTok::ArrOpen),
            "/array" => out.push(PlistTok::ArrClose),
            "dict/" => {
                out.push(PlistTok::DictOpen);
                out.push(PlistTok::DictClose);
            }
            "array/" => {
                out.push(PlistTok::ArrOpen);
                out.push(PlistTok::ArrClose);
            }
            "key" => out.extend(body("key").map(PlistTok::Key)),
            "string" => out.extend(body("string").map(PlistTok::Str)),
            "string/" => out.push(PlistTok::Str(String::new())),
            "true/" | "false/" => out.push(PlistTok::Str(tag.trim_end_matches('/').to_string())),
            "date" | "data" => out.extend(body(tag).map(PlistTok::Str)),
            "integer" => out.extend(body("integer").and_then(|t| t.parse().ok()).map(PlistTok::Num)),
            "real" => out.extend(body("real").and_then(|t| t.parse().ok()).map(PlistTok::Num)),
            _ => {}
        }
    }
    out
}

/// `groups.plist` -> `(group name, members)` in file order.
fn parse_ufo_groups(xml: &str) -> Vec<(String, Vec<String>)> {
    let toks = plist_tokens(xml);
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut depth = 0usize;
    let mut in_array = false;
    for t in toks {
        match t {
            PlistTok::DictOpen => depth += 1,
            PlistTok::DictClose => depth = depth.saturating_sub(1),
            PlistTok::Key(k) if depth == 1 && !in_array => out.push((k, Vec::new())),
            PlistTok::ArrOpen => in_array = true,
            PlistTok::ArrClose => in_array = false,
            PlistTok::Str(m) if in_array => {
                if let Some(last) = out.last_mut() {
                    last.1.push(m);
                }
            }
            _ => {}
        }
    }
    out
}

/// `kerning.plist` -> `(first, second, value)`.
fn parse_ufo_kerning(xml: &str) -> Vec<(String, String, f64)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut first = String::new();
    let mut second = String::new();
    for t in plist_tokens(xml) {
        match t {
            PlistTok::DictOpen => depth += 1,
            PlistTok::DictClose => depth = depth.saturating_sub(1),
            PlistTok::Key(k) if depth == 1 => first = k,
            PlistTok::Key(k) if depth == 2 => second = k,
            PlistTok::Num(v) if depth == 2 => out.push((first.clone(), second.clone(), v)),
            _ => {}
        }
    }
    out
}

/// Import a **UFO v3** (`.ufo`) directory into a `FontProject` with one master (named after
/// the UFO's style): glyph outlines, anchors, all code points, vertical metrics,
/// `groups.plist` kerning classes, `kerning.plist` pairs and `features.fea`.
pub fn import_ufo_v3(ufo_dir: &Path) -> Result<FontProject, String> {
    let mut project = import_ufo_layer(ufo_dir, "glyphs")?;
    settle_proposals(&mut project);
    read_glyph_meta(&mut project, ufo_dir);
    Ok(project)
}

/// Folder of a named layer; `None` for the default layer, which a source may name too.
pub(crate) fn ufo_layer_folder(ufo_dir: &Path, layer: &str) -> Result<Option<String>, String> {
    if !ufo_dir.is_dir() {
        return Err(format!("the source {} is missing", ufo_dir.display()));
    }
    let xml = fs::read_to_string(ufo_dir.join("layercontents.plist")).unwrap_or_default();
    let words: Vec<String> = plist_tokens(&xml).into_iter().filter_map(|t| if let PlistTok::Str(s) = t { Some(s) } else { None }).collect();
    let folder = words.chunks_exact(2).find(|w| w[0] == layer).map(|w| w[1].clone());
    match folder {
        Some(f) if f == "glyphs" => Ok(None),
        // The name of a folder inside the UFO, never a path out of it.
        Some(f) if f.starts_with("glyphs.") && !f.contains(['/', '\\']) => Ok(Some(f)),
        _ => Err(format!("{} has no layer `{}`", ufo_dir.display(), layer)),
    }
}

fn ufo_layer_name(ufo_dir: &Path, folder: &str) -> Option<String> {
    let Plist::Arr(list) = xml_plist(&fs::read_to_string(ufo_dir.join("layercontents.plist")).ok()?) else { return None };
    let pair = |v: &Plist| if let Plist::Arr(v) = v { Some((v.first()?.as_str()?.to_string(), v.get(1)?.as_str()?.to_string())) } else { None };
    list.iter().filter_map(pair).find(|(_, f)| f == folder).map(|(n, _)| n)
}

/// Read the glyphs of one layer folder, with the info of the whole UFO.
pub(crate) fn import_ufo_layer(ufo_dir: &Path, folder: &str) -> Result<FontProject, String> {
    let mut p = read_ufo_layer(ufo_dir, folder)?;
    // The background layer belongs to the default one: it becomes the sketch. A layer that is a
    // master has one named after it.
    let back = if folder == "glyphs" { "public.background".to_string() } else { ufo_layer_name(ufo_dir, folder).unwrap_or_default() + SKETCH_OF };
    let back = ufo_layer_folder(ufo_dir, &back).ok().flatten().and_then(|f| read_ufo_layer(ufo_dir, &f).ok());
    for (name, g) in back.into_iter().flat_map(|b| b.glyphs) {
        let (Some(to), Some(from)) = (p.glyphs.get_mut(&name).and_then(|g| g.layers.values_mut().next()), g.layers.into_values().next()) else { continue };
        let thin = from.elements.into_iter().flat_map(|e| e.contours).map(|line| Stroke { line, width: 0.0 });
        to.sketch = if from.sketch.is_empty() { thin.collect() } else { from.sketch };
    }
    Ok(p)
}

fn read_ufo_layer(ufo_dir: &Path, folder: &str) -> Result<FontProject, String> {
    let glyphs_dir = ufo_dir.join(folder);
    if !glyphs_dir.is_dir() {
        return Err(format!("Invalid UFO: missing glyphs/ in {:?}", ufo_dir));
    }

    let mut family = "Imported UFO".to_string();
    let mut style = "Regular".to_string();
    let mut designer = String::new();
    let mut info_nums: BTreeMap<String, f32> = BTreeMap::new();
    let mut hinting = crate::hints::HintSettings::default();
    let mut tree = Plist::Dict(Vec::new());
    if let Ok(fi) = fs::read_to_string(ufo_dir.join("fontinfo.plist")) {
        tree = xml_plist(&fi);
        hinting = ufo_hinting(&tree);
        let toks = plist_tokens(&fi);
        for w in toks.windows(2) {
            match (&w[0], &w[1]) {
                (PlistTok::Key(k), PlistTok::Str(v)) if k == "familyName" => family = v.clone(),
                (PlistTok::Key(k), PlistTok::Str(v)) if k == "styleName" => style = v.clone(),
                (PlistTok::Key(k), PlistTok::Str(v)) if k == "openTypeNameDesigner" => {
                    designer = v.clone()
                }
                (PlistTok::Key(k), PlistTok::Num(v)) => {
                    info_nums.insert(k.clone(), *v as f32);
                }
                _ => {}
            }
        }
    }
    let info = |key: &str| info_nums.get(key).copied();
    let upm = info("unitsPerEm").unwrap_or(1000.0);
    let ascender = info("ascender").unwrap_or((upm * 0.8).round());
    let descender = info("descender").unwrap_or(-(upm * 0.2).round());
    let typo_line_gap = info("openTypeOS2TypoLineGap").unwrap_or(((upm * 1.2).trunc() - ascender + descender).max(0.0));
    let metrics = crate::model::FontMetrics {
        upm,
        ascender,
        descender,
        cap_height: info("capHeight").unwrap_or((upm * 0.7).round()),
        x_height: info("xHeight").unwrap_or((upm * 0.5).round()),
        italic_angle: info("italicAngle").unwrap_or(0.0),
        typo_ascender: info("openTypeOS2TypoAscender").unwrap_or(ascender),
        typo_descender: info("openTypeOS2TypoDescender").unwrap_or(descender),
        typo_line_gap,
        hhea_ascender: info("openTypeHheaAscender").or(Some(ascender + typo_line_gap)),
        hhea_descender: info("openTypeHheaDescender").or(Some(descender)),
        hhea_line_gap: info("openTypeHheaLineGap").or(Some(0.0)),
        win_ascent: info("openTypeOS2WinAscent").or(Some(ascender + typo_line_gap)),
        win_descent: info("openTypeOS2WinDescent").or(Some(descender.abs())),
    };

    let mut project = FontProject::new(family);
    project.font_guides.clear();
    project.designer = designer; // only what the file says
    if let Some(v) = ufo_version(&tree) {
        project.version = v;
    }
    for f in crate::font_info::FIELDS {
        project.info.set_name(f.name_id, tree.str(f.ufo).unwrap_or(""));
    }
    project.info.set_vendor(tree.str("openTypeOS2VendorID").unwrap_or(""));
    let bits = |k: &str| tree.get(k).map(|_| crate::font_info::from_bits(tree.arr(k).iter().filter_map(|v| v.as_num())));
    project.info.fs_type = bits("openTypeOS2Type");
    project.info.typo_metrics = bits("openTypeOS2Selection").map(|b| b & 0x80 != 0);
    project.info.wws = bits("openTypeOS2Selection").is_some_and(|b| b & 0x100 != 0);
    let class = |k: &str| tree.num(k).filter(|v| (1.0..=1000.0).contains(v)).map(|v| v as u16);
    (project.info.weight_class, project.info.width_class) = (class("openTypeOS2WeightClass"), class("openTypeOS2WidthClass").filter(|v| *v < 10));
    project.set_single_master(&style, info("openTypeOS2WeightClass").unwrap_or(400.0), metrics.clone());

    if !hinting.is_empty() {
        project.hinting.insert(style.clone(), hinting);
    }
    if let Ok(fea) = fs::read_to_string(ufo_dir.join("features.fea")) {
        project.opentype_fea = fea;
    }
    if let Ok(lib) = fs::read_to_string(ufo_dir.join("lib.plist")) {
        if let Some((_, order)) = parse_ufo_groups(&lib).into_iter().find(|(k, _)| k == "public.glyphOrder") {
            project.glyph_order = order;
        }
        let lib = xml_plist(&lib);
        project.info.grid = lib.get(crate::grid::KEY).and_then(|v| v.as_str()).and_then(crate::grid::parse);
        project.color = crate::source_colors::read_ufo_lib(&lib);
        project.filters = crate::filters::from_text(lib.str(crate::filters::FILTERS).unwrap_or(""));
        project.profiles = crate::export::from_text(lib.str(crate::export::PROFILES).unwrap_or(""), &mut project.notes);
    }

    // groups.plist: `public.kern1.X` / `public.kern2.X` become kerning class `X`
    // (kept apart as `X.kern2` only when both exist with different members).
    let groups = fs::read_to_string(ufo_dir.join("groups.plist"))
        .map(|xml| parse_ufo_groups(&xml))
        .unwrap_or_default();
    // UFO 2 has no names for kerning groups: there they are the ones that kerning uses.
    let kerning = text_of(&ufo_dir.join("kerning.plist")).map_or(Vec::new(), |xml| parse_ufo_kerning(&xml));
    let used: std::collections::BTreeSet<&str> = kerning.iter().flat_map(|k| [k.0.as_str(), k.1.as_str()]).collect();
    let mut group_to_class: BTreeMap<String, String> = BTreeMap::new();
    for (gname, members) in groups.iter().filter(|g| g.0.starts_with("public.kern") || used.contains(g.0.as_str())) {
        let base = gname
            .strip_prefix("public.kern1.")
            .or_else(|| gname.strip_prefix("public.kern2."))
            .unwrap_or(gname);
        let class = match project.kerning_classes.get(base) {
            Some(existing) if existing != members => format!("{}.kern2", base),
            _ => base.to_string(),
        };
        project.kerning_classes.insert(class.clone(), members.clone());
        group_to_class.insert(gname.clone(), class);
    }
    {
        let key = |k: &str| -> String {
            match group_to_class.get(k) {
                Some(class) => format!("@{}", class),
                None => k.to_string(),
            }
        };
        for (first, second, value) in &kerning {
            project.kerning_pairs.insert((key(first), key(second)), value.round() as i32);
        }
    }

    let mut kept = read_ufo_data(ufo_dir, folder, (project.family_name.clone(), style.clone()), &group_to_class);
    project.font_guides = crate::guides::take_info(&mut kept.info);
    project.underline = info("postscriptUnderlinePosition").zip(info("postscriptUnderlineThickness"));

    project.vhea = FontProject::vhea_from(upm, ["Ascender", "Descender", "LineGap"].map(|k| info(&format!("openTypeVheaVertTypo{k}"))));

    // Files that contents.plist does not name are leftovers of deleted glyphs.
    // Its names win over the ones inside the files.
    let listed: Option<BTreeMap<String, String>> = fs::read_to_string(glyphs_dir.join("contents.plist")).ok().map(|xml| {
        let t = plist_tokens(&xml);
        t.windows(2).filter_map(|w| if let (PlistTok::Key(k), PlistTok::Str(f)) = (&w[0], &w[1]) { Some((f.clone(), k.clone())) } else { None }).collect()
    });
    // Turned or slanted components: glyph, part and its transform, drawn as outlines below.
    let mut turned: Vec<(String, String, [f32; 6])> = Vec::new();
    let entries = fs::read_dir(&glyphs_dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        let known = listed.as_ref().map(|l| path.file_name().and_then(|n| l.get(n.to_string_lossy().as_ref())));
        if known == Some(None) {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("glif") {
            continue;
        }
        let Ok(xml) = fs::read_to_string(&path) else {
            continue;
        };
        let mut gname = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unnamed")
            .to_string();
        let mut adv = 0.0f32;
        let mut height = None;
        let mut unicodes: Vec<u32> = Vec::new();
        let mut anchors = Vec::new();
        let mut contours = Vec::new();
        // (point, segment type, smooth, genius)
        let mut cur_points: Option<Vec<(Pt, Option<String>, bool, bool)>> = None;

        let mut parts: Vec<Element> = Vec::new();
        // Tag by tag, whatever the line breaks.
        for raw in xml.split('<').skip(1) {
            let Some(end) = raw.find('>') else { continue };
            let line = format!("<{}>", raw[..end].split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(" /"));
            let line = line.replace(" =", "=").replace("= ", "=");
            let line = line.as_str();
            if line.starts_with("<component ") {
                let v = |k: &str, usual: f32| extract_xml_attr(line, k).and_then(|s| s.parse::<f32>().ok()).unwrap_or(usual);
                let Some(base) = extract_xml_attr(line, "base") else { continue };
                let (xy, yx) = (v("xyScale", 0.0), v("yxScale", 0.0));
                let (scale, at) = (Pt::new(v("xScale", 1.0), v("yScale", 1.0)), Pt::new(v("xOffset", 0.0), v("yOffset", 0.0)));
                if xy != 0.0 || yx != 0.0 {
                    turned.push((gname.clone(), base, [scale.x, xy, yx, scale.y, at.x, at.y]));
                } else {
                    parts.push(Element { scale, ..Element::component(base.clone(), base, at) });
                }
            } else if line.starts_with("<glyph ") {
                if let Some(n) = known.flatten().cloned().or_else(|| extract_xml_attr(line, "name")) {
                    gname = n;
                }
            } else if line.starts_with("<advance ") {
                if let Some(w) = extract_xml_attr(line, "width").and_then(|s| s.parse::<f32>().ok()) {
                    adv = w;
                }
                height = extract_xml_attr(line, "height").and_then(|s| s.parse::<f32>().ok());
            } else if line.starts_with("<unicode ") {
                if let Some(cp) = extract_xml_attr(line, "hex").and_then(|h| u32::from_str_radix(&h, 16).ok()) {
                    if !unicodes.contains(&cp) {
                        unicodes.push(cp);
                    }
                }
            } else if line.starts_with("<anchor ") {
                if let (Some(ax), Some(ay), Some(an)) = (
                    extract_xml_attr(line, "x").and_then(|s| s.parse::<f32>().ok()),
                    extract_xml_attr(line, "y").and_then(|s| s.parse::<f32>().ok()),
                    extract_xml_attr(line, "name"),
                ) {
                    anchors.push(Anchor { name: an, pt: Pt::new(ax, ay) });
                }
            } else if line.starts_with("<contour") && !line.ends_with("/>") {
                cur_points = Some(Vec::new());
            } else if line == "</contour>" {
                if let Some(points) = cur_points.take() {
                    if let Some(c) = ufo_points_to_contour(points) {
                        contours.push(c);
                    }
                }
            } else if line.starts_with("<point ") {
                if let (Some(px), Some(py)) = (
                    extract_xml_attr(line, "x").and_then(|s| s.parse::<f32>().ok()),
                    extract_xml_attr(line, "y").and_then(|s| s.parse::<f32>().ok()),
                ) {
                    if let Some(ref mut pts) = cur_points {
                        pts.push((
                            Pt::new(px, py),
                            extract_xml_attr(line, "type").filter(|t| t != "offcurve"),
                            extract_xml_attr(line, "smooth").as_deref() == Some("yes"),
                            extract_xml_attr(line, "name").as_deref() == Some("genius"),
                        ));
                    }
                }
            }
        }

        let mut glyph = Glyph::new(gname.clone(), unicodes.first().copied());
        if let Some(text) = lib_text(&xml, PROPOSAL) {
            match crate::project_io::proposal_from_text(&text) {
                Ok(p) => glyph.proposal = Some(Box::new(p)),
                Err(e) => project.notes.push(format!("the proposal for {} cannot be read: {}", gname, e)),
            }
        }
        let origin = xml.split_once(VERTICAL_ORIGIN).and_then(|(_, t)| t.split_once("</key>")?.1.split_once('>')?.1.split_once('<')?.0.trim().parse::<f32>().ok());
        if height.is_some() || origin.is_some() {
            glyph.vertical = Some((height.unwrap_or(metrics.ascender - metrics.descender), origin.unwrap_or(metrics.ascender)));
        }
        glyph.extra_unicodes = unicodes.iter().skip(1).copied().collect();
        let widths = xml.split_once(SKETCH_WIDTHS).and_then(|(_, t)| t.split_once("<string>")?.1.split_once('<')).map_or("", |t| t.0);
        let widths = widths.split_whitespace().filter_map(|w| w.parse().ok()).filter(|w: &f32| w.is_finite() && *w >= 0.0);
        let sketch = contours.iter().cloned().zip(widths).map(|(line, width)| Stroke { line, width }).collect();
        let (balls, lost) = take_balls(&lib_text(&xml, METABALLS).unwrap_or_default(), &mut contours);
        if lost > 0 {
            project.notes.push(format!("{}: its metaball outline was changed since; it is kept as a plain outline", gname));
        }
        for i in lib_text(&xml, FREE).unwrap_or_default().split_whitespace().filter_map(|i| i.parse::<usize>().ok()) {
            if let Some(e) = parts.get_mut(i) {
                e.free = true;
            }
        }
        parts.splice(0..0, balls);
        let mut layer = GlyphLayer::new(
            style.clone(),
            adv,
            if contours.is_empty() && !parts.is_empty() { Vec::new() } else { vec![Element::outline("UFO Outlines", contours)] },
        );
        layer.elements.extend(parts);
        if !crate::shapes::restore(&mut layer, &lib_text(&xml, crate::shapes::KEY).unwrap_or_default()) {
            project.notes.push(format!("{}: its drawing was changed since, so its list of shapes is new", gname));
        }
        layer.anchors = anchors;
        layer.sketch = sketch;
        layer.hints = read_glif_hints(&xml);
        if crate::effects::set_layer_text(&mut layer, &lib_text(&xml, crate::effects::KEY).unwrap_or_default()) > 0 {
            project.notes.push(format!("{}: some of its live filters could not be read", gname));
        }
        let mut data = crate::font_info::glif_data(&xml, &["public.postscript.hints", SKETCH_WIDTHS, VERTICAL_ORIGIN]);
        glyph.mark_color = data.lib.iter().find(|(k, _)| k == MARK_COLOR).and_then(|(_, v)| mark_color(v));
        if let Some((_, v)) = data.lib.iter().find(|(k, _)| k == crate::filters::TAGS) {
            glyph.tags = if let Plist::Arr(t) = xml_plist(v) { t.iter().filter_map(|t| t.as_str().map(String::from)).collect() } else { Vec::new() };
        }
        if let Some(text) = lib_text(&xml, crate::project_io::SNAPSHOTS) {
            glyph.snapshots = crate::project_io::snapshots_from_text(&gname, &text, &mut project.notes);
            glyph.snapshots.iter_mut().for_each(|s| s.layer.master_name = style.clone());
        }
        if let Some(text) = lib_text(&xml, crate::color_fonts::PICTURES) {
            crate::color_fonts::read_pictures(&mut project.color, &gname, &text);
        }
        data.lib.retain(|(k, _)| k != crate::project_io::SNAPSHOTS && k != crate::color_fonts::PICTURES);
        layer.guides = crate::guides::take_tags(&mut data.tags);
        if data != Default::default() {
            kept.glyphs.insert(gname.clone(), data);
        }
        glyph.layers.insert(style.clone(), layer);
        glyph.links = read_glif_links(&xml, &style);
        glyph.tt_commands = read_tt_commands(&xml);
        project.glyphs.insert(gname, glyph);
    }
    for (name, part, m) in turned {
        let Some(l) = project.glyphs.get(&part).and_then(|g| g.layers.get(&style)) else { continue };
        let drawn = crate::ttf_compiler::resolved_layer_contours(&project, l, &style, 1).iter().map(|c| crate::importers::transform_contour(c, &m)).collect();
        if let Some(l) = project.glyphs.get_mut(&name).and_then(|g| g.layers.get_mut(&style)) {
            l.elements.push(Element::outline(part, drawn));
        }
    }
    project.info.ufo.insert(style, kept.into());

    Ok(project)
}

/// GLIF points -> contour. Off-curve points are cubic handles before a `curve` point and
/// quadratic control points before a `qcurve` point; a leading `move` marks an open contour.
fn ufo_points_to_contour(mut points: Vec<(Pt, Option<String>, bool, bool)>) -> Option<Contour> {
    if points.is_empty() {
        return None;
    }
    let closed = points[0].1.as_deref() != Some("move");
    if closed {
        if let Some(first_on) = points.iter().position(|p| p.1.is_some()) {
            points.rotate_left(first_on);
        }
    }
    let n = points.len();
    let all_off = points.iter().all(|p| p.1.is_none());
    let mut nodes = Vec::with_capacity(n);
    for i in 0..n {
        let (p, typ, smooth, genius) = &points[i];
        let kind = match typ {
            Some(_) if *genius => NodeKind::Genius,
            Some(_) if *smooth => NodeKind::Smooth,
            Some(_) => NodeKind::Corner,
            None => {
                // Look ahead (cyclically) to the on-curve point that ends this segment.
                let next_on = (1..=n).map(|k| &points[(i + k) % n]).find(|q| q.1.is_some());
                match next_on.and_then(|q| q.1.as_deref()) {
                    Some("qcurve") => NodeKind::OffCurveQuad,
                    Some(_) => NodeKind::OffCurveCubic,
                    None => NodeKind::OffCurveQuad, // no on-curve at all: TrueType-style
                }
            }
        };
        nodes.push(Node { pt: *p, kind, selected: false, name: None });
    }
    if closed || all_off {
        nodes = crate::importers::explicit_quad_midpoints(nodes);
    }
    Some(Contour::new(nodes, closed))
}

// =============================================================================
// 2. Pure-Rust Glyphs 3 `.glyphspackage` Export & Import
// =============================================================================

/// Open any supported font or source file, chosen by its extension.
pub fn open_any(path: &Path) -> Result<FontProject, String> {
    // `fonts.ttc#2` opens the third font of a collection.
    let whole = path.to_string_lossy().to_string();
    if let Some((file, number)) = whole.rsplit_once('#').filter(|(f, _)| [".ttc", ".otc"].iter().any(|e| f.to_ascii_lowercase().ends_with(e))) {
        let data = fs::read(file).map_err(|e| e.to_string())?;
        let number = number.parse().map_err(|_| format!("`{number}` is not a font number"))?;
        return crate::importers::import_ttf_bytes(&crate::importers::collection_face(&data, number)?);
    }
    let lower = whole.to_ascii_lowercase();
    let ext = lower.trim_end_matches('/').rsplit('.').next().unwrap_or("").to_string();
    let mut project = match ext.as_str() {
        "gforge" => crate::project_io::load_project(path),
        "vfj" => crate::importers::import_vfj_json(&fs::read_to_string(path).map_err(|e| e.to_string())?),
        "ttf" | "otf" | "woff" | "woff2" | "ttc" | "otc" => crate::importers::import_ttf_bytes(&fs::read(path).map_err(|e| e.to_string())?),
        "pfb" | "pfa" => crate::postscript::import_type1(path),
        "ufo" => import_ufo_v3(path),
        "glyphspackage" => crate::glyphs_io::import_glyphspackage(path),
        "glyphs" => crate::glyphs_io::import_glyphs_file(path),
        "designspace" => crate::designspace_io::import_designspace(path),
        "fontra" => crate::fontra_io::import_fontra(path),
        _ => Err(format!("Unsupported file format: {}", path.display())),
    }?;
    if !matches!(ext.as_str(), "gforge" | "ttf" | "otf" | "woff" | "woff2" | "ttc" | "otc") {
        // A mistake in the feature code must not keep the font from opening.
        crate::fea::adopt_from(&mut project, path, None);
    }
    Ok(project)
}

/// Save a source format chosen by extension. `Ok(None)` means the extension is not a
/// source format handled here (the caller then saves the native project).
pub fn save_source(project: &FontProject, master: &str, path: &Path) -> Result<Option<usize>, String> {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    let ext = lower.trim_end_matches('/').rsplit('.').next().unwrap_or("").to_string();
    Ok(Some(match ext.as_str() {
        "ufo" => export_ufo_v3(project, master, path)?,
        "glyphspackage" => crate::glyphs_io::export_glyphspackage(project, path)?,
        "glyphs" => crate::glyphs_io::export_glyphs_file(project, path)?,
        "designspace" => crate::designspace_io::export_designspace(project, path)?,
        "fontra" => crate::fontra_io::export_fontra(project, path)?,
        "pfb" | "pfa" => {
            crate::postscript::export_type1(project, master, path)?;
            project.glyphs.len()
        }
        _ => return Ok(None),
    }))
}

/// What a source file cannot hold of this font, though `.gforge` can.
pub fn source_warning(project: &FontProject) -> Option<&'static str> {
    project.avar2.as_ref().map(|_| "the way the axes move each other (`avar` version 2) is kept in .gforge only")
}

/// Data that FontLab files have no place for, and in how many glyphs it is (1 for the font's own).
const NOT_IN_VFJ: [(&str, fn(&FontProject) -> usize); 16] = [
    ("hidden or locked shapes", |p| p.glyphs.values().filter(|g| g.layers.values().any(|l| l.elements.iter().any(|e| !e.visible || e.locked))).count()),
    ("live filters (the drawing stays)", |p| p.glyphs.values().filter(|g| g.layers.values().any(crate::effects::has_filters)).count()),
    ("tags", |p| p.glyphs.values().filter(|g| !g.tags.is_empty()).count()),
    ("label colours", |p| p.glyphs.values().filter(|g| g.mark_color.is_some()).count()),
    ("proposals", |p| p.glyphs.values().filter(|g| g.proposal.is_some()).count()),
    ("links and recipes", |p| p.glyphs.values().filter(|g| !g.links.is_empty()).count()),
    ("TrueType hint commands", |p| p.glyphs.values().filter(|g| !g.tt_commands.is_empty()).count()),
    ("TrueType instructions", |p| p.glyphs.values().filter(|g| g.instructions.is_some()).count()),
    ("metaballs (the outline stays)", |p| p.glyphs.values().filter(|g| g.layers.values().any(|l| l.elements.iter().any(|e| !e.balls.is_empty()))).count()),
    ("sketches", |p| p.glyphs.values().filter(|g| g.layers.values().any(|l| !l.sketch.is_empty())).count()),
    ("stem hints", |p| p.glyphs.values().filter(|g| g.layers.values().any(|l| !l.hints.is_empty())).count()),
    ("glyph swaps", |p| p.glyphs.values().filter(|g| g.layers.values().any(|l| !l.bracket_layers.is_empty())).count()),
    ("colour layers", |p| p.color.layers.len()),
    ("saved filters", |p| p.filters.len()),
    ("export profiles", |p| p.profiles.len()),
    ("design grid", |p| p.info.grid.is_some() as usize),
];

/// What the project has and a source format chosen by extension does not keep.
pub fn not_kept(project: &FontProject, path: &Path) -> Vec<String> {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    let ext = lower.trim_end_matches('/').rsplit('.').next().unwrap_or("").to_string();
    let layers = || project.glyphs.values().flat_map(|g| g.layers.values());
    let glyphs = |what: &str, n: usize| (n > 0).then(|| format!("{} of {} glyph(s)", what, n));
    let of = |f: fn(&GlyphLayer) -> bool| project.glyphs.values().filter(|g| g.layers.values().any(f)).count();
    let mut out = crate::smart::not_kept(project, &ext);
    if matches!(ext.as_str(), "glyphs" | "glyphspackage" | "fontra") {
        out.extend(glyphs("proposals", project.glyphs.values().filter(|g| g.proposal.is_some()).count()));
        out.extend(glyphs("label colours", project.glyphs.values().filter(|g| g.mark_color.is_some()).count()));
        out.extend(glyphs("metaballs (the outline stays)", of(|l| l.elements.iter().any(|e| !e.balls.is_empty()))));
    }
    if ext == "vfj" {
        out.extend(NOT_IN_VFJ.iter().map(|(what, count)| (what, count(project))).filter(|n| n.1 > 0).map(|(what, n)| match *what {
            "design grid" => "the design grid".to_string(),
            "saved filters" | "export profiles" => format!("{} {}", n, what),
            _ => format!("{} of {} glyph(s)", what, n),
        }));
    }
    if matches!(ext.as_str(), "vfj" | "fontra") {
        out.extend(glyphs("components that do not follow anchors", of(|l| l.elements.iter().any(|e| e.free))));
    }
    if ext == "fontra" {
        out.extend(glyphs("sketches", of(|l| !l.sketch.is_empty())));
        out.extend(glyphs("hints", of(|l| !l.hints.is_empty())));
    }
    if matches!(ext.as_str(), "ufo" | "designspace") {
        out.extend(glyphs("metaballs whose outline was edited (the outline stays)", of(|l| l.elements.iter().any(|e| !e.balls.is_empty() && !balls_draw_it(e)))));
    }
    if ext == "ufo" {
        let full = project.masters.iter().filter(|m| !m.partial).count();
        out.extend((full > 1).then(|| format!("the other {} master(s): save as .designspace for all", full - 1)));
        out.extend((!project.instances.is_empty()).then(|| format!("{} named instance(s)", project.instances.len())));
        out.extend(layers().any(|l| !l.bracket_layers.is_empty()).then(|| "glyph swaps".to_string()));
    }
    out
}

/// Export every master as a **Glyphs 3 `.glyphspackage`** folder (see [`crate::glyphs_io`]).
pub fn export_glyphspackage(project: &FontProject, _master: &str, pkg_dir: &Path) -> Result<usize, String> {
    crate::glyphs_io::export_glyphspackage(project, pkg_dir)
}

/// Import a **Glyphs `.glyphspackage`** folder into a `FontProject`.
pub fn import_glyphspackage(pkg_dir: &Path) -> Result<FontProject, String> {
    crate::glyphs_io::import_glyphspackage(pkg_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("glyphforge-formats-io-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_vfj_export_names_what_it_leaves_out() {
        let mut p = crate::opentype::seed_demo_project();
        for (glyph, id, v) in [
            ("O", "tag_add", "draft"), ("O", "label", "red"), ("O", "link", "left =A"), ("A", "sketch_from_outline", ""), ("A", "autohint", ""),
            ("A", "tt_hints_auto", "both"), ("dollar", "tt_glyph", "PUSH 0; MDAP[rnd]; IUP[y]"), ("O", "color_add", "A #e5484d"), ("O", "metaball", "300 300 120"),
            ("O", "grid", "50 5"), ("O", "save_filter", "todo = tag:draft"), ("O", "save_profile", "Web = formats:woff2"), ("A", "live_slant", "8"), ("A", "lock_shape", "0 on"),
        ] {
            crate::actions::run(&mut p, id, v, &[glyph.into()]).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let r = crate::codemode::execute_script(&mut p, "start_proposal(); select(\"A\"); action(\"move\", \"10 0\"); propose(\"wider\")");
        assert!(r.ok, "{:?}", r.error);
        let dir = scratch_dir("vfj");
        let file = dir.join("a.vfj");
        fs::write(&file, crate::opentype::export_vfj_json(&p)).unwrap();
        let back = open_any(&file).unwrap();
        let _ = fs::remove_dir_all(&dir);
        let said = not_kept(&p, &file).join("; ");
        for (what, count) in NOT_IN_VFJ {
            assert!(count(&p) > 0 && count(&back) == 0 && said.contains(what), "{what}: {} -> {} in {said}", count(&p), count(&back));
        }
        assert!(not_kept(&back, &file).is_empty());
    }

    #[test]
    fn metaballs_and_proposals_live_in_ufo_and_designspace() {
        let mut p = crate::opentype::seed_demo_project();
        for ball in ["300 300 120", "450 300 100"] {
            crate::actions::run(&mut p, "metaball", ball, &["O".into()]).unwrap();
        }
        let r = crate::codemode::execute_script(&mut p, "start_proposal(); draw(\"A\", \"M 100 0 L 300 700\", \"80\"); action(\"metaball\", \"500 200 90\"); propose(\"a <single> \\\"stroke\\\" & more\")");
        assert!(r.ok, "{:?}", r.error);
        let offer = p.glyphs["A"].proposal.clone().unwrap();
        let dir = scratch_dir("lib");
        let (doc, ufo) = (dir.join("L.designspace"), dir.join("One.ufo"));
        crate::designspace_io::export_designspace(&p, &doc).unwrap();
        export_ufo_v3(&p, "Black", &ufo).unwrap();
        let balls = |p: &FontProject, m: &str| p.glyphs["O"].layers[m].elements.iter().flat_map(|e| e.balls.clone()).collect::<Vec<_>>();
        for (file, masters) in [(&doc, &["Thin", "Regular", "Black"][..]), (&ufo, &["Black"][..])] {
            let mut q = open_any(file).unwrap();
            // The demo font's features name glyphs it does not have; that is told too.
            assert!(!q.notes.iter().any(|n| n.contains("proposal") || n.contains("metaball")), "{:?}", q.notes);
            for m in masters {
                assert_eq!(balls(&q, m).len(), 2);
                assert_eq!(balls(&q, m), balls(&p, m));
                assert_eq!(q.glyphs["O"].layers[*m].bounds(), p.glyphs["O"].layers[*m].bounds());
            }
            // Balls can still be changed, and the proposal accepted.
            crate::actions::run(&mut q, "metaball_change", "1 320 300 120", &["O".into()]).unwrap();
            let there = q.glyphs["A"].proposal.clone().unwrap();
            assert_eq!((&there.note, there.layers.len()), (&offer.note, masters.len()));
            crate::actions::run(&mut q, "accept_proposal", "", &["A".into()]).unwrap();
            assert!(masters.iter().all(|m| q.glyphs["A"].layers[*m] == offer.layers[*m]));
        }
        // An outline changed by another program stays as it is, and the balls are given up.
        let glif = ufo.join("glyphs/O_.glif");
        let text = fs::read_to_string(&glif).unwrap();
        let from = text.rfind("<point x=\"").unwrap() + 10;
        fs::write(&glif, format!("{}9{}", &text[..from], &text[from..])).unwrap();
        let a = ufo.join("glyphs/A_.glif");
        fs::write(&a, fs::read_to_string(&a).unwrap().replace("<advance width=\"", "<advance width=\"1")).unwrap();
        let mut q = open_any(&ufo).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(balls(&q, "Black").is_empty());
        assert_eq!(q.glyphs["O"].layers["Black"].all_contours().len(), p.glyphs["O"].layers["Black"].all_contours().len());
        assert!(q.notes[0].starts_with("O: its metaball outline was changed"));
        assert!(crate::actions::run(&mut q, "accept_proposal", "", &["A".into()]).unwrap_err().contains("changed since"));
        // Formats without a place for them say so.
        let lost = not_kept(&p, Path::new("x.glyphs")).join("; ");
        assert!(lost.contains("proposals of") && lost.contains("metaballs"), "{}", lost);
        assert!(!not_kept(&p, Path::new("x.designspace")).iter().any(|l| l.contains("metaballs")));
        // So does a save of balls whose outline was edited since.
        p.glyphs.get_mut("O").unwrap().layers.get_mut("Black").unwrap().elements.iter_mut().find(|e| !e.balls.is_empty()).unwrap().contours[0].nodes[0].pt.x += 5.0;
        assert!(not_kept(&p, Path::new("x.designspace")).iter().any(|l| l.contains("metaballs whose outline was edited")));
    }

    #[test]
    fn ufo_round_trips_kerning_groups_features_metrics_and_curve_types() {
        let mut p = crate::opentype::seed_demo_project();
        p.kerning_pairs.insert(("A".into(), "O".into()), -37);
        p.kerning_pairs.insert(("O".into(), "@L_O".into()), 9); // class used on both sides
        p.kerning_pairs.insert(("@L_O".into(), "A".into()), -12);
        p.kerning_classes.insert("R_&odd<".into(), vec!["dollar".into()]);
        p.masters[1].metrics.typo_line_gap = 77.0;
        p.masters[1].metrics.hhea_ascender = Some(1700.0);
        p.masters[1].metrics.win_descent = Some(555.0);
        p.glyphs.get_mut("A").unwrap().extra_unicodes = vec![0x391];
        // A TrueType-style contour: quadratic segments, one implied on-curve point.
        let quad = Contour::new(
            vec![
                Node::on(0.0, 0.0, NodeKind::Corner),
                Node::off_quad(50.5, 100.0),
                Node::on(100.0, 0.0, NodeKind::Smooth),
                Node::off_quad(50.0, -100.25),
            ],
            true,
        );
        let open = Contour::new(
            vec![Node::on(1.0, 2.0, NodeKind::Corner), Node::on(30.0, 40.0, NodeKind::Corner)],
            false,
        );
        let o_reg = p.glyphs.get_mut("O").unwrap().layers.get_mut("Regular").unwrap();
        o_reg.elements[0].contours.push(quad);
        o_reg.elements[0].contours.push(open);

        let dir = scratch_dir("kern").join("T.ufo");
        let n = export_ufo_v3(&p, "Regular", &dir).expect("export");
        let back = import_ufo_v3(&dir).expect("import");
        assert_eq!(back.glyphs.len(), n);
        assert_eq!(back.kerning_pairs, p.kerning_pairs, "kerning.plist must round-trip");
        assert_eq!(back.kerning_classes, p.kerning_classes, "groups.plist must round-trip");
        assert_eq!(back.opentype_fea, p.opentype_fea);
        assert_eq!((&back.family_name, &back.designer), (&p.family_name, &p.designer));
        // One real master with the exported master's metrics, no invented axis.
        assert_eq!(back.masters.len(), 1);
        assert_eq!(back.masters[0].name, "Regular");
        assert!(back.axes.is_empty());
        let (bm, pm) = (&back.masters[0].metrics, &p.masters[1].metrics);
        assert_eq!(bm.hhea_values(), pm.hhea_values());
        assert_eq!(bm.win_values(), pm.win_values());
        assert_eq!((bm.upm, bm.typo_ascender, bm.typo_line_gap), (pm.upm, pm.typo_ascender, 77.0));
        assert_eq!(back.glyphs["A"].all_unicodes(), vec![0x41, 0x391]);
        // Outlines: same nodes, same kinds (cubic / quadratic / genius), same open flag.
        for name in ["A", "O", "dollar"] {
            let (a, b) = (&p.glyphs[name].layers["Regular"], &back.glyphs[name].layers["Regular"]);
            assert_eq!(a.advance_width, b.advance_width);
            assert_eq!(a.anchors, b.anchors);
            assert_eq!(a.all_contours(), b.all_contours(), "glyph {}", name);
        }

        // The files use standard UFO group names that other tools understand.
        let groups = fs::read_to_string(dir.join("groups.plist")).unwrap();
        assert!(groups.contains("<key>public.kern1.L_A</key>"));
        assert!(groups.contains("<key>public.kern2.R_V</key>"));
        assert!(groups.contains("<key>public.kern1.L_O</key>") && groups.contains("<key>public.kern2.L_O</key>"));
        let kerning = fs::read_to_string(dir.join("kerning.plist")).unwrap();
        assert!(kerning.contains("<key>public.kern1.L_A</key>"));
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn contours_drawn_beside_a_component_survive_ufo_and_glyphs_save() {
        use crate::model::{Element, Glyph, GlyphLayer, Pt};
        let mut p = crate::opentype::seed_demo_project();
        let mut layer = GlyphLayer::new("Regular", 600.0, vec![Element::component("part", "A", Pt::new(0.0, 0.0))]);
        let ei = layer.drawing_element();
        layer.elements[ei].contours.push(Contour::rect(10.0, 20.0, 300.0, 400.0));
        let mut g = Glyph::new("Composed", None);
        g.layers.insert("Regular".into(), layer);
        p.glyphs.insert("Composed".into(), g);

        let dir = scratch_dir("beside").join("C.ufo");
        export_ufo_v3(&p, "Regular", &dir).expect("export");
        let glif = fs::read_dir(dir.join("glyphs")).unwrap().flatten().map(|e| e.path()).filter_map(|f| fs::read_to_string(&f).ok()).find(|t| t.contains("name=\"Composed\"")).expect("glif");
        let text = glif;
        assert!(text.contains("<point x=\"300\" y=\"400\""), "the contour is in the file: {text}");
        assert!(text.contains("<component base=\"A\""), "the component stays: {text}");

        let file = scratch_dir("beside").join("C.glyphs");
        crate::glyphs_io::export_glyphs_file(&p, &file).expect("save");
        let back = crate::glyphs_io::import_glyphs_file(&file).expect("reopen");
        let drawn: usize = back.glyphs["Composed"].layers["Regular"].elements.iter().map(|e| e.contours.len()).sum();
        assert_eq!(drawn, 1, "the Glyphs file keeps the contour");
    }

}
