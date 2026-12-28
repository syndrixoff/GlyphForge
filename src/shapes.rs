//! The shapes of a glyph as a list: their order, which are hidden or locked, their names; taking
//! them apart and putting them together, the same in every master; and how source files that
//! know only one drawing keep the list.

use crate::model::{Contour, Element, FontProject, Glyph, GlyphLayer, LiveFilter};

/// Key of the list in source files.
pub(crate) const KEY: &str = "glyphforge.shapes";

/// A shape while the list changes, with the numbers its contours had: among the drawn ones, and
/// among those the filters of the glyph get. Contours that did not show have `NONE`.
struct Item {
    e: Element,
    from: Option<usize>,
    own: Vec<usize>,
    flat: Vec<usize>,
}

const NONE: usize = usize::MAX;
/// A glyph is not split into more shapes than this.
const MOST: usize = 500;

fn items(project: &FontProject, l: &GlyphLayer) -> Vec<Item> {
    let (mut own, mut flat) = (0, 0);
    let take = |at: &mut usize, n: usize, seen: bool| -> Vec<usize> {
        let ids = (0..n).map(|k| if seen { *at + k } else { NONE }).collect();
        *at += if seen { n } else { 0 };
        ids
    };
    l.elements
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let alone = GlyphLayer::new(l.master_name.clone(), l.advance_width, vec![Element { visible: true, ..e.clone() }]);
            let shown = if e.component_ref.is_none() && e.filters.is_empty() { e.contours.len() } else { crate::ttf_compiler::resolved_layer_contours(project, &alone, &l.master_name, 0).len() };
            Item { e: e.clone(), from: Some(i), own: take(&mut own, e.contours.len(), e.visible), flat: take(&mut flat, shown, e.visible) }
        })
        .collect()
}

/// Put the list back, and let what names contours by number follow them.
fn settle(l: &mut GlyphLayer, list: Vec<Item>) {
    let after = |ids: fn(&Item) -> &Vec<usize>| -> Vec<usize> { list.iter().filter(|i| i.e.visible).flat_map(|i| ids(i).clone()).collect() };
    let (own, flat) = (after(|i| &i.own), after(|i| &i.flat));
    let places = |ids: &[usize], old: usize| -> Vec<usize> { (0..ids.len()).filter(|&k| ids[k] == old).collect() };
    l.sigma_trajectories = l.sigma_trajectories.iter().flat_map(|s| places(&own, s.contour_idx).into_iter().map(|c| crate::model::SigmaTrajectory { contour_idx: c, ..s.clone() })).collect();
    crate::effects::renumber(&mut l.filters, &|old| places(&flat, old));
    for c in &mut l.color_layers {
        c.element_indices = c.element_indices.iter().flat_map(|old| (0..list.len()).filter(|&k| list[k].from == Some(*old)).collect::<Vec<_>>()).collect();
    }
    l.elements = list.into_iter().map(|i| i.e).collect();
}

/// Masters with the same shapes in the same order get the same change.
fn alike(a: &GlyphLayer, b: &GlyphLayer) -> bool {
    let of = |l: &GlyphLayer| l.elements.iter().map(|e| (e.component_ref.clone(), e.contours.len())).collect::<Vec<_>>();
    of(a) == of(b)
}

/// Change the list in the drawing `key` and in all that have the same shapes. Returns those
/// that do not and were left alone.
fn change(project: &FontProject, g: &mut Glyph, key: &str, f: &dyn Fn(&mut Vec<Item>) -> Result<(), String>) -> Result<Vec<String>, String> {
    let base = g.layers.get(key).ok_or_else(|| format!("`{}` is not drawn in {}", g.name, key))?.clone();
    let mut skipped = Vec::new();
    for (name, l) in g.layers.iter_mut() {
        if !alike(&base, l) {
            skipped.push(name.clone());
            continue;
        }
        let mut list = items(project, l);
        f(&mut list)?;
        settle(l, list);
    }
    // Every master takes the same pieces of a rough edge.
    if let Some(mut lead) = g.layers.get(key).cloned() {
        crate::effects::recount(project, &mut lead);
        let same = |l: &&mut GlyphLayer| !skipped.contains(&l.master_name) && l.filters.len() == lead.filters.len();
        g.layers.values_mut().filter(same).for_each(|l| crate::effects::same_counts(l, &lead));
    }
    Ok(skipped)
}

