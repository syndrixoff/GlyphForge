//! Components placed by anchors follow them: one that sits where its `_top` meets the `top` of
//! the parts before it still does after an edit, unless it is set free.

use crate::model::{FontProject, GlyphLayer, Pt};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

/// The most parts of a layer, and anchors of a part, that are looked at. Real glyphs stay far
/// below; a damaged file would otherwise take minutes to open.
const MOST: usize = 256;

/// Where component `i` of a layer can hang: the anchor of an earlier part, and the offset that
/// puts its own `_` anchor there.
pub(crate) fn places(p: &FontProject, l: &GlyphLayer, master: &str, i: usize) -> Vec<(String, Pt)> {
    let part = |name: &str| {
        let layers = &p.glyphs.get(name)?.layers;
        layers.get(crate::smart::home(p, master)).or_else(|| layers.get(&p.default_master_name())).filter(|l| l.anchors.len() <= MOST)
    };
    let e = &l.elements[i];
    if l.elements.len() > MOST {
        return Vec::new();
    }
    let Some(own) = e.component_ref.as_deref().filter(|_| e.location.is_empty()).and_then(part) else { return Vec::new() };
    let hooks: BTreeMap<&str, Pt> = own.anchors.iter().filter_map(|a| Some((a.name.strip_prefix('_')?, a.pt))).collect();
    if hooks.is_empty() {
        return Vec::new();
    }
    // A later part takes over the anchor of an earlier one: marks stack.
    let mut there: BTreeMap<&str, Pt> = BTreeMap::new();
    for before in &l.elements[..i] {
        let Some(bl) = before.component_ref.as_deref().and_then(part) else { continue };
        for a in bl.anchors.iter().filter(|a| !a.name.starts_with('_')) {
            there.insert(&a.name, Pt::new(before.offset.x + a.pt.x * before.scale.x, before.offset.y + a.pt.y * before.scale.y));
        }
    }
    let mut out = Vec::new();
    for (class, hook) in hooks {
        let mut put = |name: &str, at: Pt| out.push((name.to_string(), Pt::new(at.x - hook.x * e.scale.x, at.y - hook.y * e.scale.y)));
        if let Some(at) = there.get(class) {
            put(class, *at);
        }
        // `top_1`, `top_2` of a ligature.
        let numbered = format!("{}_", class);
        for (name, at) in there.range(numbered.as_str()..).take_while(|a| a.0.starts_with(&numbered)) {
            if name[numbered.len()..].parse::<u32>().is_ok() {
                put(name, *at);
            }
        }
    }
    out
}

/// A number that changes when anything that decides where components hang does.
fn fingerprint(p: &FontProject) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let pt = |h: &mut std::collections::hash_map::DefaultHasher, q: Pt| (q.x.to_bits(), q.y.to_bits()).hash(h);
    for (name, g) in &p.glyphs {
        (name, g.links.recipe.is_some()).hash(&mut h);
        for (m, l) in &g.layers {
            (m, l.elements.len(), l.anchors.len()).hash(&mut h);
            for e in &l.elements {
                (&e.component_ref, e.free, e.location.is_empty()).hash(&mut h);
                pt(&mut h, e.offset);
                pt(&mut h, e.scale);
            }
            for a in &l.anchors {
                a.name.hash(&mut h);
                pt(&mut h, a.pt);
            }
        }
    }
    h.finish()
}

fn near(a: Pt, b: Pt) -> bool {
    (a.x - b.x).abs() <= 1.0 && (a.y - b.y).abs() <= 1.0
}

/// A component that sat on an anchor.
#[derive(Debug, Clone)]
struct Held {
    index: usize,
    part: String,
    anchor: String,
    offset: Pt,
    place: Pt,
}

/// What sat on anchors at the last look, by glyph and master.
#[derive(Default, Debug, Clone)]
pub struct Aligned {
    held: HashMap<(String, String), Vec<Held>>,
    mark: u64,
}

impl Aligned {
    pub fn new(p: &FontProject) -> Self {
        let mut out = HashMap::new();
        // A recipe places its own parts.
        for g in p.glyphs.values().filter(|g| g.links.recipe.is_none()) {
            for (master, l) in &g.layers {
                let held: Vec<Held> = (1..l.elements.len())
                    .filter(|&i| !l.elements[i].free)
                    .filter_map(|i| {
                        let e = &l.elements[i];
                        let (anchor, place) = places(p, l, master, i).into_iter().find(|x| near(x.1, e.offset))?;
                        Some(Held { index: i, part: e.component_ref.clone()?, anchor, offset: e.offset, place })
                    })
                    .collect();
                if !held.is_empty() {
                    out.insert((g.name.clone(), master.clone()), held);
                }
            }
        }
        Self { held: out, mark: fingerprint(p) }
    }

