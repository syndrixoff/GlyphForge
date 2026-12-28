//! `reinterpolate`: draw a glyph in one master again from its drawings in the other masters, at
//! the place that master has on the axes. Between the others it is the shape the font would have
//! without that drawing; past them the change goes on in a straight line.

use crate::instances::{factors_of, mixed_layer};
use crate::model::{FontProject, Glyph, GlyphLayer};
use crate::ttf_compiler::{build_variation_model, support_scalar};
use crate::variations::{can_interpolate, interpolate_glyph_at_weight, why_incompatible_with};

/// How much of each master goes into a shape. The first one is the base; all shares make 1.
type Shares = Vec<(String, f32)>;

/// Do these shares lead to `at`?
fn meets(shares: &[f32], places: &[Vec<f32>], at: &[f32]) -> bool {
    (0..at.len()).all(|a| (shares.iter().zip(places).map(|(k, p)| k * p[a]).sum::<f32>() - at[a]).abs() < 2e-3)
}

/// Shares of places anywhere on the axes: of two in line with `at`, better on both sides of it
/// than on one, else of all, with more weight on the near ones.
fn straight(places: &[Vec<f32>], at: &[f32]) -> Option<Vec<f32>> {
    let dist = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>().sqrt();
    let mut best: Option<((bool, f32, f32), Vec<f32>)> = None;
    for i in 0..places.len() {
        for j in 0..i {
            let (a, b) = (&places[i], &places[j]);
            let long = dist(a, b);
            if long < 1e-4 {
                continue;
            }
            let t = at.iter().zip(a).zip(b).map(|((p, a), b)| (p - a) * (b - a)).sum::<f32>() / (long * long);
            let mut k = vec![0.0; places.len()];
            (k[i], k[j]) = (1.0 - t, t);
            let rank = (!(0.0..=1.0).contains(&t), dist(at, a).min(dist(at, b)), long);
            let rank = if rank.0 { rank } else { (false, long, 0.0) };
            if meets(&k, places, at) && best.as_ref().is_none_or(|b| rank.partial_cmp(&b.0) == Some(std::cmp::Ordering::Less)) {
                best = Some((rank, k));
            }
        }
    }
    if let Some((_, k)) = best {
        return Some(k);
    }
    // The smallest shares, for their distance, that make 1 and meet the place.
    let near: Vec<f64> = places.iter().map(|p| 1.0 / (dist(p, at) as f64).powi(2).max(1e-9)).collect();
    let row = |p: &[f32]| std::iter::once(1.0).chain(p.iter().map(|v| *v as f64)).collect::<Vec<f64>>();
    let (rows, want) = (places.iter().map(|p| row(p)).collect::<Vec<_>>(), row(at));
    let n = want.len();
    let mut m: Vec<Vec<f64>> = (0..n).map(|r| (0..n).map(|c| rows.iter().zip(&near).map(|(p, w)| p[r] * p[c] * w).sum()).chain([want[r]]).collect()).collect();
    let size = m.iter().flat_map(|r| &r[..n]).fold(0.0f64, |s, v| s.max(v.abs()));
    let mut found = vec![0.0; n];
    let mut pivots = Vec::new();
    for c in 0..n {
        let Some(r) = (pivots.len()..n).max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs())).filter(|r| m[*r][c].abs() > size * 1e-7) else { continue };
        let k = pivots.len();
        m.swap(k, r);
        for r in (0..n).filter(|r| *r != k) {
            let f = m[r][c] / m[k][c];
            for i in c..=n {
                m[r][i] -= f * m[k][i];
            }
        }
        pivots.push(c);
    }
    pivots.iter().enumerate().for_each(|(r, c)| found[*c] = m[r][n] / m[r][*c]);
    let k: Vec<f32> = rows.iter().zip(&near).map(|(p, w)| (p.iter().zip(&found).map(|(a, b)| a * b).sum::<f64>() * w) as f32).collect();
    meets(&k, places, at).then_some(k)
}

