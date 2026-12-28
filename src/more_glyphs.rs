//! More glyphs for a font: empty or composed ones for characters it lacks, and copies from
//! another font file.

use crate::compare::Reference;
use crate::encodings::{Encoding, Slot, STANDARD};
use crate::instances::{layer_at, Mixer};
use crate::model::{FontProject, Glyph, GlyphLayer};
use std::collections::{BTreeMap, BTreeSet};

/// A list cannot ask for more than this.
const MOST: usize = 20_000;

fn code(t: &str) -> Option<u32> {
    let h = t.strip_prefix("U+").or_else(|| t.strip_prefix("u+"))?;
    u32::from_str_radix(h, 16).ok().filter(|u| char::from_u32(*u).is_some())
}

/// Whether a code point stands for a character that shows: the standard library writes all others
/// as escapes. A mark is only escaped on its own.
fn is_there(c: char) -> bool {
    !format!("a{c}").escape_debug().to_string().contains("\\u{")
}

/// Whether a glyph comes back to itself through its components.
fn holds_itself(p: &FontProject, name: &str) -> bool {
    let (mut open, mut seen) = (vec![name.to_string()], BTreeSet::new());
    while let Some(n) = open.pop() {
        for part in p.glyphs.get(&n).into_iter().flat_map(|g| g.layers.values()).flat_map(|l| &l.elements).filter_map(|e| e.component_ref.as_ref()) {
            if part == name {
                return true;
            }
            if seen.insert(part.clone()) {
                open.push(part.clone());
            }
        }
    }
    false
}

/// Add glyphs for characters, `U+0E01-U+0E3A` ranges, glyph names and built-in encodings. Letters
/// with accents are built from their parts where the font has them.
pub fn add(p: &mut FontProject, what: &str) -> Result<String, String> {
    let mut slots: Vec<Slot> = Vec::new();
    let mut lines = String::new();
    for t in what.split_whitespace() {
        if let Some((a, b)) = t.split_once('-').and_then(|(a, b)| Some((code(a)?, code(b)?))) {
            if a > b || (b - a) as usize >= MOST {
                return Err(format!("`{t}` is not a range of at most {MOST} characters"));
            }
            // Codes that stand for no character are left out.
            (a..=b).filter(|u| char::from_u32(*u).is_some_and(is_there)).for_each(|u| lines.push_str(&format!("U+{u:04X}\n")));
        } else if STANDARD.iter().any(|s| s.0.eq_ignore_ascii_case(t)) {
            slots.extend(Encoding::open(t)?.slots);
        } else if code(t).is_some() || t.len() > 1 && t.is_ascii() {
            lines.push_str(&format!("{t}\n"));
        } else {
            t.chars().for_each(|c| lines.push_str(&format!("U+{:04X}\n", c as u32)));
        }
        if lines.len() > MOST * 12 {
            return Err(format!("more than {MOST} glyphs at once"));
        }
    }
    if !lines.is_empty() {
        slots.extend(crate::encodings::parse(&lines)?);
    }
    if slots.is_empty() {
        return Err("type characters, U+0E01-U+0E3A, glyph names, or latin1, win1252, macroman, adobe".into());
    }
    let list = Encoding { title: "the list".into(), slots };
    let have = list.filled(p);
    let missing: BTreeSet<u32> = list.slots.iter().zip(&have).filter(|(_, h)| h.is_none()).filter_map(|(s, _)| s.unicode).collect();
    let built = missing.iter().filter(|u| crate::actions::compose(p, &format!("U+{u:04X}")).is_ok()).count();
    let empty = list.add_missing(p, None)?;
    let there = have.iter().filter(|h| h.is_some()).count();
    let names = if empty.is_empty() { String::new() } else { format!(": {}{}", empty[..empty.len().min(60)].join(" "), if empty.len() > 60 { " …" } else { "" }) };
    Ok(format!("{} glyphs added, {built} of them built from their parts; {there} were there. To draw{names}", built + empty.len()))
}

