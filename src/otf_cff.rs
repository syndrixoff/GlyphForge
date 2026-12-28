//! **GlyphForge Pure-Rust CFF / OpenType `.otf` (`OTTO`) Export Pipeline**.
//!
//! Compiles any [`FontProject`] directly into a spec-compliant PostScript-flavored
//! OpenType `.otf` binary (`OTTO` SFNT + `CFF ` v1.0 native cubic Bézier Type 2 CharStrings
//! + `GDEF` / `GPOS` / `GSUB` / `OS/2` / `cmap` / `head` / `hhea` / `hmtx` / `maxp` 0.5 / `name` / `post` 3.0)
//! with **zero external font-compiler dependencies**.

use std::collections::BTreeMap;

use crate::model::{Contour, FontProject, GlyphLayer, NodeKind, Pt};
use crate::ot_layout::{encode_gpos, encode_gsub};

// =============================================================================
// 1. CFF v1.0 Binary Primitives (INDEX, DICT operands, Type 2 CharStrings)
// =============================================================================

fn encode_cff_index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(items.len() as u16).to_be_bytes());
    if items.is_empty() {
        return out;
    }
    let total_data: usize = items.iter().map(|i| i.len()).sum();
    let max_off = total_data + 1;
    let off_size: u8 = if max_off <= 0xFF {
        1
    } else if max_off <= 0xFFFF {
        2
    } else if max_off <= 0xFF_FFFF {
        3
    } else {
        4
    };
    out.push(off_size);

    let mut cur: usize = 1;
    let push_off = |buf: &mut Vec<u8>, off: usize, sz: u8| match sz {
        1 => buf.push(off as u8),
        2 => buf.extend_from_slice(&(off as u16).to_be_bytes()),
        3 => {
            buf.push(((off >> 16) & 0xFF) as u8);
            buf.push(((off >> 8) & 0xFF) as u8);
            buf.push((off & 0xFF) as u8);
        }
        _ => buf.extend_from_slice(&(off as u32).to_be_bytes()),
    };

    push_off(&mut out, cur, off_size);
    for item in items {
        cur += item.len();
        push_off(&mut out, cur, off_size);
    }
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

/// Encode a CFF DICT integer operand.
pub(crate) fn push_dict_int(buf: &mut Vec<u8>, v: i32) {
    if (-107..=107).contains(&v) {
        buf.push((v + 139) as u8);
    } else if (108..=1131).contains(&v) {
        let a = v - 108;
        buf.push(((a >> 8) + 247) as u8);
        buf.push((a & 0xFF) as u8);
    } else if (-1131..=-108).contains(&v) {
        let a = -v - 108;
        buf.push(((a >> 8) + 251) as u8);
        buf.push((a & 0xFF) as u8);
    } else if (-32768..=32767).contains(&v) {
        buf.push(28);
        buf.extend_from_slice(&(v as i16).to_be_bytes());
    } else {
        buf.push(29);
        buf.extend_from_slice(&v.to_be_bytes());
    }
}

/// Encode a Type 2 CharString integer operand (16-bit integer encoding).
pub(crate) fn push_t2_int(buf: &mut Vec<u8>, v: i32) {
    let v = v.clamp(-32768, 32767);
    if (-107..=107).contains(&v) {
        buf.push((v + 139) as u8);
    } else if (108..=1131).contains(&v) {
        let a = v - 108;
        buf.push(((a >> 8) + 247) as u8);
        buf.push((a & 0xFF) as u8);
    } else if (-1131..=-108).contains(&v) {
        let a = -v - 108;
        buf.push(((a >> 8) + 251) as u8);
        buf.push((a & 0xFF) as u8);
    } else {
        buf.push(28);
        buf.extend_from_slice(&(v as i16).to_be_bytes());
    }
}

/// One outline step of a layer in integer font units, relative to the previous point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CubicOp {
    /// Start a new closed contour.
    Move(i32, i32),
    Line(i32, i32),
    /// Cubic curve: the two control points and the end point, each relative to the one before.
    Curve([i32; 6]),
}

