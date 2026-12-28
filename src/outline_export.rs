//! Outlines as compiled fonts want them: outer contours running the way of the format, and in
//! static fonts no overlaps. Neither changes what is filled, and the drawing stays as it is.

use crate::boolean::{filled_area, union_contours};
use crate::contour_ops::reverse;
use crate::geometry::signed_area;
use crate::model::{Contour, Element, FontProject, GlyphLayer};
use std::borrow::Cow;
use std::collections::BTreeSet;

/// What the compiled font is like.
pub(crate) struct Target<'a> {
    /// Outer contours run clockwise (`glyf`) or counter-clockwise (PostScript).
    pub clockwise: bool,
    /// The one master of a static font; `None` for a variable font, where every layer is turned
    /// alike and overlaps stay, as removing them would part the masters.
    pub master: Option<&'a str>,
}

/// The indexes of the contours to turn around, so that the largest of each group of touching
/// contours runs as asked. A group is turned as a whole, which fills the same places.
fn turns(layers: &[Vec<Contour>], clockwise: bool) -> Vec<usize> {
    let Some(first) = layers.first() else { return Vec::new() };
    let n = first.len();
    let mut group: Vec<usize> = (0..n).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    for layer in layers {
        let boxes: Vec<_> = layer.iter().map(|c| c.bounds()).collect();
        for i in 0..boxes.len().min(n) {
            for j in i + 1..boxes.len().min(n) {
                if let (Some(a), Some(b)) = (boxes[i], boxes[j]) {
                    if a.2 >= b.0 && b.2 >= a.0 && a.3 >= b.1 && b.3 >= a.1 {
                        let (a, b) = (root(&mut group, i), root(&mut group, j));
                        group[a] = b;
                    }
                }
            }
        }
    }
    let areas: Vec<f32> = first.iter().map(|c| if c.closed { signed_area(c) } else { 0.0 }).collect();
    let mut largest = vec![0.0f32; n];
    for i in 0..n {
        let r = root(&mut group, i);
        if areas[i].abs() > largest[r].abs() {
            largest[r] = areas[i];
        }
    }
    (0..n).filter(|&i| {
        let a = largest[root(&mut group, i)];
        first[i].closed && a != 0.0 && (a < 0.0) != clockwise
    })
    .collect()
}

