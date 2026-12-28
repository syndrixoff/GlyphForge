//! What a glyph is in source files and at export, beside its drawing: whether it goes into the
//! compiled font, and the name it has there.

use crate::glyphs_io::Plist;
use crate::model::{Element, ElementKind, FontProject, GlyphLayer};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// Kept on the glyph, so that renaming and copying take it along.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GlyphMeta {
    /// The name the glyph had in the Glyphs file it was read from; empty for other glyphs.
    /// What that file said about it is written back under this name.
    pub source_name: String,
    /// Left out of compiled fonts; other glyphs may still be made of it.
    pub skip_export: bool,
    /// The name in compiled fonts, where the source or the designer gave one.
    pub production: String,
}

const SKIP: &str = "public.skipExportGlyphs";
const NAMES: &str = "public.postscriptNames";
const USE_NAMES: &str = "com.github.googlei18n.ufo2ft.useProductionNames";
/// The keys of a UFO `lib.plist` that the project writes itself.
const DIRECTION: &str = "com.glyphforge.keepDirections";
const OVERLAPS: &str = "com.glyphforge.keepOverlaps";
const SNAPSHOTS: &str = "com.glyphforge.keepSnapshots";
pub(crate) const UFO_KEYS: [&str; 6] = [SKIP, NAMES, USE_NAMES, DIRECTION, OVERLAPS, SNAPSHOTS];

/// Take over what the `lib` of a UFO or designspace says.
pub(crate) fn read_lib(project: &mut FontProject, lib: &Plist) {
    for name in lib.arr(SKIP).iter().filter_map(Plist::as_str) {
        if let Some(g) = project.glyphs.get_mut(name) {
            g.meta.skip_export = true;
        }
    }
    if let Some(Plist::Dict(names)) = lib.get(NAMES) {
        for (name, new) in names {
            if let (Some(g), Some(new)) = (project.glyphs.get_mut(name), new.as_str()) {
                g.meta.production = new.to_string();
            }
        }
    }
    project.info.keep_direction |= lib.str(DIRECTION) == Some("true");
    project.info.keep_overlaps |= lib.str(OVERLAPS) == Some("true");
    project.info.keep_snapshots |= lib.str(SNAPSHOTS) == Some("true");
    if let Some(on) = lib.str(USE_NAMES) {
        project.info.keep_names = matches!(on, "false" | "0");
    }
}

/// The same as entries of a `lib.plist`.
pub(crate) fn ufo_lib(project: &FontProject) -> String {
    let text = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut out = String::new();
    let skip: String = project.glyphs.iter().filter(|g| g.1.meta.skip_export).map(|g| format!("<string>{}</string>\n", text(g.0))).collect();
    if !skip.is_empty() {
        out.push_str(&format!("<key>{SKIP}</key>\n<array>\n{skip}</array>\n"));
    }
    let names: String = project.glyphs.iter().filter(|g| !g.1.meta.production.is_empty()).map(|(n, g)| format!("<key>{}</key>\n<string>{}</string>\n", text(n), text(&g.meta.production))).collect();
    if !names.is_empty() {
        out.push_str(&format!("<key>{NAMES}</key>\n<dict>\n{names}</dict>\n"));
    }
    for (key, keep) in [(DIRECTION, project.info.keep_direction), (OVERLAPS, project.info.keep_overlaps), (SNAPSHOTS, project.info.keep_snapshots)] {
        if keep {
            out.push_str(&format!("<key>{key}</key>\n<true/>\n"));
        }
    }
    if project.info.keep_names {
        out.push_str(&format!("<key>{USE_NAMES}</key>\n<false/>\n"));
    }
    out
}