/// Contours that belong together: each outer one with the counters inside it.
fn groups(contours: &[Contour]) -> Vec<Vec<usize>> {
    let rings: Vec<_> = contours.iter().map(|c| crate::geometry::flatten_contour(c, 12)).collect();
    let area: Vec<f32> = contours.iter().map(crate::geometry::signed_area).collect();
    let holds = |ring: &[crate::model::Pt], p: crate::model::Pt| {
        let mut odd = false;
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                odd = !odd;
            }
        }
        odd
    };
    // A counter runs the other way than the smallest contour all around it.
    let home = |i: usize| -> Option<usize> {
        if !contours[i].closed || rings[i].is_empty() {
            return None;
        }
        let around = (0..contours.len()).filter(|&k| k != i && contours[k].closed && area[k].abs() > area[i].abs() && rings[i].iter().all(|p| holds(&rings[k], *p)));
        around.min_by(|a, b| area[*a].abs().total_cmp(&area[*b].abs())).filter(|&k| (area[k] > 0.0) != (area[i] > 0.0))
    };
    let homes: Vec<Option<usize>> = (0..contours.len()).map(home).collect();
    let outer: Vec<usize> = (0..contours.len()).filter(|&i| homes[i].is_none()).collect();
    outer.into_iter().map(|o| (0..contours.len()).filter(|&i| i == o || homes[i] == Some(o)).collect()).collect()
}

/// What a shape is called in lists.
pub fn label(l: &GlyphLayer, i: usize) -> String {
    let Some(e) = l.elements.get(i) else { return String::new() };
    match crate::parts::name_of(l, i) {
        Some(n) if e.name.is_empty() || Some(&e.name) == e.component_ref.as_ref() => n,
        Some(n) => format!("{} ({})", e.name, n),
        None if e.name.is_empty() => format!("Shape {}", i),
        None => e.name.clone(),
    }
}

/// One line for each shape, the lowest first.
pub fn describe(l: &GlyphLayer) -> Vec<String> {
    let what = |e: &Element| match (&e.component_ref, e.balls.is_empty()) {
        (Some(r), _) => format!("component {r}"),
        (_, false) => "metaballs".to_string(),
        _ => format!("{} path(s)", e.contours.len()),
    };
    let line = |(i, e): (usize, &Element)| format!("{}: {}: {}{}{}", i, label(l, i), what(e), if e.visible { "" } else { ", hidden" }, if e.locked { ", locked" } else { "" });
    l.elements.iter().enumerate().map(line).collect()
}

/// Can the contours of a shape be taken apart or put with others?
fn plain(i: &Item) -> Result<(), String> {
    let why = if i.e.component_ref.is_some() {
        "is a component: make it an outline first"
    } else if !i.e.balls.is_empty() {
        "is drawn from metaballs"
    } else if i.e.locked {
        "is locked"
    } else if !i.e.filters.is_empty() {
        "has live filters of its own: expand them first"
    } else {
        return Ok(());
    };
    Err(format!("`{}` {}", i.e.name, why))
}

/// Some contours of a plain shape as a shape of their own.
fn piece(i: &Item, name: String, take: &[usize]) -> Item {
    let pick = |ids: &Vec<usize>| take.iter().map(|&k| ids[k]).collect();
    let contours = take.iter().map(|&k| i.e.contours[k].clone()).collect();
    Item { e: Element { name, contours, ..i.e.clone() }, from: i.from, own: pick(&i.own), flat: pick(&i.flat) }
}

