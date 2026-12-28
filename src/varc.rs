//! The `VARC` table: components drawn from another place in the design space than the glyph that
//! holds them. `glyf` or `CFF2` keep the plain outlines, so renderers without `VARC` show the same.

use crate::model::{ElementKind, FontProject, Glyph};
use crate::ttf_compiler::VariationModel;

const HAVE_AXES: u32 = 1 << 1;
const TRANSLATE_X: u32 = 1 << 4;
const TRANSLATE_Y: u32 = 1 << 5;
const SCALE_X: u32 = 1 << 8;
const SCALE_Y: u32 = 1 << 9;

fn var32(out: &mut Vec<u8>, v: u32) {
    match v {
        0..=0x7F => out.push(v as u8),
        0x80..=0x3FFF => out.extend([(v >> 8) as u8 | 0x80, v as u8]),
        _ => out.extend([0xF0, (v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]),
    }
}

/// Numbers in the packed form of variation deltas, always as words.
fn words(out: &mut Vec<u8>, values: &[i16]) {
    for run in values.chunks(64) {
        out.push(0x40 | (run.len() - 1) as u8);
        run.iter().for_each(|v| out.extend(v.to_be_bytes()));
    }
}

/// A `CFF2` INDEX.
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u32).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(4);
    let mut at = 1u32;
    out.extend(at.to_be_bytes());
    for i in items {
        at += i.len() as u32;
        out.extend(at.to_be_bytes());
    }
    items.iter().for_each(|i| out.extend_from_slice(i));
    out
}

const TRANSFORM_VARIES: u32 = 1 << 3;

/// The record of a glyph made of components only, some of them placed on the axes. The places are
/// the same in every master; offsets and sizes may differ, their deltas going into `deltas`.
fn record(project: &FontProject, g: &Glyph, model: &VariationModel, gid: &dyn Fn(&str) -> Option<u16>, axes: &mut Vec<Vec<i16>>, deltas: &mut Vec<Vec<i16>>) -> Option<Vec<u8>> {
    let first = g.layers.get(&model.default_master)?;
    let shown = |l: &crate::model::GlyphLayer| l.elements.iter().filter(|e| e.visible).map(|e| (e.kind, e.component_ref.clone(), e.location.clone(), e.contours.is_empty())).collect::<Vec<_>>();
    let parts = shown(first);
    // The axes of a glyph are not those of the font: such parts are outlines.
    // Components would show without the live filters of the glyph.
    if crate::smart::uses(project, first) || g.layers.values().any(crate::effects::has_filters) {
        return None;
    }
    let component = |k: ElementKind| matches!(k, ElementKind::Component | ElementKind::Reference);
    if parts.iter().any(|p| !component(p.0) || !p.3) || parts.iter().all(|p| p.2.is_empty()) {
        return None;
    }
    let others = model.masters.iter().map(|m| g.layers.get(&m.name).filter(|l| shown(l) == parts)).collect::<Option<Vec<_>>>()?;
    let whole = |v: f32| v.round().clamp(-32768.0, 32767.0) as i16;
    let tenths = |v: f32| (v * 1024.0).round().clamp(-32768.0, 32767.0) as i16;
    let numbers = |l: &crate::model::GlyphLayer, at: usize| {
        l.elements.iter().filter(|e| e.visible).nth(at).map(|e| [whole(e.offset.x), whole(e.offset.y), tenths(e.scale.x), tenths(e.scale.y)])
    };
    let mut out = Vec::new();
    for (at, (_, base, location, _)) in parts.iter().enumerate() {
        let mut used: Vec<i16> = Vec::new();
        let mut values: Vec<i16> = Vec::new();
        for (i, a) in model.axes.iter().enumerate() {
            if let Some(v) = location.get(&a.tag) {
                used.push(i as i16);
                values.push((model.normalize(i, *v) * 16384.0).round() as i16);
            }
        }
        let own = numbers(first, at)?;
        let elsewhere = others.iter().map(|l| numbers(l, at)).collect::<Option<Vec<_>>>()?;
        let usual = [0i16, 0, 1024, 1024];
        let bits = [TRANSLATE_X, TRANSLATE_Y, SCALE_X, SCALE_Y];
        let varies = |k: usize| elsewhere.iter().any(|v| v[k] != own[k]);
        let mut flags = (0..4).filter(|&k| own[k] != usual[k] || varies(k)).fold(0, |a, k| a | bits[k]);
        // Without its own scale the height takes the width's.
        if flags & SCALE_X != 0 {
            flags |= SCALE_Y;
        }
        if (0..4).any(varies) {
            flags |= TRANSFORM_VARIES;
        }
        if !used.is_empty() {
            flags |= HAVE_AXES;
        }
        var32(&mut out, flags);
        out.extend(gid(base.as_deref()?)?.to_be_bytes());
        if !used.is_empty() {
            let list = axes.iter().position(|a| *a == used).unwrap_or_else(|| {
                axes.push(used.clone());
                axes.len() - 1
            });
            var32(&mut out, list as u32);
            words(&mut out, &values);
        }
        let fields: Vec<usize> = (0..4).filter(|&k| flags & bits[k] != 0).collect();
        if flags & TRANSFORM_VARIES != 0 {
            // One run of fields for every region. Sets of the same length share a store.
            let by_field: Vec<Vec<i16>> = fields.iter().map(|&k| model.deltas(&elsewhere.iter().map(|v| f32::from(v[k]) - f32::from(own[k])).collect::<Vec<_>>())).collect();
            let set: Vec<i16> = (0..model.masters.len()).flat_map(|r| by_field.iter().map(move |f| f[r])).collect();
            // The outer number is the count of fields less one, the inner one the set.
            let inner = deltas.iter().filter(|d| d.len() == set.len()).position(|d| *d == set).unwrap_or_else(|| {
                deltas.push(set.clone());
                deltas.iter().filter(|d| d.len() == set.len()).count() - 1
            });
            var32(&mut out, ((fields.len() as u32 - 1) << 16) | inner as u32);
        }
        for k in fields {
            out.extend(own[k].to_be_bytes());
        }
    }
    Some(out)
}