/// `export_glyph on|off` for the glyphs, and `production_name name|auto` for one.
pub(crate) fn run_action(project: &mut FontProject, id: &str, text: &str, glyphs: &[String]) -> Result<String, String> {
    let text = text.trim();
    let change: Box<dyn Fn(&mut GlyphMeta)> = if id == "export_glyph" {
        let skip = match text {
            "on" => false,
            "off" => true,
            _ => return Err("answer on or off".into()),
        };
        Box::new(move |m| m.skip_export = skip)
    } else {
        let name = if text == "auto" { String::new() } else { text.to_string() };
        if !name.is_empty() && !valid_name(&name) {
            return Err("a font name has letters, digits, `.` and `_`, at most 63, and no digit or period first".into());
        }
        if let Some(other) = project.glyphs.iter().find(|(n, g)| !name.is_empty() && !glyphs.contains(n) && g.meta.production == name) {
            return Err(format!("`{}` already has that name", other.0));
        }
        Box::new(move |m| m.production = name.clone())
    };
    let mut changed = 0;
    for name in glyphs {
        if let Some(g) = project.glyphs.get_mut(name) {
            let was = g.meta.clone();
            change(&mut g.meta);
            changed += (was != g.meta) as usize;
        }
    }
    if changed == 0 {
        return Err("nothing to change".into());
    }
    Ok(format!("{changed} glyphs"))
}

/// May a compiled font hold this name? Letters, digits, `.` and `_`, at most 63, and no digit or
/// period first.
pub fn valid_name(name: &str) -> bool {
    name == ".notdef"
        || (!name.is_empty()
            && name.len() <= 63
            && !name.starts_with(|c: char| c == '.' || c.is_ascii_digit())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_'))
}

fn code_of(project: &FontProject, name: &str) -> Option<u32> {
    project.glyphs.get(name).and_then(|g| g.unicode).or_else(|| crate::glyph_db::unicode_for_name(name))
}

fn uni(code: u32) -> String {
    if code <= 0xFFFF { format!("uni{code:04X}") } else { format!("u{code:05X}") }
}

/// A name made from code points, as the Adobe Glyph List says, for a name a font cannot hold:
/// `beh-ar.init` is `uni0628.init`, `lam_alef-ar` is `uni06440627`.
fn made_name(project: &FontProject, name: &str) -> String {
    let (base, suffix) = match name.find('.').filter(|&i| i > 0) {
        Some(i) => name.split_at(i),
        None => (name, ""),
    };
    let code = if suffix.is_empty() { code_of(project, name) } else { code_of(project, base) };
    let stem = code.map(uni).or_else(|| {
        // Parts of a ligature; a script ending such as `-ar` belongs to each of them.
        let (parts, script) = base.rsplit_once('-').map_or((base, String::new()), |(p, s)| (p, format!("-{s}")));
        let codes: Vec<Option<u32>> = parts.split('_').map(|p| code_of(project, &format!("{p}{script}"))).collect();
        (codes.len() > 1 && codes.iter().all(|c| c.is_some_and(|c| c <= 0xFFFF))).then(|| format!("uni{}", codes.iter().map(|c| format!("{:04X}", c.unwrap_or(0))).collect::<String>()))
    });
    let mut out: String = format!("{}{suffix}", stem.as_deref().unwrap_or(base)).chars().filter(|&c| c.is_ascii_alphanumeric() || c == '.' || c == '_').collect();
    if !valid_name(&out) {
        out.insert(0, 'g');
    }
    out.truncate(60);
    out
}

/// The names that differ in a compiled font: name in the project -> name in the font. No two
/// glyphs get the same.
pub fn export_names(project: &FontProject) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if project.info.keep_names {
        return out;
    }
    let wanted = |name: &str, g: &crate::model::Glyph| {
        let given = g.meta.production.as_str();
        if valid_name(given) {
            Some(given.to_string())
        } else {
            (!valid_name(name)).then(|| made_name(project, name))
        }
    };
    let mut used: BTreeSet<String> = project.glyphs.iter().filter(|(n, g)| wanted(n, g).is_none()).map(|(n, _)| n.clone()).collect();
    used.extend([".notdef", "space"].map(String::from));
    for (name, g) in &project.glyphs {
        let Some(mut new) = wanted(name, g).filter(|n| n != name && name != ".notdef") else { continue };
        let stem = new.clone();
        let mut k = 0;
        while used.contains(&new) && !(new == "space" && g.unicode == Some(0x20)) {
            k += 1;
            new = format!("{stem}.{k}");
        }
        used.insert(new.clone());
        out.insert(name.clone(), new);
    }
    out
}

