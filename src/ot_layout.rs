//! **GlyphForge OpenType Binary Layout Compiler** (`GDEF`, `GPOS`, `GSUB`).
//!
//! Pure-Rust, zero-dependency compiler producing spec-compliant OpenType 1.0 binary tables:
//! - **`GDEF`**: `GlyphClassDef` (Format 2) classifying Base (1), Ligature (2), and Mark (3) glyphs.
//! - **`GPOS`**: `PairPos` (Lookup Type 2, Format 1) for `kern`, expanding both direct glyph pairs
//!   and `@Class` kerning classes into sorted `PairSet` records with `XAdvance` deltas (`0x0004`).
//! - **`GSUB`**: Parses AFDKO `.fea` feature/lookup blocks from `FontProject::opentype_fea` and
//!   compiles `SingleSubst` (Lookup Type 1, Format 2) and `LigatureSubst` (Lookup Type 4, Format 1)
//!   across `DFLT`, `latn`, and `taml` scripts (`akhn`, `abvs`, `blws`, `pres`, `psts`, `liga`,
//!   `subs`, `sups`, `tnum`, `zero`, etc.).

use std::collections::{BTreeMap, BTreeSet};

use crate::model::FontProject;

fn push_u16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_be_bytes());
}

fn push_i16(b: &mut Vec<u8>, v: i16) {
    b.extend_from_slice(&v.to_be_bytes());
}

fn push_tag(b: &mut Vec<u8>, tag: &str) {
    let mut bytes = [b' '; 4];
    for (i, ch) in tag.bytes().take(4).enumerate() {
        bytes[i] = ch;
    }
    b.extend_from_slice(&bytes);
}

/// Encode an OpenType Coverage table (Format 1: sorted list of glyph IDs).
fn encode_coverage_f1(gids: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + gids.len() * 2);
    push_u16(&mut out, 1); // Format 1
    push_u16(&mut out, gids.len() as u16);
    for &g in gids {
        push_u16(&mut out, g);
    }
    out
}

/// Encode a ClassDef Format 2 table from `(gid, class_id)` entries.
fn encode_class_def_f2(entries: &[(u16, u16)]) -> Vec<u8> {
    if entries.is_empty() {
        let mut out = Vec::with_capacity(4);
        push_u16(&mut out, 2);
        push_u16(&mut out, 0);
        return out;
    }
    let mut ranges: Vec<(u16, u16, u16)> = Vec::new();
    let mut cur_start = entries[0].0;
    let mut cur_end = entries[0].0;
    let mut cur_cls = entries[0].1;
    for &(g, c) in &entries[1..] {
        if c == cur_cls && g == cur_end + 1 {
            cur_end = g;
        } else {
            ranges.push((cur_start, cur_end, cur_cls));
            cur_start = g;
            cur_end = g;
            cur_cls = c;
        }
    }
    ranges.push((cur_start, cur_end, cur_cls));

    let mut out = Vec::with_capacity(4 + ranges.len() * 6);
    push_u16(&mut out, 2); // Format 2
    push_u16(&mut out, ranges.len() as u16);
    for (s, e, c) in ranges {
        push_u16(&mut out, s);
        push_u16(&mut out, e);
        push_u16(&mut out, c);
    }
    out
}

/// Build an OpenType `ScriptList` referencing all feature indices for `DFLT`, `latn`, and `taml`.
fn encode_script_list(feature_count: u16) -> Vec<u8> {
    let scripts = ["DFLT", "latn", "taml", "tml2"];
    let mut lang_sys = Vec::new();
    push_u16(&mut lang_sys, 0); // lookupOrder = NULL
    push_u16(&mut lang_sys, 0xFFFF); // reqFeatureIndex = none
    push_u16(&mut lang_sys, feature_count);
    for fi in 0..feature_count {
        push_u16(&mut lang_sys, fi);
    }

    // One Script table shared or emitted per script
    let mut script_tbl = Vec::new();
    push_u16(&mut script_tbl, 4); // defaultLangSys offset = 4
    push_u16(&mut script_tbl, 0); // langSysCount = 0
    script_tbl.extend_from_slice(&lang_sys);

    let header_len = 2 + scripts.len() * 6;
    let mut out = Vec::with_capacity(header_len + script_tbl.len());
    push_u16(&mut out, scripts.len() as u16);
    for tag in &scripts {
        push_tag(&mut out, tag);
        push_u16(&mut out, header_len as u16);
    }
    out.extend_from_slice(&script_tbl);
    out
}

/// Build an OpenType `FeatureList` from sorted `(tag, lookup_indices)` pairs.
fn encode_feature_list(features: &[(String, Vec<u16>)]) -> Vec<u8> {
    let header_len = 2 + features.len() * 6;
    let mut bodies: Vec<Vec<u8>> = Vec::with_capacity(features.len());
    for (_, lookups) in features {
        let mut fb = Vec::with_capacity(4 + lookups.len() * 2);
        push_u16(&mut fb, 0); // featureParams = NULL
        push_u16(&mut fb, lookups.len() as u16);
        for &li in lookups {
            push_u16(&mut fb, li);
        }
        bodies.push(fb);
    }

    let mut out = Vec::new();
    push_u16(&mut out, features.len() as u16);
    let mut cur_off = header_len;
    for ((tag, _), body) in features.iter().zip(bodies.iter()) {
        push_tag(&mut out, tag);
        push_u16(&mut out, cur_off as u16);
        cur_off += body.len();
    }
    for body in bodies {
        out.extend_from_slice(&body);
    }
    out
}

