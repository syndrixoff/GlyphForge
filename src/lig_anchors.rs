//! Anchors of ligatures (`top_1`, `top_2` …) worked out from the anchors of their parts.

use crate::model::{Anchor, FontProject, GlyphLayer, Pt};
use std::collections::{BTreeMap, BTreeSet};

/// No ligature has more letters; a name or a glyph that says so is damaged.
const MOST_LETTERS: usize = 64;

/// One letter of a ligature, where it stands in the ligature.
struct Part {
    anchors: BTreeMap<String, Pt>,
    /// The ink, for a top or bottom the part has no anchor for.
    ink: Option<(f32, f32, f32, f32)>,
}

/// A glyph name without its ending, and without the script such as `-ar`.
fn stem(name: &str) -> &str {
    let n = name.split('.').next().unwrap_or(name);
    n.split('-').next().unwrap_or(n)
}

/// `-ar` of `lam_alef-ar.fina`, with the dash.
fn script(name: &str) -> &str {
    let n = name.split('.').next().unwrap_or(name);
    n.find('-').map_or("", |i| &n[i..])
}

fn right_to_left(p: &FontProject, name: &str, parts: &[String]) -> bool {
    matches!(script(name), "-ar" | "-fa" | "-hb" | "-syr" | "-nko")
        || parts.iter().filter_map(|n| p.glyphs.get(n)?.unicode.or_else(|| crate::glyph_db::unicode_for_name(n.split('.').next()?))).any(|c| matches!(c, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

pub(crate) fn is_ligature(p: &FontProject, name: &str) -> bool {
    let code = p.glyphs.get(name).and_then(|g| g.unicode).unwrap_or(0);
    stem(name).split('_').filter(|s| !s.is_empty()).count() > 1 || matches!(code, 0xFB00..=0xFB06 | 0xFBEA..=0xFDFB | 0xFEF5..=0xFEFC)
}

fn layer_of<'a>(p: &'a FontProject, glyph: &str, master: &str) -> Option<&'a GlyphLayer> {
    let layers = &p.glyphs.get(glyph)?.layers;
    layers.get(crate::smart::home(p, master)).or_else(|| layers.get(&p.default_master_name()))
}

/// The letters a part glyph stands for: more than one when it is a ligature itself.
fn slots(p: &FontProject, glyph: &str, master: &str, at: Pt, scale: Pt) -> Vec<Part> {
    let Some(l) = layer_of(p, glyph, master) else { return Vec::new() };
    let place = |q: Pt| Pt::new(at.x + q.x * scale.x, at.y + q.y * scale.y);
    let mut many: BTreeMap<usize, BTreeMap<String, Pt>> = BTreeMap::new();
    let mut one = BTreeMap::new();
    for a in l.anchors.iter().filter(|a| !a.name.starts_with('_')) {
        match a.name.rsplit_once('_').and_then(|(c, k)| Some((c, k.parse::<usize>().ok()?))) {
            Some((c, k)) => drop(many.entry(k).or_default().insert(c.to_string(), place(a.pt))),
            None => drop(one.insert(a.name.clone(), place(a.pt))),
        }
    }
    if !many.is_empty() {
        return many.into_values().map(|anchors| Part { anchors, ink: None }).collect();
    }
    let ink = crate::ttf_compiler::flatten_layer_components(p, l, master).bounds().map(|b| {
        let (a, c) = (place(Pt::new(b.0, b.1)), place(Pt::new(b.2, b.3)));
        (a.x.min(c.x), a.y.min(c.y), a.x.max(c.x), a.y.max(c.y))
    });
    vec![Part { anchors: one, ink }]
}

/// The parts of a ligature in reading order: its letter components, or else the glyphs its name
/// lists, side by side.
fn parts(p: &FontProject, name: &str, l: &GlyphLayer, master: &str) -> Vec<Part> {
    let mark = |n: &str| layer_of(p, n, master).is_some_and(|l| l.anchors.iter().any(|a| a.name.starts_with('_')));
    let mut comps: Vec<(String, Pt, Pt)> = l.elements.iter().filter(|e| e.visible).filter_map(|e| Some((e.component_ref.clone()?, e.offset, e.scale))).filter(|c| !mark(&c.0)).collect();
    let listed: Vec<&str> = stem(name).split('_').filter(|s| !s.is_empty()).collect();
    if comps.len() > MOST_LETTERS || listed.len() > MOST_LETTERS {
        return Vec::new();
    }
    if comps.len() > 1 {
        let names: Vec<String> = comps.iter().map(|c| c.0.clone()).collect();
        let back = if right_to_left(p, name, &names) { -1.0 } else { 1.0 };
        comps.sort_by(|a, b| (a.1.x * back).total_cmp(&(b.1.x * back)));
        // The name knows the order better than the places do.
        let mut left = comps.clone();
        let named: Vec<_> = listed.iter().filter_map(|n| Some(left.remove(left.iter().position(|c| stem(&c.0) == *n)?))).collect();
        if named.len() == comps.len() {
            comps = named;
        }
        return comps.iter().flat_map(|c| slots(p, &c.0, master, c.1, c.2)).collect();
    }
    if listed.len() < 2 {
        return Vec::new();
    }
    // Small capitals and the like are made of their own kind; positional forms are not.
    let ending = name.find('.').map_or("", |i| &name[i..]);
    let ending = if matches!(ending, ".init" | ".medi" | ".fina" | ".isol") { "" } else { ending };
    let found: Vec<String> = listed
        .iter()
        .filter_map(|n| [format!("{}{}{}", n, script(name), ending), format!("{}{}", n, script(name)), n.to_string()].into_iter().find(|g| g != name && p.glyphs.contains_key(g)))
        .collect();
    let widths: Vec<f32> = found.iter().filter_map(|n| Some(layer_of(p, n, master)?.advance_width)).collect();
    let total: f32 = widths.iter().sum();
    if found.len() != listed.len() || widths.len() != found.len() || total <= 0.0 {
        return Vec::new();
    }
    let k = l.advance_width / total;
    let back = right_to_left(p, name, &found);
    let mut pen = if back { l.advance_width } else { 0.0 };
    let mut out = Vec::new();
    for (g, w) in found.iter().zip(widths) {
        if back {
            pen -= w * k;
        }
        out.extend(slots(p, g, master, Pt::new(pen, 0.0), Pt::new(k, 1.0)));
        if !back {
            pen += w * k;
        }
    }
    out
}

/// Halfway between the ink of each two letters that stand side by side in a ligature, from left to
/// right; nothing when the letters are not known.
pub(crate) fn gaps(p: &FontProject, name: &str, l: &GlyphLayer, master: &str) -> Vec<f32> {
    let parts = parts(p, name, l, master);
    let mut ink: Vec<(f32, f32)> = parts.iter().filter_map(|s| s.ink.map(|b| (b.0, b.2))).collect();
    if ink.len() != parts.len() {
        return Vec::new();
    }
    ink.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
    ink.windows(2).map(|w| (w[0].1 + w[1].0) * 0.5).collect()
}

/// The anchors a ligature layer should have, and what could not be worked out.
fn wanted(p: &FontProject, name: &str, l: &GlyphLayer, master: &str, marks: &BTreeSet<String>) -> (Vec<(String, Pt)>, Vec<String>) {
    let parts = parts(p, name, l, master);
    if parts.len() < 2 {
        return Default::default();
    }
    let mut classes: BTreeSet<&str> = parts.iter().flat_map(|s| s.anchors.keys().map(String::as_str)).collect();
    classes.retain(|c| !matches!(*c, "entry" | "exit") && !c.starts_with(['#', '*']) && !c.starts_with("caret") && (marks.is_empty() || marks.contains(*c)));
    let (mut out, mut gaps) = (Vec::new(), Vec::new());
    for class in classes {
        for (i, part) in parts.iter().enumerate() {
            let at = part.anchors.get(class).copied().or_else(|| {
                let b = part.ink?;
                let y = match class {
                    "top" => b.3,
                    "bottom" => b.1.min(0.0),
                    _ => return None,
                };
                gaps.push(format!("{}_{} is taken from the ink, part {} has no `{}`", class, i + 1, i + 1, class));
                Some(Pt::new((b.0 + b.2) * 0.5, y))
            });
            match at {
                Some(at) => out.push((format!("{}_{}", class, i + 1), Pt::new(at.x.round(), at.y.round()))),
                None => gaps.push(format!("no {}_{}, part {} has no `{}`", class, i + 1, i + 1, class)),
            }
        }
    }
    (out, gaps)
}

/// `ligature_anchors`: add the missing ones, replace all, or only list them.
pub fn run_action(p: &mut FontProject, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    let mode = words.first().copied().unwrap_or("missing");
    if !matches!(mode, "missing" | "all" | "list") {
        return Err(format!("`{}` is not missing, all or list", mode));
    }
    let marks: BTreeSet<String> = p.glyphs.values().flat_map(|g| g.layers.values()).flat_map(|l| &l.anchors).filter_map(|a| a.name.strip_prefix('_').map(String::from)).collect();
    let default = p.default_master_name();
    let (mut lines, mut found, mut count) = (Vec::new(), 0, 0);
    for name in glyphs {
        let Some(g) = p.glyphs.get(name) else { return Err(format!("no glyph named `{}`", name)) };
        if !is_ligature(p, name) || g.layers.values().any(|l| l.anchors.iter().any(|a| a.name.starts_with('_'))) {
            continue;
        }
        let made: Vec<_> = g.layers.iter().map(|(m, l)| (m.clone(), wanted(p, name, l, m, &marks))).collect();
        if made.iter().all(|m| m.1 .0.is_empty()) {
            continue;
        }
        found += 1;
        for (master, (anchors, gaps)) in made {
            let Some(l) = p.glyphs.get_mut(name).and_then(|g| g.layers.get_mut(&master)) else { continue };
            let mut said = Vec::new();
            for (n, pt) in anchors {
                match l.anchors.iter_mut().find(|a| a.name == n) {
                    Some(a) if mode == "all" && a.pt != pt => a.pt = pt,
                    Some(_) if mode != "list" => continue,
                    Some(a) if a.pt == pt => continue,
                    Some(_) => {}
                    None if mode != "list" => l.anchors.push(Anchor { name: n.clone(), pt }),
                    None => {}
                }
                said.push(format!("{} {} {}", n, pt.x, pt.y));
            }
            count += said.len();
            // The text shows one master; the others are the same parts at their own places.
            if master == default && !(said.is_empty() && gaps.is_empty()) {
                let gaps = if gaps.is_empty() { String::new() } else { format!(" ({})", gaps.join("; ")) };
                lines.push(format!("{}: {}{}", name, said.join(", "), gaps));
            }
        }
    }
    if found == 0 {
        return Err("needs a ligature such as `f_i` whose parts have anchors: none of these is one".into());
    }
    let what = match mode {
        "list" => "would add or change",
        "all" => "added or changed",
        _ => "added",
    };
    Ok(format!("{} {} anchor(s) in {} ligature(s){}{}", what, count, found, if lines.is_empty() { "" } else { "\n" }, lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemode::execute_script;
    use crate::model::{Element, Glyph};

    fn glyph(p: &mut FontProject, name: &str, width: f32, anchors: &[(&str, f32, f32)], comps: &[(&str, f32)]) {
        let mut g = Glyph::new(name, None);
        for m in &p.masters {
            let mut l = GlyphLayer::new(m.name.clone(), width, comps.iter().map(|c| Element::component(c.0, c.0, Pt::new(c.1, 0.0))).collect());
            l.anchors = anchors.iter().map(|a| Anchor { name: a.0.into(), pt: Pt::new(a.1, a.2) }).collect();
            g.layers.insert(m.name.clone(), l);
        }
        p.glyph_order.push(name.into());
        p.glyphs.insert(name.into(), g);
    }

    fn anchors(p: &FontProject, g: &str) -> Vec<(String, f32, f32)> {
        let mut v: Vec<_> = p.glyphs[g].layers[&p.default_master_name()].anchors.iter().map(|a| (a.name.clone(), a.pt.x, a.pt.y)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    fn at(v: &[(&str, f32, f32)]) -> Vec<(String, f32, f32)> {
        v.iter().map(|a| (a.0.to_string(), a.1, a.2)).collect()
    }

    #[test]
    fn ligature_anchors_come_from_the_parts_in_reading_order() {
        let mut p = crate::opentype::seed_demo_project();
        glyph(&mut p, "acutecomb", 0.0, &[("_top", 0.0, 500.0)], &[]);
        glyph(&mut p, "lam-ar", 300.0, &[("top", 150.0, 700.0)], &[]);
        glyph(&mut p, "alef-ar", 200.0, &[("top", 100.0, 800.0)], &[]);
        // Right to left: the first letter stands at the right.
        glyph(&mut p, "lam_alef-ar", 500.0, &[("top_2", 1.0, 2.0)], &[("alef-ar", 0.0), ("lam-ar", 200.0)]);
        let run = |p: &mut FontProject, v: &str| crate::actions::run(p, "ligature_anchors", v, &["lam_alef-ar".into()]).unwrap();
        let said = run(&mut p, "list");
        assert!(said.contains("top_1 350 700") && said.contains("top_2 100 800"), "{said}");
        assert_eq!(anchors(&p, "lam_alef-ar"), at(&[("top_2", 1.0, 2.0)]));
        run(&mut p, "missing");
        assert_eq!(anchors(&p, "lam_alef-ar"), at(&[("top_1", 350.0, 700.0), ("top_2", 1.0, 2.0)]));
        run(&mut p, "all");
        assert_eq!(anchors(&p, "lam_alef-ar"), at(&[("top_1", 350.0, 700.0), ("top_2", 100.0, 800.0)]));
        // Through Code Mode on every glyph, as a proposal.
        let r = execute_script(&mut p, "action_all(\"ligature_anchors\", \"all\")");
        assert!(r.ok, "{:?}", r.error);
    }

    #[test]
    fn a_drawn_ligature_takes_the_letters_its_name_lists() {
        let mut p = crate::opentype::seed_demo_project();
        glyph(&mut p, "f", 300.0, &[("top", 150.0, 700.0), ("entry", 0.0, 0.0)], &[]);
        glyph(&mut p, "f_f", 500.0, &[], &[]);
        glyph(&mut p, "f_f_f", 900.0, &[], &[("f_f", 0.0), ("f", 600.0)]);
        crate::actions::run(&mut p, "ligature_anchors", "", &["f_f".into()]).unwrap();
        assert_eq!(anchors(&p, "f_f"), at(&[("top_1", 125.0, 700.0), ("top_2", 375.0, 700.0)]));
        // A ligature inside a ligature counts as its letters.
        crate::actions::run(&mut p, "ligature_anchors", "", &["f_f_f".into()]).unwrap();
        assert_eq!(anchors(&p, "f_f_f"), at(&[("top_1", 125.0, 700.0), ("top_2", 375.0, 700.0), ("top_3", 750.0, 700.0)]));
        assert!(crate::actions::run(&mut p, "ligature_anchors", "", &["f".into()]).is_err());
        // Small capitals take the anchors of small capitals.
        glyph(&mut p, "f.sc", 300.0, &[("top", 150.0, 500.0)], &[]);
        glyph(&mut p, "f_f.sc", 600.0, &[], &[]);
        crate::actions::run(&mut p, "ligature_anchors", "", &["f_f.sc".into()]).unwrap();
        assert_eq!(anchors(&p, "f_f.sc"), at(&[("top_1", 150.0, 500.0), ("top_2", 450.0, 500.0)]));
    }

    #[test]
    fn a_ligature_keeps_its_later_parts_when_the_first_has_no_anchor() {
        let mut p = crate::opentype::seed_demo_project();
        glyph(&mut p, "acutecomb", 0.0, &[("_top", 0.0, 500.0)], &[]);
        glyph(&mut p, "j_i", 800.0, &[("top_2", 600.0, 600.0)], &[]);
        crate::actions::run(&mut p, "mark_features", "", &[]).unwrap();
        let fea = execute_script(&mut p, "get_features()").logs.join("\n");
        let lig = fea.split_once("pos ligature j_i").map(|l| l.1.split_once(';').unwrap().0).unwrap_or("");
        assert!(lig.contains("<anchor NULL>") && lig.contains("<anchor 600 600>"), "{fea}");
    }

}
