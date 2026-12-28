//! One anchor or component at a time: rename and delete anchors, add, move and remove
//! components, and say which marks hang from which anchor.

use crate::model::{Element, FontProject, GlyphLayer, Pt};

/// The class of an anchor a mark hangs from: `top` for `top` and for `top_2` of a ligature.
pub fn class_of(anchor: &str) -> &str {
    match anchor.rsplit_once('_') {
        Some((class, n)) if !class.is_empty() && n.parse::<u32>().is_ok() => class,
        _ => anchor,
    }
}

fn anchor_at(l: &GlyphLayer, name: &str) -> Option<Pt> {
    l.anchors.iter().find(|a| a.name == name).map(|a| a.pt)
}

/// Glyphs with a `_class` anchor in this master, in font order.
pub fn marks_for(p: &FontProject, class: &str, master: &str) -> Vec<(String, Pt)> {
    let hook = format!("_{}", class);
    p.ordered_glyphs()
        .into_iter()
        .filter_map(|(n, _)| Some((n.clone(), anchor_at(&*crate::instances::layer_at(p, n, master)?, &hook)?)))
        .collect()
}

/// Glyphs that a mark with `_class` hangs on, common letters first.
pub fn bases_for(p: &FontProject, class: &str, master: &str) -> Vec<(String, Pt)> {
    let mut out: Vec<(String, Pt)> = p
        .ordered_glyphs()
        .into_iter()
        .filter_map(|(n, _)| {
            let l = crate::instances::layer_at(p, n, master)?;
            if l.anchors.iter().any(|a| a.name.starts_with('_')) {
                return None;
            }
            Some((n.clone(), l.anchors.iter().find(|a| class_of(&a.name) == class)?.pt))
        })
        .collect();
    let usual = ["o", "n", "H", "O", "a", "e"];
    out.sort_by_key(|b| usual.iter().position(|u| *u == b.0).unwrap_or(usual.len()));
    out
}