/// Build an OpenType `LookupList` from pre-encoded Lookup tables.
fn encode_lookup_list(lookups: &[Vec<u8>]) -> Vec<u8> {
    let header_len = 2 + lookups.len() * 2;
    let mut out = Vec::new();
    push_u16(&mut out, lookups.len() as u16);
    let mut cur_off = header_len;
    for l in lookups {
        push_u16(&mut out, cur_off as u16);
        cur_off += l.len();
    }
    for l in lookups {
        out.extend_from_slice(l);
    }
    out
}

/// Assemble a GPOS or GSUB v1.0 header + ScriptList + FeatureList + LookupList.
fn assemble_ot_table(script_list: &[u8], feature_list: &[u8], lookup_list: &[u8]) -> Vec<u8> {
    let script_off: u16 = 10;
    let feature_off: u16 = script_off + script_list.len() as u16;
    let lookup_off: u16 = feature_off + feature_list.len() as u16;

    let mut out = Vec::with_capacity(lookup_off as usize + lookup_list.len());
    push_u16(&mut out, 1); // majorVersion
    push_u16(&mut out, 0); // minorVersion
    push_u16(&mut out, script_off);
    push_u16(&mut out, feature_off);
    push_u16(&mut out, lookup_off);
    out.extend_from_slice(script_list);
    out.extend_from_slice(feature_list);
    out.extend_from_slice(lookup_list);
    out
}

// =============================================================================
// 1. GDEF v1.0 Binary Encoder
// =============================================================================