/// The shares of the other drawings of a glyph at the place of a master.
/// `true`: as the font itself mixes them there.
fn shares(project: &FontProject, g: &Glyph, master: &str) -> Result<(Shares, bool), String> {
    let model = build_variation_model(project)?;
    let home = model.default_master.clone();
    let mut all: Vec<(String, Vec<f32>)> = vec![(home.clone(), vec![0.0; model.axes.len()])];
    all.extend(model.masters.iter().map(|m| (m.name.clone(), m.loc.clone())));
    let at = all.iter().find(|m| m.0 == master).map(|m| m.1.clone()).ok_or_else(|| format!("{} is at the same place as another master", master))?;
    let others: Vec<(String, Vec<f32>)> = all.into_iter().filter(|m| m.0 != master && g.layers.contains_key(&m.0)).collect();
    if others.len() < 2 {
        return Err(format!("needs drawings in two other masters; there {}", if others.is_empty() { "are none" } else { "is one" }));
    }
    let names = || others.iter().map(|m| m.0.clone());
    let places: Vec<Vec<f32>> = others.iter().map(|m| m.1.clone()).collect();
    if master != home && others[0].0 == home {
        let have: Vec<bool> = model.masters.iter().map(|m| m.name != master && g.layers.contains_key(&m.name)).collect();
        let part = model.only(&have);
        let k = factors_of(&part.masters, |m| support_scalar(&at, &m.support));
        let of = |n: &String| k.iter().find(|m| m.0 == *n).map_or(0.0, |m| m.1);
        let mut k: Vec<f32> = names().map(|n| of(&n)).collect();
        k[0] = 1.0 - k[1..].iter().sum::<f32>();
        // Past the last master of an axis the font stands still: that is not its place.
        if meets(&k, &places, &at) {
            return Ok((names().zip(k).collect(), true));
        }
    }
    // The two sides of an axis are scaled to 1 each, so across the default count what is typed.
    let typed = |name: &str, a: usize| {
        let axis = &model.axes[a];
        let v = project.masters.iter().find(|m| m.name == name).and_then(|m| m.location.get(&axis.tag)).copied().unwrap_or(axis.default);
        (v - axis.default) / (axis.max - axis.min).max(1e-6)
    };
    let sides: Vec<bool> = (0..at.len()).map(|a| places.iter().chain([&at]).any(|p| p[a] > 0.0) && places.iter().chain([&at]).any(|p| p[a] < 0.0)).collect();
    let real = |name: &str, p: &[f32]| p.iter().enumerate().map(|(a, v)| if sides[a] { typed(name, a) } else { *v }).collect::<Vec<f32>>();
    let (at, places) = (real(master, &at), others.iter().map(|m| real(&m.0, &m.1)).collect::<Vec<_>>());
    let k = straight(&places, &at).ok_or_else(|| {
        let still: Vec<&str> = (0..at.len()).filter(|a| places.iter().all(|p| (p[*a] - places[0][*a]).abs() < 1e-4) && (at[*a] - places[0][*a]).abs() > 1e-4).map(|a| model.axes[a].tag.as_str()).collect();
        let on = if still.is_empty() { String::new() } else { format!(" on {}", still.join(" and ")) };
        format!("the other drawings do not show how the glyph changes{} towards {}", on, master)
    })?;
    Ok((names().zip(k).collect(), false))
}