/// Lines of text: what hangs where on a glyph, or what a mark hangs on.
pub fn describe_marks(p: &FontProject, glyph: &str, master: &str) -> Result<String, String> {
    let l = p.glyphs.get(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    let l = l.layers.get(master).ok_or_else(|| format!("`{}` is not drawn in `{}`", glyph, master))?;
    let mut lines = Vec::new();
    for a in &l.anchors {
        let (found, what): (Vec<String>, _) = match a.name.strip_prefix('_') {
            Some(class) => (bases_for(p, class, master).into_iter().map(|(n, at)| format!("{} at {:.0},{:.0}", n, at.x - a.pt.x, at.y - a.pt.y)).collect(), "hangs on"),
            None => (
                marks_for(p, class_of(&a.name), master).into_iter().filter(|m| m.0 != glyph).map(|(n, hook)| format!("{} at {:.0},{:.0}", n, a.pt.x - hook.x, a.pt.y - hook.y)).collect(),
                "takes",
            ),
        };
        let more = if found.len() > 20 { format!(" and {} more", found.len() - 20) } else { String::new() };
        let list = if found.is_empty() { "nothing".to_string() } else { format!("{}{}", found[..found.len().min(20)].join("; "), more) };
        lines.push(format!("{} {} ({:.0},{:.0}) {} {}", glyph, a.name, a.pt.x, a.pt.y, what, list));
    }
    if lines.is_empty() {
        return Err(format!("`{}` has no anchors", glyph));
    }
    Ok(lines.join("\n"))
}

/// Is the anchor (or the one it hangs on) under the letter?
fn is_low(name: &str) -> bool {
    ["bottom", "ogonek", "cedilla", "below"].iter().any(|w| name.trim_start_matches('_').starts_with(w))
}

/// Up to 80 glyphs with an anchor of this name in a master, spread over the font.
fn others_with(p: &FontProject, name: &str, master: &str) -> Vec<(String, Pt)> {
    let all: Vec<(String, Pt)> = p.glyphs.iter().filter_map(|(n, g)| Some((n.clone(), g.layers.get(master).and_then(|l| anchor_at(l, name))?))).collect();
    let step = all.len().div_ceil(80).max(1);
    all.into_iter().step_by(step).collect()
}

/// The heights at which most glyphs have this anchor, the most usual first.
pub fn usual_heights(p: &FontProject, name: &str, master: &str) -> Vec<f32> {
    let mut found: Vec<(f32, usize)> = Vec::new();
    for l in p.glyphs.values().filter_map(|g| g.layers.get(master)) {
        let Some(at) = anchor_at(l, name) else { continue };
        match found.iter_mut().find(|f| (f.0 - at.y).abs() < 0.5) {
            Some(f) => f.1 += 1,
            None => found.push((at.y, 1)),
        }
    }
    found.retain(|f| f.1 > 1);
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    found.into_iter().take(6).map(|f| f.0).collect()
}

/// Left, bottom, right and top of what a layer shows, components included.
fn drawn(p: &FontProject, l: &GlyphLayer, master: &str) -> Option<(f32, f32, f32, f32)> {
    crate::ttf_compiler::flatten_layer_components(p, l, master).bounds()
}

/// How far x goes with each unit of height in a master.
pub fn slope(p: &FontProject, master: &str) -> f32 {
    p.master(master).map_or(0.0, |m| (-m.metrics.italic_angle.clamp(-60.0, 60.0)).to_radians().tan())
}

/// Where an anchor fits: over or under the middle of the drawing, along the slant, as high as
/// the glyphs of about the same height have it, else on the edge of the drawing.
pub fn fitting(p: &FontProject, glyph: &str, name: &str, master: &str) -> Option<Pt> {
    let l = p.glyphs.get(glyph)?.layers.get(master)?;
    let m = p.master(master).map(|m| m.metrics.clone()).unwrap_or_default();
    let low = is_low(name);
    // A mark hangs from its other side.
    let bottom = low != name.starts_with('_');
    let edge = |b: (f32, f32, f32, f32)| if bottom { b.1 } else { b.3 };
    let own = drawn(p, l, master).unwrap_or((0.0, 0.0, l.advance_width, if name.starts_with('_') { 0.0 } else { m.x_height }));
    let mut near: Vec<f32> = others_with(p, name, master)
        .into_iter()
        .filter(|o| o.0 != glyph)
        .filter_map(|(n, at)| {
            let b = drawn(p, p.glyphs.get(&n)?.layers.get(master)?, master)?;
            ((edge(b) - edge(own)).abs() <= m.upm * 0.03).then_some(at.y)
        })
        .collect();
    near.sort_by(f32::total_cmp);
    let y = near.get(near.len() / 2).copied().unwrap_or(edge(own));
    let x = (own.0 + own.2) / 2.0 + (y - (own.1 + own.3) / 2.0) * slope(p, master);
    Some(Pt::new(x.round(), y.round()))
}

/// Add an anchor where it fits in every master; one that is there moves to that place.
pub fn fit_anchor(p: &mut FontProject, glyph: &str, name: &str) -> Result<(), String> {
    if name.is_empty() || name == "_" || name.chars().any(|c| c.is_control()) {
        return Err(format!("`{}` is not an anchor name", name));
    }
    let g = p.glyphs.get(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    let spots: Vec<(String, Pt)> = g.layers.keys().filter_map(|k| Some((k.clone(), fitting(p, glyph, name, crate::smart::home(p, k))?))).collect();
    for (key, at) in spots {
        if let Some(l) = p.glyphs.get_mut(glyph).and_then(|g| g.layers.get_mut(&key)) {
            put(l, name, at);
        }
    }
    Ok(())
}

fn put(l: &mut GlyphLayer, name: &str, at: Pt) {
    match l.anchors.iter_mut().find(|a| a.name == name) {
        Some(a) => a.pt = at,
        None => l.anchors.push(crate::model::Anchor { name: name.to_string(), pt: at }),
    }
}

/// Take anchors from another glyph (all of them, or those named), master by master. Heights stay;
/// across, they keep their distance from the middle of the drawing.
pub fn copy_anchors(p: &mut FontProject, glyph: &str, from: &str, names: &[&str]) -> Result<usize, String> {
    let g = p.glyphs.get(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    let src = p.glyphs.get(from).ok_or_else(|| format!("no glyph named `{}`", from))?;
    if let Some(n) = names.iter().find(|n| !src.layers.values().any(|l| anchor_at(l, n).is_some())) {
        return Err(format!("`{}` has no anchor `{}`", from, n));
    }
    let mut put_in: Vec<(String, String, Pt)> = Vec::new();
    for key in g.layers.keys() {
        let (Some(to), Some(s)) = (g.layers.get(key), src.layers.get(key)) else { continue };
        let middle = |l: &GlyphLayer| drawn(p, l, key).map_or(l.advance_width / 2.0, |b| (b.0 + b.2) / 2.0 - (b.1 + b.3) / 2.0 * slope(p, key));
        let by = middle(to) - middle(s);
        put_in.extend(s.anchors.iter().filter(|a| names.is_empty() || names.contains(&a.name.as_str())).map(|a| (key.clone(), a.name.clone(), Pt::new((a.pt.x + by).round(), a.pt.y))));
    }
    if put_in.is_empty() {
        return Err(format!("`{}` has no anchors", from));
    }
    let count = put_in.iter().map(|a| &a.1).collect::<std::collections::BTreeSet<_>>().len();
    for (key, name, at) in put_in {
        if let Some(l) = p.glyphs.get_mut(glyph).and_then(|g| g.layers.get_mut(&key)) {
            put(l, &name, at);
        }
    }
    Ok(count)
}

/// Rename an anchor in every master that has it.
pub fn rename_anchor(p: &mut FontProject, glyph: &str, old: &str, new: &str) -> Result<(), String> {
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    if new.is_empty() || new == "_" || new.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("`{}` is not an anchor name", new));
    }
    if !g.layers.values().any(|l| anchor_at(l, old).is_some()) {
        return Err(format!("`{}` has no anchor `{}`", glyph, old));
    }
    if old != new && g.layers.values().any(|l| anchor_at(l, new).is_some()) {
        return Err(format!("`{}` has an anchor `{}` already", glyph, new));
    }
    g.layers.values_mut().flat_map(|l| &mut l.anchors).filter(|a| a.name == old).for_each(|a| a.name = new.to_string());
    Ok(())
}

/// Delete one anchor in every master.
pub fn remove_anchor(p: &mut FontProject, glyph: &str, name: &str) -> Result<(), String> {
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    let mut had = false;
    for l in g.layers.values_mut() {
        let n = l.anchors.len();
        l.anchors.retain(|a| a.name != name);
        had |= l.anchors.len() < n;
    }
    if had { Ok(()) } else { Err(format!("`{}` has no anchor `{}`", glyph, name)) }
}

/// Whether drawing `of` draws `part`, at any depth.
fn holds(p: &FontProject, of: &str, part: &str) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    let mut open = vec![of.to_string()];
    while let Some(n) = open.pop() {
        if n == part {
            return true;
        }
        if !seen.insert(n.clone()) {
            continue;
        }
        let layers = p.glyphs.get(&n).into_iter().flat_map(|g| g.layers.values());
        open.extend(layers.flat_map(|l| &l.elements).filter_map(|e| e.component_ref.clone()));
    }
    false
}