pub const ACTIONS: [&str; 10] = ["list_shapes", "show_shape", "lock_shape", "move_shape", "rename_shape", "duplicate_shape", "remove_shape", "split_shape", "join_shapes", "make_shape"];

pub(crate) fn run_action(p: &mut FontProject, id: &str, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    // A master name may hold spaces, so `in=` comes last.
    let at = words.iter().position(|w| w.starts_with("in="));
    let master = at.map(|i| words[i..].join(" ")[3..].to_string());
    let words = &words[..at.unwrap_or(words.len())];
    let mut said = Vec::new();
    for name in glyphs {
        let mut g = p.glyphs.get(name).cloned().ok_or_else(|| format!("no glyph named `{}`", name))?;
        let home = Some(p.default_master_name()).filter(|m| g.layers.contains_key(m)).or_else(|| g.layers.keys().next().cloned());
        let Some(key) = master.clone().or(home) else { continue };
        if id == "list_shapes" {
            let l = g.layers.get(&key).ok_or_else(|| format!("`{}` is not drawn in {}", name, key))?;
            said.push(format!("{}: {}", name, describe(l).join("; ")));
            continue;
        }
        let before = g.clone();
        let skipped = edit(p, &mut g, &key, id, words)?;
        if g == before {
            continue;
        }
        let mut note = if skipped.is_empty() { String::new() } else { format!("; other shapes there, left alone: {}", skipped.join(", ")) };
        let lost = |g: &Glyph| g.layers.values().map(|l| l.sigma_trajectories.len()).sum::<usize>();
        if lost(&g) < lost(&before) {
            note.push_str("; curved paths between masters went with the shape");
        }
        said.push(format!("{}{}", name, note));
        p.glyphs.insert(name.clone(), g);
    }
    Ok(if said.is_empty() { "nothing to change".into() } else { said.join(if id == "list_shapes" { "\n" } else { ", " }) })
}

