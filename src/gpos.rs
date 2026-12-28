//! Structured OpenType positioning model (`GPOS`): import, compiler and project text form.
//!
//! Covered: Single (1), Pair (2, glyph and class formats), Cursive (3), Mark-to-Base (4),
//! Mark-to-Ligature (5), Mark-to-Mark (6), Context (7), Chaining Context (8), Extension (9).
//! Values that change along the axes of a variable font are kept per master.
//!
//! Kerning stays editable: pair lookups of the `kern` feature are also read into
//! `FontProject::kerning_pairs`. While that kerning is untouched the imported lookups are
//! written back as they were; once it is edited they are replaced by the project's kerning.

use std::collections::BTreeMap;

use crate::gsub::{
    assemble_table, class_def, count_at, coverage, encode_coverage, fit, link, p16, read_features_scripts, u16_at, u32_at, ChainRule,
    Encoder, Importer, LangSys, LayoutModel, Subtable,
};
use crate::model::FontProject;

/// `[x placement, y placement, x advance, y advance]`.
pub type Val = [i16; 4];
pub type Anchor = Option<(i16, i16)>;
pub type MarkRec = (String, u16, (i16, i16));

#[derive(Debug, Clone, PartialEq)]
pub enum PosSubtable {
    Single(Vec<(String, Val)>),
    Pair(Vec<(String, String, Val, Val)>),
    /// `first` rows and `second` columns are glyph sets; column 0 is "any other glyph", so
    /// `values` holds `first.len() * (second.len() + 1)` cells.
    PairClass { first: Vec<u32>, second: Vec<u32>, values: Vec<(Val, Val)> },
    /// `(glyph, entry, exit)`.
    Cursive(Vec<(String, Anchor, Anchor)>),
    MarkBase { marks: Vec<MarkRec>, bases: Vec<(String, Vec<Anchor>)> },
    MarkMark { marks: Vec<MarkRec>, bases: Vec<(String, Vec<Anchor>)> },
    /// Each ligature has one anchor row per component.
    MarkLig { marks: Vec<MarkRec>, ligs: Vec<(String, Vec<Vec<Anchor>>)> },
    Chain(ChainRule),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PosLookup {
    pub kind: u16,
    pub flag: u16,
    pub mark_set: Option<u16>,
    /// A pair lookup of the `kern` feature, mirrored in the project's kerning.
    pub kern: bool,
    pub subtables: Vec<PosSubtable>,
}

/// Fingerprint of the project's kerning, to tell whether it was edited after import.
pub fn kern_hash(project: &FontProject) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        h = (h ^ 0xff).wrapping_mul(0x100000001b3);
    };
    for ((l, r), v) in &project.kerning_pairs {
        eat(l.as_bytes());
        eat(r.as_bytes());
        eat(&v.to_be_bytes());
    }
    for (m, pairs) in &project.master_kerning {
        for ((l, r), v) in pairs {
            [m, l, r].into_iter().for_each(|t| eat(t.as_bytes()));
            eat(&v.to_be_bytes());
        }
    }
    for (k, members) in &project.kerning_classes {
        eat(k.as_bytes());
        for m in members {
            eat(m.as_bytes());
        }
    }
    h
}

// =============================================================================
// Reading
// =============================================================================

fn i16_at(d: &[u8], off: usize) -> i16 {
    u16_at(d, off) as u16 as i16
}

fn val_size(fmt: usize) -> usize {
    (fmt & 0xFF).count_ones() as usize * 2
}

/// A value record; `base` is the table its device offsets count from.
fn read_val(imp: &Importer, off: usize, fmt: usize, base: usize) -> Val {
    let d = imp.d;
    let mut v = [0i16; 4];
    let mut p = off;
    for (i, slot) in v.iter_mut().enumerate() {
        if fmt & (1 << i) != 0 {
            *slot = i16_at(d, p);
            p += 2;
        }
    }
    if let Some(store) = &imp.vary {
        for (i, slot) in v.iter_mut().enumerate() {
            if fmt & (0x10 << i) != 0 {
                let rel = u16_at(d, p);
                p += 2;
                if rel != 0 {
                    *slot = (*slot as f32 + store.device(d, base + rel)).round() as i16;
                }
            }
        }
    }
    v
}

fn anchor(imp: &Importer, base: usize, rel: usize) -> Anchor {
    let (d, at) = (imp.d, base + rel);
    if rel == 0 || at + 6 > d.len() {
        return None;
    }
    let mut a = (i16_at(d, at + 2), i16_at(d, at + 4));
    if let (Some(store), 3) = (&imp.vary, u16_at(d, at)) {
        for (slot, off) in [(&mut a.0, 6), (&mut a.1, 8)] {
            let rel = u16_at(d, at + off);
            if rel != 0 {
                *slot = (*slot as f32 + store.device(d, at + rel)).round() as i16;
            }
        }
    }
    Some(a)
}

fn mark_array(imp: &Importer, cov: &[u16], off: usize) -> Vec<MarkRec> {
    let d = imp.d;
    let mut out = Vec::new();
    for (i, &g) in cov.iter().enumerate().take(count_at(d, off, 4)) {
        let rec = off + 2 + i * 4;
        if let (Some(n), Some(a)) = (imp.name(g), anchor(imp, off, u16_at(d, rec + 2))) {
            out.push((n, u16_at(d, rec) as u16, a));
        }
    }
    out
}

/// Every number of a subtable, always in the same order.
fn visit(st: &mut PosSubtable, f: &mut dyn FnMut(&mut i16)) {
    fn anchors(v: &mut [Anchor], f: &mut dyn FnMut(&mut i16)) {
        v.iter_mut().flatten().for_each(|a| {
            f(&mut a.0);
            f(&mut a.1);
        });
    }
    fn mark_list(v: &mut [MarkRec], f: &mut dyn FnMut(&mut i16)) {
        v.iter_mut().for_each(|m| {
            f(&mut m.2 .0);
            f(&mut m.2 .1);
        });
    }
    match st {
        PosSubtable::Single(r) => r.iter_mut().flat_map(|r| &mut r.1).for_each(f),
        PosSubtable::Pair(r) => r.iter_mut().flat_map(|r| r.2.iter_mut().chain(&mut r.3)).for_each(f),
        PosSubtable::PairClass { values, .. } => values.iter_mut().flat_map(|r| r.0.iter_mut().chain(&mut r.1)).for_each(f),
        PosSubtable::Cursive(r) => r.iter_mut().for_each(|r| {
            anchors(std::slice::from_mut(&mut r.1), f);
            anchors(std::slice::from_mut(&mut r.2), f);
        }),
        PosSubtable::MarkBase { marks, bases } | PosSubtable::MarkMark { marks, bases } => {
            mark_list(marks, f);
            bases.iter_mut().for_each(|b| anchors(&mut b.1, f));
        }
        PosSubtable::MarkLig { marks, ligs } => {
            mark_list(marks, f);
            ligs.iter_mut().flat_map(|l| &mut l.1).for_each(|r| anchors(r, f));
        }
        PosSubtable::Chain(_) => {}
    }
}

fn numbers(l: &PosLookup) -> Vec<i16> {
    let mut out = Vec::new();
    l.clone().subtables.iter_mut().for_each(|st| visit(st, &mut |v| out.push(*v)));
    out
}

fn set_numbers(l: &mut PosLookup, v: impl IntoIterator<Item = i16>) {
    let mut it = v.into_iter();
    l.subtables.iter_mut().for_each(|st| visit(st, &mut |x| *x = it.next().unwrap_or(*x)));
}