    /// Move what sat on an anchor along with it, unless it was moved itself. Gives the glyphs
    /// that changed.
    pub fn follow(&mut self, p: &mut FontProject) -> Vec<String> {
        let mut moved = std::collections::BTreeSet::new();
        if self.mark == fingerprint(p) {
            return Vec::new();
        }
        for ((glyph, master), held) in &self.held {
            for h in held {
                let Some(l) = p.glyphs.get(glyph).and_then(|g| g.layers.get(master)) else { continue };
                let same = l.elements.get(h.index).is_some_and(|e| !e.free && e.component_ref.as_ref() == Some(&h.part) && e.offset == h.offset);
                if !same {
                    continue;
                }
                let Some((_, now)) = places(p, l, master, h.index).into_iter().find(|x| x.0 == h.anchor) else { continue };
                let step = now.sub(h.place);
                if step.x.abs() < 0.01 && step.y.abs() < 0.01 {
                    continue;
                }
                if let Some(e) = p.glyphs.get_mut(glyph).and_then(|g| g.layers.get_mut(master)).and_then(|l| l.elements.get_mut(h.index)) {
                    e.offset = e.offset.add(step);
                    moved.insert(glyph.clone());
                }
            }
        }
        *self = Self::new(p);
        moved.into_iter().collect()
    }
}