/// The new drawing, and what it was made from.
pub fn redrawn(project: &FontProject, g: &Glyph, master: &str) -> Result<(GlyphLayer, String), String> {
    let (all, as_font) = shares(project, g, master)?;
    let mut used: Shares = all.iter().filter(|m| m.1.abs() > 1e-4).cloned().collect();
    // The base is a master with a large share; the default one where it has any.
    used.sort_by(|a, b| (b.0 == all[0].0).cmp(&(a.0 == all[0].0)).then(b.1.total_cmp(&a.1)));
    let base = used[0].0.clone();
    let mut from = g.clone();
    from.layers.retain(|n, _| used.iter().any(|u| u.0 == *n));
    from.layers.values_mut().for_each(|l| l.bracket_layers.clear());
    let parts = |l: &GlyphLayer| l.elements.iter().map(|e| e.component_ref.clone()).collect::<Vec<_>>();
    let first = &from.layers[&base];
    if from.layers.values().any(|l| parts(l) != parts(first) || !can_interpolate(first, l)) {
        let why = why_incompatible_with(project, &from, &base);
        return Err(format!("the other masters do not match: {}", if why.is_empty() { "their elements differ".into() } else { why.join("; ") }));
    }
    let own = g.layers.get(master);
    let wght = project.master(master).and_then(|m| m.location.get("wght"));
    let curved = as_font && from.layers.values().any(|l| !l.sigma_trajectories.is_empty());
    let mut new = match wght.filter(|_| curved) {
        Some(w) => interpolate_glyph_at_weight(&from, *w),
        None => mixed_layer(project, &from, &base, &used[1..]),
    }
    .ok_or("there is nothing to draw from")?;
    if !new.advance_width.is_finite() || !(0.0..=crate::checks::MAX_WIDTH).contains(&new.advance_width.round()) {
        return Err(format!("its width would be {:.0}, past what a font can hold", new.advance_width));
    }
    // Whole widths, and points without the noise of the sums.
    let tidy = |v: &mut f32| *v = (*v * 100.0).round() / 100.0;
    new.advance_width = new.advance_width.round();
    for p in new.elements.iter_mut().flat_map(|e| std::iter::once(&mut e.offset).chain(e.contours.iter_mut().flat_map(|c| &mut c.nodes).map(|n| &mut n.pt))).chain(new.anchors.iter_mut().map(|a| &mut a.pt)) {
        tidy(&mut p.x);
        tidy(&mut p.y);
    }
    new.vertical = g.layers.values().any(|l| l.vertical.is_some()).then(|| {
        let sum = |f: fn((f32, f32)) -> f32| used.iter().map(|(n, k)| f(project.vertical_of(g, n)) * k).sum::<f32>().round();
        (sum(|v| v.0), sum(|v| v.1))
    });
    // What is not the drawing stays that of the master.
    let blank = GlyphLayer::new(master, 0.0, Vec::new());
    let own = own.unwrap_or(&blank);
    new.master_name = master.to_string();
    new.guides = own.guides.clone();
    new.sketch = own.sketch.clone();
    new.color_layers = own.color_layers.clone();
    new.bracket_layers = own.bracket_layers.clone();
    new.sigma_trajectories = own.sigma_trajectories.clone();
    let said = used.iter().map(|(n, k)| format!("{} {}%", n, (k * 1000.0).round() / 10.0)).collect::<Vec<_>>().join(", ");
    Ok((new, said))
}