/// Take over kerning and positioning from the same font drawn as another master. The exact lookups
/// are kept when both have the same rules with other numbers.
pub fn add_master(project: &mut FontProject, master: &str, from: &FontProject) {
    let shape = |l: &PosLookup| {
        let mut l = l.clone();
        l.subtables.iter_mut().for_each(|st| visit(st, &mut |v| *v = 0));
        l
    };
    let (a, b) = (&project.layout, &from.layout);
    let untouched = kern_hash(project) == a.kern_hash && kern_hash(from) == b.kern_hash;
    let mut exact = untouched && a.pos_lookups.len() == b.pos_lookups.len();
    let mut differ: BTreeMap<usize, PosLookup> = BTreeMap::new();
    if a.pos_lookups.len() == b.pos_lookups.len() {
        for (i, (l, m)) in a.pos_lookups.iter().zip(&b.pos_lookups).enumerate().filter(|(_, (l, m))| l != m) {
            let classes = l.subtables.iter().any(|st| matches!(st, PosSubtable::PairClass { .. }));
            if shape(l) == shape(m) && (!classes || a.sets == b.sets) {
                differ.insert(i, m.clone());
            } else if l.kern {
                exact = false; // written from the pairs instead
            }
        }
    }
    if !differ.is_empty() {
        project.layout.pos_masters.insert(master.to_string(), differ);
    }
    project.add_master_kerning(master, &from.kerning_pairs);
    if exact {
        project.layout.kern_hash = kern_hash(project);
    }
}

/// Kerning and positioning where `master - default` counts `weights` times; the result does not
/// vary any more.
pub fn mix_positioning(project: &mut FontProject, weights: &[(String, f32)]) {
    let untouched = kern_hash(project) == project.layout.kern_hash;
    let kerning = std::mem::take(&mut project.master_kerning);
    let mut sums: BTreeMap<(String, String), f32> = BTreeMap::new();
    for (m, k) in weights {
        for (pair, v) in kerning.get(m).into_iter().flatten() {
            let base = project.kerning_pairs.get(pair).copied().unwrap_or(0);
            *sums.entry(pair.clone()).or_insert(base as f32) += (v - base) as f32 * k;
        }
    }
    project.kerning_pairs.extend(sums.into_iter().map(|(p, v)| (p, v.round() as i32)));
    let masters = std::mem::take(&mut project.layout.pos_masters);
    for (i, l) in project.layout.pos_lookups.iter_mut().enumerate() {
        let varied: Vec<(Vec<i16>, f32)> = weights.iter().filter_map(|(m, k)| Some((numbers(masters.get(m)?.get(&i)?), *k))).collect();
        if varied.is_empty() {
            continue;
        }
        let base = numbers(l);
        let mixed: Vec<i16> = (0..base.len())
            .map(|n| (base[n] as f32 + varied.iter().map(|(v, k)| (v.get(n).copied().unwrap_or(base[n]) as f32 - base[n] as f32) * k).sum::<f32>()).round() as i16)
            .collect();
        set_numbers(l, mixed);
    }
    if untouched {
        project.layout.kern_hash = kern_hash(project);
    }
}

/// The value record of a kerning pair. Right to left the glyph also has to move: only its advance
/// would change the space on its far side.
pub(crate) fn kern_record(right_to_left: bool, v: i16) -> Val {
    [if right_to_left { v } else { 0 }, 0, v, 0]
}

/// Pair subtables, with a model that holds only the glyph sets they use.
type Kerning = (LayoutModel, Vec<PosSubtable>);