/// `component_align`: `on`, `off` or `list`, for all components or one (`name` or `name#2`).
pub fn run_action(p: &mut FontProject, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    let what = words.first().copied().unwrap_or("list");
    if !matches!(what, "on" | "off" | "list") {
        return Err(format!("`{}` is not on, off or list", what));
    }
    let (wanted, nth) = match words.get(1).map(|w| w.rsplit_once('#').map_or((*w, None), |(n, k)| (n, Some(k)))) {
        Some((n, Some(k))) => (Some(n), Some(k.parse::<usize>().ok().filter(|k| *k > 0).ok_or_else(|| format!("`#{}` is not a number from 1", k))?)),
        Some((n, None)) => (Some(n), None),
        None => (None, None),
    };
    let (mut lines, mut done, mut dropped) = (Vec::new(), 0, Vec::new());
    for name in glyphs {
        let Some(g) = p.glyphs.get(name) else { return Err(format!("no glyph named `{}`", name)) };
        let masters: Vec<String> = g.layers.keys().cloned().collect();
        // What each component is, and the masters that say so.
        let mut said: Vec<(String, Vec<String>)> = Vec::new();
        for master in &masters {
            let mut seen: HashMap<String, usize> = HashMap::new();
            let mut parts = 0;
            for i in 0..p.glyphs[name].layers[master].elements.len() {
                let l = &p.glyphs[name].layers[master];
                let Some(part) = l.elements[i].component_ref.clone() else { continue };
                parts += 1;
                let k = seen.entry(part.clone()).or_insert(0);
                *k += 1;
                if wanted.is_some_and(|w| w != part) || nth.is_some_and(|n| n != *k) {
                    continue;
                }
                let k = *k;
                let at = l.elements[i].offset;
                let spots = places(p, l, master, i);
                let free = l.elements[i].free;
                let k_first = parts == 1;
                done += 1;
                if what == "list" {
                    let state = match spots.iter().find(|s| near(s.1, at)) {
                        _ if free => "off".to_string(),
                        Some(s) => format!("on `{}`", s.0),
                        None if spots.is_empty() && k_first => "the base".to_string(),
                        None if spots.is_empty() => "no anchor to hang from".to_string(),
                        None => format!("placed by hand at {} {}", at.x, at.y),
                    };
                    let line = format!("{}: {}#{} {}", name, part, k, state);
                    match said.iter_mut().find(|s| s.0 == line) {
                        Some(s) => s.1.push(master.clone()),
                        None => said.push((line, vec![master.clone()])),
                    }
                    continue;
                }
                let to = spots.iter().min_by(|a, b| a.1.sub(at).len().total_cmp(&b.1.sub(at).len())).map(|s| s.1);
                let e = &mut p.glyphs.get_mut(name).ok_or("no glyph")?.layers.get_mut(master).ok_or("no layer")?.elements[i];
                e.free = what == "off";
                if let (false, Some(to)) = (e.free, to) {
                    e.offset = Pt::new(to.x.round(), to.y.round());
                }
            }
        }
        lines.extend(said.into_iter().map(|(line, m)| if m.len() == masters.len() { line } else { format!("{} ({})", line, m.join(", ")) }));
        let g = p.glyphs.get_mut(name).ok_or("no glyph")?;
        if what == "off" && g.layers.values().flat_map(|l| &l.elements).any(|e| e.free) && g.links.recipe.take().is_some() {
            dropped.push(name.clone());
        }
    }
    if done == 0 {
        return Err("needs a component: there is none here by that name".into());
    }
    if what == "list" {
        return Ok(lines.join("\n"));
    }
    let tail = if dropped.is_empty() { String::new() } else { format!("; no longer rebuilt from a recipe: {}", dropped.join(", ")) };
    Ok(format!("{} for {} component(s){}", what, done, tail))
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::codemode::execute_script;
    use crate::model::{Anchor, Element, FontProject, Glyph, GlyphLayer, Pt};

    pub(crate) fn font() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        for (name, anchors, comps) in [
            ("base", vec![("top", 200.0, 700.0)], vec![]),
            ("acutecomb", vec![("_top", 0.0, 500.0), ("top", 0.0, 750.0)], vec![]),
            ("both", vec![], vec![("base", 0.0, 0.0), ("acutecomb", 200.0, 200.0), ("acutecomb", 200.0, 450.0)]),
            ("hand", vec![], vec![("base", 0.0, 0.0), ("acutecomb", 260.0, 200.0)]),
        ] {
            let mut g = Glyph::new(name, None);
            for m in &p.masters {
                let mut l = GlyphLayer::new(m.name.clone(), 400.0, comps.iter().map(|c| Element::component(c.0, c.0, Pt::new(c.1, c.2))).collect());
                l.anchors = anchors.iter().map(|a: &(&str, f32, f32)| Anchor { name: a.0.into(), pt: Pt::new(a.1, a.2) }).collect();
                g.layers.insert(m.name.clone(), l);
            }
            p.glyph_order.push(name.into());
            p.glyphs.insert(name.into(), g);
        }
        p
    }

    fn offsets(p: &FontProject, g: &str) -> Vec<(f32, f32)> {
        p.glyphs[g].layers[&p.default_master_name()].elements.iter().map(|e| (e.offset.x, e.offset.y)).collect()
    }

    fn run(p: &mut FontProject, script: &str) -> String {
        let r = execute_script(p, script);
        assert!(r.ok, "{script}: {:?}", r.error);
        r.logs.join("\n")
    }

    #[test]
    fn components_on_anchors_follow_them_unless_set_free() {
        let mut p = font();
        let said = run(&mut p, "select(\"both\"); action(\"component_align\", \"list\")");
        assert!(said.contains("both: acutecomb#1 on `top`") && said.contains("acutecomb#2 on `top`"), "{said}");
        let move_top = "select(\"base\"); action(\"set_anchor\", \"top 230 740\")";
        let mut q = p.clone();
        run(&mut q, move_top);
        // A stacked mark goes along.
        assert_eq!(offsets(&q, "both"), [(0.0, 0.0), (230.0, 240.0), (230.0, 490.0)]);
        assert_eq!(offsets(&q, "hand"), [(0.0, 0.0), (260.0, 200.0)]);
        // The mark's own anchors count too.
        run(&mut q, "select(\"acutecomb\"); action(\"set_anchor\", \"_top 10 500\")");
        assert_eq!(offsets(&q, "both"), [(0.0, 0.0), (220.0, 240.0), (210.0, 490.0)]);
        // Set free, it stays; put back, it goes to the anchor.
        run(&mut p, "select(\"both\"); action(\"component_align\", \"off acutecomb#1\")");
        run(&mut p, move_top);
        assert_eq!(offsets(&p, "both")[1], (200.0, 200.0));
        run(&mut p, "select(\"both\"); action(\"component_align\", \"on\")");
        assert_eq!(offsets(&p, "both"), [(0.0, 0.0), (230.0, 240.0), (230.0, 490.0)]);
        run(&mut p, "select(\"hand\"); action(\"component_align\", \"on acutecomb\")");
        assert_eq!(offsets(&p, "hand")[1], (230.0, 240.0));
    }

    #[test]
    fn a_glyph_of_very_many_parts_does_not_stall() {
        let mut p = font();
        let many: Vec<Element> = (0..20_000).map(|i| Element::component("m", "acutecomb", Pt::new(200.0, 200.0 + 250.0 * i as f32))).collect();
        for l in p.glyphs.get_mut("both").unwrap().layers.values_mut() {
            l.elements.extend(many.iter().cloned());
        }
        for l in p.glyphs.get_mut("hand").unwrap().layers.values_mut() {
            l.anchors = (0..20_000).map(|i| Anchor { name: format!("top_{i}"), pt: Pt::new(0.0, 0.0) }).collect();
        }
        let start = std::time::Instant::now();
        run(&mut p, "select(\"base\"); action(\"set_anchor\", \"top 230 740\"); select(\"both\"); action(\"component_align\", \"list\")");
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn a_free_component_is_saved_or_named() {
        let mut p = font();
        run(&mut p, "select(\"both\"); action(\"component_align\", \"off acutecomb#2\")");
        let free = |p: &FontProject| {
            let l = &p.glyphs["both"].layers[&p.default_master_name()];
            l.elements.iter().filter(|e| e.component_ref.is_some()).map(|e| e.free).collect::<Vec<_>>()
        };
        assert_eq!(free(&p), [false, false, true]);
        let dir = std::env::temp_dir().join(format!("gf-align-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.gforge");
        crate::project_io::save_project(&p, &file).unwrap();
        assert_eq!(free(&crate::project_io::load_project(&file).unwrap()), [false, false, true]);
        for name in ["a.glyphs", "a.ufo", "a.designspace"] {
            run(&mut p.clone(), &format!("save_as(\"{}\")", dir.join(name).display()));
            assert_eq!(free(&crate::formats_io::open_any(&dir.join(name)).unwrap()), [false, false, true], "{name}");
        }
        let said = crate::formats_io::not_kept(&p, std::path::Path::new("a.vfj")).join("; ");
        assert!(said.contains("do not follow anchors"), "{said}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
