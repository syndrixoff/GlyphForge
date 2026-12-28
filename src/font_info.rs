//! Names, licence, vendor, embedding rights and version of a font, under the names each format
//! has for them; and what a UFO holds that nothing here edits, kept to be written back.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::model::FontProject;

/// One text about the font: its action, its number in the `name` table and its key in sources.
pub struct Field {
    pub action: &'static str,
    pub name_id: u16,
    pub ufo: &'static str,
    /// Property of a Glyphs 3 file, and the key or custom parameter of Glyphs 2.
    pub glyphs: &'static str,
    pub glyphs2: &'static str,
    pub fontra: &'static str,
}

const fn f(action: &'static str, name_id: u16, ufo: &'static str, glyphs: &'static str, glyphs2: &'static str, fontra: &'static str) -> Field {
    Field { action, name_id, ufo, glyphs, glyphs2, fontra }
}

pub const FIELDS: &[Field] = &[
    f("copyright", 0, "copyright", "copyrights", "copyright", "copyright"),
    f("trademark", 7, "trademark", "trademarks", "trademark", "trademark"),
    f("manufacturer", 8, "openTypeNameManufacturer", "manufacturers", "manufacturer", "manufacturer"),
    f("description", 10, "openTypeNameDescription", "descriptions", "description", "description"),
    f("manufacturer_url", 11, "openTypeNameManufacturerURL", "manufacturerURL", "manufacturerURL", "manufacturerURL"),
    f("designer_url", 12, "openTypeNameDesignerURL", "designerURL", "designerURL", "designerURL"),
    f("license", 13, "openTypeNameLicense", "licenses", "license", "licenseDescription"),
    f("license_url", 14, "openTypeNameLicenseURL", "licenseURL", "licenseURL", "licenseInfoURL"),
    f("sample_text", 19, "openTypeNameSampleText", "sampleTexts", "sampleText", "sampleText"),
];

pub fn field(action: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.action == action)
}

/// Font information beside the family, designer and version. `None` means the source says nothing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FontInfo {
    /// Texts by their number in the `name` table (see [`FIELDS`]).
    pub names: BTreeMap<u16, String>,
    /// At most four letters; empty for none.
    pub vendor_id: String,
    /// Embedding rights, as in `OS/2`. Installable when unset.
    pub fs_type: Option<u16>,
    /// USE_TYPO_METRICS. On when unset.
    pub typo_metrics: Option<bool>,
    /// WWS: the family differs only in weight, width and slope.
    pub wws: bool,
    /// Weight and width of a font whose masters have no place on those axes.
    pub weight_class: Option<u16>,
    pub width_class: Option<u16>,
    /// The design grid; without one points snap to 10 units.
    pub grid: Option<crate::grid::Grid>,
    /// Compiled fonts keep the glyph names of the project, also those a font should not hold.
    pub keep_names: bool,
    /// Compiled fonts keep the contour directions and, in static fonts, the overlaps as drawn.
    pub keep_direction: bool,
    pub keep_overlaps: bool,
    /// Compiled fonts hold the snapshots of their glyphs.
    pub keep_snapshots: bool,
    /// The Glyphs file the font was read from.
    pub glyphs: Option<Arc<crate::glyphs_keep::Source>>,
    /// Data of the UFO each master came from.
    pub ufo: BTreeMap<String, Arc<UfoData>>,
}

/// Everything of a UFO that the project has no other place for. Values are XML as it was.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UfoData {
    /// Family and style the names in `info` were made for.
    pub named: (String, String),
    pub info: Vec<(String, String)>,
    pub lib: Vec<(String, String)>,
    /// Groups that are not for kerning.
    pub groups: Vec<(String, Vec<String>)>,
    pub layers: Vec<UfoLayer>,
    /// Notes, images, guidelines and `lib` entries of glyphs.
    pub glyphs: BTreeMap<String, GlifData>,
    /// Files of the `data` and `images` folders.
    pub files: Vec<(String, Vec<u8>)>,
}