/// Walk a layer's contours as moves, lines and cubic curves (quadratic segments are
/// degree-elevated, which is exact). Shared by the CFF and Type 1 charstring encoders.
pub(crate) fn layer_cubic_ops(layer: &GlyphLayer) -> Vec<CubicOp> {
    let max = crate::checks::MAX_COORD;
    let whole = |v: f32| v.round().clamp(-max, max) as i32;
    let mut ops = Vec::new();
    let mut cur_x: i32 = 0;
    let mut cur_y: i32 = 0;

    // Open paths have no fill.
    for contour in layer.all_contours().into_iter().filter(|c| c.closed) {
        let nodes = &contour.nodes;
        let n = nodes.len();
        if n < 2 {
            continue;
        }
        let Some(start_idx) = nodes.iter().position(|nd| nd.is_on_curve()) else {
            continue;
        };

        let sp = nodes[start_idx].pt;
        let sx = whole(sp.x);
        let sy = whole(sp.y);
        ops.push(CubicOp::Move(sx - cur_x, sy - cur_y));
        cur_x = sx;
        cur_y = sy;

        let mut cur_idx = start_idx;
        let mut visited = 0usize;
        while visited < n {
            let next1 = (cur_idx + 1) % n;
            let n1 = &nodes[next1];
            if n1.is_on_curve() {
                let tx = whole(n1.pt.x);
                let ty = whole(n1.pt.y);
                if tx != cur_x || ty != cur_y {
                    ops.push(CubicOp::Line(tx - cur_x, ty - cur_y));
                    cur_x = tx;
                    cur_y = ty;
                }
                cur_idx = next1;
                visited += 1;
            } else if n1.kind == NodeKind::OffCurveQuad {
                // Degree-elevate quadratic (P0, Q1, P2) -> exact cubic (P0, C1, C2, P2)
                let next2 = (cur_idx + 2) % n;
                let p0 = Pt::new(cur_x as f32, cur_y as f32);
                let q1 = n1.pt;
                let p2 = nodes[next2].pt;
                let c1 = Pt::new(p0.x + (2.0 / 3.0) * (q1.x - p0.x), p0.y + (2.0 / 3.0) * (q1.y - p0.y));
                let c2 = Pt::new(p2.x + (2.0 / 3.0) * (q1.x - p2.x), p2.y + (2.0 / 3.0) * (q1.y - p2.y));

                let c1x = whole(c1.x);
                let c1y = whole(c1.y);
                let c2x = whole(c2.x);
                let c2y = whole(c2.y);
                let p2x = whole(p2.x);
                let p2y = whole(p2.y);

                ops.push(CubicOp::Curve([c1x - cur_x, c1y - cur_y, c2x - c1x, c2y - c1y, p2x - c2x, p2y - c2y]));

                cur_x = p2x;
                cur_y = p2y;
                cur_idx = next2;
                visited += 2;
            } else {
                // Native cubic (P0, C1, C2, P3): emitted as is, no splitting.
                let next2 = (cur_idx + 2) % n;
                let next3 = (cur_idx + 3) % n;
                let c1x = whole(n1.pt.x);
                let c1y = whole(n1.pt.y);
                let c2x = whole(nodes[next2].pt.x);
                let c2y = whole(nodes[next2].pt.y);
                let p3x = whole(nodes[next3].pt.x);
                let p3y = whole(nodes[next3].pt.y);

                ops.push(CubicOp::Curve([c1x - cur_x, c1y - cur_y, c2x - c1x, c2y - c1y, p3x - c2x, p3y - c2y]));

                cur_x = p3x;
                cur_y = p3y;
                cur_idx = next3;
                visited += 3;
            }
        }
    }
    ops
}

/// Standard vertical stem: as set by hand, else the median of the font.
pub(crate) fn std_vertical(stems: &[(Vec<(i16, i16)>, Vec<(i16, i16)>)], hints: &crate::tt_hinter::FontHints) -> i16 {
    if hints.std_v > 0 {
        return hints.std_v;
    }
    let mut widths: Vec<i16> = stems.iter().flat_map(|s| s.1.iter().map(|v| v.1)).filter(|w| *w > 0).collect();
    widths.sort_unstable();
    widths.get(widths.len() / 2).copied().unwrap_or(hints.std_stem)
}

/// Overshoots are hidden below about 40 pixels per em; every zone must fit in one pixel.
pub(crate) fn blue_scale(blues: &[i16], other: &[i16], upm: f32) -> f32 {
    let tallest = blues.chunks(2).chain(other.chunks(2)).map(|z| z[1] - z[0]).max().unwrap_or(0).max(1) as f32;
    (39.625 / upm).min(0.98 / tallest)
}

/// One mask per contour, saying which of the overlapping stems count for it.
pub(crate) fn hint_masks(ops: &[CubicOp], stems: &(Vec<(i16, i16)>, Vec<(i16, i16)>)) -> Vec<Vec<u8>> {
    let mut contours: Vec<Vec<(i32, i32)>> = Vec::new();
    let (mut x, mut y) = (0, 0);
    for op in ops {
        match op {
            CubicOp::Move(dx, dy) | CubicOp::Line(dx, dy) => (x, y) = (x + dx, y + dy),
            CubicOp::Curve(d) => (x, y) = (x + d[0] + d[2] + d[4], y + d[1] + d[3] + d[5]),
        }
        if matches!(op, CubicOp::Move(..)) {
            contours.push(Vec::new());
        }
        if let Some(c) = contours.last_mut() {
            c.push((x, y));
        }
    }
    let mask = |c: &Vec<(i32, i32)>| {
        let on = |v: i32, at: i32| (v - at).abs() <= 2;
        let met = |s: (i16, i16), pick: fn(&(i32, i32)) -> i32| {
            let (a, b) = (s.0 as i32, s.0 as i32 + s.1 as i32);
            // An edge hint has one real edge: the end of a bottom one, the start of a top one.
            let ends = match s.1 {
                -21 => vec![b],
                -20 => vec![a],
                _ => vec![a, b],
            };
            ends.iter().all(|e| c.iter().any(|p| on(pick(p), *e)))
        };
        let mut flags = crate::hints::compatible(&stems.0, |s| met(s, |p| p.1));
        flags.extend(crate::hints::compatible(&stems.1, |s| met(s, |p| p.0)));
        flags.chunks(8).map(|b| b.iter().enumerate().fold(0u8, |m, (i, on)| m | ((*on as u8) << (7 - i)))).collect()
    };
    contours.iter().map(mask).collect()
}

