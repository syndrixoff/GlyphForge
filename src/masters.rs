//! Masters and axes as a whole: renaming and removing them, and the map of an axis.

use crate::model::{FontProject, GlyphLayer};
use crate::smart::AT;
use std::collections::BTreeMap;

fn move_key<V>(map: &mut BTreeMap<String, V>, old: &str, new: &str) {
    if let Some(v) = map.remove(old) {
        map.insert(new.to_string(), v);
    }
}

/// Give a master another name, everywhere the project keeps something by it.
pub fn rename(p: &mut FontProject, old: &str, new: &str) -> Result<String, String> {
    let (old, new) = (old.trim(), new.trim());
    if !p.masters.iter().any(|m| m.name == old) {
        return Err(format!("no master named `{old}`"));
    }
    if new.is_empty() || new.contains(AT) || new.contains(['"', ',', '=', '|']) || new.chars().any(char::is_control) {
        return Err("a master name has no quotes, commas, `=`, `|` or ` @ `".into());
    }
    if p.masters.iter().any(|m| m.name == new) {
        return Err(format!("there is a master named `{new}` already"));
    }
    let untouched = crate::gpos::kern_hash(p) == p.layout.kern_hash;
    let (from, to) = (format!("{old}{AT}"), format!("{new}{AT}"));
    let renamed = |key: &str| if key == old { Some(new.to_string()) } else { key.strip_prefix(&from).map(|at| format!("{to}{at}")) };
    let layers = |all: &mut BTreeMap<String, GlyphLayer>| {
        for (key, mut l) in std::mem::take(all) {
            if let Some(n) = renamed(&l.master_name) {
                l.master_name = n;
            }
            all.insert(renamed(&key).unwrap_or(key), l);
        }
    };
    p.masters.iter_mut().filter(|m| m.name == old).for_each(|m| m.name = new.to_string());
    for g in p.glyphs.values_mut() {
        layers(&mut g.layers);
        g.snapshots.iter_mut().filter(|s| s.layer.master_name == old).for_each(|s| s.layer.master_name = new.to_string());
        g.smart.places = std::mem::take(&mut g.smart.places).into_iter().map(|(k, at)| (renamed(&k).unwrap_or(k), at)).collect();
        move_key(&mut g.links.own, old, new);
        if let Some(offer) = &mut g.proposal {
            layers(&mut offer.layers);
            layers(&mut offer.from);
        }
    }
    move_key(&mut p.master_kerning, old, new);
    move_key(&mut p.hinting, old, new);
    move_key(&mut p.info.ufo, old, new);
    p.font_guides.iter_mut().filter(|g| g.master.as_deref() == Some(old)).for_each(|g| g.master = Some(new.to_string()));
    move_key(&mut p.layout.pos_masters, old, new);
    p.instructions.iter_mut().for_each(|f| move_key(&mut f.masters, old, new));
    p.color.layers.values_mut().flatten().for_each(|l| move_key(&mut l.own, old, new));
    for f in &mut p.profiles {
        if let crate::export::Designs::Masters(names) = &mut f.designs {
            names.iter_mut().filter(|n| *n == old).for_each(|n| *n = new.to_string());
        }
    }
    if untouched {
        p.layout.kern_hash = crate::gpos::kern_hash(p);
    }
    Ok(format!("Master {old} is now {new}"))
}

/// Delete a master and all that belongs to it.
pub fn remove(p: &mut FontProject, name: &str) -> Result<String, String> {
    if p.masters.len() < 2 {
        return Err("a font needs at least one master".into());
    }
    if !p.masters.iter().any(|m| m.name == name) {
        return Err(format!("no master named `{name}`"));
    }
    let on_axes: Vec<(String, Vec<String>)> = p.glyphs.iter().filter(|(_, g)| !g.smart.places.is_empty()).map(|(n, _)| (n.clone(), crate::smart::forget_master(p, n, name))).collect();
    let untouched = crate::gpos::kern_hash(p) == p.layout.kern_hash;
    p.masters.retain(|m| m.name != name);
    for (n, keys) in &on_axes {
        p.glyphs.get_mut(n).into_iter().for_each(|g| crate::smart::drop_layers(g, keys));
    }
    p.glyphs.values_mut().for_each(|g| {
        g.layers.retain(|l, _| l != name);
        g.links.own.remove(name);
    });
    p.master_kerning.remove(name);
    p.hinting.remove(name);
    p.info.ufo.remove(name);
    p.font_guides.retain(|g| g.master.as_deref() != Some(name));
    p.instructions.iter_mut().for_each(|f| drop(f.masters.remove(name)));
    p.layout.pos_masters.remove(name);
    p.color.layers.values_mut().flatten().for_each(|l| drop(l.own.remove(name)));
    if untouched {
        p.layout.kern_hash = crate::gpos::kern_hash(p);
    }
    Ok(format!("Removed master {name}"))
}