fn clamp16(v: i32) -> i16 {
    v.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

/// The project's kerning as exceptions (anything with a glyph in it) before one class table.
/// `None` when a glyph sits in two classes of the same side, which a class table cannot hold.
fn kerning_by_class(project: &FontProject, value: &mut dyn FnMut(&(String, String)) -> i16) -> Option<Kerning> {
    let members = |k: &str| -> Vec<String> { project.kerning_class(k).cloned().unwrap_or_else(|| if k.starts_with('@') { Vec::new() } else { vec![k.to_string()] }) };
    let is_class = |k: &str| k.starts_with('@');
    let mut sides: [BTreeMap<&str, u32>; 2] = Default::default();
    let mut seen: [std::collections::HashSet<String>; 2] = Default::default();
    let mut sets = LayoutModel::default();
    for (l, r) in project.kerning_pairs.keys().filter(|(l, r)| is_class(l) && is_class(r)) {
        for (i, k) in [l, r].into_iter().enumerate() {
            if !sides[i].contains_key(k.as_str()) {
                let m = members(k);
                if !m.iter().all(|g| seen[i].insert(g.clone())) {
                    return None;
                }
                sides[i].insert(k, sets.sets.len() as u32);
                sets.sets.push(m);
            }
        }
    }
    let mut out = Vec::new();
    let dirs = crate::kern_groups::Directions::new(project);
    let mut single: BTreeMap<(String, String), i16> = BTreeMap::new();
    for rank in 1..3 {
        for pair @ (l, r) in project.kerning_pairs.keys().filter(|(l, r)| !is_class(l) as usize + !is_class(r) as usize == rank) {
            let v = value(pair);
            for a in members(l) {
                single.extend(members(r).into_iter().map(|b| ((a.clone(), b), v)));
            }
        }
    }
    if !single.is_empty() {
        out.push(PosSubtable::Pair(single.into_iter().map(|((a, b), v)| {
            let record = kern_record(dirs.pair(project, &a, &b), v);
            (a, b, record, [0; 4])
        }).collect()));
    }
    if !sides[0].is_empty() {
        let mut values = Vec::with_capacity(sides[0].len() * (sides[1].len() + 1));
        for l in sides[0].keys() {
            values.push(Default::default());
            for r in sides[1].keys() {
                let pair = (l.to_string(), r.to_string());
                let v = if project.kerning_pairs.contains_key(&pair) { value(&pair) } else { 0 };
                values.push((kern_record(dirs.pair(project, l, r), v), [0; 4]));
            }
        }
        out.push(PosSubtable::PairClass { first: sides[0].values().copied().collect(), second: sides[1].values().copied().collect(), values });
    }
    Some((sets, out))
}

/// Positioning for a variable font: every number in the lookups below is an index into `table`,
/// which holds the default value and the row of the variation store that changes it.
#[derive(Default)]
pub struct Varied {
    lookups: BTreeMap<usize, PosLookup>,
    table: Vec<(i16, Option<u16>)>,
    seen: std::collections::HashMap<Vec<i16>, u16>,
    /// Per row, the difference from the default in each master.
    pub rows: Vec<Vec<f32>>,
    /// Edited or native kerning.
    kerning: Option<Kerning>,
}

impl Varied {
    /// `masters` are the ones that are not the default, in the order of the store's columns.
    pub fn new(project: &FontProject, gid: &BTreeMap<String, u16>, masters: &[String]) -> Self {
        let mut out = Varied { table: vec![(0, None)], ..Default::default() };
        out.seen.insert(vec![0; masters.len() + 1], 0);
        let model = &project.layout;
        for (i, l) in model.pos_lookups.iter().enumerate() {
            let per: Vec<Option<Vec<i16>>> = masters.iter().map(|m| Some(numbers(model.pos_masters.get(m)?.get(&i)?))).collect();
            if per.iter().all(Option::is_none) {
                continue;
            }
            let base = numbers(l);
            let codes: Vec<i16> = (0..base.len())
                .map(|n| {
                    let v = std::iter::once(base[n]).chain(per.iter().map(|p| p.as_ref().and_then(|p| p.get(n)).copied().unwrap_or(base[n])));
                    out.code(v.collect())
                })
                .collect();
            let mut coded = l.clone();
            set_numbers(&mut coded, codes);
            out.lookups.insert(i, coded);
        }
        if project.master_kerning.iter().any(|(m, k)| masters.contains(m) && !k.is_empty()) {
            out.kerning = kerning_by_class(project, &mut |pair| {
                let v = std::iter::once(project.kerning_pairs.get(pair).copied().unwrap_or(0)).chain(masters.iter().map(|m| project.kern_value(m, pair)));
                out.code(v.map(clamp16).collect())
            });
            if out.kerning.is_none() {
                out.kerning = Some(out.expanded_kerning(project, gid, masters));
            }
        }
        out
    }

    /// Kerning of overlapping classes, glyph by glyph.
    fn expanded_kerning(&mut self, project: &FontProject, gid: &BTreeMap<String, u16>, masters: &[String]) -> Kerning {
        let expand = |m: Option<&String>| {
            let mut pairs = project.kerning_pairs.clone();
            pairs.extend(m.and_then(|m| project.master_kerning.get(m)).into_iter().flatten().map(|(p, v)| (p.clone(), *v)));
            crate::ot_layout::expand_kerning(project, &pairs, gid)
        };
        let all: Vec<BTreeMap<u16, BTreeMap<u16, i16>>> = std::iter::once(None).chain(masters.iter().map(Some)).map(expand).collect();
        let keys: std::collections::BTreeSet<(u16, u16)> = all.iter().flat_map(|m| m.iter().flat_map(|(a, r)| r.keys().map(move |b| (*a, *b)))).collect();
        let names: BTreeMap<u16, &String> = gid.iter().map(|(n, g)| (*g, n)).collect();
        let dirs = crate::kern_groups::Directions::new(project);
        let rows = keys
            .into_iter()
            .map(|(a, b)| {
                let c = self.code(all.iter().map(|m| m.get(&a).and_then(|r| r.get(&b)).copied().unwrap_or(0)).collect());
                let record = kern_record(dirs.pair(project, names[&a], names[&b]), c);
                (names[&a].clone(), names[&b].clone(), record, [0; 4])
            })
            .collect();
        (LayoutModel::default(), vec![PosSubtable::Pair(rows)])
    }

    fn code(&mut self, v: Vec<i16>) -> i16 {
        if let Some(c) = self.seen.get(&v) {
            return *c as i16;
        }
        if self.table.len() >= 0xFFFF {
            return 0;
        }
        let row = v.iter().any(|x| *x != v[0]).then(|| {
            self.rows.push(v[1..].iter().map(|x| *x as f32 - v[0] as f32).collect());
            self.rows.len() as u16 - 1
        });
        self.table.push((v[0], row));
        let c = self.table.len() as u16 - 1;
        self.seen.insert(v, c);
        c as i16
    }
}

fn pos_subtable(imp: &mut Importer, off: usize, kind: usize, out: &mut Vec<PosSubtable>) {
    let d = imp.d;
    if off == 0 || off + 2 > d.len() {
        return;
    }
    let format = u16_at(d, off);
    match kind {
        1 => {
            let cov = coverage(d, off + u16_at(d, off + 2));
            let vf = u16_at(d, off + 4);
            let mut rows = Vec::new();
            for (i, &g) in cov.iter().enumerate() {
                let v = if format == 1 { read_val(imp, off + 6, vf, off) } else { read_val(imp, off + 8 + i * val_size(vf), vf, off) };
                if let Some(n) = imp.name(g) {
                    rows.push((n, v));
                }
            }
            out.push(PosSubtable::Single(rows));
        }
        2 => {
            let cov = coverage(d, off + u16_at(d, off + 2));
            let (vf1, vf2) = (u16_at(d, off + 4), u16_at(d, off + 6));
            let rs = val_size(vf1) + val_size(vf2);
            if format == 1 {
                let mut pairs = Vec::new();
                for (i, &g) in cov.iter().enumerate().take(count_at(d, off + 8, 2)) {
                    let set = off + u16_at(d, off + 10 + i * 2);
                    let n = count_at(d, set, 2 + rs);
                    for k in 0..if crate::gsub::spend(n * 24) { n } else { 0 } {
                        let rec = set + 2 + k * (2 + rs);
                        if let (Some(a), Some(b)) = (imp.name(g), imp.name(u16_at(d, rec) as u16)) {
                            pairs.push((a, b, read_val(imp, rec + 2, vf1, set), read_val(imp, rec + 2 + val_size(vf1), vf2, set)));
                        }
                    }
                }
                out.push(PosSubtable::Pair(pairs));
            } else if format == 2 {
                let cd1 = class_def(d, link(d, off, off + 8));
                let cd2 = class_def(d, link(d, off, off + 10));
                let (c1n, c2n) = (u16_at(d, off + 12), u16_at(d, off + 14));
                if fit(d, c1n * c2n, off + 16, rs) != c1n * c2n {
                    return;
                }
                let mut first = Vec::new();
                let mut values = Vec::new();
                let mut left: BTreeMap<usize, Vec<u16>> = BTreeMap::new();
                for &g in &cov {
                    left.entry(cd1.get(&g).copied().unwrap_or(0) as usize).or_default().push(g);
                }
                for (c1, glyphs) in left.into_iter().filter(|l| l.0 < c1n) {
                    first.push(imp.set(glyphs));
                    for c2 in 0..c2n {
                        let rec = off + 16 + (c1 * c2n + c2) * rs;
                        values.push((read_val(imp, rec, vf1, off), read_val(imp, rec + val_size(vf1), vf2, off)));
                    }
                }
                let mut right: BTreeMap<usize, Vec<u16>> = BTreeMap::new();
                for (&g, &c) in &cd2 {
                    right.entry(c as usize).or_default().push(g);
                }
                let second: Vec<u32> = (1..c2n).map(|c2| imp.set(right.remove(&c2).unwrap_or_default())).collect();
                if c2n > 0 {
                    out.push(PosSubtable::PairClass { first, second, values });
                }
            }
        }
        3 => {
            let cov = coverage(d, off + u16_at(d, off + 2));
            let mut rows = Vec::new();
            for (i, &g) in cov.iter().enumerate().take(count_at(d, off + 4, 4)) {
                let rec = off + 6 + i * 4;
                if let Some(n) = imp.name(g) {
                    rows.push((n, anchor(imp, off, u16_at(d, rec)), anchor(imp, off, u16_at(d, rec + 2))));
                }
            }
            out.push(PosSubtable::Cursive(rows));
        }
        4 | 6 => {
            let mark_cov = coverage(d, off + u16_at(d, off + 2));
            let base_cov = coverage(d, off + u16_at(d, off + 4));
            let classes = u16_at(d, off + 6);
            let marks = mark_array(imp, &mark_cov, off + u16_at(d, off + 8));
            let ba = off + u16_at(d, off + 10);
            let mut bases = Vec::new();
            let anchors = u16_at(d, ba) * classes;
            if fit(d, anchors, ba + 2, 2) != anchors {
                return;
            }
            for (i, &g) in base_cov.iter().enumerate().take(u16_at(d, ba)) {
                let row: Vec<Anchor> = (0..classes).map(|c| anchor(imp, ba, u16_at(d, ba + 2 + (i * classes + c) * 2))).collect();
                if let Some(n) = imp.name(g) {
                    bases.push((n, row));
                }
            }
            out.push(if kind == 4 { PosSubtable::MarkBase { marks, bases } } else { PosSubtable::MarkMark { marks, bases } });
        }
        5 => {
            let mark_cov = coverage(d, off + u16_at(d, off + 2));
            let lig_cov = coverage(d, off + u16_at(d, off + 4));
            let classes = u16_at(d, off + 6);
            let marks = mark_array(imp, &mark_cov, off + u16_at(d, off + 8));
            let la = off + u16_at(d, off + 10);
            let mut ligs = Vec::new();
            for (i, &g) in lig_cov.iter().enumerate().take(count_at(d, la, 2)) {
                let at = la + u16_at(d, la + 2 + i * 2);
                let anchors = u16_at(d, at) * classes;
                if fit(d, anchors, at + 2, 2) != anchors {
                    continue;
                }
                let comps: Vec<Vec<Anchor>> = (0..u16_at(d, at))
                    .map(|k| (0..classes).map(|c| anchor(imp, at, u16_at(d, at + 2 + (k * classes + c) * 2))).collect())
                    .collect();
                if let Some(n) = imp.name(g) {
                    ligs.push((n, comps));
                }
            }
            out.push(PosSubtable::MarkLig { marks, ligs });
        }
        7 | 8 => {
            let mut tmp = Vec::new();
            imp.context(off, kind == 8, format, &mut tmp);
            for st in tmp {
                if let Subtable::Chain(rule) = st {
                    out.push(PosSubtable::Chain(rule));
                }
            }
        }
        9 => {
            let real = u16_at(d, off + 2);
            if real != 9 {
                pos_subtable(imp, off + u32_at(d, off + 4), real, out);
            }
        }
        _ => {}
    }
}

/// [`import_gpos`] for a variable font: also the lookups that differ in the masters at `locs`.
pub fn import_gpos_varied(d: &[u8], store: &[u8], locs: &[(String, Vec<f32>)], names: &[String], model: &mut LayoutModel) {
    let start = model.sets.clone();
    import_gpos(d, names, model);
    for (master, loc) in locs {
        let Some(vary) = crate::gvar_import::VarStore::new(store, loc) else { continue };
        let mut m = LayoutModel { sets: start.clone(), ..Default::default() };
        read_gpos(d, names, &mut m, Some(vary));
        let differ: BTreeMap<usize, PosLookup> = m.pos_lookups.into_iter().enumerate().filter(|(i, l)| model.pos_lookups.get(*i) != Some(l)).collect();
        if !differ.is_empty() {
            model.pos_masters.insert(master.clone(), differ);
        }
    }
}

/// Read a binary `GPOS` table (`d` is the table's bytes) into `model`.
pub fn import_gpos(d: &[u8], names: &[String], model: &mut LayoutModel) {
    read_gpos(d, names, model, None);
}

fn read_gpos<'a>(d: &'a [u8], names: &'a [String], model: &mut LayoutModel, vary: Option<crate::gvar_import::VarStore<'a>>) {
    if d.len() < 10 || u16_at(d, 0) != 1 {
        return;
    }
    crate::gsub::start_table(d);
    let ll = u16_at(d, 8);
    let mut imp = Importer { d, names, sets: std::mem::take(&mut model.sets), interned: Default::default(), vary };
    let mut lookups = Vec::new();
    if ll != 0 {
        for i in 0..count_at(d, ll, 2) {
            let lo = ll + u16_at(d, ll + 2 + i * 2);
            let (raw, flag, n) = (u16_at(d, lo), u16_at(d, lo + 2) as u16, count_at(d, lo + 4, 2));
            let mut kind = raw;
            let mut subtables = Vec::new();
            for s in 0..n {
                let so = lo + u16_at(d, lo + 6 + s * 2);
                if raw == 9 {
                    kind = u16_at(d, so + 2);
                    pos_subtable(&mut imp, so + u32_at(d, so + 4), kind, &mut subtables);
                } else {
                    pos_subtable(&mut imp, so, raw, &mut subtables);
                }
            }
            let mark_set = if flag & 0x10 != 0 { Some(u16_at(d, lo + 6 + n * 2) as u16) } else { None };
            lookups.push(PosLookup { kind: if kind == 7 { 8 } else { kind as u16 }, flag, mark_set, kern: false, subtables });
        }
    }
    let (features, langsys) = read_features_scripts(d);
    for (tag, ids) in &features {
        if tag == "kern" {
            for &i in ids {
                if let Some(l) = lookups.get_mut(i as usize) {
                    l.kern = l.kind == 2;
                }
            }
        }
    }
    model.sets = imp.sets;
    model.pos_lookups = lookups;
    model.pos_features = features;
    model.pos_langsys = langsys;
}