/// Encode a GlyphLayer into a native cubic **Type 2 CharString**.
///
/// `stems` are the horizontal and vertical stem hints, ascending. Where some overlap, every
/// contour gets a `hintmask` with the ones that belong to it.
fn encode_type2_charstring(layer: &GlyphLayer, nominal_width: i32, stems: &(Vec<(i16, i16)>, Vec<(i16, i16)>)) -> Vec<u8> {
    let mut cs = Vec::new();
    let adv = layer.advance_width.round().clamp(0.0, crate::checks::MAX_WIDTH) as i32;
    let width_delta = adv - nominal_width;
    push_t2_int(&mut cs, width_delta);
    let ops = layer_cubic_ops(layer);
    let masked = crate::hints::any_overlap(&stems.0) || crate::hints::any_overlap(&stems.1);
    let mut masks = if masked { hint_masks(&ops, stems) } else { Vec::new() }.into_iter();
    let mut mask_now: Vec<u8> = Vec::new();
    for (list, op) in [(&stems.0, if masked { 18u8 } else { 1 }), (&stems.1, if masked { 23 } else { 3 })] {
        let mut edge = 0i32;
        for &(pos, width) in list {
            push_t2_int(&mut cs, pos as i32 - edge);
            push_t2_int(&mut cs, width as i32);
            edge = pos as i32 + width as i32;
        }
        if !list.is_empty() {
            cs.push(op); // hstem, vstem, hstemhm, vstemhm
        }
    }

    for op in ops {
        match op {
            CubicOp::Move(dx, dy) => {
                if let Some(m) = masks.next().filter(|m| *m != mask_now) {
                    cs.push(19); // hintmask
                    cs.extend(&m);
                    mask_now = m;
                }
                push_t2_int(&mut cs, dx);
                push_t2_int(&mut cs, dy);
                cs.push(21); // rmoveto
            }
            CubicOp::Line(dx, dy) => {
                push_t2_int(&mut cs, dx);
                push_t2_int(&mut cs, dy);
                cs.push(5); // rlineto
            }
            CubicOp::Curve(d) => {
                for v in d {
                    push_t2_int(&mut cs, v);
                }
                cs.push(8); // rrcurveto
            }
        }
    }

    cs.push(14); // endchar
    cs
}

// =============================================================================
// 2. CFF v1.0 Table Builder
// =============================================================================

struct OtfGlyph {
    name: String,
    unicode: Option<u32>,
    extra_unicodes: Vec<u32>,
    advance_width: u16,
    lsb: i16,
    bbox: (i16, i16, i16, i16),
    layer: GlyphLayer,
}

fn collect_otf_glyphs(project: &FontProject, master: &str) -> Vec<OtfGlyph> {
    let build = |name: &String, g: &crate::model::Glyph| -> Option<OtfGlyph> {
        let Some(layer) = g.layers.get(master).or_else(|| g.layers.values().next()) else {
            return None;
        };
        let flat = crate::ttf_compiler::flatten_layer_components(project, layer, master);
        let layer = &flat;
        let bbox = layer
            .bounds()
            .map(|(x0, y0, x1, y1)| {
                let whole = |v: f32| v.round().clamp(-crate::checks::MAX_COORD, crate::checks::MAX_COORD) as i16;
                (whole(x0), whole(y0), whole(x1), whole(y1))
            })
            .unwrap_or((0, 0, 0, 0));
        Some(OtfGlyph {
            name: name.clone(),
            // Only `space` is encoded by its name: any other unencoded glyph must stay so, or
            // it would take the code point from the glyph that has it.
            unicode: g.unicode.or_else(|| (name == "space" && !project.glyphs.values().any(|g| g.all_unicodes().contains(&0x20))).then_some(0x20)),
            extra_unicodes: g.extra_unicodes.clone(),
            advance_width: layer.advance_width.round().clamp(0.0, crate::checks::MAX_WIDTH) as u16,
            lsb: bbox.0,
            bbox,
            layer: flat,
        })
    };
    let notdef_layer = GlyphLayer::new(
        master,
        600.0,
        vec![crate::model::Element::outline(
            ".notdef",
            vec![Contour::rect(60.0, 0.0, 480.0, 700.0)],
        )],
    );
    let mut list = vec![OtfGlyph {
        name: ".notdef".into(),
        unicode: None,
        extra_unicodes: Vec::new(),
        advance_width: 600,
        lsb: 60,
        bbox: (60, 0, 540, 700),
        layer: notdef_layer,
    }];
    // The font's own `.notdef` when it has one.
    if let Some(g) = project.glyphs.get_key_value(".notdef").and_then(|(n, g)| build(n, g)) {
        list[0] = OtfGlyph { unicode: None, extra_unicodes: Vec::new(), ..g };
    }

    // Same rule as the TrueType compiler: synthesize `space` right after `.notdef` when the
    // project neither has a `space` glyph nor maps U+0020, so both exports share a glyph set.
    if crate::ttf_compiler::lacks_space(project) {
        let upm = project
            .masters
            .iter()
            .find(|m| m.name == master)
            .or_else(|| project.masters.first())
            .map(|m| m.metrics.upm)
            .unwrap_or(2048.0);
        let adv = crate::ttf_compiler::synthesized_space_advance(upm);
        list.push(OtfGlyph {
            name: "space".into(),
            unicode: Some(0x0020),
            extra_unicodes: Vec::new(),
            advance_width: adv as u16,
            lsb: 0,
            bbox: (0, 0, 0, 0),
            layer: GlyphLayer::new(master, adv, Vec::new()),
        });
    }

    // `.notdef` first, then `space`, then the rest by name (the TrueType glyph order).
    for (name, g) in project.ordered_glyphs() {
        if name == ".notdef" {
            continue;
        }
        list.extend(build(name, g));
    }
    list
}