/// A layer that is neither a master nor a sketch, file by file. The folder `glyphs` stands for the
/// default layer; only its name and `layerinfo.plist` are here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UfoLayer {
    pub name: String,
    pub folder: String,
    pub files: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GlifData {
    pub tags: String,
    pub lib: Vec<(String, String)>,
}

impl FontInfo {
    pub fn set_name(&mut self, id: u16, text: &str) {
        if text.trim().is_empty() {
            self.names.remove(&id);
        } else {
            self.names.insert(id, text.trim().to_string());
        }
    }

    /// A vendor ID as files have it: padded, or one of the ways to say there is none.
    pub fn set_vendor(&mut self, id: &str) {
        let id = id.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        self.vendor_id = if matches!(id, "NONE" | "????") { String::new() } else { id.chars().filter(|c| (' '..='~').contains(c)).take(4).collect() };
    }

    /// `achVendID`.
    pub fn vendor_tag(&self) -> [u8; 4] {
        let id = if self.vendor_id.is_empty() { "NONE" } else { &self.vendor_id };
        let mut out = [b' '; 4];
        out.iter_mut().zip(id.bytes()).for_each(|(a, b)| *a = b);
        out
    }

    /// Follow a glyph to its new name.
    pub fn rename_glyph(&mut self, old: &str, new: &str) {
        let (from, to) = (escape(old), escape(new));
        for u in self.ufo.values_mut() {
            let u = Arc::make_mut(u);
            u.groups.iter_mut().flat_map(|g| &mut g.1).filter(|n| *n == old).for_each(|n| *n = new.to_string());
            if let Some(g) = u.glyphs.remove(old) {
                u.glyphs.insert(new.to_string(), g);
            }
            for (_, v) in u.lib.iter_mut().filter(|(k, _)| k.starts_with("public.")) {
                for t in ["string", "key"] {
                    *v = v.replace(&format!("<{t}>{from}</{t}>"), &format!("<{t}>{to}</{t}>"));
                }
            }
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The texts for the `name` table, the designer with them.
pub fn name_records(p: &FontProject) -> Vec<(u16, String)> {
    let designer = Some((9, p.designer.clone())).filter(|d| !d.1.trim().is_empty());
    p.info.names.iter().map(|(k, v)| (*k, v.clone())).chain(designer).collect()
}

/// `Version 1.10; build 4` and `Release 1.10` are version 1.10.
pub fn version_text(s: &str) -> String {
    let s = s.split(';').next().unwrap_or(s).trim();
    s.find(|c: char| c.is_ascii_digit()).map_or(s, |i| &s[i..]).to_string()
}

/// The whole number and the digits after the point.
fn version_digits(v: &str) -> (String, String) {
    let v = version_text(v);
    let digits = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>();
    let major = digits(&v);
    let minor = v[major.len()..].strip_prefix('.').map_or(String::new(), digits);
    (major, minor)
}

/// The version in whole numbers, the second one in thousandths: 1.10 is `(1, 100)`.
pub fn version_parts(v: &str) -> (u32, u32) {
    let (major, minor) = version_digits(v);
    let minor: String = minor.chars().chain("000".chars()).take(3).collect();
    (major.parse().unwrap_or(if major.is_empty() { 1 } else { 0 }), minor.parse().unwrap_or(0))
}

/// `fontRevision` of the `head` table.
pub fn revision(v: &str) -> f32 {
    let (major, minor) = version_digits(v);
    if major.is_empty() { 1.0 } else { format!("{major}.{minor}0").parse::<f32>().unwrap_or(1.0).min(32767.0) }
}

/// The version from two whole numbers.
pub fn version_from(major: u32, minor: u32) -> String {
    format!("{major}.{minor:03}")
}

/// A version text when the two numbers cannot say it all.
pub fn version_more(v: &str) -> Option<String> {
    let (major, minor) = version_parts(v);
    (version_from(major, minor) != v).then(|| format!("Version {v}"))
}

/// The numbers of the set bits.
pub fn bits(v: u16) -> Vec<u16> {
    (0..16).filter(|b| v & (1 << b) != 0).collect()
}

pub fn from_bits(list: impl IntoIterator<Item = f32>) -> u16 {
    list.into_iter().filter(|b| (0.0..16.0).contains(b)).fold(0, |a, b| a | 1 << b as u16)
}

const RIGHTS: [(&str, u16); 6] = [("installable", 0), ("restricted", 2), ("preview", 4), ("editable", 8), ("no-subsetting", 0x100), ("bitmap-only", 0x200)];

/// Embedding rights in words, or as a number.
pub fn rights_from(text: &str) -> Result<u16, String> {
    let mut out = 0;
    for w in text.split_whitespace() {
        let known = RIGHTS.iter().find(|r| r.0 == w.to_ascii_lowercase()).map(|r| r.1);
        out |= known.or_else(|| w.parse().ok()).ok_or_else(|| format!("`{w}` is not an embedding right; use installable, restricted, preview, editable, no-subsetting or bitmap-only"))?;
    }
    if text.trim().is_empty() || (out & 0xE).count_ones() > 1 {
        return Err("give one of installable, restricted, preview or editable".into());
    }
    Ok(out)
}

pub fn rights_text(v: u16) -> String {
    let words: Vec<&str> = RIGHTS.iter().filter(|r| if r.1 == 0 { v & 0xE == 0 } else { v & r.1 != 0 }).map(|r| r.0).collect();
    words.join(" ")
}

/// What a file of this kind has no room for, in words; nothing when it holds everything.
pub fn left_behind(p: &FontProject, path: &std::path::Path) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    if matches!(ext.as_str(), "ufo" | "designspace" | "gforge") || p.info.ufo.values().all(|u| u.info.is_empty() && u.lib.is_empty() && u.groups.is_empty() && u.glyphs.is_empty() && u.files.is_empty() && u.layers.iter().all(|l| l.folder == "glyphs")) {
        return None;
    }
    Some(format!("a .{ext} file cannot hold the tool data, plain groups and extra layers of the UFO; .ufo, .designspace and .gforge keep them"))
}

/// The entries of the outer dictionary of an XML property list, each value as written.
pub fn plist_entries(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(start) = xml.find("<dict>") else { return out };
    let mut at = start + 6;
    let mut key: Option<String> = None;
    while let Some(open) = xml[at..].find('<').map(|i| i + at) {
        let rest = &xml[open..];
        if rest.starts_with("<!--") {
            let Some(e) = rest.find("-->") else { break };
            at = open + e + 3;
        } else if rest.starts_with("</") {
            break;
        } else if rest.starts_with("<key>") {
            let Some(e) = rest.find("</key>") else { break };
            key = Some(rest[5..e].trim().replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"));
            at = open + e + 6;
        } else {
            let Some(len) = element_len(rest) else { break };
            if let Some(k) = key.take() {
                out.push((k, rest[..len].to_string()));
            }
            at = open + len;
        }
    }
    out
}

/// Length of the element that starts here, with all inside it.
pub(crate) fn element_len(xml: &str) -> Option<usize> {
    let (mut at, mut depth) = (0, 0usize);
    loop {
        let open = xml[at..].find('<')? + at;
        let rest = &xml[open..];
        let skip = [("<!--", "-->"), ("<![CDATA[", "]]>")].iter().find(|s| rest.starts_with(s.0));
        if let Some((_, end)) = skip {
            at = open + rest.find(end)? + end.len();
            continue;
        }
        let end = rest.find('>')?;
        at = open + end + 1;
        if rest.starts_with("</") {
            depth = depth.checked_sub(1)?;
        } else if !rest[..end].ends_with('/') {
            depth += 1;
        }
        if depth == 0 {
            return Some(at);
        }
    }
}

/// What a `.glif` file has besides outlines, anchors, metrics and the `lib` keys in `own`.
pub fn glif_data(xml: &str, own: &[&str]) -> GlifData {
    let mut out = GlifData::default();
    let (head, lib) = match xml.find("<lib>").zip(xml.rfind("</lib>")) {
        Some((a, b)) if a < b => (format!("{}{}", &xml[..a], &xml[b + 6..]), &xml[a..b]),
        _ => (xml.to_string(), ""),
    };
    for tag in ["<guideline", "<image", "<note"] {
        let mut rest = head.as_str();
        while let Some(i) = rest.find(tag) {
            let Some(len) = element_len(&rest[i..]) else { break };
            out.tags.push_str(&format!("  {}\n", &rest[i..i + len]));
            rest = &rest[i + len..];
        }
    }
    out.lib = plist_entries(lib).into_iter().filter(|(k, _)| !own.contains(&k.as_str())).collect();
    out
}

/// A path inside the UFO: no way out of its folder.
pub fn safe_path(p: &str) -> bool {
    !p.is_empty() && !p.contains(['\\', ':', '\0']) && p.split('/').all(|s| !matches!(s, "" | "." | ".."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_as_decimals() {
        assert_eq!(version_text("Version 1.002;GOOG;x"), "1.002");
        assert_eq!(version_text("Release 1.10"), "1.10");
        for (v, want) in [("1.10", (1, 100)), ("1.002", (1, 2)), ("2", (2, 0)), ("0.5", (0, 500)), ("1.0451", (1, 45)), ("", (1, 0))] {
            assert_eq!(version_parts(v), want, "{v}");
        }
        assert_eq!((revision("1.10"), revision("3"), revision("x")), (1.1, 3.0, 1.0));
        assert_eq!((version_more("1.100"), version_more("1.10")), (None, Some("Version 1.10".into())));
    }

    #[test]
    fn embedding_rights_have_words() {
        assert_eq!(rights_from("preview no-subsetting"), Ok(0x104));
        assert_eq!(rights_text(0x104), "preview no-subsetting");
        assert_eq!(rights_text(0), "installable");
        assert!(rights_from("restricted editable").is_err() && rights_from("free").is_err() && rights_from("").is_err());
    }

    #[test]
    fn property_list_values_are_kept_as_written() {
        let xml = "<plist><dict><!-- <key>no</key> --><key>a&amp;b</key><true/><key>d</key><dict><key>x</key><array><date>2020</date></array></dict><key>e</key><string></string></dict></plist>";
        let all = plist_entries(xml);
        assert_eq!(all[0], ("a&b".to_string(), "<true/>".to_string()));
        assert_eq!(all[1].1, "<dict><key>x</key><array><date>2020</date></array></dict>");
        assert_eq!(all[2].1, "<string></string>");
        assert!(plist_entries("<dict><key>a</key><array>").is_empty());
        assert!(safe_path("a/b.png") && !safe_path("../b") && !safe_path("/etc") && !safe_path("a//b"));
    }

    /// A font with every field set, and line metrics that all differ.
    fn full() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        p.designer = "Zoë".into();
        p.version = "1.10".into();
        for f in FIELDS {
            p.info.set_name(f.name_id, &format!("The \"{}\" of ©\nläne 2", f.action));
        }
        p.info.set_vendor("AB");
        p.info.fs_type = Some(0x104);
        (p.info.typo_metrics, p.info.wws) = (Some(false), true);
        // No master moves in width, so the class says it.
        p.axes.retain(|a| a.tag != "wdth");
        p.info.width_class = Some(3);
        p.underline = Some((-213.0, 143.0));
        for (i, m) in p.masters.iter_mut().enumerate() {
            let k = i as f32;
            m.metrics = crate::model::FontMetrics {
                typo_ascender: 1500.0 + k,
                typo_descender: -490.0 - k,
                typo_line_gap: 410.0 + k,
                hhea_ascender: Some(1901.0 + k),
                hhea_descender: Some(-483.0 - k),
                hhea_line_gap: Some(7.0 + k),
                win_ascent: Some(1950.0 + k),
                win_descent: Some(600.0 + k),
                ..m.metrics.clone()
            };
        }
        p
    }

    fn same(a: &FontProject, b: &FontProject, what: &str) {
        let info = |p: &FontProject| FontInfo { ufo: BTreeMap::new(), glyphs: None, weight_class: None, width_class: None, ..p.info.clone() };
        assert_eq!(info(a), info(b), "{what}");
        assert_eq!((&a.designer, version_parts(&a.version), a.underline), (&b.designer, version_parts(&b.version), b.underline), "{what}");
        let classes = |p: &FontProject| {
            let s = crate::ttf_compiler::Style::of(p, &p.default_master_name());
            (s.weight_class, s.width_class)
        };
        assert_eq!(classes(a), classes(b), "{what}");
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("gf-info-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_source_format_keeps_font_info_and_line_metrics() {
        let mut p = full();
        let dir = scratch("sources");
        // All masters, then one alone, whose weight no axis tells.
        for one in [false, true] {
            if one {
                p.masters.retain(|m| m.name == "Regular");
                p.masters[0].location = [("wght".to_string(), 500.0)].into();
                p.glyphs.values_mut().for_each(|g| g.layers.retain(|l, _| l == "Regular"));
                p.axes.clear();
            }
            crate::project_io::save_project(&p, &dir.join("a.gforge")).unwrap();
            std::fs::write(dir.join("a.vfj"), crate::opentype::export_vfj_json(&p)).unwrap();
            for file in ["a.gforge", "a.vfj", "a.glyphs", "a.glyphspackage", "a.fontra", "a.designspace", "a.ufo"] {
                let path = dir.join(file);
                if !file.ends_with("gforge") && !file.ends_with("vfj") {
                    crate::formats_io::save_source(&p, "Regular", &path).unwrap();
                }
                let mut back = crate::formats_io::open_any(&path).unwrap();
                // FontLab files have no known place for the WWS bit.
                assert_eq!(back.info.wws, !file.ends_with("vfj"), "{file}");
                back.info.wws = true;
                same(&p, &back, file);
                assert_eq!(back.version, "1.10", "{file}");
                for m in &back.masters {
                    let want = &p.masters.iter().find(|o| o.name == m.name).unwrap().metrics;
                    assert_eq!(&m.metrics, want, "{file} {}", m.name);
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> &'a [u8] {
        let at = |o: usize| u32::from_be_bytes(font[o..o + 4].try_into().unwrap()) as usize;
        let o = (12..).step_by(16).find(|&o| &font[o..o + 4] == tag).unwrap();
        &font[at(o + 8)..at(o + 8) + at(o + 12)]
    }

    #[test]
    fn every_compiled_font_keeps_font_info() {
        use crate::ttf_compiler as t;
        let p = full();
        let fonts = [
            t::compile_static_ttf(&p, "Regular"),
            t::compile_static_ttf_hinted(&p, "Regular"),
            crate::otf_cff::compile_static_otf(&p, "Regular"),
            t::try_compile_variable_ttf(&p).unwrap(),
            t::try_compile_variable_otf(&p).unwrap(),
        ];
        for (i, f) in fonts.iter().enumerate() {
            let back = crate::importers::import_ttf_bytes(f).unwrap();
            same(&p, &back, &format!("font {i}"));
            assert_eq!(table(f, b"OS/2")[8..10], [1, 4]);
            assert_eq!(&table(f, b"OS/2")[58..62], b"AB  ");
            assert_eq!(table(f, b"OS/2")[63], 0x40, "font {i}: regular, without typo metrics");
            assert_eq!(table(f, b"head")[4..8], [0, 1, 0x19, 0x9A], "font {i}: revision 1.1");
            let ids: Vec<u8> = table(f, b"name")[6..].chunks(12).take(table(f, b"name")[3] as usize).map(|r| r[7]).collect();
            assert!(ids.is_sorted() || i > 2, "font {i}: names in order");
        }
        // The default sets the bit in every format.
        let q = crate::opentype::seed_demo_project();
        for f in [t::compile_static_ttf(&q, "Regular"), crate::otf_cff::compile_static_otf(&q, "Regular")] {
            assert_eq!((table(&f, b"OS/2")[63], &table(&f, b"OS/2")[58..62]), (0xC0, &b"NONE"[..]));
        }
    }

    #[test]
    fn a_new_font_has_line_metrics_for_its_em_and_nobody_in_it() {
        let p = crate::model::new_blank_font("One", &["A".into()]);
        assert!(p.designer.is_empty() && p.info == FontInfo::default());
        let f = crate::ttf_compiler::compile_static_ttf(&p, "Regular");
        let at = |t: &[u8; 4], o: usize| i16::from_be_bytes(table(&f, t)[o..o + 2].try_into().unwrap());
        assert_eq!([at(b"hhea", 4), at(b"hhea", 6), at(b"hhea", 8)], [950, -250, 0]);
        assert_eq!([at(b"OS/2", 68), at(b"OS/2", 70), at(b"OS/2", 74), at(b"OS/2", 76)], [950, -250, 950, 250]);
        assert!(!crate::importers::import_ttf_bytes(&f).unwrap().info.names.contains_key(&9));
    }

    #[test]
    fn a_ufo_comes_back_with_all_it_had() {
        let dir = scratch("ufo");
        let mut p = crate::opentype::seed_demo_project();
        p.masters.retain(|m| m.name == "Regular");
        p.axes.clear();
        let src = dir.join("a.ufo");
        crate::formats_io::export_ufo_v3(&p, "Regular", &src).unwrap();
        let put = |file: &str, before: &str, new: &str| {
            let t = std::fs::read_to_string(src.join(file)).unwrap();
            let i = t.rfind(before).unwrap();
            std::fs::write(src.join(file), format!("{}{new}{}", &t[..i], &t[i..])).unwrap();
        };
        let named = "<key>postscriptFontName</key><string>Own-Name</string>";
        put("fontinfo.plist", "</dict>", &format!("{named}<key>year</key><integer>2004</integer><key>guidelines</key><array><dict><key>x</key><integer>5</integer></dict></array><key>openTypeOS2Selection</key><array><integer>8</integer></array><key>postscriptStemSnapH</key><array><integer>80</integer><integer>90</integer></array>"));
        put("lib.plist", "</dict>", "<key>com.tool.on</key><true/><key>public.skipExportGlyphs</key><array><string>A</string></array>");
        put("groups.plist", "</dict>", "<key>testGroup</key><array><string>A</string><string>O</string></array>");
        put("glyphs/A_.glif", "</glyph>", "<note>look &amp; see</note><guideline x=\"3\"/><lib><dict><key>public.markColor</key><string>1,0.501,0,1</string><key>com.tool.x</key><date>2020-01-01T00:00:00Z</date></dict></lib>");
        put("layercontents.plist", "</array>", "<array><string>notes</string><string>glyphs.master1</string></array>");
        std::fs::create_dir_all(src.join("glyphs.master1")).unwrap();
        std::fs::write(src.join("glyphs.master1/contents.plist"), "<plist><dict/></plist>").unwrap();
        std::fs::create_dir_all(src.join("data/tool")).unwrap();
        std::fs::write(src.join("data/tool/x.bin"), [0u8, 255, 3]).unwrap();

        let read = crate::formats_io::import_ufo_v3(&src).unwrap();
        assert!(!read.kerning_classes.contains_key("testGroup"), "a plain group is not for kerning");
        assert_eq!(read.glyphs["A"].mark_color, Some([255, 128, 0, 255]));
        assert!(left_behind(&read, std::path::Path::new("a.glyphs")).is_some());
        // Through the native file as well.
        let mut read = crate::project_io::project_from_str(&crate::project_io::project_to_string(&read)).unwrap();
        let out = dir.join("b.ufo");
        let all = |p: &FontProject| {
            let _ = std::fs::remove_dir_all(&out);
            crate::formats_io::export_ufo_v3(p, "Regular", &out).unwrap();
            ["fontinfo.plist", "lib.plist", "groups.plist", "glyphs/A_.glif", "layercontents.plist"].map(|f| std::fs::read_to_string(out.join(f)).unwrap_or_default())
        };
        let [info, lib, groups, glif, layers] = all(&read);
        for t in ["Own-Name", "<integer>2004</integer>", "<dict><key>x</key><integer>5</integer></dict>", "<array><integer>8</integer></array>", "<integer>80</integer><integer>90</integer>"] {
            assert!(info.contains(t), "{t}: {info}");
        }
        assert!(lib.contains("<key>com.tool.on</key>\n<true/>") && lib.matches("public.glyphOrder").count() == 1);
        assert!(groups.contains("<key>testGroup</key>"));
        for t in ["<note>look &amp; see</note>", "<guideline x=\"3\"/>", "1,0.501,0,1", "<date>2020-01-01T00:00:00Z</date>"] {
            assert!(glif.contains(t), "{t}: {glif}");
        }
        assert!(layers.contains("<string>notes</string>") && out.join("glyphs.master1/contents.plist").exists());
        assert_eq!(std::fs::read(out.join("data/tool/x.bin")).unwrap(), [0, 255, 3]);

        // Changes win over what was read, and names made for another family go.
        crate::actions::run(&mut read, "rename", "Alpha", &["A".into()]).unwrap();
        crate::actions::run(&mut read, "family", "Other", &["O".into()]).unwrap();
        crate::actions::run(&mut read, "version", "2.5", &["O".into()]).unwrap();
        let [info, lib, groups, _, _] = all(&read);
        assert!(!info.contains("Own-Name") && info.contains("<key>versionMinor</key>\n  <integer>500</integer>"));
        assert!(lib.contains("<key>public.skipExportGlyphs</key>\n<array>\n<string>Alpha</string>\n</array>") && groups.contains("<string>Alpha</string>"));
        assert!(std::fs::read_to_string(out.join("glyphs/A_lpha.glif")).unwrap().contains("look &amp; see"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn actions_set_the_font_info() {
        let mut p = crate::opentype::seed_demo_project();
        let mut run = |id: &str, v: &str| crate::actions::run(&mut p, id, v, &[]);
        for (id, v) in [("license", "OFL 1.1"), ("vendor_id", "ABCD"), ("embedding", "editable"), ("typo_metrics", "no"), ("hhea", "1 -2 3"), ("win", "4 5")] {
            run(id, v).unwrap();
        }
        assert!(run("vendor_id", "ABCDE").is_err() && run("win", "4 -5").is_err() && run("typo_metrics", "maybe").is_err());
        for (id, v) in [("license", "OFL 1.1"), ("vendor_id", "ABCD"), ("embedding", "editable"), ("typo_metrics", "no"), ("hhea", "1 -2 3"), ("win", "4 5")] {
            assert_eq!(crate::actions::current_value(&p, id).as_deref(), Some(v), "{id}");
        }
        crate::actions::run(&mut p, "license", "", &[]).unwrap();
        crate::actions::run(&mut p, "hhea", "auto", &[]).unwrap();
        assert!(p.info.names.is_empty() && p.masters[0].metrics.hhea_ascender.is_none());
    }
}