fn edit(p: &FontProject, g: &mut Glyph, key: &str, id: &str, words: &[&str]) -> Result<Vec<String>, String> {
    let lead = g.layers.get(key).ok_or_else(|| format!("`{}` is not drawn in {}", g.name, key))?.clone();
    let count = lead.elements.len();
    let shape = |i: usize| -> Result<usize, String> {
        let w = words.get(i).ok_or("needs the number of a shape; list_shapes gives them")?;
        w.parse::<usize>().ok().filter(|n| *n < count).ok_or_else(|| format!("no shape {}; `{}` has {}", w, g.name, count))
    };
    let run: Box<dyn Fn(&mut Vec<Item>) -> Result<(), String>> = match id {
        "show_shape" | "lock_shape" => {
            let which = if words.first() == Some(&"all") { None } else { Some(shape(0)?) };
            let on = match words.get(1) {
                Some(&"on") => true,
                Some(&"off") => false,
                _ => return Err("write on or off after the shape".into()),
            };
            let show = id == "show_shape";
            Box::new(move |list| {
                let hit = list.iter_mut().enumerate().filter(|(i, _)| which.is_none_or(|w| w == *i));
                hit.for_each(|(_, i)| *(if show { &mut i.e.visible } else { &mut i.e.locked }) = on);
                Ok(())
            })
        }
        "move_shape" => {
            let from = shape(0)?;
            let to = match words.get(1).copied() {
                Some("up") => (from + 1).min(count - 1),
                Some("down") => from.saturating_sub(1),
                Some("top") => count - 1,
                Some("bottom") => 0,
                _ => shape(1).map_err(|_| "write where to: up, down, top, bottom or the number of a shape")?,
            };
            Box::new(move |list| {
                let i = list.remove(from);
                list.insert(to, i);
                Ok(())
            })
        }
        "rename_shape" => {
            let (at, name) = (shape(0)?, words[1..].join(" "));
            if name.is_empty() {
                return Err("needs a name".into());
            }
            Box::new(move |list| {
                list[at].e.name = name.clone();
                Ok(())
            })
        }
        "duplicate_shape" => {
            let at = shape(0)?;
            let by = |i: usize| words.get(i).map_or(Ok(0.0), |w| w.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() < 1e5).ok_or_else(|| format!("`{}` is not a number", w)));
            let by = crate::model::Pt::new(by(1)?, by(2)?);
            Box::new(move |list| {
                let i = &list[at];
                let mut e = Element { locked: false, name: format!("{} copy", i.e.name), ..i.e.clone() };
                if e.component_ref.is_some() {
                    e.offset = e.offset.add(by);
                    // It stands where it was put, not on an anchor.
                    e.free = true;
                } else {
                    e.contours.iter_mut().flat_map(|c| &mut c.nodes).for_each(|n| n.pt = n.pt.add(by));
                    e.balls.iter_mut().for_each(|b| b.at = b.at.add(by));
                }
                let copy = Item { e, from: None, own: i.own.clone(), flat: i.flat.clone() };
                list.insert(at + 1, copy);
                Ok(())
            })
        }
        "remove_shape" => {
            let at = shape(0)?;
            Box::new(move |list| {
                if list[at].e.locked {
                    return Err(format!("`{}` is locked", list[at].e.name));
                }
                list.remove(at);
                Ok(())
            })
        }
        "split_shape" => {
            let at = shape(0)?;
            let parts = groups(&lead.elements[at].contours);
            if lead.elements[at].component_ref.is_none() && parts.len() < 2 {
                return Err(format!("`{}` is one shape already", lead.elements[at].name));
            }
            if count + parts.len() > MOST {
                return Err(format!("that would make more than {} shapes", MOST));
            }
            Box::new(move |list| {
                plain(&list[at])?;
                let i = list.remove(at);
                let new = parts.iter().enumerate().map(|(k, take)| piece(&i, format!("{} {}", i.e.name, k + 1), take)).collect::<Vec<_>>();
                list.splice(at..at, new);
                Ok(())
            })
        }
        "join_shapes" => {
            let mut all: Vec<usize> = (0..words.len()).map(shape).collect::<Result<_, _>>()?;
            all.sort_unstable();
            all.dedup();
            if all.len() < 2 {
                return Err("needs two shapes or more".into());
            }
            Box::new(move |list| {
                all.iter().try_for_each(|&i| plain(&list[i]))?;
                if all.iter().any(|&i| list[i].e.visible != list[all[0]].e.visible) {
                    return Err("a hidden shape cannot join one that shows".into());
                }
                for (gone, &i) in all[1..].iter().enumerate() {
                    let top = list.remove(i - gone);
                    let low = &mut list[all[0]];
                    low.e.contours.extend(top.e.contours);
                    low.own.extend(top.own);
                    low.flat.extend(top.flat);
                }
                Ok(())
            })
        }
        _ => {
            let drawn = lead.all_contours().len();
            let take: Vec<usize> = words.iter().map(|w| w.parse::<usize>().ok().filter(|n| *n < drawn).ok_or_else(|| format!("no contour {}; `{}` has {}", w, g.name, drawn))).collect::<Result<_, _>>()?;
            if take.is_empty() {
                return Err("needs the numbers of contours".into());
            }
            Box::new(move |list| {
                let (mut new, mut top): (Option<Item>, usize) = (None, 0);
                for (at, i) in list.iter_mut().enumerate() {
                    let (out, stay): (Vec<usize>, Vec<usize>) = (0..i.own.len()).partition(|&k| take.contains(&i.own[k]));
                    if out.is_empty() {
                        continue;
                    }
                    plain(i)?;
                    let got = piece(i, "Shape".into(), &out);
                    *i = piece(i, i.e.name.clone(), &stay);
                    top = at + 1;
                    match &mut new {
                        None => new = Some(got),
                        Some(n) => {
                            n.e.contours.extend(got.e.contours);
                            n.own.extend(got.own);
                            n.flat.extend(got.flat);
                        }
                    }
                }
                list.splice(top..top, new);
                list.retain(|i| i.e.component_ref.is_some() || !i.e.contours.is_empty() || !i.e.balls.is_empty());
                Ok(())
            })
        }
    };
    change(p, g, key, &*run)
}