/// Classify a glyph into OpenType `GDEF` GlyphClass (1 = Base, 2 = Ligature, 3 = Mark).
fn classify_gdef_glyph(name: &str, unicode: Option<u32>) -> u16 {
    if let Some(cp) = unicode {
        if (0x0300..=0x036F).contains(&cp)
            || cp == 0x0B82
            || (0x0BBE..=0x0BCD).contains(&cp)
            || cp == 0x0BD7
            || crate::joining::is_mark(cp)
        {
            return 3; // Mark
        }
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("comb")
        || lower.contains("virama")
        || lower.contains("anusvara")
        || lower.ends_with(".mark")
    {
        return 3; // Mark
    }
    if lower.contains('_') && !lower.starts_with("digit_") {
        return 2; // Ligature
    }
    1 // Base
}

/// Encode a spec-compliant `GDEF` v1.0 table.
pub fn encode_gdef(glyph_order: &[(String, Option<u32>)]) -> Vec<u8> {
    let mut entries: Vec<(u16, u16)> = Vec::with_capacity(glyph_order.len());
    for (gid, (name, uni)) in glyph_order.iter().enumerate() {
        if gid == 0 {
            continue;
        }
        entries.push((gid as u16, classify_gdef_glyph(name, *uni)));
    }
    let class_def = encode_class_def_f2(&entries);
    let mut out = Vec::with_capacity(12 + class_def.len());
    push_u16(&mut out, 1); // majorVersion
    push_u16(&mut out, 0); // minorVersion
    push_u16(&mut out, 12); // glyphClassDefOffset
    push_u16(&mut out, 0); // attachListOffset
    push_u16(&mut out, 0); // ligCaretListOffset
    push_u16(&mut out, 0); // markAttachClassDefOffset
    out.extend_from_slice(&class_def);
    out
}

/// `GDEF` for a project: the imported classes when present, otherwise classes guessed from names.
/// Guessed marks change how shapers treat a glyph, so a font with no lookups, kerning or anchors
/// (which is what needs them) gets no `GDEF` (an empty table, which is left out).
pub fn encode_gdef_for(project: &FontProject, glyph_order: &[(String, Option<u32>)]) -> Vec<u8> {
    let gid: BTreeMap<String, u16> = glyph_order.iter().enumerate().map(|(i, (n, _))| (n.clone(), i as u16)).collect();
    if let Some(imported) = crate::gsub::encode_gdef_model(&project.layout, &gid) {
        return imported;
    }
    let anchored = project.glyphs.values().any(|g| g.layers.values().any(|l| l.anchors.iter().any(|a| !crate::carets::is_caret(&a.name))));
    if project.layout.lookups.is_empty() && project.layout.pos_lookups.is_empty() && project.kerning_pairs.is_empty() && !anchored {
        return Vec::new();
    }
    encode_gdef(glyph_order)
}

/// `GDEF` of one master, with its ligature carets.
pub(crate) fn static_gdef(project: &FontProject, glyph_order: &[(String, Option<u32>)], gid: &BTreeMap<String, u16>, master: &str) -> Vec<u8> {
    crate::carets::add(encode_gdef_for(project, glyph_order), project, gid, &[master.to_string()], &mut Vec::new())
}

/// Add an item variation store to a `GDEF` table: version 1.3.
pub(crate) fn gdef_with_store(gdef: &[u8], store: &[u8]) -> Vec<u8> {
    let head = if gdef[3] >= 2 { 14 } else { 12 };
    let grow = 18 - head;
    let mut out = vec![0, 1, 0, 3];
    for at in [4, 6, 8, 10, 12] {
        let off = if at < head { u16::from_be_bytes([gdef[at], gdef[at + 1]]) } else { 0 };
        push_u16(&mut out, if off == 0 { 0 } else { off + grow as u16 });
    }
    out.extend_from_slice(&((gdef.len() + grow) as u32).to_be_bytes());
    out.extend_from_slice(&gdef[head..]);
    out.extend_from_slice(store);
    out
}

// =============================================================================
// 2. GPOS v1.0 Binary Encoder (PairPos Format 1 for `kern`)
// =============================================================================

/// Expand a kerning key (either a glyph name or `@ClassName`) into matching glyph IDs.
fn expand_kern_key(
    key: &str,
    project: &FontProject,
    name_to_gid: &BTreeMap<String, u16>,
) -> Vec<u16> {
    if let Some(cls) = key.strip_prefix('@') {
        if let Some(members) = project.kerning_classes.get(cls) {
            return members
                .iter()
                .filter_map(|m| name_to_gid.get(m).copied())
                .collect();
        }
        if let Some(members) = project.kerning_classes.get(key) {
            return members
                .iter()
                .filter_map(|m| name_to_gid.get(m).copied())
                .collect();
        }
        return Vec::new();
    }
    name_to_gid.get(key).copied().into_iter().collect()
}

/// Encode a `PairPos` Format 1 subtable for a chunk of `(first_gid -> Vec<(second_gid, value)>)`.
/// Right to left the first glyph also moves, as in `gpos::kern_record`.
fn encode_pair_pos_f1_subtable(chunk: &[(u16, Vec<(u16, i16)>)], rtl: &dyn Fn(u16, u16) -> bool) -> Vec<u8> {
    let first_gids: Vec<u16> = chunk.iter().map(|(g, _)| *g).collect();
    let cov = encode_coverage_f1(&first_gids);

    // Header: format(2) + coverageOff(2) + valueFormat1(2) + valueFormat2(2) + pairSetCount(2) + offsets(2*N)
    let header_len = 10 + chunk.len() * 2;
    let cov_off = header_len;
    let placed = chunk.iter().any(|(a, pairs)| pairs.iter().any(|(b, _)| rtl(*a, *b)));
    let mut pair_sets: Vec<Vec<u8>> = Vec::with_capacity(chunk.len());
    for (first, pairs) in chunk {
        let mut ps = Vec::with_capacity(2 + pairs.len() * 6);
        push_u16(&mut ps, pairs.len() as u16);
        for &(sec_gid, val) in pairs {
            push_u16(&mut ps, sec_gid);
            if placed {
                push_i16(&mut ps, if rtl(*first, sec_gid) { val } else { 0 }); // XPlacement
            }
            push_i16(&mut ps, val); // XAdvance
        }
        pair_sets.push(ps);
    }

    let mut out = Vec::new();
    push_u16(&mut out, 1); // posFormat = 1
    push_u16(&mut out, cov_off as u16);
    push_u16(&mut out, if placed { 0x0005 } else { 0x0004 }); // valueFormat1
    push_u16(&mut out, 0x0000); // valueFormat2 = none
    push_u16(&mut out, chunk.len() as u16);

    let mut ps_off = header_len + cov.len();
    for ps in &pair_sets {
        push_u16(&mut out, ps_off as u16);
        ps_off += ps.len();
    }
    out.extend_from_slice(&cov);
    for ps in pair_sets {
        out.extend_from_slice(&ps);
    }
    out
}


/// Parse `<anchor X Y>` from a `.fea` line.
fn parse_anchor_xy(s: &str) -> Option<(i16, i16)> {
    let start = s.find("<anchor ")? + 8;
    let end = s[start..].find('>')? + start;
    let nums: Vec<i16> = s[start..end]
        .split_whitespace()
        .filter_map(|t| t.parse::<i16>().ok())
        .collect();
    if nums.len() >= 2 {
        Some((nums[0], nums[1]))
    } else {
        None
    }
}

/// Parse GPOS MarkToBase rules (`markClass` + `pos base ... <anchor X Y> mark @cls;`) per feature tag.
fn parse_fea_mark_base(
    fea: &str,
    name_to_gid: &BTreeMap<String, u16>,
) -> BTreeMap<String, (BTreeMap<u16, (u16, i16, i16)>, BTreeMap<u16, BTreeMap<u16, (i16, i16)>>, u16)> {
    let mut out = BTreeMap::new();
    let mut cur_feature: Option<String> = None;
    let mut in_nested = false;
    let mut feat_lines: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for raw in fea.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("feature ") && line.ends_with('{') {
            let tag = line
                .trim_start_matches("feature ")
                .trim_end_matches('{')
                .trim()
                .to_string();
            cur_feature = Some(tag);
            in_nested = false;
            continue;
        }
        if let Some(ref ftag) = cur_feature.clone() {
            if line.starts_with("lookup ") && line.ends_with('{') {
                in_nested = true;
                continue;
            }
            if line.starts_with('}') {
                if in_nested {
                    in_nested = false;
                } else {
                    cur_feature = None;
                }
                continue;
            }
            feat_lines.entry(ftag.clone()).or_default().push(line.to_string());
        }
    }

    for (tag, lines) in feat_lines {
        if tag.len() != 4 {
            continue;
        }
        let mut cls_to_idx: BTreeMap<String, u16> = BTreeMap::new();
        let mut marks: BTreeMap<u16, (u16, i16, i16)> = BTreeMap::new();
        let mut bases: BTreeMap<u16, BTreeMap<u16, (i16, i16)>> = BTreeMap::new();
        let mut pending_base: Option<u16> = None;

        for line in lines {
            if line.starts_with("markClass ") {
                if let Some((ax, ay)) = parse_anchor_xy(&line) {
                    let rest = line.trim_start_matches("markClass ").trim();
                    let gname = rest.split_whitespace().next().unwrap_or("");
                    let cls_name = line
                        .split('>')
                        .nth(1)
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches(';')
                        .trim();
                    if let Some(&mgid) = name_to_gid.get(gname) {
                        if cls_name.starts_with('@') {
                            let next_id = cls_to_idx.len() as u16;
                            let cid = *cls_to_idx.entry(cls_name.to_string()).or_insert(next_id);
                            marks.insert(mgid, (cid, ax, ay));
                        }
                    }
                }
            } else if line.starts_with("pos base ") {
                let rest = line.trim_start_matches("pos base ").trim();
                let bname = rest.split_whitespace().next().unwrap_or("");
                pending_base = name_to_gid.get(bname).copied();
                if let (Some(bgid), Some((ax, ay))) = (pending_base, parse_anchor_xy(&line)) {
                    if let Some(after_mark) = line.split(" mark ").nth(1) {
                        let cls_name = after_mark.trim().trim_end_matches(';').trim();
                        if let Some(&cid) = cls_to_idx.get(cls_name) {
                            bases.entry(bgid).or_default().insert(cid, (ax, ay));
                        }
                    }
                }
                if line.ends_with(';') {
                    pending_base = None;
                }
            } else if let Some(bgid) = pending_base {
                if let Some((ax, ay)) = parse_anchor_xy(&line) {
                    if let Some(after_mark) = line.split(" mark ").nth(1) {
                        let cls_name = after_mark.trim().trim_end_matches(';').trim();
                        if let Some(&cid) = cls_to_idx.get(cls_name) {
                            bases.entry(bgid).or_default().insert(cid, (ax, ay));
                        }
                    }
                }
                if line.ends_with(';') {
                    pending_base = None;
                }
            }
        }

        if !marks.is_empty() && !bases.is_empty() && !cls_to_idx.is_empty() {
            out.insert(tag, (marks, bases, cls_to_idx.len() as u16));
        }
    }
    out
}