// =============================================================================
// Writing
// =============================================================================

const LIMIT: usize = 58_000;

type Codes<'a> = Option<&'a Varied>;

fn val_format(codes: Codes, vals: impl Iterator<Item = Val>) -> usize {
    let mut f = 0;
    for v in vals {
        for (i, x) in v.iter().enumerate() {
            if *x != 0 {
                f |= 1 << i;
                if codes.is_some_and(|c| c.table[*x as u16 as usize].1.is_some()) {
                    f |= 0x10 << i;
                }
            }
        }
    }
    f
}

/// Device tables wanted by the values of one table: `(where the offset goes, store row)`.
type Fixups = Vec<(usize, u16)>;

fn put_val(b: &mut Vec<u8>, v: &Val, fmt: usize, codes: Codes, fix: &mut Fixups) {
    for (i, x) in v.iter().enumerate() {
        if fmt & (1 << i) != 0 {
            let x = codes.map_or(*x, |c| c.table[*x as u16 as usize].0);
            b.extend_from_slice(&x.to_be_bytes());
        }
    }
    for (i, x) in v.iter().enumerate() {
        if fmt & (0x10 << i) != 0 {
            if let Some(row) = codes.and_then(|c| c.table[*x as u16 as usize].1) {
                fix.push((b.len(), row));
            }
            p16(b, 0);
        }
    }
}

fn put_device(b: &mut Vec<u8>, row: u16) {
    p16(b, 0);
    p16(b, row as usize);
    p16(b, 0x8000);
}

/// Append the device tables and point the value records at them. `false` when they are out of reach.
fn put_devices(b: &mut Vec<u8>, fix: Fixups) -> bool {
    let mut at: BTreeMap<u16, usize> = BTreeMap::new();
    for (pos, row) in fix {
        let off = *at.entry(row).or_insert_with(|| {
            let o = b.len();
            put_device(b, row);
            o
        });
        if off > 0xFFFF {
            return false;
        }
        b[pos..pos + 2].copy_from_slice(&(off as u16).to_be_bytes());
    }
    true
}

fn put_anchor(b: &mut Vec<u8>, a: (i16, i16), codes: Codes) {
    let of = |v: i16| codes.map_or((v, None), |c| c.table[v as u16 as usize]);
    let (x, y) = (of(a.0), of(a.1));
    let varies = x.1.is_some() || y.1.is_some();
    p16(b, if varies { 3 } else { 1 });
    b.extend_from_slice(&x.0.to_be_bytes());
    b.extend_from_slice(&y.0.to_be_bytes());
    if varies {
        p16(b, if x.1.is_some() { 10 } else { 0 });
        p16(b, if y.1.is_some() { 10 + 6 * x.1.is_some() as usize } else { 0 });
        [x.1, y.1].into_iter().flatten().for_each(|row| put_device(b, row));
    }
}

fn class_def_bytes(mut entries: Vec<(u16, u16)>) -> Vec<u8> {
    entries.sort_unstable();
    let mut ranges: Vec<(u16, u16, u16)> = Vec::new();
    for (g, c) in entries {
        match ranges.last_mut() {
            Some(r) if r.2 == c && r.1 as u32 + 1 == g as u32 => r.1 = g,
            _ => ranges.push((g, g, c)),
        }
    }
    let mut b = Vec::new();
    p16(&mut b, 2);
    p16(&mut b, ranges.len());
    for (s, e, c) in ranges {
        p16(&mut b, s as usize);
        p16(&mut b, e as usize);
        p16(&mut b, c as usize);
    }
    b
}

/// Resolved, gid-sorted mark records plus the mark array bytes.
fn encode_marks(enc: &Encoder, marks: &[MarkRec], codes: Codes) -> (Vec<u16>, Vec<u8>, usize) {
    let mut m: BTreeMap<u16, (u16, (i16, i16))> = BTreeMap::new();
    for (n, c, a) in marks {
        if let Some(g) = enc.g(n) {
            m.entry(g).or_insert((*c, *a));
        }
    }
    let classes = m.values().map(|v| v.0 as usize + 1).max().unwrap_or(0);
    let mut b = Vec::new();
    p16(&mut b, m.len());
    let head = 2 + m.len() * 4;
    let mut tail = Vec::new();
    for (c, a) in m.values() {
        p16(&mut b, *c as usize);
        p16(&mut b, head + tail.len());
        put_anchor(&mut tail, *a, codes);
    }
    b.extend_from_slice(&tail);
    (m.keys().copied().collect(), b, classes)
}

/// An anchor matrix (`rows` x `classes`) as offsets followed by anchors; `head` is where the
/// offsets start, relative to the table the offsets count from.
fn anchor_matrix(rows: &[&Vec<Anchor>], classes: usize, head: usize, b: &mut Vec<u8>, codes: Codes) {
    let mut tail = Vec::new();
    let base = head + rows.len() * classes * 2;
    for row in rows {
        for c in 0..classes {
            match row.get(c).copied().flatten() {
                Some(a) => {
                    p16(b, base + tail.len());
                    put_anchor(&mut tail, a, codes);
                }
                None => p16(b, 0),
            }
        }
    }
    b.extend_from_slice(&tail);
}