/// Take an axis out of the font. What lies at its default stays; masters, instances and glyph
/// swaps elsewhere on it go.
pub fn remove_axis(p: &mut FontProject, tag: &str) -> Result<String, String> {
    let a = p.axes.iter().find(|a| a.tag == tag).cloned().ok_or_else(|| format!("the font has no axis `{tag}`"))?;
    let at_default = |at: &BTreeMap<String, f32>| at.get(tag).is_none_or(|v| (v - a.default).abs() < 0.01);
    let gone: Vec<String> = p.masters.iter().filter(|m| !at_default(&m.location)).map(|m| m.name.clone()).collect();
    if !p.masters.iter().any(|m| at_default(&m.location) && !m.partial) {
        return Err(format!("no full master lies at the default of {tag} ({}): add one there first", a.default));
    }
    // Components placed elsewhere on the axis would change their shape.
    let mut placed: Vec<&str> = Vec::new();
    for (n, g) in &p.glyphs {
        let mut parts = g.layers.iter().filter(|(k, _)| !gone.contains(k)).flat_map(|(_, l)| &l.elements);
        let own = |e: &crate::model::Element| e.component_ref.as_ref().and_then(|r| p.glyphs.get(r)).is_some_and(|r| r.smart.axes.iter().any(|x| x.name == tag));
        if parts.any(|e| !at_default(&e.location) && !own(e)) {
            placed.push(n);
        }
    }
    if !placed.is_empty() {
        return Err(format!("components stand elsewhere on {tag} in {}: decompose those first", placed[..placed.len().min(8)].join(", ")));
    }
    for name in &gone {
        remove(p, name)?;
    }
    let owners: Vec<String> = p.glyphs.iter().filter(|(_, g)| g.smart.axes.iter().any(|x| x.name == tag)).map(|(n, _)| n.clone()).collect();
    let mut swaps = 0;
    for l in p.glyphs.values_mut().flat_map(|g| g.layers.values_mut()) {
        for e in l.elements.iter_mut().filter(|e| e.component_ref.as_ref().is_none_or(|r| !owners.contains(r))) {
            e.location.remove(tag);
        }
        if tag == "wght" {
            l.sigma_trajectories.clear();
        }
        for mut b in std::mem::take(&mut l.bracket_layers) {
            let ranges = std::iter::once((b.axis_tag.clone(), b.min_value, b.max_value)).chain(b.more.clone());
            let (on, mut rest): (Vec<_>, Vec<_>) = ranges.partition(|r| r.0 == tag);
            if on.iter().any(|r| a.default < r.1 || a.default > r.2) {
                swaps += 1;
                continue;
            }
            if rest.is_empty() {
                // The swap holds everywhere now.
                (l.elements, l.advance_width) = (b.elements, b.advance_width);
                break;
            }
            (b.axis_tag, b.min_value, b.max_value) = rest.remove(0);
            b.more = rest;
            l.bracket_layers.push(b);
        }
    }
    p.masters.iter_mut().for_each(|m| {
        m.location.remove(tag);
    });
    let named = p.instances.len();
    p.instances.retain(|i| at_default(&i.1));
    p.instances.iter_mut().for_each(|i| {
        i.1.remove(tag);
    });
    let named = named - p.instances.len();
    if let Some(s) = &mut p.stat {
        if let Some(i) = s.axes.iter().position(|x| x.0 == tag) {
            s.axes.remove(i);
            s.values.retain_mut(|v| {
                let here = v.at.iter().filter(|x| x.0 == i).all(|x| (x.1 - a.default).abs() < 0.01);
                v.at.retain(|x| x.0 != i);
                v.at.iter_mut().filter(|x| x.0 > i).for_each(|x| x.0 -= 1);
                here && !v.at.is_empty()
            });
        }
    }
    p.axes.retain(|x| x.tag != tag);
    p.axis_maps.remove(tag);
    p.avar2 = None;
    let list = if gone.is_empty() { String::new() } else { format!(": {}", gone.join(", ")) };
    Ok(format!("Removed axis {tag}; the font stays at {}. Gone with it: {} master(s){list}, {named} instance(s), {swaps} glyph swap(s)", a.default, gone.len()))
}