/// The drawing of a glyph of `from` for a master of `p`, in the units of `p`; `flat` draws its
/// components out.
fn drawing(p: &FontProject, from: &FontProject, name: &str, master: &crate::model::MasterDef, flat: bool) -> Option<GlyphLayer> {
    let there = from.masters.iter().filter(|m| !m.partial);
    let same = there.clone().find(|m| !m.location.is_empty() && m.location == master.location).or_else(|| there.clone().find(|m| m.name == master.name));
    let (l, home) = match same {
        Some(m) => (layer_at(from, name, &m.name)?.into_owned(), m),
        None => {
            // Only the axes both fonts have, inside the range of the other font.
            let at = from.axes.iter().filter_map(|a| Some((a.tag.clone(), master.location.get(&a.tag)?.clamp(a.min, a.max)))).collect();
            let home = from.default_master_name();
            let l = Mixer::new(from, &at).ok().and_then(|m| m.glyph(from, &from.glyphs[name])).or_else(|| Some(layer_at(from, name, &home)?.into_owned()))?;
            (l, from.master(&home)?)
        }
    };
    // Filters and places on axes mean nothing here: take what they draw.
    let special = flat || crate::effects::has_filters(&l) || l.elements.iter().any(|e| !e.location.is_empty());
    let mut l = if special { crate::ttf_compiler::flatten_layer_components(from, &l, &home.name) } else { l };
    let k = p.master(&master.name)?.metrics.upm / home.metrics.upm.max(16.0);
    if k != 1.0 {
        crate::actions::transform(&mut l, [k, 0.0, 0.0, k, 0.0, 0.0]);
        l.elements.iter_mut().filter(|e| e.component_ref.is_some()).for_each(|e| e.scale = e.scale.scale(1.0 / k));
        l.advance_width *= k;
    }
    let mut new = GlyphLayer::new(master.name.clone(), l.advance_width, l.elements);
    (new.anchors, new.hints) = (l.anchors, l.hints);
    Some(new)
}

/// Whether a glyph of this font has the outlines that its partner in the other one has.
fn alike(p: &FontProject, from: &FontProject, name: &str, here: &str, m: &crate::model::MasterDef) -> bool {
    let points = |l: &GlyphLayer| -> Vec<(i32, i32)> {
        let mut all: Vec<_> = l.elements.iter().flat_map(|e| &e.contours).flat_map(|c| &c.nodes).map(|n| (n.pt.x.round() as i32, n.pt.y.round() as i32)).collect();
        all.sort_unstable();
        all
    };
    let mine = layer_at(p, here, &m.name).map(|l| crate::ttf_compiler::flatten_layer_components(p, &l, &m.name));
    let theirs = drawing(p, from, name, m, true);
    mine.zip(theirs).is_some_and(|(a, b)| {
        let (a, b) = (points(&a), points(&b));
        a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x.0 - y.0).abs() <= 1 && (x.1 - y.1).abs() <= 1)
    })
}