/// Pair lists as format 1 subtables, split where 16-bit offsets would not reach.
fn encode_pairs(m: BTreeMap<u16, BTreeMap<u16, (Val, Val)>>, codes: Codes, out: &mut Vec<Vec<u8>>) {
    let vf1 = val_format(codes, m.values().flat_map(|s| s.values().map(|v| v.0)));
    let vf2 = val_format(codes, m.values().flat_map(|s| s.values().map(|v| v.1)));
    // Room for the device tables of a varying record too.
    let rs = 2 + val_size(vf1) + val_size(vf2) + 6 * ((vf1 | vf2) >> 4).count_ones() as usize;
    let all: Vec<(u16, BTreeMap<u16, (Val, Val)>)> = m.into_iter().collect();
    let mut start = 0;
    while start < all.len() {
        let (mut end, mut size) = (start, 16usize);
        while end < all.len() && (end == start || size + 6 + all[end].1.len() * rs < LIMIT) {
            size += 6 + all[end].1.len() * rs;
            end += 1;
        }
        let chunk = &all[start..end];
        let head = 10 + chunk.len() * 2;
        let mut body = Vec::new();
        let mut b = Vec::new();
        p16(&mut b, 1);
        let cov_at = b.len();
        p16(&mut b, 0);
        p16(&mut b, vf1);
        p16(&mut b, vf2);
        p16(&mut b, chunk.len());
        for (_, set) in chunk {
            p16(&mut b, head + body.len());
            let mut table = Vec::new();
                let mut fix = Vec::new();
                p16(&mut table, set.len());
            for (second, (v1, v2)) in set {
                p16(&mut table, *second as usize);
                put_val(&mut table, v1, vf1, codes, &mut fix);
                put_val(&mut table, v2, vf2, codes, &mut fix);
            }
            put_devices(&mut table, fix);
            body.extend_from_slice(&table);
        }
        b.extend_from_slice(&body);
        let cov_off = b.len();
        b[cov_at..cov_at + 2].copy_from_slice(&(cov_off as u16).to_be_bytes());
        b.extend_from_slice(&encode_coverage(&chunk.iter().map(|r| r.0).collect::<Vec<_>>()));
        if b.len() <= 0xFFFF {
            out.push(b);
        }
        start = end;
    }
}

fn encode_pos_subtable(enc: &Encoder, st: &PosSubtable, lookup_count: usize, codes: Codes, out: &mut Vec<Vec<u8>>) {
    // An anchor takes 6 bytes and its offset 2, or up to 24 when it varies.
    let per_anchor = if codes.is_some() { 24 } else { 8 };
    match st {
        PosSubtable::Single(rows) => {
            let mut m: BTreeMap<u16, Val> = BTreeMap::new();
            for (n, v) in rows {
                if let Some(g) = enc.g(n) {
                    m.entry(g).or_insert(*v);
                }
            }
            let all: Vec<(u16, Val)> = m.into_iter().collect();
            for chunk in all.chunks(if codes.is_some() { 1500 } else { 5000 }) {
                let vf = val_format(codes, chunk.iter().map(|r| r.1));
                let mut b = Vec::new();
                p16(&mut b, 2);
                p16(&mut b, 8 + chunk.len() * val_size(vf));
                p16(&mut b, vf);
                p16(&mut b, chunk.len());
                let mut fix = Vec::new();
                for (_, v) in chunk {
                    put_val(&mut b, v, vf, codes, &mut fix);
                }
                b.extend_from_slice(&encode_coverage(&chunk.iter().map(|r| r.0).collect::<Vec<_>>()));
                put_devices(&mut b, fix);
                out.push(b);
            }
        }
        PosSubtable::Pair(pairs) => {
            let mut m: BTreeMap<u16, BTreeMap<u16, (Val, Val)>> = BTreeMap::new();
            for (a, b, v1, v2) in pairs {
                if let (Some(a), Some(b)) = (enc.g(a), enc.g(b)) {
                    m.entry(a).or_default().entry(b).or_insert((*v1, *v2));
                }
            }
            encode_pairs(m, codes, out);
        }
        PosSubtable::PairClass { first, second, values } => {
            let cols = second.len() + 1;
            let mut taken = std::collections::BTreeSet::new();
            let mut rows: Vec<(Vec<u16>, &[(Val, Val)])> = Vec::new();
            for (ri, &id) in first.iter().enumerate() {
                let Some(cells) = values.get(ri * cols..(ri + 1) * cols) else { break };
                let gids: Vec<u16> = enc.set_gids(id).into_iter().filter(|g| taken.insert(*g)).collect();
                if !gids.is_empty() {
                    rows.push((gids, cells));
                }
            }
            let mut cd2 = Vec::new();
            let mut seen2 = std::collections::BTreeSet::new();
            for (ci, &id) in second.iter().enumerate() {
                for g in enc.set_gids(id) {
                    if seen2.insert(g) {
                        cd2.push((g, ci as u16 + 1));
                    }
                }
            }
            let cd2_bytes = class_def_bytes(cd2);
            let vf1 = val_format(codes, values.iter().map(|v| v.0));
            let vf2 = val_format(codes, values.iter().map(|v| v.1));
            let rs = val_size(vf1) + val_size(vf2);
            if rs == 0 {
                return;
            }
            let build = |chunk: &[(Vec<u16>, &[(Val, Val)])]| -> Option<Vec<u8>> {
                let mut cov: Vec<u16> = chunk.iter().flat_map(|r| r.0.iter().copied()).collect();
                cov.sort_unstable();
                let cd1: Vec<(u16, u16)> =
                    chunk.iter().enumerate().flat_map(|(i, r)| r.0.iter().map(move |&g| (g, i as u16 + 1))).collect();
                let cd1_bytes = class_def_bytes(cd1);
                let cov_bytes = encode_coverage(&cov);
                let recs = (chunk.len() + 1) * cols * rs;
                let mut b = Vec::new();
                p16(&mut b, 2);
                p16(&mut b, 16 + recs);
                p16(&mut b, vf1);
                p16(&mut b, vf2);
                p16(&mut b, 16 + recs + cov_bytes.len());
                p16(&mut b, 16 + recs + cov_bytes.len() + cd1_bytes.len());
                p16(&mut b, chunk.len() + 1);
                p16(&mut b, cols);
                b.resize(16 + cols * rs, 0); // class 0 row: no glyph of this subtable uses it
                let mut fix = Vec::new();
                for (_, cells) in chunk {
                    for (v1, v2) in cells.iter() {
                        put_val(&mut b, v1, vf1, codes, &mut fix);
                        put_val(&mut b, v2, vf2, codes, &mut fix);
                    }
                }
                b.extend_from_slice(&cov_bytes);
                b.extend_from_slice(&cd1_bytes);
                b.extend_from_slice(&cd2_bytes);
                (16 + recs + cov_bytes.len() + cd1_bytes.len() <= 0xFFFF && put_devices(&mut b, fix)).then_some(b)
            };
            // Split where 16-bit offsets would not reach.
            let per_chunk = ((LIMIT.saturating_sub(cd2_bytes.len() + 2000)) / (cols * rs)).saturating_sub(1).max(1);
            let mut todo: Vec<&[(Vec<u16>, &[(Val, Val)])]> = rows.chunks(per_chunk).rev().collect();
            while let Some(chunk) = todo.pop() {
                match build(chunk) {
                    Some(b) => out.push(b),
                    None if chunk.len() > 1 => {
                        let (a, b) = chunk.split_at(chunk.len() / 2);
                        todo.extend([b, a]);
                    }
                    None => {}
                }
            }
        }
        PosSubtable::Cursive(rows) => {
            let mut m: BTreeMap<u16, (Anchor, Anchor)> = BTreeMap::new();
            for (n, a, b) in rows {
                if let Some(g) = enc.g(n) {
                    m.entry(g).or_insert((*a, *b));
                }
            }
            if m.is_empty() {
                return;
            }
            let head = 6 + m.len() * 4;
            let mut tail = Vec::new();
            let mut b = Vec::new();
            p16(&mut b, 1);
            let cov_at = b.len();
            p16(&mut b, 0);
            p16(&mut b, m.len());
            for (entry, exit) in m.values() {
                for a in [entry, exit] {
                    match a {
                        Some(a) => {
                            p16(&mut b, head + tail.len());
                            put_anchor(&mut tail, *a, codes);
                        }
                        None => p16(&mut b, 0),
                    }
                }
            }
            b.extend_from_slice(&tail);
            let cov_off = b.len();
            b[cov_at..cov_at + 2].copy_from_slice(&(cov_off as u16).to_be_bytes());
            b.extend_from_slice(&encode_coverage(&m.keys().copied().collect::<Vec<_>>()));
            if cov_off <= 0xFFFF {
                out.push(b);
            }
        }
        PosSubtable::MarkBase { marks, bases } | PosSubtable::MarkMark { marks, bases } => {
            let (mark_gids, mark_bytes, mark_classes) = encode_marks(enc, marks, codes);
            let mut m: BTreeMap<u16, &Vec<Anchor>> = BTreeMap::new();
            for (n, row) in bases {
                if let Some(g) = enc.g(n) {
                    m.entry(g).or_insert(row);
                }
            }
            let classes = mark_classes.max(m.values().map(|r| r.len()).max().unwrap_or(0));
            if mark_gids.is_empty() || m.is_empty() || classes == 0 {
                return;
            }
            let mark_cov = encode_coverage(&mark_gids);
            let all: Vec<(u16, &Vec<Anchor>)> = m.into_iter().collect();
            let fixed = 12 + mark_bytes.len() + mark_cov.len() + 64;
            let per_chunk = (LIMIT.saturating_sub(fixed) / (classes * per_anchor + 2)).max(1);
            for chunk in all.chunks(per_chunk) {
                let mut base_arr = Vec::new();
                p16(&mut base_arr, chunk.len());
                anchor_matrix(&chunk.iter().map(|r| r.1).collect::<Vec<_>>(), classes, 2, &mut base_arr, codes);
                let base_cov = encode_coverage(&chunk.iter().map(|r| r.0).collect::<Vec<_>>());
                let mut b = Vec::new();
                p16(&mut b, 1);
                p16(&mut b, 12 + mark_bytes.len() + base_arr.len());
                p16(&mut b, 12 + mark_bytes.len() + base_arr.len() + mark_cov.len());
                p16(&mut b, classes);
                p16(&mut b, 12);
                p16(&mut b, 12 + mark_bytes.len());
                b.extend_from_slice(&mark_bytes);
                b.extend_from_slice(&base_arr);
                b.extend_from_slice(&mark_cov);
                b.extend_from_slice(&base_cov);
                if 12 + mark_bytes.len() + base_arr.len() + mark_cov.len() <= 0xFFFF {
                    out.push(b);
                }
            }
        }
        PosSubtable::MarkLig { marks, ligs } => {
            let (mark_gids, mark_bytes, mark_classes) = encode_marks(enc, marks, codes);
            let mut m: BTreeMap<u16, &Vec<Vec<Anchor>>> = BTreeMap::new();
            for (n, comps) in ligs {
                if let Some(g) = enc.g(n) {
                    m.entry(g).or_insert(comps);
                }
            }
            let classes = mark_classes.max(m.values().flat_map(|c| c.iter().map(|r| r.len())).max().unwrap_or(0));
            if mark_gids.is_empty() || m.is_empty() || classes == 0 {
                return;
            }
            let mark_cov = encode_coverage(&mark_gids);
            let all: Vec<(u16, &Vec<Vec<Anchor>>)> = m.into_iter().collect();
            let fixed = 12 + mark_bytes.len() + mark_cov.len() + 64;
            let mut start = 0;
            while start < all.len() {
                let (mut end, mut size) = (start, fixed);
                while end < all.len() && (end == start || size + 4 + all[end].1.len() * classes * per_anchor < LIMIT) {
                    size += 4 + all[end].1.len() * classes * per_anchor;
                    end += 1;
                }
                let chunk = &all[start..end];
                let mut lig_arr = Vec::new();
                let mut body = Vec::new();
                let head = 2 + chunk.len() * 2;
                p16(&mut lig_arr, chunk.len());
                for (_, comps) in chunk {
                    p16(&mut lig_arr, head + body.len());
                    let mut at = Vec::new();
                    p16(&mut at, comps.len());
                    anchor_matrix(&comps.iter().collect::<Vec<_>>(), classes, 2, &mut at, codes);
                    body.extend_from_slice(&at);
                }
                lig_arr.extend_from_slice(&body);
                let lig_cov = encode_coverage(&chunk.iter().map(|r| r.0).collect::<Vec<_>>());
                let mut b = Vec::new();
                p16(&mut b, 1);
                p16(&mut b, 12 + mark_bytes.len() + lig_arr.len());
                p16(&mut b, 12 + mark_bytes.len() + lig_arr.len() + mark_cov.len());
                p16(&mut b, classes);
                p16(&mut b, 12);
                p16(&mut b, 12 + mark_bytes.len());
                b.extend_from_slice(&mark_bytes);
                b.extend_from_slice(&lig_arr);
                b.extend_from_slice(&mark_cov);
                b.extend_from_slice(&lig_cov);
                if 12 + mark_bytes.len() + lig_arr.len() + mark_cov.len() <= 0xFFFF {
                    out.push(b);
                }
                start = end;
            }
        }
        PosSubtable::Chain(rule) => out.extend(enc.chain_bytes(rule, lookup_count)),
    }
}