/// Encode a GPOS Lookup Type 4 (MarkBasePos Format 1).
fn encode_mark_base_lookup(
    marks: &BTreeMap<u16, (u16, i16, i16)>,
    bases: &BTreeMap<u16, BTreeMap<u16, (i16, i16)>>,
    class_count: u16,
) -> Vec<u8> {
    let mark_gids: Vec<u16> = marks.keys().copied().collect();
    let base_gids: Vec<u16> = bases.keys().copied().collect();
    let mark_cov = encode_coverage_f1(&mark_gids);
    let base_cov = encode_coverage_f1(&base_gids);

    // MarkArray: markCount(2) + MarkRecord[N](4 each) + Anchor Format 1 (6 each)
    let mut mark_arr = Vec::new();
    let mark_header = 2 + marks.len() * 4;
    push_u16(&mut mark_arr, marks.len() as u16);
    for (idx, (_, &(cid, _, _))) in marks.iter().enumerate() {
        push_u16(&mut mark_arr, cid);
        push_u16(&mut mark_arr, (mark_header + idx * 6) as u16);
    }
    for (_, &(_, ax, ay)) in marks.iter() {
        push_u16(&mut mark_arr, 1); // Anchor Format 1
        push_i16(&mut mark_arr, ax);
        push_i16(&mut mark_arr, ay);
    }

    // BaseArray: baseCount(2) + BaseRecord[M](2 * class_count each) + Anchors (6 each)
    let mut base_arr = Vec::new();
    let base_header = 2 + bases.len() * (class_count as usize) * 2;
    let mut anchor_blobs: Vec<u8> = Vec::new();
    push_u16(&mut base_arr, bases.len() as u16);
    for (_, cls_map) in bases.iter() {
        for cid in 0..class_count {
            if let Some(&(ax, ay)) = cls_map.get(&cid) {
                let off = base_header + anchor_blobs.len();
                push_u16(&mut base_arr, off as u16);
                push_u16(&mut anchor_blobs, 1);
                push_i16(&mut anchor_blobs, ax);
                push_i16(&mut anchor_blobs, ay);
            } else {
                push_u16(&mut base_arr, 0); // NULL anchor
            }
        }
    }
    base_arr.extend_from_slice(&anchor_blobs);

    // MarkBasePos Format 1 header = 12 bytes
    let mark_cov_off = 12usize;
    let base_cov_off = mark_cov_off + mark_cov.len();
    let mark_arr_off = base_cov_off + base_cov.len();
    let base_arr_off = mark_arr_off + mark_arr.len();

    let mut sub = Vec::with_capacity(base_arr_off + base_arr.len());
    push_u16(&mut sub, 1); // posFormat = 1
    push_u16(&mut sub, mark_cov_off as u16);
    push_u16(&mut sub, base_cov_off as u16);
    push_u16(&mut sub, class_count);
    push_u16(&mut sub, mark_arr_off as u16);
    push_u16(&mut sub, base_arr_off as u16);
    sub.extend_from_slice(&mark_cov);
    sub.extend_from_slice(&base_cov);
    sub.extend_from_slice(&mark_arr);
    sub.extend_from_slice(&base_arr);

    let mut l = Vec::with_capacity(8 + sub.len());
    push_u16(&mut l, 4); // LookupType = 4 (MarkBasePos)
    push_u16(&mut l, 0); // LookupFlag
    push_u16(&mut l, 1); // SubTableCount
    push_u16(&mut l, 8); // Subtable offset
    l.extend_from_slice(&sub);
    l
}

/// `pairs` with their classes expanded to glyphs.
pub(crate) fn expand_kerning(project: &FontProject, pairs: &BTreeMap<(String, String), i32>, name_to_gid: &BTreeMap<String, u16>) -> BTreeMap<u16, BTreeMap<u16, i16>> {
    // Expand class kerning to glyph pairs. The more specific pair always wins:
    // class-class first, then class-glyph / glyph-class, then glyph-glyph on top.
    // An explicit 0 is kept when it overrides a class value (a kerning exception).
    let mut expanded: BTreeMap<u16, BTreeMap<u16, i16>> = BTreeMap::new();
    for specificity in 0..3usize {
        for ((l_key, r_key), &val) in pairs {
            let rank = usize::from(!l_key.starts_with('@')) + usize::from(!r_key.starts_with('@'));
            if rank != specificity {
                continue;
            }
            let val16 = val.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            let l_gids = expand_kern_key(l_key, project, name_to_gid);
            let r_gids = expand_kern_key(r_key, project, name_to_gid);
            for lg in l_gids {
                let entry = expanded.entry(lg).or_default();
                for &rg in &r_gids {
                    if val16 != 0 {
                        entry.insert(rg, val16);
                    } else {
                        entry.remove(&rg);
                    }
                }
            }
        }
    }

    expanded
}