/// A real number in a DICT, packed as decimal nibbles.
pub(crate) fn push_dict_real(buf: &mut Vec<u8>, s: &str) {
    buf.push(30); // real number operator
    let mut nibbles: Vec<u8> = Vec::new();
    for ch in s.chars() {
        match ch {
            '0'..='9' => nibbles.push((ch as u8) - b'0'),
            '.' => nibbles.push(0x0A),
            '-' => nibbles.push(0x0E),
            _ => {}
        }
    }
    nibbles.push(0x0F);
    if nibbles.len() % 2 != 0 {
        nibbles.push(0x0F);
    }
    for pair in nibbles.chunks(2) {
        buf.push((pair[0] << 4) | pair[1]);
    }
}

fn encode_cff_table(
    project: &FontProject,
    master: &str,
    ps_name: &str,
    glyphs: &[OtfGlyph],
    bbox: (i16, i16, i16, i16),
) -> Vec<u8> {
    let metrics = project
        .masters
        .iter()
        .find(|m| m.name == master)
        .or_else(|| project.masters.first())
        .map(|m| m.metrics.clone())
        .unwrap_or_default();
    let upm = metrics.upm.round().max(256.0);
    // A charstring says how far a width is from this, in 16 signed bits.
    let nominal_width: i32 = if glyphs.iter().any(|g| g.advance_width > 33000) { 32768 } else { 1000 };

    // String INDEX (custom SIDs start at 391)
    let mut custom_strings: Vec<Vec<u8>> = Vec::with_capacity(glyphs.len() + 4);
    let mut sid_by_str: std::collections::HashMap<Vec<u8>, u16> =
        std::collections::HashMap::with_capacity(glyphs.len() + 4);
    let mut intern_sid = |s: &str| -> u16 {
        if let Some(&sid) = sid_by_str.get(s.as_bytes()) {
            return sid;
        }
        let sid = (391 + custom_strings.len()) as u16;
        let bytes = s.as_bytes().to_vec();
        sid_by_str.insert(bytes.clone(), sid);
        custom_strings.push(bytes);
        sid
    };

    let sid_version = intern_sid(&project.version);
    let sid_full_name = intern_sid(&format!("{} {}", project.family_name, master));
    let sid_family_name = intern_sid(&project.family_name);
    let sid_weight = intern_sid(master);

    // Charset Format 0 (one u16 SID per glyph after .notdef)
    let mut charset = Vec::with_capacity(1 + glyphs.len().saturating_sub(1) * 2);
    charset.push(0u8); // Format 0
    let renamed = crate::glyph_meta::export_names(project);
    for g in &glyphs[1..] {
        let sid = intern_sid(renamed.get(&g.name).unwrap_or(&g.name));
        charset.extend_from_slice(&sid.to_be_bytes());
    }

    // CharStrings INDEX (native cubic Type 2 CharStrings)
    let outlines: Vec<crate::tt_hinter::HintGlyph> = glyphs
        .iter()
        .map(|g| crate::hints::outline(project, g.unicode.iter().chain(&g.extra_unicodes).copied().collect(), &g.layer, master, metrics.upm))
        .collect();
    let hints = crate::hints::measure(project, master, &outlines);
    let stems: Vec<_> = outlines.iter().map(|o| crate::hints::stems(o, &hints)).collect();
    let charstrings: Vec<Vec<u8>> = glyphs
        .iter()
        .zip(&stems)
        .map(|(g, s)| encode_type2_charstring(&g.layer, nominal_width, s))
        .collect();
    let std_vw = std_vertical(&stems, &hints);
    let charstrings_index = encode_cff_index(&charstrings);

    // Private DICT: alignment zones, standard stems, default widths.
    let mut private_dict = Vec::new();
    let (blues, other) = hints.postscript_blues();
    for (values, op) in [(&blues, 6u8), (&other, 7u8)] {
        let mut last = 0i32;
        for &v in values {
            push_dict_int(&mut private_dict, v as i32 - last);
            last = v as i32;
        }
        if !values.is_empty() {
            private_dict.push(op); // BlueValues, OtherBlues (delta encoded)
        }
    }
    push_dict_real(&mut private_dict, &format!("{:.6}", blue_scale(&blues, &other, upm)));
    private_dict.extend_from_slice(&[12, 9]); // BlueScale
    push_dict_int(&mut private_dict, 0);
    private_dict.push(20); // defaultWidthX
    push_dict_int(&mut private_dict, nominal_width);
    private_dict.push(21); // nominalWidthX
    push_dict_int(&mut private_dict, hints.std_stem as i32);
    private_dict.push(10); // StdHW
    push_dict_int(&mut private_dict, std_vw as i32);
    private_dict.push(11); // StdVW

    // Fixed components before variable-offset Top DICT
    let header = vec![1u8, 0u8, 4u8, 4u8]; // CFF 1.0, hdrSize=4, offSize=4
    let name_index = encode_cff_index(&[ps_name.as_bytes().to_vec()]);
    let string_index = encode_cff_index(&custom_strings);
    let global_subr_index = encode_cff_index(&[]);

    // Build Top DICT with fixed-width 5-byte integer placeholders for offsets so size is invariant!
    let build_top_dict = |charset_off: i32, cs_off: i32, priv_off: i32| -> Vec<u8> {
        let mut d = Vec::new();
        push_dict_int(&mut d, sid_version as i32);
        d.push(0); // version
        push_dict_int(&mut d, sid_full_name as i32);
        d.push(2); // FullName
        push_dict_int(&mut d, sid_family_name as i32);
        d.push(3); // FamilyName
        push_dict_int(&mut d, sid_weight as i32);
        d.push(4); // Weight

        // FontBBox
        push_dict_int(&mut d, bbox.0 as i32);
        push_dict_int(&mut d, bbox.1 as i32);
        push_dict_int(&mut d, bbox.2 as i32);
        push_dict_int(&mut d, bbox.3 as i32);
        d.push(5); // FontBBox

        // FontMatrix (only needed when UPM != 1000; encode 1/upm as CFF real BCD)
        if (upm - 1000.0).abs() > 0.5 {
            let inv = format!("{:.7}", 1.0f64 / upm as f64);
            push_dict_real(&mut d, &inv);
            push_dict_int(&mut d, 0);
            push_dict_int(&mut d, 0);
            push_dict_real(&mut d, &inv);
            push_dict_int(&mut d, 0);
            push_dict_int(&mut d, 0);
            d.push(12);
            d.push(7); // FontMatrix (12 7)
        }

        // Always use 5-byte op=29 for offsets so Top DICT byte length is 100% fixed!
        let push_i32_fixed = |buf: &mut Vec<u8>, v: i32| {
            buf.push(29);
            buf.extend_from_slice(&v.to_be_bytes());
        };
        push_i32_fixed(&mut d, charset_off);
        d.push(15); // charset
        push_i32_fixed(&mut d, cs_off);
        d.push(17); // CharStrings
        push_i32_fixed(&mut d, private_dict.len() as i32);
        push_i32_fixed(&mut d, priv_off);
        d.push(18); // Private
        d
    };

    let dummy_top_index = encode_cff_index(&[build_top_dict(0, 0, 0)]);
    let base = header.len()
        + name_index.len()
        + dummy_top_index.len()
        + string_index.len()
        + global_subr_index.len();
    let charset_off = base as i32;
    let cs_off = charset_off + charset.len() as i32;
    let priv_off = cs_off + charstrings_index.len() as i32;

    let top_index = encode_cff_index(&[build_top_dict(charset_off, cs_off, priv_off)]);
    debug_assert_eq!(top_index.len(), dummy_top_index.len());

    let mut cff = Vec::with_capacity(priv_off as usize + private_dict.len());
    cff.extend_from_slice(&header);
    cff.extend_from_slice(&name_index);
    cff.extend_from_slice(&top_index);
    cff.extend_from_slice(&string_index);
    cff.extend_from_slice(&global_subr_index);
    cff.extend_from_slice(&charset);
    cff.extend_from_slice(&charstrings_index);
    cff.extend_from_slice(&private_dict);
    cff
}