// ---- Source files -------------------------------------------------------------------

/// A shape as source files keep it beside their one drawing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub what: What,
    pub name: String,
    pub locked: bool,
    pub filters: Vec<LiveFilter>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum What {
    /// The next contours of the drawing.
    Paths(usize),
    /// The next component.
    Part,
    /// The next metaball drawing.
    Balls,
    /// All of it, as the drawing does not have it.
    Hidden(Box<Element>),
}

/// The list for a source file; empty when the drawing says it all.
pub(crate) fn file_text(l: &GlyphLayer) -> String {
    let paths = |e: &Element| e.component_ref.is_none() && e.balls.is_empty();
    let shown: Vec<&Element> = l.elements.iter().filter(|e| e.visible && (!paths(e) || !e.contours.is_empty())).collect();
    let first_part = shown.iter().position(|e| !paths(e)).unwrap_or(shown.len());
    let mixed = shown.iter().filter(|e| paths(e)).count() > 1 || shown[first_part..].iter().any(|e| paths(e));
    if !mixed && l.elements.iter().all(|e| e.visible && !e.locked && e.filters.is_empty()) {
        return String::new();
    }
    let row = |e: &Element| {
        let what = match e {
            e if !e.visible => What::Hidden(Box::new(e.clone())),
            e if e.component_ref.is_some() => What::Part,
            e if !e.balls.is_empty() => What::Balls,
            e => What::Paths(e.contours.iter().filter(|c| !c.nodes.is_empty()).count()),
        };
        Row { what, name: e.name.clone(), locked: e.locked, filters: e.filters.clone() }
    };
    let empty = |e: &&Element| !e.visible || !paths(e) || !e.contours.is_empty();
    crate::project_io::shapes_to_text(&l.elements.iter().filter(empty).map(row).collect::<Vec<_>>())
}