/// PairPos format 1 subtables for the project's kerning, classes expanded to glyph pairs.
pub(crate) fn kern_pair_subtables(project: &FontProject, name_to_gid: &BTreeMap<String, u16>) -> Vec<Vec<u8>> {
    let expanded = expand_kerning(project, &project.kerning_pairs, name_to_gid);
    let dirs = crate::kern_groups::Directions::new(project);
    let names: BTreeMap<u16, &str> = name_to_gid.iter().map(|(n, g)| (*g, n.as_str())).collect();
    let rtl = |a: u16, b: u16| names.get(&a).zip(names.get(&b)).is_some_and(|(a, b)| dirs.pair(project, a, b));
    let mut subtables: Vec<Vec<u8>> = Vec::new();
    let mut cur_chunk: Vec<(u16, Vec<(u16, i16)>)> = Vec::new();
    let mut cur_est_bytes: usize = 32;

    for (first_gid, sec_map) in expanded {
        let pairs: Vec<(u16, i16)> = sec_map.into_iter().collect();
        let entry_bytes = 6 + pairs.len() * 6;
        if !cur_chunk.is_empty() && cur_est_bytes + entry_bytes > 44_000 {
            subtables.push(encode_pair_pos_f1_subtable(&cur_chunk, &rtl));
            cur_chunk.clear();
            cur_est_bytes = 32;
        }
        cur_est_bytes += entry_bytes;
        cur_chunk.push((first_gid, pairs));
    }
    if !cur_chunk.is_empty() {
        subtables.push(encode_pair_pos_f1_subtable(&cur_chunk, &rtl));
    }
    subtables
}

/// Encode a `GPOS` v1.0 table (`kern` PairPos + `abvm`/`mark` MarkBasePos).
pub fn encode_gpos(
    project: &FontProject,
    name_to_gid: &BTreeMap<String, u16>,
    varied: Option<&crate::gpos::Varied>,
) -> Option<Vec<u8>> {
    if project.layout.has_gpos() {
        return crate::gpos::encode_gpos_model(project, name_to_gid, varied);
    }
    let subtables = crate::gpos::kern_subtables(project, name_to_gid, varied);
    let mark_feats = if !project.opentype_fea.trim().is_empty() {
        parse_fea_mark_base(&project.opentype_fea, name_to_gid)
    } else {
        BTreeMap::new()
    };

    if subtables.is_empty() && mark_feats.is_empty() {
        return None;
    }

    let mut lookups: Vec<Vec<u8>> = Vec::new();
    let mut features_map: BTreeMap<String, Vec<u16>> = BTreeMap::new();
    let mut kern_extension: Vec<Vec<u8>> = Vec::new();

    // 1. PairPos Format 1 (`kern`)
    if !subtables.is_empty() {
        // One `kern` lookup. When the pair data is too big for 16-bit offsets it becomes an
        // Extension lookup (type 9): small 8-byte records here, the real PairPos subtables
        // behind every lookup, addressed with 32-bit offsets.
        let total: usize = subtables.iter().map(|s| s.len()).sum();
        let n = subtables.len();
        let mut l = Vec::new();
        if total + 8 + n * 2 < 60_000 {
            push_u16(&mut l, 2); // LookupType = 2 (PairPos)
            push_u16(&mut l, 0); // LookupFlag = 0
            push_u16(&mut l, n as u16);
            let mut off = 6 + n * 2;
            for sub in &subtables {
                push_u16(&mut l, off as u16);
                off += sub.len();
            }
            for sub in &subtables {
                l.extend_from_slice(sub);
            }
        } else {
            push_u16(&mut l, 9); // LookupType = 9 (Extension positioning)
            push_u16(&mut l, 0); // LookupFlag = 0
            push_u16(&mut l, n as u16);
            for i in 0..n {
                push_u16(&mut l, (6 + n * 2 + i * 8) as u16);
            }
            for _ in 0..n {
                push_u16(&mut l, 1); // ExtensionPosFormat1
                push_u16(&mut l, 2); // extensionLookupType = PairPos
                l.extend_from_slice(&0u32.to_be_bytes()); // extensionOffset, patched below
            }
            kern_extension = subtables;
        }
        lookups.push(l);
        features_map.insert("kern".to_string(), vec![0]);
    }

    // 2. MarkBasePos Format 1 (`abvm`, `mark`, etc.)
    for (tag, (marks, bases, class_count)) in mark_feats {
        let idx = lookups.len() as u16;
        lookups.push(encode_mark_base_lookup(&marks, &bases, class_count));
        features_map.entry(tag).or_default().push(idx);
    }

    let features: Vec<(String, Vec<u16>)> = features_map.into_iter().collect();
    let script_list = encode_script_list(features.len() as u16);
    let feature_list = encode_feature_list(&features);
    let mut lookup_list = encode_lookup_list(&lookups);

    // Append the extension subtables and patch their 32-bit offsets. The kern lookup is
    // lookup 0, so its extension records start right after the lookup-list header.
    let n = kern_extension.len();
    let records_at = 2 + lookups.len() * 2 + 6 + n * 2;
    for (i, sub) in kern_extension.iter().enumerate() {
        let rec = records_at + i * 8;
        let rel = (lookup_list.len() - rec) as u32;
        lookup_list[rec + 4..rec + 8].copy_from_slice(&rel.to_be_bytes());
        lookup_list.extend_from_slice(sub);
    }

    Some(assemble_ot_table(&script_list, &feature_list, &lookup_list))
}