/// The multi item variation store of the transforms: a data block for 1 to 4 fields.
fn store(model: &VariationModel, deltas: &[Vec<i16>]) -> Vec<u8> {
    let regions: Vec<Vec<u8>> = model.masters.iter().map(|m| {
        let used: Vec<(usize, &(f32, f32, f32))> = m.support.iter().enumerate().filter(|(_, s)| s.1 != 0.0).collect();
        // The axes are reached through offsets, each record 8 bytes.
        let mut out = (used.len() as u16).to_be_bytes().to_vec();
        (0..used.len()).for_each(|i| out.extend((2 + 4 * used.len() as u32 + 8 * i as u32).to_be_bytes()));
        for (axis, s) in used {
            out.extend((axis as u16).to_be_bytes());
            for v in [s.0, s.1, s.2] {
                out.extend(((v * 16384.0).round() as i16).to_be_bytes());
            }
        }
        out
    }).collect();
    let mut list = (regions.len() as u32).to_be_bytes().to_vec();
    let mut at = 4 + 4 * regions.len() as u32;
    for r in &regions {
        list.extend(at.to_be_bytes());
        at += r.len() as u32;
    }
    regions.iter().for_each(|r| list.extend_from_slice(r));

    let n = model.masters.len();
    let blocks: Vec<Vec<u8>> = (1..=4).map(|fields| {
        let mut out = vec![1];
        out.extend((n as u16).to_be_bytes());
        (0..n as u16).for_each(|r| out.extend(r.to_be_bytes()));
        let items: Vec<Vec<u8>> = deltas.iter().filter(|d| d.len() == fields * n).map(|d| {
            let mut item = Vec::new();
            words(&mut item, d);
            item
        }).collect();
        // The sets follow, reached through an offset.
        out.extend((out.len() as u32 + 4).to_be_bytes());
        out.extend(index(&items));
        out
    }).collect();
    let header = 2 + 4 + 2 + 4 * blocks.len() as u32;
    let mut out = vec![0, 1];
    out.extend(header.to_be_bytes());
    out.extend((blocks.len() as u16).to_be_bytes());
    let mut at = header + list.len() as u32;
    for b in &blocks {
        out.extend(at.to_be_bytes());
        at += b.len() as u32;
    }
    out.extend(list);
    blocks.iter().for_each(|b| out.extend_from_slice(b));
    out
}