// =============================================================================
// 3. Minimal SFNT (`OTTO`) Table Encoders & Assembler
// =============================================================================

fn calc_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut i = 0;
    while i < data.len() {
        let w = u32::from_be_bytes([
            data[i],
            *data.get(i + 1).unwrap_or(&0),
            *data.get(i + 2).unwrap_or(&0),
            *data.get(i + 3).unwrap_or(&0),
        ]);
        sum = sum.wrapping_add(w);
        i += 4;
    }
    sum
}

fn encode_otf_head(upm: u16, bbox: (i16, i16, i16, i16), mac_style: u16, version: &str) -> Vec<u8> {
    let mut b = Vec::with_capacity(54);
    b.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // major/minor
    b.extend_from_slice(&((crate::font_info::revision(version) as f64 * 65536.0).round() as i32).to_be_bytes()); // fontRevision
    b.extend_from_slice(&0u32.to_be_bytes()); // checkSumAdjustment
    b.extend_from_slice(&0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
    b.extend_from_slice(&0x000Bu16.to_be_bytes()); // flags
    b.extend_from_slice(&upm.to_be_bytes());
    let stamp = crate::ttf_compiler::font_timestamp();
    b.extend_from_slice(&stamp.to_be_bytes()); // created (seconds since 1904-01-01)
    b.extend_from_slice(&stamp.to_be_bytes()); // modified
    b.extend_from_slice(&bbox.0.to_be_bytes());
    b.extend_from_slice(&bbox.1.to_be_bytes());
    b.extend_from_slice(&bbox.2.to_be_bytes());
    b.extend_from_slice(&bbox.3.to_be_bytes());
    b.extend_from_slice(&mac_style.to_be_bytes());
    b.extend_from_slice(&8u16.to_be_bytes()); // lowestRecPPEM
    b.extend_from_slice(&2i16.to_be_bytes()); // fontDirectionHint
    b.extend_from_slice(&0i16.to_be_bytes()); // indexToLocFormat (unused in CFF)
    b.extend_from_slice(&0i16.to_be_bytes()); // glyphDataFormat
    b
}

pub(crate) fn encode_otf_maxp(num_glyphs: u16) -> Vec<u8> {
    let mut b = Vec::with_capacity(6);
    b.extend_from_slice(&0x0000_5000u32.to_be_bytes()); // version 0.5 (required for CFF OTF)
    b.extend_from_slice(&num_glyphs.to_be_bytes());
    b
}

fn encode_otf_post(italic_angle: f32, (ul_pos, ul_size): (i16, i16)) -> Vec<u8> {
    let mut b = Vec::with_capacity(32);
    b.extend_from_slice(&0x0003_0000u32.to_be_bytes()); // version 3.0 (glyph names live in CFF)
    b.extend_from_slice(&((italic_angle * 65536.0).round() as i32).to_be_bytes()); // italicAngle
    b.extend_from_slice(&ul_pos.to_be_bytes()); // underlinePosition
    b.extend_from_slice(&ul_size.to_be_bytes()); // underlineThickness
    b.extend_from_slice(&0u32.to_be_bytes()); // isFixedPitch
    b.extend_from_slice(&[0u8; 16]); // min/maxMem
    b
}

fn encode_otf_hhea(asc: i16, desc: i16, line_gap: i16, glyphs: &[OtfGlyph]) -> Vec<u8> {
    let max_adv = glyphs.iter().map(|g| g.advance_width).max().unwrap_or(1000);
    let mut b = Vec::with_capacity(36);
    b.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    b.extend_from_slice(&asc.to_be_bytes());
    b.extend_from_slice(&desc.to_be_bytes());
    b.extend_from_slice(&line_gap.to_be_bytes()); // lineGap
    b.extend_from_slice(&max_adv.to_be_bytes());
    b.extend_from_slice(&0i16.to_be_bytes()); // minLSB
    b.extend_from_slice(&0i16.to_be_bytes()); // minRSB
    b.extend_from_slice(&(max_adv.min(32767) as i16).to_be_bytes()); // xMaxExtent
    b.extend_from_slice(&1i16.to_be_bytes()); // caretSlopeRise
    b.extend_from_slice(&0i16.to_be_bytes()); // caretSlopeRun
    b.extend_from_slice(&0i16.to_be_bytes()); // caretOffset
    b.extend_from_slice(&[0u8; 8]); // reserved
    b.extend_from_slice(&0i16.to_be_bytes()); // metricDataFormat
    b.extend_from_slice(&(glyphs.len() as u16).to_be_bytes());
    b
}

fn encode_otf_hmtx(glyphs: &[OtfGlyph]) -> Vec<u8> {
    let mut b = Vec::with_capacity(glyphs.len() * 4);
    for g in glyphs {
        b.extend_from_slice(&g.advance_width.to_be_bytes());
        b.extend_from_slice(&g.lsb.to_be_bytes());
    }
    b
}

fn encode_otf_cmap(glyphs: &[OtfGlyph]) -> Vec<u8> {
    // Format 12 (full Unicode BMP + Astral) — clean, universal in HarfBuzz, FreeType, fontTools, browsers
    let mut pairs: Vec<(u32, u16)> = Vec::new();
    for (gid, g) in glyphs.iter().enumerate() {
        for cp in g.unicode.into_iter().chain(g.extra_unicodes.iter().copied()) {
            pairs.push((cp, gid as u16));
        }
    }
    pairs.sort_by_key(|p| p.0); // stable: the first glyph claiming a code point keeps it
    pairs.dedup_by_key(|p| p.0);

    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (cp, gid) in pairs {
        if let Some(last) = groups.last_mut() {
            if cp == last.1 + 1 && (gid as u32) == last.2 + (cp - last.0) {
                last.1 = cp;
                continue;
            }
        }
        groups.push((cp, cp, gid as u32));
    }

    let mut f12 = Vec::with_capacity(16 + groups.len() * 12);
    f12.extend_from_slice(&12u16.to_be_bytes()); // format 12
    f12.extend_from_slice(&0u16.to_be_bytes()); // reserved
    let len = (16 + groups.len() * 12) as u32;
    f12.extend_from_slice(&len.to_be_bytes());
    f12.extend_from_slice(&0u32.to_be_bytes()); // language
    f12.extend_from_slice(&(groups.len() as u32).to_be_bytes());
    for (s, e, g) in groups {
        f12.extend_from_slice(&s.to_be_bytes());
        f12.extend_from_slice(&e.to_be_bytes());
        f12.extend_from_slice(&g.to_be_bytes());
    }

    let mut out = Vec::with_capacity(12 + f12.len());
    out.extend_from_slice(&0u16.to_be_bytes()); // version
    out.extend_from_slice(&1u16.to_be_bytes()); // numTables = 1 (Platform 3, Encoding 10)
    out.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
    out.extend_from_slice(&10u16.to_be_bytes()); // encodingID = Unicode full
    out.extend_from_slice(&12u32.to_be_bytes()); // offset
    out.extend_from_slice(&f12);
    out
}

fn encode_otf_os2(project: &FontProject, master: &str, glyphs: &[OtfGlyph]) -> Vec<u8> {
    let m = project
        .masters
        .iter()
        .find(|ms| ms.name == master)
        .or_else(|| project.masters.first())
        .map(|ms| ms.metrics.clone())
        .unwrap_or_default();
    let avg_w: i16 = if glyphs.is_empty() {
        600
    } else {
        (glyphs.iter().map(|g| g.advance_width as u64).sum::<u64>() / glyphs.len() as u64).min(32767) as i16
    };
    let mut b = Vec::with_capacity(96);
    b.extend_from_slice(&4u16.to_be_bytes()); // version 4
    b.extend_from_slice(&avg_w.to_be_bytes());
    let style = crate::ttf_compiler::Style::of(project, master);
    b.extend_from_slice(&style.weight_class.to_be_bytes());
    b.extend_from_slice(&style.width_class.to_be_bytes());
    b.extend_from_slice(&project.info.fs_type.unwrap_or(0).to_be_bytes());
    crate::ttf_compiler::script_values(m.upm).into_iter().for_each(|v| b.extend_from_slice(&v.to_be_bytes()));
    b.extend_from_slice(&0i16.to_be_bytes()); // sFamilyClass
    b.extend_from_slice(&[0u8; 10]); // panose
    b.extend_from_slice(&[0u8; 16]); // ulUnicodeRange1..4
    b.extend_from_slice(&project.info.vendor_tag()); // achVendID
    b.extend_from_slice(&style.fs_selection().to_be_bytes());
    b.extend_from_slice(&0x0020u16.to_be_bytes()); // usFirstCharIndex
    b.extend_from_slice(&0xFFFFu16.to_be_bytes()); // usLastCharIndex
    b.extend_from_slice(&(m.typo_ascender.round() as i16).to_be_bytes());
    b.extend_from_slice(&(m.typo_descender.round() as i16).to_be_bytes());
    b.extend_from_slice(&(m.typo_line_gap.round() as i16).to_be_bytes()); // sTypoLineGap
    let (win_ascent, win_descent) = m.win_values();
    b.extend_from_slice(&(win_ascent.round().max(0.0) as u16).to_be_bytes());
    b.extend_from_slice(&(win_descent.round().max(0.0) as u16).to_be_bytes());
    b.extend_from_slice(&1u32.to_be_bytes()); // ulCodePageRange1
    b.extend_from_slice(&0u32.to_be_bytes()); // ulCodePageRange2
    b.extend_from_slice(&(m.x_height.round() as i16).to_be_bytes());
    b.extend_from_slice(&(m.cap_height.round() as i16).to_be_bytes());
    b.extend_from_slice(&0u16.to_be_bytes()); // usDefaultChar
    b.extend_from_slice(&0x0020u16.to_be_bytes()); // usBreakChar
    b.extend_from_slice(&2u16.to_be_bytes()); // usMaxContext
    b
}

fn assemble_otto_sfnt(mut tables: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    tables.retain(|t| !t.1.is_empty());
    tables.sort_by(|a, b| a.0.cmp(b.0));
    let n = tables.len() as u16;
    let mut entry_sel = 0u16;
    let mut search_range = 16u16;
    while (search_range << 1) <= n * 16 {
        search_range <<= 1;
        entry_sel += 1;
    }
    let range_shift = n * 16 - search_range;

    let mut out = Vec::new();
    out.extend_from_slice(b"OTTO"); // CFF OpenType flavor!
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_sel.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let mut offset = 12 + tables.len() * 16;
    let mut head_offset = 0usize;
    let mut padded_bodies: Vec<Vec<u8>> = Vec::with_capacity(tables.len());

    for (tag, data) in &tables {
        let len = data.len() as u32;
        let csum = calc_checksum(data);
        if *tag == "head" {
            head_offset = offset;
        }
        let mut tag_bytes = [b' '; 4];
        for (i, ch) in tag.bytes().take(4).enumerate() {
            tag_bytes[i] = ch;
        }
        out.extend_from_slice(&tag_bytes);
        out.extend_from_slice(&csum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&len.to_be_bytes());

        let mut body = data.clone();
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset += body.len();
        padded_bodies.push(body);
    }
    for body in padded_bodies {
        out.extend_from_slice(&body);
    }

    // Patch head.checkSumAdjustment
    if head_offset + 12 <= out.len() {
        let total = calc_checksum(&out);
        let adj = 0xB1B0_AFBAu32.wrapping_sub(total);
        out[head_offset + 8..head_offset + 12].copy_from_slice(&adj.to_be_bytes());
    }
    out
}

/// Compile a master of [`FontProject`] into a spec-compliant PostScript-flavored
/// **OpenType `.otf` (`OTTO` + `CFF `)** binary with native cubic Type 2 CharStrings
/// and full binary `GDEF`, `GPOS`, and `GSUB` layout tables.
pub fn compile_static_otf(project: &FontProject, master: &str) -> Vec<u8> {
    let project = &*crate::glyph_meta::exported(project);
    let project = &*crate::ttf_compiler::static_view(project, master);
    let project = &*crate::outline_export::settle(project, &crate::outline_export::Target { clockwise: false, master: Some(master) }).0;
    let glyphs = collect_otf_glyphs(project, master);
    let metrics = project
        .masters
        .iter()
        .find(|m| m.name == master)
        .or_else(|| project.masters.first())
        .map(|m| m.metrics.clone())
        .unwrap_or_default();

    let mut x0 = i16::MAX;
    let mut y0 = i16::MAX;
    let mut x1 = i16::MIN;
    let mut y1 = i16::MIN;
    for g in &glyphs {
        x0 = x0.min(g.bbox.0);
        y0 = y0.min(g.bbox.1);
        x1 = x1.max(g.bbox.2);
        y1 = y1.max(g.bbox.3);
    }
    let bbox = if x0 <= x1 { (x0, y0, x1, y1) } else { (0, 0, 1000, 1000) };

    let ps_name = format!(
        "{}-{}",
        project.family_name.replace(' ', ""),
        master.replace(' ', "")
    );
    let mut name_entries = crate::ttf_compiler::static_names(project, master);
    let stat = crate::ttf_compiler::static_stat(project, &mut name_entries);

    let glyph_order: Vec<(String, Option<u32>)> = glyphs
        .iter()
        .map(|g| (g.name.clone(), g.unicode))
        .collect();
    let name_to_gid: BTreeMap<String, u16> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| (g.name.clone(), i as u16))
        .collect();

    let mut tables = vec![
        ("CFF ", encode_cff_table(project, master, &ps_name, &glyphs, bbox)),
        ("GDEF", crate::ot_layout::static_gdef(project, &glyph_order, &name_to_gid, master)),
        ("OS/2", encode_otf_os2(project, master, &glyphs)),
        ("cmap", encode_otf_cmap(&glyphs)),
        ("head", encode_otf_head(metrics.upm.round() as u16, bbox, crate::ttf_compiler::Style::of(project, master).mac_style(), &project.version)),
        (
            "hhea",
            encode_otf_hhea(
                metrics.hhea_values().0.round() as i16,
                metrics.hhea_values().1.round() as i16,
                metrics.hhea_values().2.round() as i16,
                &glyphs,
            ),
        ),
        ("hmtx", encode_otf_hmtx(&glyphs)),
        ("maxp", encode_otf_maxp(glyphs.len() as u16)),
        ("name", crate::ttf_compiler::encode_name(&[name_entries, project.layout.name_records()].concat())),
        ("post", encode_otf_post(metrics.italic_angle, crate::ttf_compiler::underline_of(project, metrics.upm))),
    ];
    if let Some(gpos) = encode_gpos(project, &name_to_gid, None) {
        tables.push(("GPOS", gpos));
    }
    if let Some(gsub) = encode_gsub(project, &name_to_gid) {
        tables.push(("GSUB", gsub));
    }
    let order: Vec<String> = glyphs.iter().map(|g| g.name.clone()).collect();
    tables.extend(crate::color_fonts::export_color(project, &order, None));
    tables.extend(crate::font_snapshots::table(project, &order, Some(master)));
    let bounds = glyphs.iter().map(|g| (g.name.as_str(), (g.bbox != (0, 0, 0, 0)).then_some((g.bbox.1, g.bbox.3))));
    tables.extend(crate::ttf_compiler::vertical_tables(project, &metrics, master, bounds));
    tables.extend(stat);
    assemble_otto_sfnt(tables)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
        let n = u16::from_be_bytes([font[4], font[5]]) as usize;
        (0..n).map(|i| 12 + i * 16).find(|&o| &font[o..o + 4] == tag).map(|o| {
            let off = u32::from_be_bytes(font[o + 8..o + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(font[o + 12..o + 16].try_into().unwrap()) as usize;
            &font[off..off + len]
        })
    }

    #[test]
    fn otf_and_ttf_agree_on_synthesized_space_and_write_head_dates() {
        // The demo project has no `space` glyph: both compilers must add the same one.
        let proj = crate::opentype::seed_demo_project();
        assert!(!proj.glyphs.contains_key("space"));
        let otf = compile_static_otf(&proj, "Regular");
        let ttf = crate::ttf_compiler::compile_static_ttf(&proj, "Regular");

        let glyph_count = |f: &[u8]| {
            let maxp = table(f, b"maxp").unwrap();
            u16::from_be_bytes([maxp[4], maxp[5]])
        };
        assert_eq!(glyph_count(&otf), glyph_count(&ttf));
        assert_eq!(glyph_count(&otf) as usize, proj.glyphs.len() + 2); // + .notdef + space

        // gid 1 is `space` in both, with the same advance.
        let adv1 = |f: &[u8]| {
            let hmtx = table(f, b"hmtx").unwrap();
            u16::from_be_bytes([hmtx[4], hmtx[5]])
        };
        assert_eq!(adv1(&otf), adv1(&ttf));
        assert_eq!(adv1(&otf), 540);
        let glyphs = collect_otf_glyphs(&proj, "Regular");
        assert_eq!(glyphs[1].name, "space");
        assert_eq!(glyphs[1].unicode, Some(0x20));

        // head.created / head.modified hold a real date (seconds since 1904), not 0.
        for font in [&otf, &ttf] {
            let head = table(font, b"head").unwrap();
            let created = i64::from_be_bytes(head[20..28].try_into().unwrap());
            let modified = i64::from_be_bytes(head[28..36].try_into().unwrap());
            assert!(created > 3_786_000_000, "created = {}", created); // after 2024-01-01
            assert_eq!(created, modified);
        }
    }

    #[test]
    fn otf_keeps_an_existing_space_glyph() {
        let mut proj = crate::opentype::seed_demo_project();
        let mut sp = crate::model::Glyph::new("space", Some(0x20));
        sp.layers.insert("Regular".into(), GlyphLayer::new("Regular", 321.0, Vec::new()));
        proj.glyphs.insert("space".into(), sp);
        let glyphs = collect_otf_glyphs(&proj, "Regular");
        assert_eq!(glyphs.iter().filter(|g| g.name == "space").count(), 1);
        assert_eq!(glyphs[1].advance_width, 321);
    }
}