// =============================================================================
// 3. GSUB v1.0 Binary Encoder (AFDKO `.fea` SingleSubst + LigatureSubst)
// =============================================================================

#[derive(Default)]
struct ParsedRules {
    singles: BTreeMap<u16, u16>,
    ligatures: BTreeMap<u16, Vec<(Vec<u16>, u16)>>,
}

/// Parse simple `sub A by B;` and `sub A B [C...] by D;` rules from an AFDKO `.fea` string.
fn parse_fea_features(
    fea: &str,
    name_to_gid: &BTreeMap<String, u16>,
) -> BTreeMap<String, ParsedRules> {
    let mut fea_classes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for raw in fea.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('@') {
            if let Some((lhs, rhs)) = line.split_once('=') {
                let cname = lhs.trim().to_string();
                let inner = rhs
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']');
                let members: Vec<String> = inner.split_whitespace().map(|t| t.to_string()).collect();
                if !members.is_empty() {
                    fea_classes.insert(cname, members);
                }
            }
        }
    }
    let mut named_lookups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut feature_lines: BTreeMap<String, Vec<String>> = BTreeMap::new();

    // Pass 1: collect all top-level and nested named lookup blocks
    let mut cur_lookup: Option<String> = None;
    for raw in fea.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("lookup ") && line.ends_with('{') {
            let name = line
                .trim_start_matches("lookup ")
                .trim_end_matches('{')
                .trim()
                .to_string();
            cur_lookup = Some(name);
            continue;
        }
        if line.starts_with('}') && cur_lookup.is_some() {
            cur_lookup = None;
            continue;
        }
        if let Some(ref lname) = cur_lookup {
            named_lookups
                .entry(lname.clone())
                .or_default()
                .push(line.to_string());
        }
    }

    // Pass 2: collect feature bodies, expanding `lookup <name>;` and inline nested `lookup <name> { ... }`
    let mut cur_feature: Option<String> = None;
    let mut in_nested_lookup = false;
    for raw in fea.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("feature ") && line.ends_with('{') {
            let tag = line
                .trim_start_matches("feature ")
                .trim_end_matches('{')
                .trim()
                .to_string();
            cur_feature = Some(tag);
            in_nested_lookup = false;
            continue;
        }
        if let Some(ref ftag) = cur_feature.clone() {
            if line.starts_with("lookup ") && line.ends_with('{') {
                in_nested_lookup = true;
                continue;
            }
            if line.starts_with('}') {
                if in_nested_lookup {
                    in_nested_lookup = false;
                } else {
                    cur_feature = None;
                }
                continue;
            }
            if line.starts_with("lookup ") && line.ends_with(';') {
                let ref_name = line
                    .trim_start_matches("lookup ")
                    .trim_end_matches(';')
                    .trim();
                if let Some(ref_lines) = named_lookups.get(ref_name) {
                    feature_lines
                        .entry(ftag.clone())
                        .or_default()
                        .extend(ref_lines.iter().cloned());
                }
            } else {
                feature_lines
                    .entry(ftag.clone())
                    .or_default()
                    .push(line.to_string());
            }
        }
    }

    let mut out: BTreeMap<String, ParsedRules> = BTreeMap::new();
    for (tag, lines) in feature_lines {
        if tag.len() != 4 {
            continue;
        }
        let rules = out.entry(tag).or_default();
        for stmt in lines {
            if !stmt.starts_with("sub ") {
                continue;
            }
            let body = stmt
                .trim_start_matches("sub ")
                .trim_end_matches(';')
                .trim();
            if body.contains('\'') {
                continue;
            }
            let Some((lhs, rhs)) = body.split_once(" by ") else {
                continue;
            };
            let lhs_t = lhs.trim();
            let rhs_t = rhs.trim();
            // Parallel class/bracket 1-to-1 single substitution: `sub @a by @b;` or `sub [a b] by [c d];`
            if (lhs_t.starts_with('@') || lhs_t.starts_with('['))
                && (rhs_t.starts_with('@') || rhs_t.starts_with('['))
            {
                let expand_list = |tok: &str| -> Vec<String> {
                    if tok.starts_with('@') {
                        fea_classes.get(tok).cloned().unwrap_or_default()
                    } else {
                        tok.trim_start_matches('[')
                            .trim_end_matches(']')
                            .split_whitespace()
                            .map(|x| x.to_string())
                            .collect()
                    }
                };
                let llist = expand_list(lhs_t);
                let rlist = expand_list(rhs_t);
                if llist.len() == rlist.len() && !llist.is_empty() {
                    for (lg, rg) in llist.iter().zip(rlist.iter()) {
                        if let (Some(&sg), Some(&dg)) = (name_to_gid.get(lg), name_to_gid.get(rg)) {
                            rules.singles.insert(sg, dg);
                        }
                    }
                }
                continue;
            }
            if body.contains('[') || body.contains('@') {
                continue;
            }
            let lhs_toks: Vec<&str> = lhs.split_whitespace().collect();
            let rhs_toks: Vec<&str> = rhs.split_whitespace().collect();
            if rhs_toks.len() != 1 || lhs_toks.is_empty() {
                continue;
            }
            let Some(&dst_gid) = name_to_gid.get(rhs_toks[0]) else {
                continue;
            };
            let src_gids: Option<Vec<u16>> = lhs_toks
                .iter()
                .map(|t| name_to_gid.get(*t).copied())
                .collect();
            let Some(src_gids) = src_gids else { continue };

            if src_gids.len() == 1 {
                rules.singles.insert(src_gids[0], dst_gid);
            } else {
                let first = src_gids[0];
                let rest = src_gids[1..].to_vec();
                let list = rules.ligatures.entry(first).or_default();
                if !list.iter().any(|(r, _)| r == &rest) {
                    list.push((rest, dst_gid));
                }
            }
        }
    }
    out
}