/// The action: `text` names the master. In a run over several glyphs those without a drawing
/// there are left to follow the other masters.
pub fn run_action(p: &mut FontProject, text: &str, glyphs: &[String]) -> Result<String, String> {
    let master = text.trim();
    if !p.masters.iter().any(|m| m.name == master) {
        let names: Vec<&str> = p.masters.iter().map(|m| m.name.as_str()).collect();
        return Err(format!("name the master to draw again: {}", names.join(", ")));
    }
    let mut new: Vec<(&String, GlyphLayer, String)> = Vec::new();
    let mut left: Vec<String> = Vec::new();
    let mut follow = 0;
    for name in glyphs {
        let g = p.glyphs.get(name).ok_or_else(|| format!("no glyph named `{}`", name))?;
        if glyphs.len() > 1 && !g.layers.contains_key(master) {
            follow += 1;
            continue;
        }
        match redrawn(p, g, master) {
            Ok((l, from)) => new.push((name, l, from)),
            Err(e) => left.push(format!("{}: {}", name, e)),
        }
    }
    if new.is_empty() {
        return Err(if left.is_empty() { format!("no glyph is drawn in {}", master) } else { left.into_iter().take(20).collect::<Vec<_>>().join("\n") });
    }
    let mut out = match &new[..] {
        [(name, _, from)] => format!("{} in {} from {}", name, master, from),
        _ => {
            let mut ways: Vec<&String> = new.iter().map(|n| &n.2).collect();
            ways.sort();
            ways.dedup();
            let more = if ways.len() > 3 { format!("; or in one of {} other ways", ways.len() - 3) } else { String::new() };
            format!("{} glyphs in {} from {}{}", new.len(), master, ways.iter().take(3).map(|w| w.as_str()).collect::<Vec<_>>().join("; or from "), more)
        }
    };
    if follow > 0 {
        out.push_str(&format!("; {} not drawn there follow the other masters", follow));
    }
    if !left.is_empty() {
        out.push_str(&format!("; {} left alone\n{}", left.len(), left.iter().take(40).cloned().collect::<Vec<_>>().join("\n")));
    }
    for (name, l, _) in new {
        if let Some(g) = p.glyphs.get_mut(name) {
            g.layers.insert(master.to_string(), l);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, DesignAxis, Element, MasterDef};

    /// Masters with a place on wght and wdth, and a bar of this width and advance.
    fn font(masters: &[(&str, f32, f32, f32, f32)]) -> FontProject {
        let mut p = FontProject::new("Again");
        p.glyphs.clear();
        p.axes = [("wght", 100.0, 400.0, 900.0), ("wdth", 75.0, 100.0, 125.0)].map(|(t, min, default, max)| DesignAxis { tag: t.into(), name: t.into(), min, default, max }).to_vec();
        p.axis_maps.clear();
        let metrics = p.masters[0].metrics.clone();
        p.masters = masters.iter().map(|m| MasterDef { name: m.0.into(), location: [("wght".into(), m.1), ("wdth".into(), m.2)].into(), metrics: metrics.clone(), partial: false }).collect();
        let mut g = Glyph::new("l".to_string(), Some(108));
        for m in masters {
            g.layers.insert(m.0.into(), GlyphLayer::new(m.0, m.4, vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, 50.0 + m.3, 700.0)])]));
        }
        p.glyphs.insert("l".into(), g);
        p
    }

    fn after(p: &FontProject, master: &str) -> Result<(f32, f32, String), String> {
        let mut p = p.clone();
        let said = crate::actions::run(&mut p, "reinterpolate", master, &["l".into()])?;
        let l = &p.glyphs["l"].layers[master];
        assert_eq!(l.master_name, master);
        Ok((l.bounds().unwrap().2 - 50.0, l.advance_width, said))
    }

    #[test]
    fn between_and_past_the_other_masters() {
        let p = font(&[("Thin", 100.0, 100.0, 20.0, 120.0), ("Regular", 400.0, 100.0, 1.0, 1.0), ("Bold", 900.0, 100.0, 180.0, 280.0)]);
        // The default lies at 3/8 between the others, not in the middle.
        let (w, a, said) = after(&p, "Regular").unwrap();
        assert_eq!((w, a), (80.0, 180.0));
        assert!(said.contains("Thin 62.5%") && said.contains("Bold 37.5%"), "{}", said);
        let p = font(&[("Thin", 100.0, 100.0, 20.0, 120.0), ("Regular", 400.0, 100.0, 80.0, 180.0), ("Bold", 900.0, 100.0, 1.0, 1.0)]);
        assert_eq!((after(&p, "Bold").unwrap().0, after(&p, "Bold").unwrap().1), (180.0, 280.0));
        let p = font(&[("Regular", 400.0, 100.0, 80.0, 200.0), ("Semi", 600.0, 100.0, 1.0, 1.0), ("Bold", 900.0, 100.0, 180.0, 300.0)]);
        assert_eq!((after(&p, "Semi").unwrap().0, after(&p, "Semi").unwrap().1), (120.0, 240.0));
        // The shape of the font without this drawing.
        let mut q = p.clone();
        q.glyphs.get_mut("l").unwrap().layers.remove("Semi");
        assert!((crate::instances::shape_between(&q, "l", "Semi").unwrap().bounds().unwrap().2 - 170.0).abs() < 0.01);
    }

    #[test]
    fn a_corner_adds_both_ways_and_an_edge_uses_the_opposite_side() {
        let four = [("Regular", 400.0, 100.0, 80.0, 200.0), ("Bold", 900.0, 100.0, 180.0, 300.0), ("Wide", 400.0, 125.0, 90.0, 260.0), ("BoldWide", 900.0, 125.0, 190.0, 360.0)];
        for i in 0..4 {
            let mut m = four;
            (m[i].3, m[i].4) = (1.0, 1.0);
            let (w, a, _) = after(&font(&m), four[i].0).unwrap();
            assert!((w - four[i].3).abs() < 0.02 && a == four[i].4, "{} {} {}", four[i].0, w, a);
        }
    }

    #[test]
    fn what_cannot_be_told_is_refused_and_nothing_changes() {
        let p = font(&[("Regular", 400.0, 100.0, 80.0, 200.0), ("Bold", 900.0, 100.0, 180.0, 300.0)]);
        assert!(after(&p, "Bold").unwrap_err().contains("there is one"));
        assert!(after(&p, "").unwrap_err().contains("Regular, Bold"));
        let p = font(&[("Regular", 400.0, 100.0, 80.0, 200.0), ("Bold", 900.0, 100.0, 180.0, 300.0), ("Wide", 400.0, 125.0, 90.0, 260.0)]);
        assert!(after(&p, "Wide").unwrap_err().contains("on wdth"), "{:?}", after(&p, "Wide"));
        let mut p = font(&[("Thin", 100.0, 100.0, 20.0, 120.0), ("Regular", 400.0, 100.0, 80.0, 180.0), ("Bold", 900.0, 100.0, 180.0, 280.0)]);
        p.glyphs.get_mut("l").unwrap().layers.get_mut("Thin").unwrap().elements[0].contours[0].nodes.pop();
        let e = after(&p, "Regular").unwrap_err();
        assert!(e.contains("node count"), "{}", e);
        // A drawing that does not match the others itself is just what this repairs.
        assert_eq!(after(&font(&[("Thin", 100.0, 100.0, 20.0, 120.0), ("Regular", 400.0, 100.0, 80.0, 180.0), ("Bold", 900.0, 100.0, 180.0, 280.0)]), "Regular").unwrap().0, 80.0);
    }

    #[test]
    fn guides_stay_and_a_run_over_the_font_leaves_undrawn_glyphs() {
        let mut p = font(&[("Thin", 100.0, 100.0, 20.0, 120.0), ("Regular", 400.0, 100.0, 1.0, 1.0), ("Bold", 900.0, 100.0, 180.0, 280.0)]);
        let guide = p.font_guides.first().cloned().unwrap();
        p.glyphs.get_mut("l").unwrap().layers.get_mut("Regular").unwrap().guides.push(guide.clone());
        let mut other = p.glyphs["l"].clone();
        other.name = "i".into();
        other.layers.remove("Regular");
        other.unicode = None;
        p.glyphs.insert("i".into(), other);
        let said = crate::actions::run(&mut p, "reinterpolate", "Regular", &["i".into(), "l".into()]).unwrap();
        assert!(said.contains("1 not drawn there"), "{}", said);
        assert!(!p.glyphs["i"].layers.contains_key("Regular"));
        assert_eq!(p.glyphs["l"].layers["Regular"].guides, [guide]);
        // Asked for alone, it is drawn.
        crate::actions::run(&mut p, "reinterpolate", "Regular", &["i".into()]).unwrap();
        assert_eq!(p.glyphs["i"].layers["Regular"].advance_width, 180.0);
    }
}