/// The project as a compiled font holds it: glyphs that are not exported are gone, and what was
/// made of them has their outlines.
pub fn exported(project: &FontProject) -> Cow<'_, FontProject> {
    let gone: BTreeSet<&String> = project.glyphs.iter().filter(|(n, g)| g.meta.skip_export && n.as_str() != ".notdef").map(|(n, _)| n).collect();
    if gone.is_empty() {
        return Cow::Borrowed(project);
    }
    // Draw the parts that will be gone into the glyphs that use them.
    let settle = |elements: &mut Vec<Element>, layer: &GlyphLayer, master: &str| {
        for e in elements.iter_mut() {
            let part = matches!(e.kind, ElementKind::Component | ElementKind::Reference) && e.component_ref.as_ref().is_some_and(|r| gone.contains(r));
            if part {
                let alone = GlyphLayer { elements: vec![e.clone()], filters: Vec::new(), ..layer.clone() };
                let drawn = crate::ttf_compiler::resolved_layer_contours(project, &alone, master, 0);
                let mut outline = Element::outline(e.name.clone(), drawn);
                outline.visible = e.visible;
                *e = outline;
            }
        }
    };
    let mut out = project.clone();
    out.glyphs.retain(|n, _| !gone.contains(n));
    for glyph in out.glyphs.values_mut() {
        for (key, layer) in glyph.layers.iter_mut() {
            let was = layer.clone();
            let master = if was.master_name.is_empty() { key } else { &was.master_name };
            settle(&mut layer.elements, &was, master);
            for b in layer.bracket_layers.iter_mut() {
                settle(&mut b.elements, &was, master);
            }
        }
    }
    let kept = |n: &String| !gone.contains(n);
    out.kerning_pairs.retain(|(a, b), _| kept(a) && kept(b));
    out.master_kerning.values_mut().for_each(|m| m.retain(|(a, b), _| kept(a) && kept(b)));
    out.kerning_classes.values_mut().for_each(|c| c.retain(kept));
    out.kerning_classes.retain(|_, c| !c.is_empty());
    Cow::Owned(out)
}