/// Encode a GSUB Lookup Type 1 (SingleSubst Format 2).
fn encode_single_subst_lookup(singles: &BTreeMap<u16, u16>) -> Vec<u8> {
    let srcs: Vec<u16> = singles.keys().copied().collect();
    let cov = encode_coverage_f1(&srcs);
    let sub_header = 6 + srcs.len() * 2;

    let mut sub = Vec::with_capacity(sub_header + cov.len());
    push_u16(&mut sub, 2); // substFormat = 2
    push_u16(&mut sub, sub_header as u16); // coverageOffset
    push_u16(&mut sub, srcs.len() as u16);
    for &dst in singles.values() {
        push_u16(&mut sub, dst);
    }
    sub.extend_from_slice(&cov);

    let mut l = Vec::with_capacity(8 + sub.len());
    push_u16(&mut l, 1); // LookupType = 1 (SingleSubst)
    push_u16(&mut l, 0); // LookupFlag
    push_u16(&mut l, 1); // SubTableCount
    push_u16(&mut l, 8); // Subtable offset
    l.extend_from_slice(&sub);
    l
}

/// Encode a GSUB Lookup Type 4 (LigatureSubst Format 1).
fn encode_ligature_subst_lookup(ligs: &BTreeMap<u16, Vec<(Vec<u16>, u16)>>) -> Vec<u8> {
    let first_gids: Vec<u16> = ligs.keys().copied().collect();
    let cov = encode_coverage_f1(&first_gids);

    // Build each LigatureSet (sorted longest component sequence first per OpenType best practice)
    let mut lig_sets: Vec<Vec<u8>> = Vec::with_capacity(ligs.len());
    for entries in ligs.values() {
        let mut sorted = entries.clone();
        sorted.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

        let mut lig_tables: Vec<Vec<u8>> = Vec::with_capacity(sorted.len());
        for (rest, lig_gid) in &sorted {
            let mut lt = Vec::with_capacity(4 + rest.len() * 2);
            push_u16(&mut lt, *lig_gid);
            push_u16(&mut lt, (rest.len() + 1) as u16); // componentCount incl. first glyph
            for &cg in rest {
                push_u16(&mut lt, cg);
            }
            lig_tables.push(lt);
        }

        let set_header = 2 + lig_tables.len() * 2;
        let mut ls = Vec::new();
        push_u16(&mut ls, lig_tables.len() as u16);
        let mut loff = set_header;
        for lt in &lig_tables {
            push_u16(&mut ls, loff as u16);
            loff += lt.len();
        }
        for lt in lig_tables {
            ls.extend_from_slice(&lt);
        }
        lig_sets.push(ls);
    }

    let sub_header = 6 + lig_sets.len() * 2;
    let cov_off = sub_header;
    let mut sub = Vec::new();
    push_u16(&mut sub, 1); // substFormat = 1
    push_u16(&mut sub, cov_off as u16);
    push_u16(&mut sub, lig_sets.len() as u16);
    let mut set_off = sub_header + cov.len();
    for ls in &lig_sets {
        push_u16(&mut sub, set_off as u16);
        set_off += ls.len();
    }
    sub.extend_from_slice(&cov);
    for ls in lig_sets {
        sub.extend_from_slice(&ls);
    }

    let mut l = Vec::with_capacity(8 + sub.len());
    push_u16(&mut l, 4); // LookupType = 4 (LigatureSubst)
    push_u16(&mut l, 0); // LookupFlag
    push_u16(&mut l, 1); // SubTableCount
    push_u16(&mut l, 8); // Subtable offset
    l.extend_from_slice(&sub);
    l
}