/// Set the map of an axis from `user=design` pairs on the scale of the axis, or clear it.
pub fn set_map(p: &mut FontProject, tag: &str, pairs: &[&str]) -> Result<String, String> {
    let a = p.axes.iter().find(|a| a.tag == tag).cloned().ok_or_else(|| format!("the font has no axis `{tag}`"))?;
    if pairs == ["none"] {
        p.axis_maps.remove(tag);
        return Ok(format!("{tag} runs evenly"));
    }
    if pairs.is_empty() {
        let now = crate::designspace_io::design_pairs(p, &a);
        let now: Vec<String> = now.iter().map(|(u, d)| format!("{u}={d}")).collect();
        return Err(format!("needs user=design pairs, or none; now {}", if now.is_empty() { "even".into() } else { now.join(" ") }));
    }
    let mut all = vec![(a.min, a.min), (a.default, a.default), (a.max, a.max)];
    for w in pairs {
        let (u, d) = w.split_once('=').and_then(|(u, d)| Some((u.parse::<f32>().ok()?, d.parse::<f32>().ok()?))).ok_or_else(|| format!("`{w}` is not a pair such as 500=460"))?;
        if ![u, d].iter().all(|v| (a.min..=a.max).contains(v)) {
            return Err(format!("`{w}` is off the axis, which runs from {} to {}", a.min, a.max));
        }
        if let Some(end) = all[..3].iter().find(|e| e.0 == u && e.1 != d) {
            return Err(format!("{} must stay {}: the ends and the default of an axis do not move", end.0, end.1));
        }
        all.push((u, d));
    }
    all.sort_by(|x, y| x.0.total_cmp(&y.0));
    all.dedup();
    if all.windows(2).any(|w| w[0].0 == w[1].0 || w[0].1 > w[1].1) {
        return Err("the design values must go up with the user values, one for each".into());
    }
    let normal = |v: f32| crate::designspace_io::normal(v, a.min, a.default, a.max);
    let mut map: Vec<(f32, f32)> = all.iter().map(|(u, d)| (normal(*u), normal(*d))).collect();
    // A side the axis does not have still needs its end.
    map.extend([(-1.0, -1.0), (1.0, 1.0)]);
    map.sort_by(|x, y| x.0.total_cmp(&y.0));
    map.dedup_by(|x, y| (x.0 - y.0).abs() < 1e-5);
    if map.iter().all(|m| (m.0 - m.1).abs() < 1e-5) {
        p.axis_maps.remove(tag);
    } else {
        p.axis_maps.insert(tag.to_string(), map);
    }
    let said: Vec<String> = all.iter().map(|(u, d)| format!("{u}={d}")).collect();
    Ok(format!("{tag}: {}", said.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemode::execute_script;
    use crate::project_io::project_to_string;

    fn run(p: &mut FontProject, script: &str) -> String {
        let r = execute_script(p, script);
        assert!(r.ok, "{script}: {:?}", r.error);
        r.logs.join("\n")
    }

    #[test]
    fn a_renamed_master_keeps_everything_and_nothing_keeps_the_old_name() {
        let mut p = crate::opentype::seed_demo_project();
        let name = p.masters.iter().map(|m| m.name.clone()).find(|n| *n != p.default_master_name()).unwrap();
        run(&mut p, &format!("action(\"kern\", \"A O -77 {name}\"); action(\"zones\", \"0,-10 700,712\")"));
        let before = project_to_string(&p);
        run(&mut p, &format!("action(\"rename_master\", \"{name} = Qqx One\")"));
        let after = project_to_string(&p);
        assert!(p.glyphs.values().all(|g| !g.layers.contains_key(&name) && g.layers.values().all(|l| l.master_name != name)));
        assert_eq!(p.master_kerning["Qqx One"][&("A".to_string(), "O".to_string())], -77);
        assert!(p.instances.is_empty() && !after.contains(&name), "the old name is left somewhere");
        run(&mut p, &format!("action(\"rename_master\", \"Qqx One = {name}\")"));
        assert_eq!(project_to_string(&p), before);
        assert!(!execute_script(&mut p, "action(\"rename_master\", \"Nobody = X\")").ok);
    }

    #[test]
    fn an_axis_goes_with_its_masters_and_the_default_stays() {
        let mut p = crate::opentype::seed_demo_project();
        let home = p.default_master_name();
        let look = crate::ttf_compiler::compile_static_ttf(&p, &home);
        run(&mut p, "action(\"axis\", \"wdth 50 100 200 Width\"); action(\"add_master\", \"Wide wght=400 wdth=200\"); action(\"add_instance\", \"Wide wdth=200\")");
        let masters = p.masters.len();
        assert!(run(&mut p, "action(\"remove_axis\", \"wdth\")").contains("Wide"));
        assert_eq!((p.masters.len(), p.axes.len()), (masters - 1, 1));
        assert!(p.masters.iter().all(|m| !m.location.contains_key("wdth")) && p.instances.iter().all(|i| i.0 != "Wide"));
        run(&mut p, "action(\"remove_axis\", \"wght\")");
        assert_eq!((p.masters.len(), p.axes.len(), p.default_master_name()), (1, 0, home.clone()));
        let now = crate::ttf_compiler::compile_static_ttf(&p, &home);
        assert_eq!(crate::importers::import_ttf_bytes(&now).unwrap().glyphs["A"].layers, crate::importers::import_ttf_bytes(&look).unwrap().glyphs["A"].layers);
    }

    #[test]
    fn an_axis_map_bends_the_font_between_its_masters() {
        let mut p = crate::opentype::seed_demo_project();
        run(&mut p, "action(\"axis_map\", \"wght 650=500\")");
        let q = crate::importers::import_ttf_bytes(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()).unwrap();
        let a = q.axes.iter().find(|a| a.tag == "wght").unwrap();
        assert!((crate::designspace_io::bend(&q, a, 650.0) - 500.0).abs() < 0.1);
        for bad in ["wght 400=450", "wght 650=500 700=450", "wght 2000=1", "wdth 1=1", "wght"] {
            assert!(!execute_script(&mut p, &format!("action(\"axis_map\", \"{bad}\")")).ok, "{bad}");
        }
        run(&mut p, "action(\"axis_map\", \"wght none\")");
        assert!(p.axis_maps.is_empty());
    }

    #[test]
    fn metrics_can_be_set_for_one_master() {
        let mut p = crate::opentype::seed_demo_project();
        let last = p.masters.last().unwrap().name.clone();
        let before = p.masters[0].metrics.x_height;
        run(&mut p, &format!("action(\"x_height\", \"533 {last}\")"));
        assert_eq!((p.masters[0].metrics.x_height, p.masters.last().unwrap().metrics.x_height), (before, 533.0));
        run(&mut p, "action(\"x_height\", \"500\")");
        assert!(p.masters.iter().all(|m| m.metrics.x_height == 500.0));
        assert!(!execute_script(&mut p, "action(\"x_height\", \"500 Nobody\")").ok);
    }

    #[test]
    fn the_window_stays_with_a_renamed_master_and_leaves_a_removed_one() {
        let mut a = crate::studio_ui::GlyphForgeApp::new();
        let mut scene = crate::GlyphForgeRuntime::new().scene;
        a.active_master = "Thin".into();
        a.build_scene(&mut scene, 1440.0, 900.0);
        a.project.push_undo();
        rename(&mut a.project, "Thin", "Hairline").unwrap();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.active_master, "Hairline");
        a.project.undo();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.active_master, "Thin");
        remove(&mut a.project, "Thin").unwrap();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(a.project.masters.iter().any(|m| m.name == a.active_master));
    }
}