/// Give a layer read from a source file its list again. `false`: the drawing was changed by
/// another program, so only the hidden shapes come back.
pub(crate) fn restore(l: &mut GlyphLayer, text: &str) -> bool {
    if text.trim().is_empty() {
        return true;
    }
    let Ok(rows) = crate::project_io::shapes_from_text(text) else { return false };
    let paths: Vec<Contour> = l.elements.iter().filter(|e| e.component_ref.is_none() && e.balls.is_empty()).flat_map(|e| e.contours.clone()).collect();
    let balls: Vec<Element> = l.elements.iter().filter(|e| !e.balls.is_empty()).cloned().collect();
    let parts: Vec<Element> = l.elements.iter().filter(|e| e.component_ref.is_some()).cloned().collect();
    let count = |f: fn(&What) -> usize| rows.iter().map(|r| f(&r.what)).fold(0usize, usize::saturating_add);
    let fits = count(|w| if let What::Paths(n) = w { *n } else { 0 }) == paths.len() && count(|w| (*w == What::Part) as usize) == parts.len() && count(|w| (*w == What::Balls) as usize) == balls.len();
    if !fits {
        l.elements.extend(rows.into_iter().filter_map(|r| if let What::Hidden(e) = r.what { Some(*e) } else { None }));
        return false;
    }
    let (mut paths, mut balls, mut parts) = (paths.into_iter(), balls.into_iter(), parts.into_iter());
    l.elements = rows
        .into_iter()
        .filter_map(|r| {
            let e = match r.what {
                What::Hidden(e) => return Some(*e),
                What::Paths(n) => Element::outline("", paths.by_ref().take(n).collect()),
                What::Part => parts.next()?,
                What::Balls => balls.next()?,
            };
            Some(Element { name: r.name, locked: r.locked, filters: r.filters, ..e })
        })
        .collect();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Pt;

    /// An `A` of a stem, a ring with its counter and a component, in every master.
    fn font() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        for (k, l) in p.glyphs.get_mut("A").unwrap().layers.values_mut().enumerate() {
            let d = k as f32 * 10.0;
            let mut hole = Contour::rect(350.0 + d, 50.0, 450.0, 150.0);
            hole.nodes.reverse();
            l.elements = vec![Element::outline("Main", vec![Contour::rect(0.0, 0.0, 100.0 + d, 700.0), Contour::rect(300.0, 0.0, 500.0, 200.0), hole]), Element::component("O", "O", Pt::new(600.0, d))];
            l.sigma_trajectories.clear();
            l.bracket_layers.clear();
            l.color_layers.clear();
        }
        p
    }

    fn run(p: &mut FontProject, id: &str, text: &str) -> Result<String, String> {
        crate::actions::run(p, id, text, &["A".into()])
    }

    fn list(p: &FontProject, m: &str) -> Vec<String> {
        describe(&p.glyphs["A"].layers[m])
    }

    fn shown(p: &FontProject, m: &str) -> GlyphLayer {
        crate::ttf_compiler::flatten_layer_components(p, &p.glyphs["A"].layers[m], m)
    }

    #[test]
    fn shapes_are_split_moved_hidden_and_joined_in_every_master() {
        let mut p = font();
        let was = shown(&p, "Black").all_contours().len();
        run(&mut p, "split_shape", "0").unwrap();
        for m in ["Thin", "Regular", "Black"] {
            assert_eq!(list(&p, m), ["0: Main 1: 1 path(s)", "1: Main 2: 2 path(s)", "2: O: component O"], "{m}");
        }
        run(&mut p, "move_shape", "0 top").unwrap();
        run(&mut p, "rename_shape", "2 Left stem").unwrap();
        run(&mut p, "lock_shape", "2 on").unwrap();
        assert_eq!(list(&p, "Thin")[2], "2: Left stem: 1 path(s), locked");
        assert!(run(&mut p, "remove_shape", "2").unwrap_err().contains("locked"));
        assert!(run(&mut p, "join_shapes", "0 2").unwrap_err().contains("locked"));
        run(&mut p, "show_shape", "1 off").unwrap();
        assert_eq!(shown(&p, "Black").all_contours().len(), 3);
        run(&mut p, "show_shape", "all on").unwrap();
        run(&mut p, "lock_shape", "all off").unwrap();
        assert_eq!(shown(&p, "Black").all_contours().len(), was);
        run(&mut p, "join_shapes", "2 0").unwrap();
        assert_eq!(list(&p, "Black"), ["0: Main 2: 3 path(s)", "1: O: component O"]);
        run(&mut p, "make_shape", "0 1").unwrap();
        assert_eq!(list(&p, "Black")[..2], ["0: Main 2: 1 path(s)", "1: Shape: 2 path(s)"]);
        run(&mut p, "duplicate_shape", "0 20 0").unwrap();
        run(&mut p, "remove_shape", "1").unwrap();
        for bad in [("show_shape", "0"), ("show_shape", "9 on"), ("move_shape", "0 sideways"), ("split_shape", "2"), ("join_shapes", "0"), ("make_shape", "77"), ("rename_shape", "0")] {
            assert!(run(&mut p, bad.0, bad.1).is_err(), "{bad:?}");
        }
        let layers = ["Thin", "Regular", "Black"].map(|m| p.glyphs["A"].layers[m].clone());
        assert!(layers.windows(2).all(|w| crate::variations::can_interpolate(&w[0], &w[1])));
    }

    #[test]
    fn filters_that_name_points_follow_their_contours() {
        let mut p = font();
        run(&mut p, "split_shape", "0").unwrap();
        run(&mut p, "live_delta", "7 0 0.1 3.0").unwrap();
        run(&mut p, "live_roughen", "60 8").unwrap();
        let mut before: Vec<Contour> = shown(&p, "Black").all_contours().into_iter().cloned().collect();
        run(&mut p, "move_shape", "0 top").unwrap();
        run(&mut p, "move_shape", "0 up").unwrap();
        // The stem, the ring and the component: the same outlines in another order.
        let mut after: Vec<Contour> = shown(&p, "Black").all_contours().into_iter().cloned().collect();
        let len = |c: &Contour| (c.nodes.len(), c.bounds().map(|b| b.0 as i32 / 30));
        (before.sort_by_key(len), after.sort_by_key(len));
        assert_eq!(before.iter().map(|c| c.nodes.len()).collect::<Vec<_>>(), after.iter().map(|c| c.nodes.len()).collect::<Vec<_>>());
        let crate::model::LiveFilter::Effect(crate::effects::Effect::Delta { moves }) = &p.glyphs["A"].layers["Thin"].filters[0] else { panic!() };
        let stem = p.glyphs["A"].layers["Thin"].elements.iter().position(|e| e.name == "Main 1").unwrap();
        let count: usize = items(&p, &p.glyphs["A"].layers["Thin"])[..stem].iter().map(|i| i.flat.len()).sum();
        assert!(moves.iter().any(|m| (m.contour, m.node) == (count, 1)), "{moves:?} {count}");
        let a = ["Thin", "Black"].map(|m| shown(&p, m));
        assert!(crate::variations::can_interpolate(&a[0], &a[1]));
    }

    #[test]
    fn source_files_keep_the_list_and_what_is_hidden() {
        let mut p = font();
        run(&mut p, "split_shape", "0").unwrap();
        run(&mut p, "move_shape", "2 bottom").unwrap();
        run(&mut p, "lock_shape", "1 on").unwrap();
        run(&mut p, "live_slant", "10 element=1").unwrap();
        run(&mut p, "show_shape", "2 off").unwrap();
        let dir = std::env::temp_dir().join(format!("gf-shapes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["a.glyphs", "a.glyphspackage", "a.designspace", "a.fontra"] {
            let at = dir.join(file);
            let mut q = p.clone();
            for round in 0..2 {
                crate::formats_io::save_source(&q, "Regular", &at).unwrap().unwrap();
                q = crate::formats_io::open_any(&at).unwrap();
                for m in ["Thin", "Black"] {
                    let (a, b) = (&p.glyphs["A"].layers[m], &q.glyphs["A"].layers[m]);
                    assert_eq!(describe(a), describe(b), "{file} {round}");
                    assert_eq!(a.elements.iter().map(|e| (&e.filters, e.contours.len())).collect::<Vec<_>>(), b.elements.iter().map(|e| (&e.filters, e.contours.len())).collect::<Vec<_>>(), "{file}");
                }
            }
            // Without a list the key goes away again.
            let g = q.glyphs.get_mut("A").unwrap();
            g.layers.values_mut().for_each(|l| l.elements = vec![Element::outline("One", vec![Contour::rect(0.0, 0.0, 9.0, 9.0)])]);
            crate::formats_io::save_source(&q, "Regular", &at).unwrap().unwrap();
            let r = crate::formats_io::open_any(&at).unwrap();
            assert_eq!(r.glyphs["A"].layers["Black"].elements.len(), 1, "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // Changed elsewhere: the drawing as it is now, and the hidden shape.
        let text = file_text(&p.glyphs["A"].layers["Thin"]);
        let mut l = GlyphLayer::new("Thin", 500.0, vec![Element::outline("x", vec![])]);
        assert!(!restore(&mut l, &text));
        assert_eq!(l.elements.iter().map(|e| e.visible).collect::<Vec<_>>(), [true, false]);
        assert!(!restore(&mut l, "nonsense"));
    }
}