/// Encode a `GSUB` v1.0 table from `project.opentype_fea` if any Single or Ligature rules resolve.
pub fn encode_gsub(
    project: &FontProject,
    name_to_gid: &BTreeMap<String, u16>,
) -> Option<Vec<u8>> {
    if project.layout.has_gsub() {
        return crate::gsub::encode_gsub_model(&project.layout, name_to_gid);
    }
    if project.opentype_fea.trim().is_empty() {
        return None;
    }
    let parsed = parse_fea_features(&project.opentype_fea, name_to_gid);
    let mut lookups: Vec<Vec<u8>> = Vec::new();
    let mut features: Vec<(String, Vec<u16>)> = Vec::new();
    let mut seen_tags: BTreeSet<String> = BTreeSet::new();

    for (tag, rules) in parsed {
        if !seen_tags.insert(tag.clone()) {
            continue;
        }
        let mut f_lookups = Vec::new();
        if !rules.singles.is_empty() {
            let idx = lookups.len() as u16;
            lookups.push(encode_single_subst_lookup(&rules.singles));
            f_lookups.push(idx);
        }
        if !rules.ligatures.is_empty() {
            let idx = lookups.len() as u16;
            lookups.push(encode_ligature_subst_lookup(&rules.ligatures));
            f_lookups.push(idx);
        }
        if !f_lookups.is_empty() {
            features.push((tag, f_lookups));
        }
    }

    if features.is_empty() {
        return None;
    }

    let script_list = encode_script_list(features.len() as u16);
    let feature_list = encode_feature_list(&features);
    let lookup_list = encode_lookup_list(&lookups);
    Some(assemble_ot_table(&script_list, &feature_list, &lookup_list))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be16(b: &[u8], o: usize) -> usize {
        u16::from_be_bytes([b[o], b[o + 1]]) as usize
    }

    /// Walk the kern lookup of an encoded GPOS and return every `(first, second) -> value`.
    fn decode_kern(gpos: &[u8]) -> (usize, BTreeMap<(u16, u16), i16>) {
        let ll = be16(gpos, 8);
        let lookup = ll + be16(gpos, ll + 2);
        let lookup_type = be16(gpos, lookup);
        let mut out = BTreeMap::new();
        for si in 0..be16(gpos, lookup + 4) {
            let mut sub = lookup + be16(gpos, lookup + 6 + si * 2);
            if lookup_type == 9 {
                assert_eq!(be16(gpos, sub + 2), 2);
                sub += u32::from_be_bytes(gpos[sub + 4..sub + 8].try_into().unwrap()) as usize;
            }
            assert_eq!(be16(gpos, sub), 1, "PairPosFormat1");
            let cov = sub + be16(gpos, sub + 2);
            for ci in 0..be16(gpos, sub + 8) {
                let first = be16(gpos, cov + 4 + ci * 2) as u16;
                let set = sub + be16(gpos, sub + 10 + ci * 2);
                for k in 0..be16(gpos, set) {
                    let rec = set + 2 + k * 4;
                    let prev = out.insert((first, be16(gpos, rec) as u16), be16(gpos, rec + 2) as i16);
                    assert!(prev.is_none(), "a first glyph must live in one subtable only");
                }
            }
        }
        (lookup_type, out)
    }

    #[test]
    fn gpos_kern_stays_valid_past_64k_and_specific_pairs_override_classes() {
        let mut proj = FontProject::new("Big Kern");
        let mut name_to_gid = BTreeMap::new();
        let names: Vec<String> = (0..300).map(|i| format!("g{:03}", i)).collect();
        for (i, n) in names.iter().enumerate() {
            name_to_gid.insert(n.clone(), i as u16 + 1);
        }
        proj.kerning_classes.insert("L_all".into(), names.clone());
        proj.kerning_classes.insert("R_all".into(), names.clone());
        // 300 x 300 = 90,000 pairs = 360 KB of PairValueRecords: needs 32-bit offsets.
        proj.kerning_pairs.insert(("@L_all".into(), "@R_all".into()), -10);
        // More specific entries must win whatever their sort order ("0zero" < "@").
        name_to_gid.insert("0zero".into(), 400);
        proj.kerning_classes.get_mut("L_all").unwrap().push("0zero".into());
        proj.kerning_pairs.insert(("0zero".into(), "@R_all".into()), -20);
        proj.kerning_pairs.insert(("0zero".into(), "g005".into()), -30);
        proj.kerning_pairs.insert(("g007".into(), "g008".into()), 0); // exception: no kerning

        // Written as one list of exceptions and one class table.
        let gpos = encode_gpos(&proj, &name_to_gid, None).expect("gpos");
        assert!(gpos.len() < 5_000);
        let order: Vec<String> = (0..401).map(|i| if i == 400 { "0zero".into() } else if i == 0 || i > 300 { format!("x{}", i) } else { names[i - 1].clone() }).collect();
        let mut back = crate::gsub::LayoutModel::default();
        crate::gpos::import_gpos(&gpos, &order, &mut back);
        let [crate::gpos::PosSubtable::Pair(one), crate::gpos::PosSubtable::PairClass { values, .. }] = &back.pos_lookups[0].subtables[..] else { panic!("two subtables") };
        let of = |a: &str, b: &str| one.iter().find(|p| p.0 == a && p.1 == b).map(|p| p.2[2]);
        assert_eq!((of("0zero", "g000"), of("0zero", "g005"), of("g007", "g008"), of("g000", "g000")), (Some(-20), Some(-30), Some(0), None));
        assert!(values.iter().any(|v| v.0[2] == -10));

        // A glyph in two classes of one side needs the glyph by glyph form.
        proj.kerning_classes.insert("L_dup".into(), vec!["g000".into()]);
        proj.kerning_pairs.insert(("@L_dup".into(), "@R_all".into()), -10);
        let gpos = encode_gpos(&proj, &name_to_gid, None).expect("gpos");
        assert!(gpos.len() > 65_536);
        let (lookup_type, pairs) = decode_kern(&gpos);
        assert_eq!(lookup_type, 9, "large kerning must use an Extension lookup");
        assert_eq!(pairs.len(), 301 * 300 - 1);
        assert_eq!(pairs[&(1, 1)], -10);
        assert_eq!(pairs[&(300, 300)], -10);
        assert_eq!(pairs[&(400, 1)], -20);
        assert_eq!(pairs[&(400, 6)], -30);
        assert!(!pairs.contains_key(&(8, 9)));

        // Small kerning keeps the plain PairPos lookup.
        let small = crate::opentype::seed_demo_project();
        let mut gids = BTreeMap::new();
        for (i, n) in ["A", "O", "T", "o", "V", "W", "Y"].iter().enumerate() {
            gids.insert(n.to_string(), i as u16 + 1);
        }
        let small = encode_gpos(&small, &gids, None).unwrap();
        let ll = be16(&small, 8);
        assert_eq!(be16(&small, ll + be16(&small, ll + 2)), 2);
    }
}
