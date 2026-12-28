//! Where the text cursor stands inside a ligature: the ligature carets of `GDEF`. They are anchors
//! named `caret_1`, `caret_2` and so on, as in Glyphs and UFO sources, so each master has its own.

use crate::gsub::{count_at, coverage, encode_coverage, link, p16, spend, start_table, u16_at};
use crate::gvar_import::VarStore;
use crate::model::{Anchor, FontProject, Pt};
use std::collections::BTreeMap;

pub fn is_caret(name: &str) -> bool {
    name.strip_prefix("caret_").is_some_and(|n| n.parse::<usize>().is_ok())
}

/// Read the carets of a `GDEF` table into anchors of every layer. `store` is its variation store,
/// `places` where the masters other than the default lie.
pub fn read(d: &[u8], store: &[u8], names: &[String], places: &[(String, Vec<f32>)], p: &mut FontProject) {
    let list = link(d, 0, 8);
    if d.len() < 12 || list == 0 {
        return;
    }
    start_table(d);
    let there: BTreeMap<&str, VarStore> = places.iter().filter_map(|(m, at)| Some((m.as_str(), VarStore::new(store, at)?))).collect();
    let glyphs = coverage(d, link(d, list, list));
    for (i, gid) in glyphs.iter().enumerate().take(count_at(d, list + 2, 2)) {
        let at = link(d, list, list + 4 + i * 2);
        let Some(g) = names.get(*gid as usize).and_then(|n| p.glyphs.get_mut(n)).filter(|_| at != 0) else { continue };
        // The number of a point (format 2) means nothing once an outline is edited: left out.
        let carets: Vec<usize> = (0..count_at(d, at, 2)).map(|k| link(d, at, at + 2 + k * 2)).filter(|c| *c != 0 && matches!(u16_at(d, *c), 1 | 3)).take(64).collect();
        for (master, l) in &mut g.layers {
            // A damaged table may name a glyph twice, or lead every glyph to the same long list.
            if l.anchors.iter().any(|a| is_caret(&a.name)) || !spend(carets.len()) {
                continue;
            }
            for (k, c) in carets.iter().enumerate() {
                let mut x = u16_at(d, c + 2) as u16 as i16 as f32;
                let dev = if u16_at(d, *c) == 3 { link(d, *c, c + 4) } else { 0 };
                if dev != 0 && u16_at(d, dev + 4) == 0x8000 {
                    x += there.get(master.as_str()).map_or(0.0, |s| s.delta(u16_at(d, dev), u16_at(d, dev + 2)));
                }
                l.anchors.push(Anchor { name: format!("caret_{}", k + 1), pt: Pt::new(x.round(), 0.0) });
            }
        }
    }
}

/// The carets of a glyph from left to right, each with its place in every one of `masters`.
fn places(p: &FontProject, glyph: &str, masters: &[String]) -> Vec<Vec<f32>> {
    let layers: Vec<_> = masters.iter().map(|m| crate::instances::layer_at(p, glyph, m)).collect();
    let Some(Some(first)) = layers.first() else { return Vec::new() };
    let mut out: Vec<Vec<f32>> = Vec::new();
    for a in first.anchors.iter().filter(|a| is_caret(&a.name)) {
        let x = |l: &Option<std::borrow::Cow<crate::model::GlyphLayer>>| l.as_ref().and_then(|l| l.anchors.iter().find(|b| b.name == a.name)).map_or(a.pt.x, |b| b.pt.x).round();
        out.push(layers.iter().map(x).collect());
    }
    out.sort_by(|a, b| a[0].total_cmp(&b[0]));
    out
}

/// Add the carets to a `GDEF` table, which may be empty. `masters` starts with the one the font is
/// at; for each caret that differs in the others, its differences go to `rows` of the store.
pub fn add(gdef: Vec<u8>, p: &FontProject, gid: &BTreeMap<String, u16>, masters: &[String], rows: &mut Vec<Vec<f32>>) -> Vec<u8> {
    let mut all: Vec<(u16, Vec<Vec<f32>>)> = Vec::new();
    for (name, g) in p.glyphs.iter().filter(|(_, g)| g.layers.values().any(|l| l.anchors.iter().any(|a| is_caret(&a.name)))) {
        let carets = places(p, &g.name, masters);
        if let Some(id) = gid.get(name).filter(|_| !carets.is_empty()) {
            all.push((*id, carets));
        }
    }
    if all.is_empty() {
        return gdef;
    }
    all.sort_by_key(|a| a.0);
    let before = rows.len();
    let cover = encode_coverage(&all.iter().map(|a| a.0).collect::<Vec<_>>());
    let mut list = Vec::new();
    let head = 4 + all.len() * 2;
    p16(&mut list, head);
    p16(&mut list, all.len());
    let mut body = cover;
    for (_, carets) in &all {
        p16(&mut list, head + body.len());
        let (mut heads, mut values) = (Vec::new(), Vec::new());
        p16(&mut heads, carets.len());
        for c in carets {
            p16(&mut heads, 2 + carets.len() * 2 + values.len());
            let x = c[0].clamp(-32768.0, 32767.0) as i16 as u16 as usize;
            if c.iter().all(|v| *v == c[0]) || rows.len() >= 0xFFFF {
                p16(&mut values, 1);
                p16(&mut values, x);
                continue;
            }
            // Format 3, with its variation index right behind it.
            for v in [3, x, 6, 0, rows.len(), 0x8000] {
                p16(&mut values, v);
            }
            rows.push(c[1..].iter().map(|v| v - c[0]).collect());
        }
        body.extend(heads);
        body.extend(values);
    }
    let mut out = if gdef.is_empty() { vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] } else { gdef };
    if out.len() > 0xFFFF || head + body.len() > 0xFFFF {
        // Out of reach of the offsets.
        rows.truncate(before);
        return out;
    }
    let at = (out.len() as u16).to_be_bytes();
    out[8..10].copy_from_slice(&at);
    out.extend(list);
    out.extend(body);
    out
}