/// The project's kerning as pair subtables, varying where the masters differ.
pub(crate) fn kern_subtables(project: &FontProject, gid: &BTreeMap<String, u16>, codes: Codes) -> Vec<Vec<u8>> {
    let varied = codes.and_then(|c| c.kerning.as_ref());
    let own = if varied.is_none() { kerning_by_class(project, &mut |p| clamp16(project.kerning_pairs.get(p).copied().unwrap_or(0))) } else { None };
    let Some((model, tables)) = varied.or(own.as_ref()) else {
        return crate::ot_layout::kern_pair_subtables(project, gid);
    };
    let enc = Encoder { model, gid };
    let mut out = Vec::new();
    for st in tables {
        encode_pos_subtable(&enc, st, 0, varied.and(codes), &mut out);
    }
    out
}

/// Compile the structured positioning of an imported font to a binary `GPOS` table.
pub fn encode_gpos_model(project: &FontProject, gid: &BTreeMap<String, u16>, codes: Codes) -> Option<Vec<u8>> {
    let model = &project.layout;
    if !model.has_gpos() {
        return None;
    }
    let enc = Encoder { model, gid };
    let kern_edited = kern_hash(project) != model.kern_hash;
    let mut features = model.pos_features.clone();
    let mut langsys = model.pos_langsys.clone();
    let mut kern_written = false;
    let mut lookups: Vec<(u16, u16, Option<u16>, Vec<Vec<u8>>)> = Vec::new();
    let count = model.pos_lookups.len();
    for (i, l) in model.pos_lookups.iter().enumerate() {
        let mut subs = Vec::new();
        if l.kern && kern_edited {
            if !kern_written {
                subs = kern_subtables(project, gid, codes);
                kern_written = true;
            }
        } else {
            let coded = codes.and_then(|c| c.lookups.get(&i));
            for st in &coded.unwrap_or(l).subtables {
                encode_pos_subtable(&enc, st, count, coded.and(codes), &mut subs);
            }
        }
        lookups.push((l.kind.max(1), l.flag, l.mark_set, subs));
    }
    if kern_edited && !kern_written {
        // The font had no kerning lookup: add one, and a `kern` feature in every language system.
        let subs = kern_subtables(project, gid, codes);
        if !subs.is_empty() {
            lookups.push((2, 0, None, subs));
            let li = lookups.len() as u16 - 1;
            let old = features.len();
            features.iter_mut().filter(|f| f.0 == "kern").for_each(|f| f.1.push(li));
            features.push(("kern".into(), vec![li]));
            let fi = old as u16;
            if langsys.is_empty() {
                langsys.push(LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: Vec::new() });
            }
            for ls in &mut langsys {
                // A language system that already has `kern` got the lookup above.
                if !ls.features.iter().any(|&f| features[f as usize].0 == "kern") {
                    ls.features.push(fi);
                }
            }
        }
    }
    assemble_table(lookups, 9, &features, &langsys, &BTreeMap::new())
}

// =============================================================================
// Text form for the project file
// =============================================================================

fn ints(v: &Val) -> String {
    format!("{} {} {} {}", v[0], v[1], v[2], v[3])
}

fn anchor_text(a: &Anchor) -> String {
    match a {
        Some((x, y)) => format!("{},{}", x, y),
        None => "-".into(),
    }
}

fn marks_text(marks: &[MarkRec]) -> String {
    marks.iter().map(|(n, c, a)| format!("{} {} {},{}", n, c, a.0, a.1)).collect::<Vec<_>>().join(" ")
}

fn id_text(v: &[u32]) -> String {
    v.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ")
}