/// The project with its outlines as `target` wants them, and the glyphs that keep overlaps.
/// Glyphs with instructions of their own stay as drawn, since those count points.
pub(crate) fn settle<'a>(project: &'a FontProject, target: &Target) -> (Cow<'a, FontProject>, BTreeSet<String>) {
    let mut out = Cow::Borrowed(project);
    let mut overlapping = BTreeSet::new();
    let (turn, merge) = (!project.info.keep_direction, !project.info.keep_overlaps && target.master.is_some());
    // Parts come before the glyphs made of them, so that those can stay made of parts.
    let mut names: Vec<&String> = project.glyphs.keys().collect();
    names.sort_by_key(|n| project.glyphs[*n].layers.values().any(|l| l.elements.iter().any(|e| e.component_ref.is_some())));
    for name in names {
        let glyph = &project.glyphs[name];
        if !glyph.tt_commands.is_empty() || (project.instructions.is_some() && glyph.instructions.is_some()) {
            continue;
        }
        let keys: Vec<&String> = match target.master {
            Some(m) => glyph.layers.get_key_value(m).or_else(|| glyph.layers.get_key_value("Regular")).or_else(|| glyph.layers.iter().next()).map(|l| l.0).into_iter().collect(),
            None => {
                let home = project.default_master_name();
                let mut keys: Vec<&String> = glyph.layers.keys().collect();
                keys.sort_by_key(|k| **k != home);
                keys
            }
        };
        let flat: Vec<Vec<Contour>> = keys.iter().map(|k| {
            let layer = &glyph.layers[*k];
            let master = if layer.master_name.is_empty() { k.as_str() } else { &layer.master_name };
            crate::ttf_compiler::flatten_layer_components(&out, layer, master).all_contours().into_iter().cloned().collect()
        })
        .collect();
        // A glyph made of parts alone stays so, and says that they overlap.
        let parts = keys.first().is_some_and(|k| glyph.layers[*k].elements.iter().all(|e| e.component_ref.is_some() || e.contours.is_empty()) && glyph.layers[*k].elements.iter().any(|e| e.component_ref.is_some()));
        let (new, has_overlap) = if let Some(first) = flat.first() {
            if target.master.is_some() && merge && !parts {
                match union_contours(first) {
                    Some(u) => {
                        let closed: Vec<Contour> = first.iter().filter(|c| c.closed).cloned().collect();
                        let (was, now) = (
                            filled_area(&closed, 2.0),
                            filled_area(&u.iter().filter(|c| c.closed).cloned().collect::<Vec<_>>(), 2.0),
                        );
                        if (was - now).abs() <= was.abs() * 0.005 + 50.0 {
                            (Some(u), false)
                        } else {
                            (None, true)
                        }
                    }
                    None => (None, false),
                }
            } else if !project.info.keep_overlaps {
                (None, union_contours(first).is_some())
            } else {
                (None, false)
            }
        } else {
            (None, false)
        };
        if has_overlap {
            overlapping.insert(name.clone());
        }
        let was_merged = new.is_some();
        let mut shapes: Vec<Vec<Contour>> = new.map_or(flat, |n| vec![n]);
        let turned = if turn { turns(&shapes, target.clockwise) } else { Vec::new() };
        if turned.is_empty() && !was_merged {
            continue;
        }
        for c in &mut shapes {
            turned.iter().for_each(|&i| c.get_mut(i).into_iter().for_each(reverse));
        }
        let project = out.to_mut();
        for (key, contours) in keys.iter().zip(shapes) {
            let layer = &project.glyphs[name].layers[*key];
            let master = if layer.master_name.is_empty() { key.as_str() } else { &layer.master_name };
            let flat: GlyphLayer = crate::ttf_compiler::flatten_layer_components(project, layer, master);
            let layer = GlyphLayer { elements: vec![Element::outline("Compiled", contours)], filters: Vec::new(), ..flat };
            if let Some(l) = project.glyphs.get_mut(name).and_then(|g| g.layers.get_mut(*key)) {
                *l = layer;
            }
        }
    }
    (out, overlapping)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Glyph, Pt};

    fn font() -> FontProject {
        let mut p = FontProject::new("Out");
        p.glyphs.clear();
        let outer = Contour::rect(0.0, 0.0, 300.0, 300.0);
        let mut hole = Contour::rect(100.0, 100.0, 200.0, 200.0);
        reverse(&mut hole);
        let mut mirrored = Element::component("o", "o", Pt::new(900.0, 0.0));
        mirrored.scale = Pt::new(-1.0, 1.0);
        for (name, elements) in [
            ("o", vec![Element::outline("o", vec![outer, hole])]),
            ("x", vec![Element::outline("x", vec![Contour::rect(0.0, 0.0, 200.0, 100.0), Contour::rect(100.0, 0.0, 300.0, 100.0)])]),
            ("m", vec![mirrored]),
        ] {
            let mut g = Glyph::new(name, name.chars().next().map(u32::from));
            g.layers = [("Regular".to_string(), GlyphLayer::new("Regular", 1000.0, elements))].into();
            p.glyphs.insert(name.into(), g);
        }
        p
    }

    fn contours(bytes: &[u8], glyph: &str) -> Vec<Contour> {
        let p = crate::importers::import_ttf_bytes(bytes).unwrap();
        p.glyphs[glyph].layers.values().next().unwrap().all_contours().into_iter().cloned().collect()
    }

    #[test]
    fn static_exports_have_the_direction_of_their_format_and_no_overlaps() {
        let p = font();
        for (bytes, clockwise) in [(crate::ttf_compiler::compile_static_ttf(&p, "Regular"), true), (crate::otf_cff::compile_static_otf(&p, "Regular"), false)] {
            for name in ["o", "x", "m"] {
                let got = contours(&bytes, name);
                let outer = got.iter().map(signed_area).fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m });
                assert_eq!(outer < 0.0, clockwise, "{name} {got:?}");
            }
            // The hole stays one, and the two bars are one shape.
            assert_eq!(filled_area(&contours(&bytes, "o"), 2.0).round(), 80_000.0);
            assert_eq!(contours(&bytes, "x").len(), 1);
            assert_eq!(filled_area(&contours(&bytes, "x"), 2.0).round(), 30_000.0);
        }
        // Both may be switched off.
        let mut p = font();
        for (id, v) in [("export_overlaps", "keep"), ("export_directions", "keep")] {
            crate::actions::run(&mut p, id, v, &[]).unwrap();
        }
        let got = contours(&crate::otf_cff::compile_static_otf(&p, "Regular"), "x");
        assert!(got.len() == 2 && got.iter().all(|c| signed_area(c) < 0.0), "{got:?}");
        assert_eq!(crate::project_io::project_from_str(&crate::project_io::project_to_string(&p)).unwrap().info, p.info);
    }

    #[test]
    fn variable_fonts_keep_overlaps_and_say_so() {
        let mut p = font();
        p.axes = vec![crate::model::DesignAxis { tag: "wght".into(), name: "Weight".into(), min: 400.0, default: 400.0, max: 700.0 }];
        p.masters[0].location = [("wght".to_string(), 400.0)].into();
        let mut bold = p.masters[0].clone();
        (bold.name, bold.location) = ("Bold".into(), [("wght".to_string(), 700.0)].into());
        p.masters = vec![p.masters[0].clone(), bold];
        for g in p.glyphs.values_mut() {
            let mut l = g.layers["Regular"].clone();
            l.master_name = "Bold".into();
            g.layers.insert("Bold".into(), l);
        }
        let font = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        assert_eq!(contours(&font, "x").len(), 2);
        // `OVERLAP_SIMPLE` on the first point of `x`, and of no other glyph.
        let table = |tag: &[u8]| {
            let n = u16::from_be_bytes([font[4], font[5]]) as usize;
            let at = (0..n).map(|i| 12 + 16 * i).find(|&at| &font[at..at + 4] == tag).unwrap();
            u32::from_be_bytes(font[at + 8..at + 12].try_into().unwrap()) as usize
        };
        let (loca, glyf) = (table(b"loca"), table(b"glyf"));
        let marked: Vec<String> = crate::ttf_compiler::static_glyph_names(&p)
            .into_iter()
            .enumerate()
            .filter(|(i, _)| {
                let at = |i: usize| u16::from_be_bytes([font[loca + 2 * i], font[loca + 2 * i + 1]]) as usize * 2;
                let long = u32::from_be_bytes(font[loca + 4 * i..loca + 4 * i + 4].try_into().unwrap()) as usize;
                let next = u32::from_be_bytes(font[loca + 4 * i + 4..loca + 4 * i + 8].try_into().unwrap()) as usize;
                let short = u16::from_be_bytes([font[table(b"head") + 50], font[table(b"head") + 51]]) == 0;
                let (start, end) = if short { (at(*i), at(*i + 1)) } else { (long, next) };
                let g = &font[glyf + start..glyf + end];
                if g.len() < 12 || i16::from_be_bytes([g[0], g[1]]) <= 0 {
                    return false;
                }
                let count = i16::from_be_bytes([g[0], g[1]]) as usize;
                let program = 10 + 2 * count;
                g[program + 2 + u16::from_be_bytes([g[program], g[program + 1]]) as usize] & 0x40 != 0
            })
            .map(|(_, n)| n)
            .collect();
        assert_eq!(marked, ["x"]);
    }
}