/// Put carets between the letters of ligatures, halfway between their ink, in every master.
/// `missing` leaves glyphs alone that have carets, `all` places them anew, `none` removes them.
pub fn run_action(p: &mut FontProject, how: &str, glyphs: &[String]) -> Result<String, String> {
    if !matches!(how, "missing" | "all" | "none") {
        return Err("type missing, all or none".into());
    }
    let (mut done, mut unknown) = (0, Vec::new());
    for name in glyphs {
        let Some(g) = p.glyphs.get(name) else { continue };
        let has = g.layers.values().any(|l| l.anchors.iter().any(|a| is_caret(&a.name)));
        if has && how == "missing" || !has && how == "none" {
            continue;
        }
        let mut new: BTreeMap<String, Vec<f32>> = BTreeMap::new();
        if how != "none" {
            new = g.layers.iter().map(|(m, l)| (m.clone(), crate::lig_anchors::gaps(p, name, l, m))).collect();
            let count = new.values().next().map_or(0, Vec::len);
            if count == 0 || new.values().any(|v| v.len() != count) {
                if crate::lig_anchors::is_ligature(p, name) {
                    unknown.push(name.clone());
                }
                continue;
            }
        }
        for (m, l) in p.glyphs.get_mut(name).into_iter().flat_map(|g| &mut g.layers) {
            l.anchors.retain(|a| !is_caret(&a.name));
            let xs = new.get(m).into_iter().flatten().enumerate();
            l.anchors.extend(xs.map(|(i, x)| Anchor { name: format!("caret_{}", i + 1), pt: Pt::new(x.round(), 0.0) }));
        }
        done += 1;
    }
    let left = if unknown.is_empty() { String::new() } else { format!("; the letters are not known in {}: place `caret_1` there by hand", unknown[..unknown.len().min(20)].join(", ")) };
    Ok(format!("{done} ligature(s){left}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carets(p: &FontProject, master: &str) -> Vec<(String, f32)> {
        p.glyphs["f_i"].layers[master].anchors.iter().filter(|a| is_caret(&a.name)).map(|a| (a.name.clone(), a.pt.x)).collect()
    }

    /// A ligature drawn from two letters, the second one wider in the last master.
    fn font() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        let r = crate::codemode::execute_script(&mut p, "action(\"new_glyph\", \"f_i 900\"); action(\"new_glyph\", \"f 400\"); action(\"new_glyph\", \"i 500\")");
        assert!(r.ok, "{:?}", r.error);
        for (m, right) in [("Thin", 460.0), ("Regular", 440.0), ("Black", 420.0)] {
            for (g, l, r) in [("f", 40.0, 360.0), ("i", right - 400.0, 440.0)] {
                let script = format!("set_outline(\"{g}\", \"{m}\", \"M {l} 0 L {l} 700 L {r} 700 L {r} 0 Z\")");
                assert!(crate::codemode::execute_script(&mut p, &script).ok);
            }
            let e = |g: &str, x: f32| {
                let mut e = crate::model::Element::outline("part", Vec::new());
                (e.component_ref, e.offset) = (Some(g.into()), Pt::new(x, 0.0));
                e
            };
            p.glyphs.get_mut("f_i").unwrap().layers.get_mut(m).unwrap().elements = vec![e("f", 0.0), e("i", 400.0)];
        }
        crate::actions::run(&mut p, "ligature_carets", "missing", &["f_i".into()]).unwrap();
        p
    }

    #[test]
    fn carets_are_made_between_the_letters_and_survive_export() {
        let p = font();
        // Halfway between the ink of f, which ends at 360, and that of i.
        assert_eq!(carets(&p, "Regular"), [("caret_1".to_string(), 400.0)]);
        assert_eq!((carets(&p, "Thin")[0].1, carets(&p, "Black")[0].1), (410.0, 390.0));
        let otf = crate::otf_cff::compile_static_otf(&p, "Black");
        for data in [crate::ttf_compiler::compile_static_ttf(&p, "Black"), otf] {
            let q = crate::importers::import_ttf_bytes(&data).unwrap();
            assert_eq!(carets(&q, &q.default_master_name()), [("caret_1".to_string(), 390.0)]);
        }
        let q = crate::importers::import_ttf_bytes(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()).unwrap();
        let mut at: Vec<f32> = q.masters.iter().map(|m| carets(&q, &m.name)[0].1).collect();
        at.sort_by(f32::total_cmp);
        // One more master lies inside the axis, where a curved path of the demo font bends.
        assert_eq!((at[0], at[at.len() - 1]), (390.0, 410.0));
        assert!(at.contains(&400.0) && at.iter().all(|x| (390.0..=410.0).contains(x)));
    }
}
