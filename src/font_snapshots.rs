//! Snapshots of glyphs inside a compiled font, in a table of its own (`GFsn`) that every other
//! program passes over. Only written when the font info asks for it: whoever has the font could
//! read the older drawings.
//!
//! The table is version 1 (16 bits), the length of the text (32 bits) and the text packed with
//! zlib. A line of the text is `master`, name, place on the axes; `ref`, glyph name, glyph number,
//! for the parts the drawings use; or `glyph`, glyph number, snapshots as in source files.

use crate::model::FontProject;
use std::collections::BTreeMap;

pub(crate) const TABLE: &str = "GFsn";

/// The table for an export with the glyphs of `order`: of one master, or of all of them.
pub(crate) fn table(project: &FontProject, order: &[String], master: Option<&str>) -> Option<(&'static str, Vec<u8>)> {
    if !project.info.keep_snapshots {
        return None;
    }
    let place: BTreeMap<&str, usize> = order.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let (mut lines, mut parts) = (String::new(), BTreeMap::new());
    for (gid, g) in order.iter().enumerate().filter_map(|(i, n)| Some((i, project.glyphs.get(n)?))) {
        let text = crate::project_io::snapshots_to_text(g, master);
        if text.is_empty() {
            continue;
        }
        lines.push_str(&format!("glyph\t{}\t{}\n", gid, text.replace('\n', " ")));
        for name in g.snapshots.iter().flat_map(|s| &s.layer.elements).filter_map(|e| e.component_ref.as_deref()) {
            if let Some(at) = place.get(name) {
                parts.insert(name, *at);
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    let mut text: String = parts.iter().map(|(n, at)| format!("ref\t{}\t{}\n", n, at)).collect();
    for m in project.masters.iter().filter(|m| master.is_none_or(|x| x == m.name)) {
        let at: Vec<String> = m.location.iter().map(|(tag, v)| format!("{}={}", tag, v)).collect();
        text.push_str(&format!("master\t{}\t{}\n", m.name, at.join(",")));
    }
    text.push_str(&lines);
    let mut out = vec![0, 1];
    out.extend((text.len() as u32).to_be_bytes());
    out.extend(crate::brotli::zlib(text.as_bytes()));
    Some((TABLE, out))
}

/// Puts the snapshots of the table back into the glyphs of an opened font.
pub(crate) fn read(project: &mut FontProject, d: &[u8], names: &[String]) {
    let text = (d.len() > 8 && d[..2] == [0, 1]).then(|| u32::from_be_bytes([d[2], d[3], d[4], d[5]]) as usize).filter(|n| *n < 1 << 26);
    let Some(text) = text.and_then(|n| crate::trace::inflate(&d[8..], n)).and_then(|t| String::from_utf8(t).ok()) else {
        project.notes.push("the snapshots in the font cannot be read".into());
        return;
    };
    // What masters and glyphs are called in the opened font.
    let (mut masters, mut parts) = (BTreeMap::new(), BTreeMap::new());
    for line in text.lines() {
        let [kind, a, b] = line.splitn(3, '\t').collect::<Vec<_>>()[..] else { continue };
        match kind {
            "master" => {
                let at: BTreeMap<&str, f32> = b.split(',').filter_map(|p| p.split_once('=')).filter_map(|(t, v)| Some((t, v.parse().ok()?))).collect();
                let here = |m: &&crate::model::MasterDef| {
                    project.axes.iter().all(|x| {
                        let v = |own: Option<f32>| own.unwrap_or(x.default);
                        (v(m.location.get(&x.tag).copied()) - v(at.get(x.tag.as_str()).copied())).abs() < 0.51
                    })
                };
                if let Some(m) = project.masters.iter().find(here) {
                    masters.insert(a, m.name.clone());
                }
            }
            "ref" => {
                parts.extend(b.parse().ok().and_then(|i: usize| names.get(i)).map(|n| (a, n.clone())));
            }
            "glyph" => {
                let Some(name) = a.parse().ok().and_then(|i: usize| names.get(i)) else { continue };
                let mut all = crate::project_io::snapshots_from_text(name, b, &mut project.notes);
                for s in &mut all {
                    if let Some(m) = masters.get(s.layer.master_name.as_str()) {
                        s.layer.master_name = m.clone();
                    }
                    for r in s.layer.elements.iter_mut().filter_map(|e| e.component_ref.as_mut()) {
                        if let Some(n) = parts.get(r.as_str()) {
                            *r = n.clone();
                        }
                    }
                }
                if let Some(g) = project.glyphs.get_mut(name) {
                    g.snapshots = all;
                }
            }
            _ => {}
        }
    }
    project.info.keep_snapshots = true;
}

#[cfg(test)]
mod tests {
    use crate::actions::run;

    #[test]
    fn a_font_holds_snapshots_only_when_asked() {
        let mut p = crate::opentype::seed_demo_project();
        let a = ["A".to_string()];
        p.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().elements.push(crate::model::Element::component("O", "O", crate::model::Pt::new(40.0, 10.0)));
        run(&mut p, "snapshot_save", "first draft", &a).unwrap();
        let has = |d: &[u8]| (0..d[5] as usize).any(|i| &d[12 + 16 * i..16 + 16 * i] == b"GFsn");
        let variable = |p: &_| crate::ttf_compiler::try_compile_variable_ttf(p).unwrap();
        assert!(!has(&variable(&p)) && !has(&crate::otf_cff::compile_static_otf(&p, "Black")));
        run(&mut p, "export_snapshots", "yes", &a).unwrap();
        let widths = |p: &crate::model::FontProject| {
            let mut all: Vec<_> = p.glyphs["A"].snapshots.iter().map(|s| (s.name.clone(), s.layer.advance_width as i32, s.layer.elements.len())).collect();
            all.sort();
            all
        };
        let fonts = [(variable(&p), 3), (crate::ttf_compiler::try_compile_variable_otf(&p).unwrap(), 3), (crate::ttf_compiler::compile_static_ttf(&p, "Black"), 1), (crate::ttf_compiler::compile_static_ttf_hinted(&p, "Black"), 1), (crate::otf_cff::compile_static_otf(&p, "Black"), 1)];
        for (font, count) in fonts {
            for font in [crate::woff::encode_woff2(&font).unwrap(), font] {
                let mut back = crate::importers::import_ttf_bytes(&font).unwrap();
                assert!(back.info.keep_snapshots && back.notes.is_empty(), "{:?}", back.notes);
                assert_eq!(back.glyphs["A"].snapshots.len(), count);
                if count == 3 {
                    assert_eq!(widths(&back), widths(&p));
                }
                // Each belongs to a master of the opened font, so it can be brought back.
                assert!(back.glyphs["A"].snapshots.iter().all(|s| back.masters.iter().any(|m| m.name == s.layer.master_name)));
                let want = back.glyphs["A"].snapshots[0].clone().layer;
                back.glyphs.get_mut("A").unwrap().layers.get_mut(&want.master_name).unwrap().advance_width += 70.0;
                run(&mut back, "snapshot_restore", "first draft", &a).unwrap();
                assert_eq!(back.glyphs["A"].layers[&want.master_name].advance_width, want.advance_width);
            }
        }
        // A damaged table is named, and the font opens.
        let mut font = variable(&p);
        let at = (0..font[5] as usize).map(|i| 12 + 16 * i).find(|i| &font[*i..*i + 4] == b"GFsn").unwrap();
        let from = u32::from_be_bytes([font[at + 8], font[at + 9], font[at + 10], font[at + 11]]) as usize;
        font[from + 8..from + 40].fill(0xFF);
        let back = crate::importers::import_ttf_bytes(&font).unwrap();
        assert!(back.glyphs["A"].snapshots.is_empty() && back.notes.iter().any(|n| n.contains("snapshots")), "{:?}", back.notes);
    }
}