/// What differs from a plain glyph, in words; empty for one.
pub fn words(project: &FontProject, name: &str) -> String {
    let Some(g) = project.glyphs.get(name) else { return String::new() };
    let mut out = Vec::new();
    if g.meta.skip_export {
        out.push("not exported".to_string());
    }
    if let Some(n) = export_names(project).get(name) {
        out.push(format!("named {n} in fonts"));
    }
    out.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Glyph, Pt};

    /// `_part` is not exported; `a` is made of it; Arabic glyphs under their Glyphs names.
    fn font() -> FontProject {
        let mut p = FontProject::new("Meta");
        p.glyphs.clear();
        let layer = |elements| GlyphLayer::new("Regular", 500.0, elements);
        let square = Element::outline("o", vec![Contour::rect(0.0, 0.0, 100.0, 100.0)]);
        for (name, code, element) in [
            ("_part", None, square.clone()),
            ("a", Some(0x61), Element::component("_part", "_part", Pt::new(50.0, 0.0))),
            ("beh-ar", Some(0x628), square.clone()),
            ("beh-ar.init", None, square.clone()),
            ("lam-ar", Some(0x644), square.clone()),
            ("alef-ar", Some(0x627), square.clone()),
            ("lam_alef-ar", None, square.clone()),
            ("uni0628", None, square.clone()),
        ] {
            let mut g = Glyph::new(name, code);
            g.layers = [("Regular".to_string(), layer(vec![element]))].into();
            p.glyphs.insert(name.into(), g);
        }
        p.glyphs.get_mut("_part").unwrap().meta.skip_export = true;
        p.kerning_pairs.insert(("_part".into(), "a".into()), -20);
        p
    }

    fn names_in(bytes: &[u8]) -> Vec<String> {
        crate::importers::import_ttf_bytes(bytes).unwrap().glyphs.into_keys().collect()
    }

    #[test]
    fn glyphs_that_are_not_exported_leave_their_shape_behind() {
        let p = font();
        for bytes in [crate::ttf_compiler::compile_static_ttf(&p, "Regular"), crate::ttf_compiler::compile_static_ttf_hinted(&p, "Regular"), crate::otf_cff::compile_static_otf(&p, "Regular")] {
            let back = crate::importers::import_ttf_bytes(&bytes).unwrap();
            assert!(!back.glyphs.contains_key("_part"), "{:?}", back.glyphs.keys());
            let a = &back.glyphs["a"].layers.values().next().unwrap();
            assert_eq!(a.bounds(), Some((50.0, 0.0, 150.0, 100.0)));
        }
        assert_eq!(crate::ttf_compiler::static_glyph_names(&p).iter().filter(|n| *n == "_part").count(), 0);
        let pfb = crate::postscript::compile_type1(&p, "Regular", true).unwrap();
        assert!(!String::from_utf8_lossy(&pfb).contains("/_part"));
    }

    #[test]
    fn names_a_font_cannot_hold_are_made_from_code_points() {
        let mut p = font();
        let names = export_names(&p);
        let got = |n: &str| names.get(n).map(String::as_str);
        assert_eq!((got("beh-ar"), got("beh-ar.init")), (Some("uni0628.1"), Some("uni0628.init")));
        assert_eq!((got("lam_alef-ar"), got("a"), got("uni0628")), (Some("uni06440627"), None, None));
        // A name from the source goes before a made one.
        p.glyphs.get_mut("alef-ar").unwrap().meta.production = "alefArabic".into();
        for bytes in [crate::ttf_compiler::compile_static_ttf(&p, "Regular"), crate::otf_cff::compile_static_otf(&p, "Regular")] {
            let got = names_in(&bytes);
            for want in ["uni0628.1", "uni0628.init", "uni06440627", "alefArabic", "uni0644"] {
                assert!(got.iter().any(|n| n == want), "{want} in {got:?}");
            }
            assert!(got.iter().all(|n| valid_name(n)), "{got:?}");
        }
        p.info.keep_names = true;
        assert!(names_in(&crate::ttf_compiler::compile_static_ttf(&p, "Regular")).iter().any(|n| n == "beh-ar"));
    }

    #[test]
    fn source_files_keep_the_flag_and_the_names() {
        let mut p = font();
        let run = |p: &mut FontProject, id: &str, text: &str, g: &str| crate::actions::run(p, id, text, &[g.to_string()]);
        run(&mut p, "production_name", "alefArabic", "alef-ar").unwrap();
        run(&mut p, "export_glyph", "off", "lam-ar").unwrap();
        assert!(run(&mut p, "production_name", "no-hyphen", "a").is_err() && run(&mut p, "export_glyph", "maybe", "a").is_err());
        assert_eq!(words(&p, "lam-ar"), "not exported, named uni0644 in fonts");
        let dir = std::env::temp_dir().join(format!("gf-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for keep in [false, true] {
            p.info.keep_names = keep;
            for file in ["a.gforge", "a.glyphs", "a.glyphspackage", "a.ufo", "a.designspace"] {
                let path = dir.join(file);
                if file.ends_with("gforge") {
                    crate::project_io::save_project(&p, &path).unwrap();
                } else {
                    crate::formats_io::save_source(&p, "Regular", &path).unwrap();
                }
                let back = crate::formats_io::open_any(&path).unwrap();
                let skipped: Vec<&String> = back.glyphs.iter().filter(|g| g.1.meta.skip_export).map(|g| g.0).collect();
                assert_eq!(skipped, ["_part", "lam-ar"], "{file}");
                assert_eq!((back.glyphs["alef-ar"].meta.production.as_str(), back.info.keep_names), ("alefArabic", keep), "{file}");
            }
        }
        // Turned on again, the file says so no more.
        let mut back = crate::formats_io::open_any(&dir.join("a.glyphs")).unwrap();
        run(&mut back, "export_glyph", "on", "lam-ar").unwrap();
        run(&mut back, "production_name", "auto", "alef-ar").unwrap();
        crate::formats_io::save_source(&back, "Regular", &dir.join("a.glyphs")).unwrap();
        let text = std::fs::read_to_string(dir.join("a.glyphs")).unwrap();
        assert_eq!((text.matches("export = 0").count(), text.contains("alefArabic")), (1, false), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn glyphs_style_names_have_code_points() {
        for (name, code) in [("beh-ar", 0x628), ("lam-ar", 0x644), ("fatha-ar", 0x64E), ("zero-ar", 0x660), ("alef-hb", 0x5D0), ("tav-hb", 0x5EA), ("A-cy", 0x410), ("ia-cy", 0x44F)] {
            assert_eq!(crate::glyph_db::unicode_for_name(name), Some(code), "{name}");
        }
        assert_eq!(crate::glyph_db::unicode_for_name("beh-ar.init"), None);
    }
}