/// Copy glyphs from the font file at `path`: names, characters or `*` for all this font lacks,
/// with the glyphs their components need. `replace` lets them take the place of glyphs here.
pub fn copy(p: &mut FontProject, path: &str, what: &str) -> Result<String, String> {
    let other = Reference::open(path.trim())?;
    let from = &other.project;
    let mut words: Vec<&str> = what.split_whitespace().collect();
    let replace = words.last() == Some(&"replace") && words.len() > 1;
    if replace {
        words.pop();
    }
    if words.is_empty() {
        return Err("needs the font file, then `|` and glyphs: `Other.ttf | A B adieresis`, or `*` for all that this font lacks".into());
    }
    let codes = |f: &FontProject| -> BTreeMap<u32, String> { f.glyphs.iter().flat_map(|(n, g)| g.all_unicodes().into_iter().map(move |u| (u, n.clone()))).collect() };
    let (ours, theirs) = (codes(p), codes(from));
    // The name a glyph of the other font has here: that of its character, else its own.
    let here = |n: &str| from.glyphs[n].all_unicodes().iter().find_map(|u| ours.get(u).cloned()).unwrap_or_else(|| n.to_string());
    let mut asked: Vec<String> = Vec::new();
    for w in &words {
        if *w == "*" {
            asked.extend(from.glyphs.keys().filter(|n| n.as_str() != ".notdef" && !p.glyphs.contains_key(&here(n))).cloned());
        } else if from.glyphs.contains_key(*w) {
            asked.push(w.to_string());
        } else {
            let wanted: Vec<u32> = code(w).map_or_else(|| w.chars().map(u32::from).collect(), |u| vec![u]);
            for u in wanted {
                asked.push(theirs.get(&u).filter(|_| code(w).is_some() || !w.is_ascii() || w.len() == 1).cloned().ok_or_else(|| format!("{} has no glyph `{w}`", other.name))?);
            }
        }
    }
    let mut seen = BTreeSet::new();
    asked.retain(|n| seen.insert(n.clone()));
    let taken: Vec<String> = asked.iter().map(|n| here(n)).filter(|n| p.glyphs.contains_key(n)).collect();
    if !taken.is_empty() && !replace {
        return Err(format!("this font has {} already: add `replace` at the end to draw over", taken[..taken.len().min(10)].join(", ")));
    }
    // Parts that are missing here come along.
    let (mut all, mut i) = (asked.clone(), 0);
    while i < all.len() {
        let parts: Vec<String> = from.glyphs[&all[i]].layers.values().flat_map(|l| &l.elements).filter_map(|e| e.component_ref.clone()).collect();
        for n in parts {
            if from.glyphs.contains_key(&n) && !p.glyphs.contains_key(&here(&n)) && seen.insert(n.clone()) {
                all.push(n);
            }
        }
        i += 1;
    }
    let (mut lost, mut drawn_out) = (0, BTreeSet::new());
    let copied: BTreeSet<&String> = all.iter().collect();
    let mut same: BTreeMap<(String, String), bool> = BTreeMap::new();
    let mut made: Vec<Glyph> = Vec::new();
    for n in &all {
        let g = &from.glyphs[n];
        let name = here(n);
        let old = p.glyphs.get(&name);
        let mut new = Glyph::new(name.clone(), old.map_or(g.unicode, |o| o.unicode));
        new.extra_unicodes = old.map_or(&g.extra_unicodes, |o| &o.extra_unicodes).clone();
        (new.mark_color, new.tags) = old.map_or((g.mark_color, g.tags.clone()), |o| (o.mark_color, o.tags.clone()));
        lost += usize::from(g.layers.values().any(|l| !l.bracket_layers.is_empty()) || !g.smart.axes.is_empty() || from.color.layers.contains_key(n));
        for m in p.masters.iter().filter(|m| !m.partial) {
            let read = |flat| drawing(p, from, n, m, flat).ok_or_else(|| format!("`{n}` cannot be read from {}", other.name));
            let mut l = read(false)?;
            // Parts that stay as they are here must look as they do there.
            let mut parts = l.elements.iter().filter_map(|e| e.component_ref.as_ref()).filter(|r| !copied.contains(r));
            let keeps = parts.all(|r| !from.glyphs.contains_key(r) || *same.entry((r.clone(), m.name.clone())).or_insert_with(|| alike(p, from, r, &here(r), m)));
            if !keeps {
                l = read(true)?;
                drawn_out.insert(n.clone());
            }
            for r in l.elements.iter_mut().filter_map(|e| e.component_ref.as_mut()).filter(|r| from.glyphs.contains_key(r.as_str())) {
                *r = here(r);
            }
            if l.elements.iter().any(|e| e.component_ref.as_ref() == Some(&name)) {
                return Err(format!("`{name}` would hold itself as a component"));
            }
            new.layers.insert(m.name.clone(), l);
        }
        made.push(new);
    }
    let codes_here: BTreeSet<u32> = p.glyphs.values().filter(|g| !made.iter().any(|m| m.name == g.name)).flat_map(|g| g.all_unicodes()).collect();
    for mut g in made {
        // A character belongs to one glyph.
        g.unicode = g.unicode.filter(|u| !codes_here.contains(u));
        g.extra_unicodes.retain(|u| !codes_here.contains(u));
        crate::actions::add_glyph(p, g);
    }
    if let Some(n) = all.iter().map(|n| here(n)).find(|n| holds_itself(p, n)) {
        return Err(format!("`{n}` would hold itself through its components"));
    }
    let along = all.len() - asked.len();
    let mut said = format!("Copied {} glyphs from {}", asked.len(), other.name);
    if along > 0 {
        said.push_str(&format!(", and {along} that their components need"));
    }
    if !drawn_out.is_empty() {
        said.push_str(&format!(". Without components, as their parts look different here: {}", drawn_out.len()));
    }
    if lost > 0 {
        said.push_str(&format!("\nwarning: {lost} have glyph swaps, own axes or colours in {}, which are not copied", other.name));
    }
    said.push_str(". Kerning and features are not copied");
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemode::execute_script;

    fn run(p: &mut FontProject, script: &str) -> Result<String, String> {
        let r = execute_script(p, script);
        if r.ok { Ok(r.logs.join("\n")) } else { Err(r.error.unwrap_or_default()) }
    }

    #[test]
    fn characters_ranges_names_and_accents_are_added() {
        let mut p = crate::opentype::seed_demo_project();
        let before = p.glyphs.len();
        run(&mut p, "action(\"add_glyphs\", \"ก U+0E02-U+0E04 A zz.alt\")").unwrap();
        assert_eq!(p.glyphs.len(), before + 5);
        assert!(p.glyphs.values().any(|g| g.unicode == Some(0xE01)) && p.glyphs.contains_key("zz.alt"));
        run(&mut p, "action(\"add_glyphs\", \"U+0E02\")").unwrap();
        assert_eq!(p.glyphs.len(), before + 5, "nothing twice");
        assert!(run(&mut p, "action(\"add_glyphs\", \"U+10FFFF-U+0000\")").is_err());
    }

    #[test]
    fn glyphs_come_from_another_font_with_their_parts() {
        let dir = std::env::temp_dir().join(format!("glyphforge-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("other.gforge");
        let mut q = crate::opentype::seed_demo_project();
        run(&mut q, "action(\"new_glyph\", \"part.x 300\"); action(\"new_glyph\", \"holder 500\"); set_outline(\"part.x\", \"Regular\", \"M 0 0 L 0 100 L 100 100 L 100 0 Z\"); select(\"holder\"); action(\"add_component\", \"part.x 40 0\"); action(\"upm\", \"4096\")").unwrap();
        crate::project_io::save_project(&q, &file).unwrap();
        let mut p = crate::opentype::seed_demo_project();
        let path = file.display();
        let said = run(&mut p, &format!("action(\"copy_glyphs\", \"{path} | holder\")")).unwrap();
        assert!(said.contains("1 that their components need"), "{said}");
        let m = p.default_master_name();
        let flat = crate::ttf_compiler::flatten_layer_components(&p, &p.glyphs["holder"].layers[&m], &m);
        assert_eq!((flat.bounds(), flat.advance_width), (Some((40.0, 0.0, 140.0, 100.0)), 500.0), "in the units of this font");
        assert_eq!(p.glyphs["holder"].layers.len(), p.masters.len());
        // Over a glyph that is there only when asked to.
        assert!(run(&mut p, &format!("action(\"copy_glyphs\", \"{path} | A\")")).unwrap_err().contains("replace"));
        let codes = p.glyphs["A"].all_unicodes();
        run(&mut p, &format!("action(\"copy_glyphs\", \"{path} | A replace\")")).unwrap();
        assert_eq!(p.glyphs["A"].all_unicodes(), codes);
        assert!(run(&mut p, &format!("action(\"copy_glyphs\", \"{path} | nobody\")")).is_err());
        // Its part looks different here now, so the outline comes along instead.
        run(&mut p, "set_outline(\"part.x\", \"Regular\", \"M 0 0 L 0 300 L 300 300 L 300 0 Z\")").unwrap();
        assert!(run(&mut p, &format!("action(\"copy_glyphs\", \"{path} | holder replace\")")).unwrap().contains("look different here: 1"));
        assert_eq!(p.glyphs["holder"].layers[&m].bounds(), Some((40.0, 0.0, 140.0, 100.0)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