pub(crate) fn to_text(m: &LayoutModel, s: &mut String) {
    if !m.has_gpos() {
        return;
    }
    s.push_str(&format!("kh {}\n", m.kern_hash));
    for (tag, l) in &m.pos_features {
        s.push_str(&format!("pft {} {}\n", tag.replace(' ', "_"), l.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ")));
    }
    for ls in &m.pos_langsys {
        s.push_str(&format!(
            "pls {} {} {} {}\n",
            ls.script.replace(' ', "_"),
            ls.lang.replace(' ', "_"),
            ls.required.map(|r| r.to_string()).unwrap_or_else(|| "-".into()),
            ls.features.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ")
        ));
    }
    m.pos_lookups.iter().for_each(|l| lookup_text(l, s));
    // The lookups of other masters: each is followed by a line saying where it belongs.
    for (master, lookups) in &m.pos_masters {
        for (i, l) in lookups {
            lookup_text(l, s);
            s.push_str(&format!("pm {} {}\n", i, master));
        }
    }
}

fn lookup_text(l: &PosLookup, s: &mut String) {
    {
        s.push_str(&format!(
            "plk {} {} {} {}\n",
            l.kind,
            l.flag,
            l.mark_set.map(|r| r.to_string()).unwrap_or_else(|| "-".into()),
            l.kern as u8
        ));
        for st in &l.subtables {
            match st {
                PosSubtable::Single(rows) => {
                    s.push_str("ps");
                    for (n, v) in rows {
                        s.push_str(&format!(" {} {}", n, ints(v)));
                    }
                }
                PosSubtable::Pair(pairs) => {
                    s.push_str("pp");
                    for (a, b, v1, v2) in pairs {
                        s.push_str(&format!(" {} {} {} {}", a, b, ints(v1), ints(v2)));
                    }
                }
                PosSubtable::PairClass { first, second, values } => {
                    s.push_str(&format!("pc {} ; {} ;", id_text(first), id_text(second)));
                    for (v1, v2) in values {
                        s.push_str(&format!(" {} {}", ints(v1), ints(v2)));
                    }
                }
                PosSubtable::Cursive(rows) => {
                    s.push_str("pu");
                    for (n, a, b) in rows {
                        s.push_str(&format!(" {} {} {}", n, anchor_text(a), anchor_text(b)));
                    }
                }
                PosSubtable::MarkBase { marks, bases } | PosSubtable::MarkMark { marks, bases } => {
                    s.push_str(if matches!(st, PosSubtable::MarkBase { .. }) { "pb " } else { "pk " });
                    s.push_str(&marks_text(marks));
                    s.push_str(" ;");
                    for (n, row) in bases {
                        s.push_str(&format!(" {} {} |", n, row.iter().map(anchor_text).collect::<Vec<_>>().join(" ")));
                    }
                }
                PosSubtable::MarkLig { marks, ligs } => {
                    s.push_str("pg ");
                    s.push_str(&marks_text(marks));
                    s.push_str(" ;");
                    for (n, comps) in ligs {
                        let rows: Vec<String> = comps.iter().map(|r| r.iter().map(anchor_text).collect::<Vec<_>>().join(" ")).collect();
                        s.push_str(&format!(" {} {} |", n, rows.join(" / ")));
                    }
                }
                PosSubtable::Chain(r) => {
                    let acts: Vec<String> = r.actions.iter().map(|(a, b)| format!("{}:{}", a, b)).collect();
                    s.push_str(&format!("pq {} ; {} ; {} ; {}", id_text(&r.back), id_text(&r.input), id_text(&r.look), acts.join(" ")));
                }
            }
            s.push('\n');
        }
    }
}

fn parse_val(t: &[&str]) -> Val {
    let mut v = [0i16; 4];
    for (i, slot) in v.iter_mut().enumerate() {
        *slot = t.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
    }
    v
}

fn parse_anchor(t: &str) -> Anchor {
    let (x, y) = t.split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

fn parse_marks(t: &[&str]) -> Vec<MarkRec> {
    t.chunks(3)
        .filter(|c| c.len() == 3)
        .filter_map(|c| Some((c[0].to_string(), c[1].parse().ok()?, parse_anchor(c[2])?)))
        .collect()
}

/// Parse one line of the positioning text form. Returns `false` when `head` is not one of its records.
pub(crate) fn parse_line(m: &mut LayoutModel, head: &str, rest: &[&str]) -> bool {
    let nums = |t: &[&str]| -> Vec<u32> { t.iter().filter_map(|s| s.parse().ok()).collect() };
    match head {
        "kh" => m.kern_hash = rest.first().and_then(|s| s.parse().ok()).unwrap_or(0),
        "pft" if !rest.is_empty() => {
            m.pos_features.push((rest[0].replace('_', " "), nums(&rest[1..]).into_iter().map(|v| v as u16).collect()))
        }
        "pls" if rest.len() >= 3 => m.pos_langsys.push(LangSys {
            script: rest[0].replace('_', " "),
            lang: rest[1].replace('_', " "),
            required: rest[2].parse().ok(),
            features: nums(&rest[3..]).into_iter().map(|v| v as u16).collect(),
        }),
        "plk" if rest.len() == 4 => m.pos_lookups.push(PosLookup {
            kind: rest[0].parse().unwrap_or(1),
            flag: rest[1].parse().unwrap_or(0),
            mark_set: rest[2].parse().ok(),
            kern: rest[3] == "1",
            subtables: Vec::new(),
        }),
        "pm" if rest.len() >= 2 => {
            if let (Some(l), Ok(i)) = (m.pos_lookups.pop(), rest[0].parse()) {
                m.pos_masters.entry(rest[1..].join(" ")).or_default().insert(i, l);
            }
        }
        "ps" | "pp" | "pc" | "pu" | "pb" | "pk" | "pg" | "pq" => {
            let Some(lk) = m.pos_lookups.last_mut() else { return true };
            let parts: Vec<&[&str]> = rest.split(|s| *s == ";").collect();
            let st = match head {
                "ps" => PosSubtable::Single(rest.chunks(5).filter(|c| c.len() == 5).map(|c| (c[0].to_string(), parse_val(&c[1..]))).collect()),
                "pp" => PosSubtable::Pair(
                    rest.chunks(10)
                        .filter(|c| c.len() == 10)
                        .map(|c| (c[0].to_string(), c[1].to_string(), parse_val(&c[2..6]), parse_val(&c[6..])))
                        .collect(),
                ),
                "pc" if parts.len() == 3 => PosSubtable::PairClass {
                    first: nums(parts[0]),
                    second: nums(parts[1]),
                    values: parts[2].chunks(8).filter(|c| c.len() == 8).map(|c| (parse_val(&c[..4]), parse_val(&c[4..]))).collect(),
                },
                "pu" => PosSubtable::Cursive(
                    rest.chunks(3).filter(|c| c.len() == 3).map(|c| (c[0].to_string(), parse_anchor(c[1]), parse_anchor(c[2]))).collect(),
                ),
                "pb" | "pk" if parts.len() == 2 => {
                    let marks = parse_marks(parts[0]);
                    let bases = parts[1]
                        .split(|s| *s == "|")
                        .filter(|g| !g.is_empty())
                        .map(|g| (g[0].to_string(), g[1..].iter().map(|a| parse_anchor(a)).collect()))
                        .collect();
                    if head == "pb" {
                        PosSubtable::MarkBase { marks, bases }
                    } else {
                        PosSubtable::MarkMark { marks, bases }
                    }
                }
                "pg" if parts.len() == 2 => PosSubtable::MarkLig {
                    marks: parse_marks(parts[0]),
                    ligs: parts[1]
                        .split(|s| *s == "|")
                        .filter(|g| !g.is_empty())
                        .map(|g| (g[0].to_string(), g[1..].split(|s| *s == "/").map(|r| r.iter().map(|a| parse_anchor(a)).collect()).collect()))
                        .collect(),
                },
                "pq" if parts.len() == 4 => PosSubtable::Chain(ChainRule {
                    back: nums(parts[0]),
                    input: nums(parts[1]),
                    look: nums(parts[2]),
                    actions: parts[3]
                        .iter()
                        .filter_map(|a| a.split_once(':'))
                        .filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
                        .collect(),
                }),
                _ => return true,
            };
            lk.subtables.push(st);
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gsub::{layout_from_text, layout_to_text};

    fn sample() -> (FontProject, BTreeMap<String, u16>, Vec<String>) {
        let names: Vec<String> = [".notdef", "A", "V", "T", "o", "acute", "grave", "f_i", "beh", "alef"].iter().map(|s| s.to_string()).collect();
        let gid: BTreeMap<String, u16> = names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        let s = |v: &[&str]| -> Vec<String> { v.iter().map(|x| x.to_string()).collect() };
        let mut p = FontProject::new("T");
        p.kerning_pairs.clear();
        p.kerning_classes.clear();
        let m = &mut p.layout;
        m.sets = vec![s(&["A"]), s(&["V", "T"]), s(&["o"]), s(&["acute", "grave"])];
        let marks: Vec<MarkRec> = vec![("acute".into(), 0, (10, 500)), ("grave".into(), 1, (-10, 480))];
        m.pos_lookups = vec![
            PosLookup { kind: 1, flag: 0, mark_set: None, kern: false, subtables: vec![PosSubtable::Single(vec![("A".into(), [5, 0, 10, 0])])] },
            PosLookup {
                kind: 2,
                flag: 0,
                mark_set: None,
                kern: true,
                subtables: vec![
                    PosSubtable::Pair(vec![("A".into(), "V".into(), [0, 0, -80, 0], [0; 4])]),
                    PosSubtable::PairClass { first: vec![1], second: vec![0, 2], values: vec![([0; 4], [0; 4]), ([0, 0, -60, 0], [0; 4]), ([0, 0, -90, 0], [0; 4])] },
                ],
            },
            PosLookup { kind: 3, flag: 1, mark_set: None, kern: false, subtables: vec![PosSubtable::Cursive(vec![("beh".into(), Some((0, 0)), Some((400, 20))), ("alef".into(), None, Some((200, 0)))])] },
            PosLookup {
                kind: 4,
                flag: 0,
                mark_set: None,
                kern: false,
                subtables: vec![PosSubtable::MarkBase { marks: marks.clone(), bases: vec![("A".into(), vec![Some((300, 700)), None]), ("o".into(), vec![Some((250, 520)), Some((240, 510))])] }],
            },
            PosLookup {
                kind: 5,
                flag: 0,
                mark_set: None,
                kern: false,
                subtables: vec![PosSubtable::MarkLig { marks: marks.clone(), ligs: vec![("f_i".into(), vec![vec![Some((100, 700)), None], vec![None, Some((400, 690))]])] }],
            },
            PosLookup { kind: 6, flag: 16, mark_set: Some(0), kern: false, subtables: vec![PosSubtable::MarkMark { marks, bases: vec![("acute".into(), vec![Some((10, 700)), Some((0, 690))])] }] },
            PosLookup { kind: 8, flag: 0, mark_set: None, kern: false, subtables: vec![PosSubtable::Chain(ChainRule { back: vec![0], input: vec![1], look: vec![2], actions: vec![(0, 0)] })] },
        ];
        m.pos_features = vec![("curs".into(), vec![2]), ("kern".into(), vec![0, 1, 6]), ("mark".into(), vec![3, 4]), ("mkmk".into(), vec![5])];
        m.pos_langsys = vec![LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: vec![0, 1, 2, 3] }];
        p.kerning_pairs.insert(("A".into(), "V".into()), -80);
        p.layout.kern_hash = kern_hash(&p);
        (p, gid, names)
    }

    #[test]
    fn every_positioning_type_survives_compile_and_import() {
        let (p, gid, names) = sample();
        let gpos = encode_gpos_model(&p, &gid, None).expect("gpos");
        let mut back = LayoutModel::default();
        import_gpos(&gpos, &names, &mut back);
        assert_eq!(back.pos_features, p.layout.pos_features);
        assert_eq!(back.pos_langsys, p.layout.pos_langsys);
        assert_eq!(back.pos_lookups.len(), 7);
        let sets = |m: &LayoutModel, v: &[u32]| -> Vec<Vec<String>> { v.iter().map(|&i| m.sets[i as usize].clone()).collect() };
        for (a, b) in p.layout.pos_lookups.iter().zip(&back.pos_lookups) {
            assert_eq!((a.kind, a.flag, a.mark_set, a.kern, a.subtables.len()), (b.kind, b.flag, b.mark_set, b.kern, b.subtables.len()));
            for (x, y) in a.subtables.iter().zip(&b.subtables) {
                match (x, y) {
                    (PosSubtable::PairClass { first: f1, second: s1, values: v1 }, PosSubtable::PairClass { first: f2, second: s2, values: v2 }) => {
                        assert_eq!(sets(&p.layout, f1), sets(&back, f2));
                        assert_eq!(sets(&p.layout, s1), sets(&back, s2));
                        assert_eq!(v1, v2);
                    }
                    (PosSubtable::Chain(r1), PosSubtable::Chain(r2)) => {
                        assert_eq!(sets(&p.layout, &r1.input), sets(&back, &r2.input));
                        assert_eq!(r1.actions, r2.actions);
                    }
                    _ => assert_eq!(x, y),
                }
            }
        }
    }

    #[test]
    fn text_form_round_trips_and_edited_kerning_replaces_the_imported_pairs() {
        let (mut p, gid, names) = sample();
        assert_eq!(layout_from_text(&layout_to_text(&p.layout)), p.layout);
        p.kerning_pairs.insert(("A".into(), "T".into()), -33);
        let gpos = encode_gpos_model(&p, &gid, None).expect("gpos");
        let mut back = LayoutModel::default();
        import_gpos(&gpos, &names, &mut back);
        assert_eq!(back.pos_lookups.len(), 7, "lookup indices must stay stable");
        let PosSubtable::Pair(pairs) = &back.pos_lookups[1].subtables[0] else { panic!("pair subtable") };
        let mut got: Vec<(&str, &str, i16)> = pairs.iter().map(|(a, b, v, _)| (a.as_str(), b.as_str(), v[2])).collect();
        got.sort();
        assert_eq!(got, vec![("A", "T", -33), ("A", "V", -80)]);
        assert!(matches!(back.pos_lookups[3].subtables[0], PosSubtable::MarkBase { .. }), "marks are kept");
    }

    /// A 32-byte `GPOS` 1.0 with only a DFLT script record: no features, no lookups.
    fn empty_dflt_gpos() -> Vec<u8> {
        vec![
            0x00, 0x01, 0x00, 0x00, // version 1.0
            0x00, 0x0A, // ScriptList at 10
            0x00, 0x1C, // FeatureList at 28
            0x00, 0x1E, // LookupList at 30
            0x00, 0x01, // ScriptList: one script
            b'D', b'F', b'L', b'T', 0x00, 0x08, // record -> script table at 18
            0x00, 0x04, 0x00, 0x00, // script table: default LangSys at 22, no named ones
            0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, // default LangSys: no required feature, no features
            0x00, 0x00, // FeatureList: empty
            0x00, 0x00, // LookupList: empty
        ]
    }

    #[test]
    fn imported_empty_gpos_is_exported_byte_for_byte() {
        let names: Vec<String> = [".notdef", "A"].iter().map(|s| s.to_string()).collect();
        let gid: BTreeMap<String, u16> = names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        let src = empty_dflt_gpos();
        let mut model = LayoutModel::default();
        import_gpos(&src, &names, &mut model);
        assert!(model.has_gpos(), "a GPOS with only script records is still a GPOS");
        assert_eq!(model.pos_langsys, vec![LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: Vec::new() }]);
        let mut p = FontProject::new("T");
        p.kerning_pairs.clear();
        p.kerning_classes.clear();
        p.layout = model;
        p.layout.kern_hash = kern_hash(&p);
        let out = encode_gpos_model(&p, &gid, None).expect("the imported GPOS table is written back");
        assert_eq!(out, src);
    }

    #[test]
    fn script_records_without_lookups_survive_the_text_form() {
        let mut m = LayoutModel::default();
        m.pos_langsys = vec![LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: Vec::new() }];
        let text = layout_to_text(&m);
        assert!(text.contains("pls DFLT dflt -"), "{text}");
        assert_eq!(layout_from_text(&text), m);
    }
}