/// The table for the glyphs, given in glyph order; `None` when no glyph needs it.
pub(crate) fn encode_varc(project: &FontProject, model: &VariationModel, order: &[&str]) -> Option<Vec<u8>> {
    let gids: std::collections::HashMap<&str, u16> = order.iter().enumerate().map(|(i, n)| (*n, i as u16)).collect();
    let gid = |n: &str| gids.get(n).copied();
    let (mut axes, mut deltas) = (Vec::new(), Vec::new());
    let mut covered = Vec::new();
    let mut records = Vec::new();
    for (i, name) in order.iter().enumerate() {
        if let Some(r) = project.glyphs.get(*name).and_then(|g| record(project, g, model, &gid, &mut axes, &mut deltas)) {
            covered.push(i as u16);
            records.push(r);
        }
    }
    if covered.is_empty() {
        return None;
    }
    let mut coverage = vec![0, 1];
    coverage.extend((covered.len() as u16).to_be_bytes());
    covered.iter().for_each(|g| coverage.extend(g.to_be_bytes()));
    let lists: Vec<Vec<u8>> = axes.iter().map(|a| {
        let mut out = Vec::new();
        words(&mut out, a);
        out
    }).collect();
    let (lists, records) = (index(&lists), index(&records));
    let variations = if deltas.is_empty() { Vec::new() } else { store(model, &deltas) };
    let mut out = vec![0, 1, 0, 0];
    let mut at = 24u32;
    let mut place = |len: usize| {
        let here = if len == 0 { 0 } else { at };
        at += len as u32;
        here
    };
    let (c, v, l, r) = (place(coverage.len()), place(variations.len()), place(lists.len()), place(records.len()));
    for offset in [c, v, 0, l, r] {
        out.extend(offset.to_be_bytes());
    }
    for part in [coverage, variations, lists, records] {
        out.extend(part);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_placed_component_is_stored_in_varc_and_drawn_from_there() {
        use crate::model::{Contour, Element, Glyph, GlyphLayer};
        let mut p = crate::opentype::seed_demo_project();
        let masters: Vec<(String, f32)> = p.masters.iter().map(|m| (m.name.clone(), m.location["wght"])).collect();
        let mut stem = Glyph::new("stem", None);
        let mut both = Glyph::new("both", Some(0xE000));
        for (m, w) in &masters {
            stem.layers.insert(m.clone(), GlyphLayer::new(m.clone(), 600.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, *w / 2.0, 700.0)])]));
            let part = Element::component("stem", "stem", crate::model::Pt::new(10.0, 0.0));
            both.layers.insert(m.clone(), GlyphLayer::new(m.clone(), 600.0, vec![part]));
        }
        p.glyphs.insert("stem".into(), stem);
        p.glyphs.insert("both".into(), both);
        crate::actions::run(&mut p, "component_location", "stem wght=900", &["both".into()]).unwrap();
        // The thin master draws the part as heavy as the black one.
        let home = &p.glyphs["both"].layers[&masters[0].0];
        let drawn = crate::ttf_compiler::resolved_layer_contours(&p, home, &masters[0].0, 0);
        assert_eq!(drawn[0].bounds().unwrap().2, 460.0);
        let font = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
        assert!((0..tables).any(|i| &font[12 + i * 16..16 + i * 16] == b"VARC"));
        // A live filter on the glyph is in its outlines only, so it keeps no components.
        crate::actions::run(&mut p, "live_slant", "10", &["both".into()]).unwrap();
        let font = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
        assert!(!(0..tables).any(|i| &font[12 + i * 16..16 + i * 16] == b"VARC"));
    }
}