/// Add `base` to every master of `glyph`: at `at`, or on the anchor it fits, or at the origin.
pub fn add_component(p: &mut FontProject, glyph: &str, base: &str, at: Option<Pt>) -> Result<(), String> {
    if !p.glyphs.contains_key(base) {
        return Err(format!("no glyph named `{}`", base));
    }
    let g = p.glyphs.get(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    if holds(p, base, glyph) {
        return Err(format!("`{}` cannot hold `{}`: it would contain itself", glyph, base));
    }
    let masters: Vec<String> = g.layers.keys().cloned().collect();
    for master in masters {
        let mut l = p.glyphs[glyph].layers[&master].clone();
        l.elements.push(Element::component(base, base, at.unwrap_or(Pt::new(0.0, 0.0))));
        let i = l.elements.len() - 1;
        if at.is_none() {
            if let Some((_, to)) = crate::align::places(p, &l, &master, i).into_iter().next() {
                l.elements[i].offset = Pt::new(to.x.round(), to.y.round());
            }
        }
        if let Some(g) = p.glyphs.get_mut(glyph) {
            g.layers.insert(master, l);
        }
    }
    Ok(())
}

/// `name` or `name#2` as the name and which one, from 1.
fn selector(text: &str) -> Result<(&str, usize), String> {
    match text.rsplit_once('#') {
        Some((n, k)) => Ok((n, k.parse().ok().filter(|k| *k > 0).ok_or_else(|| format!("`#{}` is not a number from 1", k))?)),
        None => Ok((text, 1)),
    }
}

/// The element of a layer that a selector names.
fn find(l: &GlyphLayer, base: &str, nth: usize) -> Option<usize> {
    l.elements.iter().enumerate().filter(|e| e.1.component_ref.as_deref() == Some(base)).nth(nth - 1).map(|e| e.0)
}

/// The selector of element `i`.
pub fn name_of(l: &GlyphLayer, i: usize) -> Option<String> {
    let base = l.elements.get(i)?.component_ref.as_ref()?;
    let k = l.elements[..i].iter().filter(|e| e.component_ref.as_ref() == Some(base)).count();
    Some(if k == 0 { base.clone() } else { format!("{}#{}", base, k + 1) })
}

/// Take a component out of every master. What sat on an anchor after it settles again.
pub fn remove_component(p: &mut FontProject, glyph: &str, which: &str) -> Result<(), String> {
    let (base, nth) = selector(which)?;
    let g = p.glyphs.get(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    if !g.layers.values().any(|l| find(l, base, nth).is_some()) {
        return Err(format!("`{}` has no component `{}`", glyph, which));
    }
    if g.layers.values().any(|l| find(l, base, nth).is_some_and(|i| l.elements[i].locked)) {
        return Err(format!("`{}` is locked", which));
    }
    let masters: Vec<String> = g.layers.keys().cloned().collect();
    for master in masters {
        let mut l = p.glyphs[glyph].layers[&master].clone();
        let Some(k) = find(&l, base, nth) else { continue };
        let near = |a: Pt, b: Pt| (a.x - b.x).abs() <= 1.0 && (a.y - b.y).abs() <= 1.0;
        let sat: Vec<(usize, String)> = (k + 1..l.elements.len())
            .filter(|&i| !l.elements[i].free)
            .filter_map(|i| Some((i - 1, crate::align::places(p, &l, &master, i).into_iter().find(|x| near(x.1, l.elements[i].offset))?.0)))
            .collect();
        l.elements.remove(k);
        for (i, anchor) in sat {
            if let Some((_, to)) = crate::align::places(p, &l, &master, i).into_iter().find(|x| x.0 == anchor) {
                l.elements[i].offset = Pt::new(to.x.round(), to.y.round());
            }
        }
        if let Some(g) = p.glyphs.get_mut(glyph) {
            g.layers.insert(master, l);
        }
    }
    Ok(())
}

/// Move a component by `by`, or to `by`, in one master or in all.
pub fn move_component(p: &mut FontProject, glyph: &str, which: &str, by: Pt, absolute: bool, master: Option<&str>) -> Result<(), String> {
    let (base, nth) = selector(which)?;
    if let Some(m) = master {
        // A master, or a drawing of the glyph such as a bracket or one on its own axes.
        if !p.masters.iter().any(|d| d.name == m) && !p.glyphs.get(glyph).is_some_and(|g| g.layers.contains_key(m)) {
            return Err(format!("no master named `{}`", m));
        }
    }
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    let mut hit = Vec::new();
    for (name, l) in g.layers.iter_mut() {
        if master.is_some_and(|m| m != name) {
            continue;
        }
        let Some(i) = find(l, base, nth) else { continue };
        if l.elements[i].locked {
            return Err(format!("`{}` is locked", which));
        }
        let e = &mut l.elements[i];
        e.offset = if absolute { by } else { e.offset.add(by) };
        hit.push(name.clone());
    }
    if hit.is_empty() {
        return Err(format!("`{}` has no component `{}`", glyph, which));
    }
    for name in hit {
        settle_align(p, glyph, &name, base, nth);
    }
    Ok(())
}

/// A component moved off the anchors it could hang from stays where it was put, also in other
/// programs; moved onto one, it follows it again.
fn settle_align(p: &mut FontProject, glyph: &str, master: &str, base: &str, nth: usize) {
    let Some(l) = p.glyphs.get(glyph).and_then(|g| g.layers.get(master)) else { return };
    let Some(i) = find(l, base, nth) else { return };
    let spots = crate::align::places(p, l, master, i);
    if spots.is_empty() {
        return;
    }
    let at = l.elements[i].offset;
    let free = !spots.iter().any(|s| (s.1.x - at.x).abs() <= 1.0 && (s.1.y - at.y).abs() <= 1.0);
    if let Some(e) = p.glyphs.get_mut(glyph).and_then(|g| g.layers.get_mut(master)).and_then(|l| l.elements.get_mut(i)) {
        e.free = free;
    }
}

pub const ACTIONS: [&str; 7] = ["copy_anchors", "rename_anchor", "remove_anchor", "attached_marks", "add_component", "move_component", "remove_component"];

/// The actions of this module on the listed glyphs; nothing changes when one of them fails.
pub(crate) fn run_action(p: &mut FontProject, id: &str, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    let word = |i: usize| words.get(i).copied().ok_or("a value is missing");
    let num = |w: &str| w.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() < 1e6).ok_or_else(|| format!("`{}` is not a number", w));
    if id == "attached_marks" {
        // The default master, or the one named.
        let master = if words.is_empty() { p.default_master_name() } else { words.join(" ") };
        let said: Result<Vec<String>, String> = glyphs.iter().map(|g| describe_marks(p, g, &master)).collect();
        return Ok(said?.join("\n"));
    }
    let mut next = p.clone();
    for glyph in glyphs {
        match id {
            "copy_anchors" => {
                // Over the whole font the glyph itself is passed over.
                if glyph != word(0)? || glyphs.len() == 1 {
                    copy_anchors(&mut next, glyph, word(0)?, words.get(1..).unwrap_or(&[]))?;
                }
            }
            "rename_anchor" => rename_anchor(&mut next, glyph, word(0)?, word(1)?)?,
            "remove_anchor" => remove_anchor(&mut next, glyph, word(0)?)?,
            "add_component" => {
                let at = if words.len() > 1 { Some(Pt::new(num(word(1)?)?, num(word(2)?)?)) } else { None };
                add_component(&mut next, glyph, word(0)?, at)?;
            }
            "remove_component" => remove_component(&mut next, glyph, word(0)?)?,
            _ => {
                let (rest, master) = match words.iter().position(|w| w.starts_with("in=")) {
                    Some(i) => (&words[..i], Some(words[i..].join(" ")[3..].to_string())),
                    None => (words, None),
                };
                let absolute = rest.get(1) == Some(&"to");
                let at = if absolute { 2 } else { 1 };
                let by = Pt::new(num(rest.get(at).ok_or("a value is missing")?)?, num(rest.get(at + 1).ok_or("a value is missing")?)?);
                move_component(&mut next, glyph, word(0)?, by, absolute, master.as_deref())?;
            }
        }
    }
    *p = next;
    Ok(format!("{} glyph(s)", glyphs.len()))
}

#[cfg(test)]
mod tests {
    use crate::align::tests::font;
    use crate::codemode::execute_script;
    use crate::model::FontProject;

    fn run(p: &mut FontProject, script: &str) -> String {
        let r = execute_script(p, script);
        assert!(r.ok, "{script}: {:?}", r.error);
        r.logs.join("\n")
    }

    fn parts(p: &FontProject, g: &str) -> Vec<(String, f32, f32)> {
        let l = &p.glyphs[g].layers[&p.default_master_name()];
        l.elements.iter().map(|e| (e.component_ref.clone().unwrap_or_default(), e.offset.x, e.offset.y)).collect()
    }

    #[test]
    fn a_new_anchor_goes_where_it_fits_and_anchors_are_copied() {
        let mut p = font();
        run(&mut p, "action(\"new_glyph\", \"wide 900\")");
        for m in p.masters.clone() {
            run(&mut p, &format!("set_outline(\"wide\", \"{}\", \"M 100 0 L 700 0 L 700 690 L 100 690 Z\")", m.name));
        }
        // As high as other glyphs of about this height have it.
        run(&mut p, "select(\"O\"); action(\"clear_anchors\"); select(\"A\"); action(\"clear_anchors\")");
        let at = |p: &FontProject, n: &str| p.glyphs["wide"].layers[&p.default_master_name()].anchors.iter().find(|a| a.name == n).map(|a| (a.pt.x, a.pt.y));
        run(&mut p, "select(\"wide\"); action(\"set_anchor\", \"top\"); action(\"set_anchor\", \"bottom\")");
        assert_eq!((at(&p, "bottom"), at(&p, "top").map(|a| a.0)), (Some((400.0, 0.0)), Some(400.0)));
        // Along the slant of an italic.
        p.masters.iter_mut().for_each(|m| m.metrics.italic_angle = -45.0);
        run(&mut p, "select(\"wide\"); action(\"set_anchor\", \"bottom\")");
        assert_eq!(at(&p, "bottom"), Some((55.0, 0.0)));
        p.masters.iter_mut().for_each(|m| m.metrics.italic_angle = 0.0);
        run(&mut p, "select(\"base\"); action(\"set_anchor\", \"ogonek 260 -10\"); select(\"wide\"); action(\"clear_anchors\"); action(\"copy_anchors\", \"base ogonek\")");
        let b = super::drawn(&p, &p.glyphs["base"].layers[&p.default_master_name()], &p.default_master_name()).map_or(200.0, |b| (b.0 + b.2) / 2.0);
        assert_eq!((at(&p, "ogonek"), at(&p, "top")), (Some((400.0 + 260.0 - b, -10.0)), None));
        for bad in ["base nothere", "nothere"] {
            assert!(!execute_script(&mut p, &format!("select(\"wide\"); action(\"copy_anchors\", \"{bad}\")")).ok);
        }
    }

    #[test]
    fn one_anchor_is_renamed_or_removed_and_marks_are_listed() {
        let mut p = font();
        let said = run(&mut p, "select(\"base\"); action(\"attached_marks\")");
        assert!(said.contains("base top (200,700) takes acutecomb at 200,200"), "{said}");
        let said = run(&mut p, "select(\"acutecomb\"); action(\"attached_marks\")");
        assert!(said.contains("acutecomb _top (0,500) hangs on base at 200,200"), "{said}");
        run(&mut p, "select(\"base\"); action(\"set_anchor\", \"bottom 200 0\"); action(\"rename_anchor\", \"bottom ogonek\")");
        let names = |p: &FontProject| p.glyphs["base"].layers.values().map(|l| l.anchors.iter().map(|a| a.name.clone()).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert!(names(&p).iter().all(|n| n == &["top", "ogonek"]), "{:?}", names(&p));
        for bad in ["rename_anchor\", \"ogonek top", "rename_anchor\", \"none x", "remove_anchor\", \"none"] {
            assert!(!execute_script(&mut p, &format!("select(\"base\"); action(\"{bad}\")")).ok, "{bad}");
        }
        run(&mut p, "select(\"base\"); action(\"remove_anchor\", \"ogonek\")");
        assert!(names(&p).iter().all(|n| n == &["top"]));
    }

    #[test]
    fn components_are_added_on_anchors_moved_and_removed() {
        let mut p = font();
        run(&mut p, "action(\"new_glyph\", \"x 400\")");
        run(&mut p, "select(\"x\"); action(\"add_component\", \"base\"); action(\"add_component\", \"acutecomb\"); action(\"add_component\", \"acutecomb\")");
        let at = |y| ("acutecomb".to_string(), 200.0, y);
        assert_eq!(parts(&p, "x"), [("base".to_string(), 0.0, 0.0), at(200.0), at(450.0)]);
        assert!(p.glyphs["x"].layers.values().all(|l| l.elements.len() == 3));
        // The one above settles where the removed one was.
        run(&mut p, "select(\"x\"); action(\"remove_component\", \"acutecomb\")");
        assert_eq!(parts(&p, "x"), [("base".to_string(), 0.0, 0.0), at(200.0)]);
        run(&mut p, "select(\"x\"); action(\"move_component\", \"acutecomb 10 -5\")");
        assert_eq!(parts(&p, "x")[1], ("acutecomb".to_string(), 210.0, 195.0));
        run(&mut p, "select(\"x\"); action(\"move_component\", \"acutecomb to 1 2 in=Regular\")");
        assert_eq!(parts(&p, "x")[1], ("acutecomb".to_string(), 1.0, 2.0));
        for bad in ["add_component\", \"nothing", "add_component\", \"x", "remove_component\", \"zzz", "move_component\", \"base 1"] {
            assert!(!execute_script(&mut p, &format!("select(\"x\"); action(\"{bad}\")")).ok, "{bad}");
        }
        // Moved off its anchor it is free, and back on it follows again.
        let free = |p: &FontProject| p.glyphs["x"].layers[&p.default_master_name()].elements[1].free;
        assert!(free(&p));
        run(&mut p, "select(\"x\"); action(\"move_component\", \"acutecomb to 200 200\")");
        assert!(!free(&p));
        // A glyph cannot hold what holds it.
        assert!(!execute_script(&mut p, "select(\"base\"); action(\"add_component\", \"x\")").ok);
    }
}
