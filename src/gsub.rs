//! Structured OpenType substitution model (`GSUB`) with the `GDEF` classes it depends on.
//!
//! A font's `GSUB` is read into glyph-name based rules, so it survives glyph reordering,
//! editing and the `.gforge` project file, and is compiled back to a binary table on export.
//!
//! Covered: Single (1), Multiple (2), Alternate (3), Ligature (4), Context (5) and Chaining
//! Context (6) in all three formats, Extension (7) and Reverse Chaining (8); lookup flags and
//! mark filtering sets; scripts, language systems and required features.
//! Context formats 1 and 2 are stored as coverage rules (format 3), which match the same input.
//!
//! Not kept: feature parameters (stylistic-set names, `size`) and feature variations.

use std::collections::{BTreeMap, HashMap};

/// One contextual rule: every position is a glyph set (an index into [`LayoutModel::sets`]).
/// `back` is stored closest glyph first, as in the font.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChainRule {
    pub back: Vec<u32>,
    pub input: Vec<u32>,
    pub look: Vec<u32>,
    /// `(input position, lookup index)` applied when the rule matches.
    pub actions: Vec<(u16, u16)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Subtable {
    Single(Vec<(String, String)>),
    Multiple(Vec<(String, Vec<String>)>),
    Alternate(Vec<(String, Vec<String>)>),
    /// `(components, ligature)`; order is the match order for a shared first glyph.
    Ligature(Vec<(Vec<String>, String)>),
    Chain(ChainRule),
    Reverse { back: Vec<u32>, look: Vec<u32>, map: Vec<(String, String)> },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lookup {
    /// OpenType lookup type written on export (5 is stored as 6).
    pub kind: u16,
    pub flag: u16,
    pub mark_set: Option<u16>,
    pub subtables: Vec<Subtable>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LangSys {
    pub script: String,
    /// `dflt` for the script's default language system.
    pub lang: String,
    pub required: Option<u16>,
    pub features: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayoutModel {
    pub sets: Vec<Vec<String>>,
    pub lookups: Vec<Lookup>,
    pub features: Vec<(String, Vec<u16>)>,
    pub langsys: Vec<LangSys>,
    /// `GDEF` glyph class: 1 base, 2 ligature, 3 mark, 4 component.
    pub glyph_class: BTreeMap<String, u16>,
    pub mark_attach: BTreeMap<String, u16>,
    pub mark_sets: Vec<Vec<String>>,
    /// Positioning (`GPOS`), see [`crate::gpos`].
    pub pos_lookups: Vec<crate::gpos::PosLookup>,
    pub pos_features: Vec<(String, Vec<u16>)>,
    pub pos_langsys: Vec<LangSys>,
    /// Positioning lookups that differ in another master: master -> lookup index -> lookup.
    pub pos_masters: BTreeMap<String, BTreeMap<usize, crate::gpos::PosLookup>>,
    /// Fingerprint of the project's kerning when the font was imported.
    pub kern_hash: u64,
    /// What applications show for a stylistic set or character variant: `ss01` -> "Open digits".
    pub set_names: BTreeMap<String, String>,
}

impl LayoutModel {
    /// An imported `GPOS` with no lookups and no features (only script records) still counts,
    /// so it is written back instead of being dropped.
    pub fn has_gpos(&self) -> bool {
        (!self.pos_lookups.is_empty() && !self.pos_features.is_empty()) || !self.pos_langsys.is_empty()
    }

    /// The `name` table entries of the set names, in a range nothing else uses.
    pub fn name_records(&self) -> Vec<(u16, String)> {
        self.set_names.values().enumerate().map(|(i, n)| (1000 + i as u16, n.clone())).collect()
    }

    pub fn has_gsub(&self) -> bool {
        !self.lookups.is_empty() && !self.features.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.lookups.is_empty() && self.pos_lookups.is_empty() && self.glyph_class.is_empty() && self.mark_sets.is_empty()
    }

    /// Number of substitution rules, for status lines.
    pub fn rule_count(&self) -> usize {
        self.lookups
            .iter()
            .flat_map(|l| l.subtables.iter())
            .map(|s| match s {
                Subtable::Single(v) => v.len(),
                Subtable::Multiple(v) | Subtable::Alternate(v) => v.len(),
                Subtable::Ligature(v) => v.len(),
                Subtable::Chain(_) => 1,
                Subtable::Reverse { map, .. } => map.len(),
            })
            .sum()
    }
}

// =============================================================================
// Reading
// =============================================================================

pub(crate) fn u16_at(d: &[u8], off: usize) -> usize {
    if off + 2 > d.len() {
        return 0;
    }
    u16::from_be_bytes([d[off], d[off + 1]]) as usize
}

pub(crate) fn u32_at(d: &[u8], off: usize) -> usize {
    if off + 4 > d.len() {
        return 0;
    }
    u32::from_be_bytes([d[off], d[off + 1], d[off + 2], d[off + 3]]) as usize
}

// Damaged counts and offsets can multiply into hours of reading. Every count is checked against
// the bytes that are there, and each table has a number of steps that a sound one never needs.
thread_local! {
    /// Steps left, and how many entries could not be read.
    static WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((usize::MAX, 0)) };
}

/// Forget the damage of the font read before.
pub(crate) fn start_reading() {
    WORK.set((usize::MAX, 0));
}

/// Set the steps for one table. A font that ran out of them once gets no more.
pub(crate) fn start_table(d: &[u8]) {
    let (left, bad) = WORK.get();
    if left > 0 {
        WORK.set((20_000_000 + d.len() * 40, bad));
    }
}

/// Note an entry that could not be read.
pub(crate) fn note_damage() {
    let (left, bad) = WORK.get();
    WORK.set((left, bad + 1));
}

/// How many damaged entries were met since `start_reading`.
pub(crate) fn damage() -> usize {
    WORK.get().1
}

/// Take `n` steps; `false` when there are none left.
pub(crate) fn spend(n: usize) -> bool {
    let (left, bad) = WORK.get();
    let ok = left > n;
    WORK.set(if ok { (left - n, bad) } else { (0, bad + 1) });
    ok
}

/// `n` when that many entries of `size` bytes fit from `at` on, otherwise none.
pub(crate) fn fit(d: &[u8], n: usize, at: usize, size: usize) -> usize {
    if n == 0 {
        return 0;
    }
    if n.saturating_mul(size).saturating_add(at) > d.len() {
        note_damage();
        return 0;
    }
    // An entry takes more memory here than in the file.
    if spend(n * 8) { n } else { 0 }
}

/// The 16-bit count at `off`, for entries of `size` bytes right after it.
pub(crate) fn count_at(d: &[u8], off: usize, size: usize) -> usize {
    fit(d, u16_at(d, off), off + 2, size)
}

/// Where the 16-bit offset at `field` leads, from `base`; 0 when it is null.
pub(crate) fn link(d: &[u8], base: usize, field: usize) -> usize {
    match u16_at(d, field) {
        0 => 0,
        o => base + o,
    }
}

pub(crate) fn tag_at(d: &[u8], off: usize) -> String {
    if off + 4 > d.len() {
        return String::new();
    }
    d[off..off + 4].iter().map(|&b| b as char).collect()
}

pub(crate) fn coverage(d: &[u8], off: usize) -> Vec<u16> {
    let mut out = Vec::new();
    if off == 0 || off >= d.len() {
        return out;
    }
    match u16_at(d, off) {
        1 => {
            for i in 0..count_at(d, off + 2, 2) {
                out.push(u16_at(d, off + 4 + i * 2) as u16);
            }
        }
        2 => {
            for i in 0..count_at(d, off + 2, 6) {
                let rec = off + 4 + i * 6;
                let (s, e) = (u16_at(d, rec), u16_at(d, rec + 2));
                if e >= s && spend(e - s) {
                    out.extend((s..=e).map(|g| g as u16));
                }
            }
        }
        _ => {}
    }
    out
}

pub(crate) fn class_def(d: &[u8], off: usize) -> BTreeMap<u16, u16> {
    let mut out = BTreeMap::new();
    if off == 0 || off >= d.len() {
        return out;
    }
    match u16_at(d, off) {
        1 => {
            let start = u16_at(d, off + 2);
            for i in 0..count_at(d, off + 4, 2) {
                let c = u16_at(d, off + 6 + i * 2) as u16;
                if c != 0 {
                    out.insert((start + i) as u16, c);
                }
            }
        }
        2 => {
            for i in 0..count_at(d, off + 2, 6) {
                let rec = off + 4 + i * 6;
                let (s, e, c) = (u16_at(d, rec), u16_at(d, rec + 2), u16_at(d, rec + 4) as u16);
                if c != 0 && e >= s && spend(e - s) {
                    for g in s..=e {
                        out.insert(g as u16, c);
                    }
                }
            }
        }
        _ => {}
    }
    out
}

pub(crate) struct Importer<'a> {
    pub(crate) d: &'a [u8],
    pub(crate) names: &'a [String],
    pub(crate) sets: Vec<Vec<String>>,
    pub(crate) interned: HashMap<Vec<u16>, u32>,
    /// Reads the values of another master of a variable font.
    pub(crate) vary: Option<crate::gvar_import::VarStore<'a>>,
}

impl<'a> Importer<'a> {
    pub(crate) fn name(&self, gid: u16) -> Option<String> {
        self.names.get(gid as usize).cloned()
    }

    pub(crate) fn set(&mut self, mut gids: Vec<u16>) -> u32 {
        gids.sort_unstable();
        gids.dedup();
        gids.retain(|g| (*g as usize) < self.names.len());
        if let Some(&id) = self.interned.get(&gids) {
            return id;
        }
        if !spend(gids.len() * 16) {
            gids.clear();
        }
        let id = self.sets.len() as u32;
        self.sets.push(gids.iter().map(|&g| self.names[g as usize].clone()).collect());
        self.interned.insert(gids, id);
        id
    }

    /// Glyphs of class `k`; class 0 is every glyph the class definition does not list.
    fn class_glyphs(&self, cd: &BTreeMap<u16, u16>, k: u16) -> Vec<u16> {
        if !spend(if k == 0 { self.names.len() } else { cd.len() }) {
            Vec::new()
        } else if k == 0 {
            (0..self.names.len() as u32).map(|g| g as u16).filter(|g| !cd.contains_key(g)).collect()
        } else {
            cd.iter().filter(|(_, &c)| c == k).map(|(&g, _)| g).collect()
        }
    }

    fn actions(&self, off: usize, count: usize) -> Vec<(u16, u16)> {
        (0..fit(self.d, count, off, 4)).map(|i| (u16_at(self.d, off + i * 4) as u16, u16_at(self.d, off + i * 4 + 2) as u16)).collect()
    }

    fn subtable(&mut self, off: usize, kind: usize, out: &mut Vec<Subtable>) {
        let d = self.d;
        if off == 0 || off + 2 > d.len() {
            return;
        }
        let format = u16_at(d, off);
        match kind {
            1 => {
                let cov = coverage(d, off + u16_at(d, off + 2));
                let mut pairs = Vec::new();
                for (i, &g) in cov.iter().enumerate() {
                    let to = if format == 1 {
                        (g as usize + u16_at(d, off + 4)) as u16
                    } else {
                        u16_at(d, off + 6 + i * 2) as u16
                    };
                    if let (Some(a), Some(b)) = (self.name(g), self.name(to)) {
                        pairs.push((a, b));
                    }
                }
                out.push(Subtable::Single(pairs));
            }
            2 | 3 => {
                let cov = coverage(d, off + u16_at(d, off + 2));
                let mut rows = Vec::new();
                for (i, &g) in cov.iter().enumerate() {
                    let seq = off + u16_at(d, off + 6 + i * 2);
                    let n = count_at(d, seq, 2);
                    let to: Vec<String> = (0..n).filter_map(|k| self.name(u16_at(d, seq + 2 + k * 2) as u16)).collect();
                    if let Some(a) = self.name(g) {
                        if to.len() == n {
                            rows.push((a, to));
                        }
                    }
                }
                out.push(if kind == 2 { Subtable::Multiple(rows) } else { Subtable::Alternate(rows) });
            }
            4 => {
                let cov = coverage(d, off + u16_at(d, off + 2));
                let mut ligs = Vec::new();
                for (i, &g) in cov.iter().enumerate() {
                    let set = off + u16_at(d, off + 6 + i * 2);
                    for k in 0..count_at(d, set, 2) {
                        let lig = set + u16_at(d, set + 2 + k * 2);
                        let n = 1 + fit(d, u16_at(d, lig + 2).saturating_sub(1), lig + 4, 2);
                        if n != u16_at(d, lig + 2) {
                            continue;
                        }
                        let mut comps = vec![g];
                        comps.extend((1..n).map(|c| u16_at(d, lig + 4 + (c - 1) * 2) as u16));
                        let names: Vec<String> = comps.iter().filter_map(|&c| self.name(c)).collect();
                        if let (true, Some(l)) = (names.len() == comps.len(), self.name(u16_at(d, lig) as u16)) {
                            ligs.push((names, l));
                        }
                    }
                }
                out.push(Subtable::Ligature(ligs));
            }
            5 | 6 => self.context(off, kind == 6, format, out),
            7 => {
                let ext_kind = u16_at(d, off + 2);
                if ext_kind != 7 {
                    self.subtable(off + u32_at(d, off + 4), ext_kind, out);
                }
            }
            8 => {
                let cov = coverage(d, off + u16_at(d, off + 2));
                let mut p = off + 4;
                let nb = count_at(d, p, 2);
                let back: Vec<u32> = (0..nb).map(|i| self.set(coverage(d, off + u16_at(d, p + 2 + i * 2)))).collect();
                p += 2 + nb * 2;
                let nl = count_at(d, p, 2);
                let look: Vec<u32> = (0..nl).map(|i| self.set(coverage(d, off + u16_at(d, p + 2 + i * 2)))).collect();
                p += 2 + nl * 2;
                let mut map = Vec::new();
                for (i, &g) in cov.iter().enumerate().take(u16_at(d, p)) {
                    if let (Some(a), Some(b)) = (self.name(g), self.name(u16_at(d, p + 2 + i * 2) as u16)) {
                        map.push((a, b));
                    }
                }
                out.push(Subtable::Reverse { back, look, map });
            }
            _ => {}
        }
    }

    pub(crate) fn context(&mut self, off: usize, chain: bool, format: usize, out: &mut Vec<Subtable>) {
        let d = self.d;
        match format {
            1 | 2 => {
                let cov = coverage(d, off + u16_at(d, off + 2));
                let (cds, sets_at) = if format == 1 {
                    (Vec::new(), off + 4)
                } else if chain {
                    (
                        vec![
                            class_def(d, link(d, off, off + 4)),
                            class_def(d, link(d, off, off + 6)),
                            class_def(d, link(d, off, off + 8)),
                        ],
                        off + 10,
                    )
                } else {
                    let cd = class_def(d, off + u16_at(d, off + 4));
                    (vec![cd.clone(), cd.clone(), cd], off + 6)
                };
                // `cds` is [backtrack, input, lookahead]; without chaining only input is used.
                let set_count = count_at(d, sets_at, 2);
                let covered: std::collections::HashSet<u16> = cov.iter().copied().collect();
                for si in 0..set_count {
                    let rs_off = u16_at(d, sets_at + 2 + si * 2);
                    if rs_off == 0 {
                        continue;
                    }
                    let first: Vec<u16> = if format == 1 {
                        match cov.get(si) {
                            Some(&g) => vec![g],
                            None => continue,
                        }
                    } else {
                        let class: Vec<u16> = self.class_glyphs(&cds[1], si as u16);
                        class.into_iter().filter(|g| covered.contains(g)).collect()
                    };
                    if first.is_empty() {
                        continue;
                    }
                    let rs = off + rs_off;
                    for ri in 0..count_at(d, rs, 2) {
                        let sound = damage();
                        if !spend(first.len()) {
                            break;
                        }
                        let mut p = rs + u16_at(d, rs + 2 + ri * 2);
                        let mut rule = ChainRule::default();
                        let read = |me: &mut Self, p: usize, n: usize, cd: usize| -> Vec<u32> {
                            (0..n)
                                .map(|i| {
                                    let v = u16_at(d, p + i * 2) as u16;
                                    let glyphs = if format == 1 { vec![v] } else { me.class_glyphs(&cds[cd], v) };
                                    me.set(glyphs)
                                })
                                .collect()
                        };
                        let subst_count;
                        if chain {
                            let nb = count_at(d, p, 2);
                            rule.back = read(self, p + 2, nb, 0);
                            p += 2 + nb * 2;
                            let ni = 1 + fit(d, u16_at(d, p).saturating_sub(1), p + 2, 2);
                            rule.input = vec![self.set(first.clone())];
                            rule.input.extend(read(self, p + 2, ni.saturating_sub(1), 1));
                            p += 2 + ni.saturating_sub(1) * 2;
                            let nl = count_at(d, p, 2);
                            rule.look = read(self, p + 2, nl, 2);
                            p += 2 + nl * 2;
                            subst_count = u16_at(d, p);
                            p += 2;
                        } else {
                            let ni = 1 + fit(d, u16_at(d, p).saturating_sub(1), p + 4, 2);
                            subst_count = u16_at(d, p + 2);
                            rule.input = vec![self.set(first.clone())];
                            rule.input.extend(read(self, p + 4, ni.saturating_sub(1), 1));
                            p += 4 + ni.saturating_sub(1) * 2;
                        }
                        rule.actions = self.actions(p, subst_count);
                        if damage() == sound {
                            out.push(Subtable::Chain(rule));
                        }
                    }
                }
            }
            3 => {
                let sound = damage();
                let mut rule = ChainRule::default();
                let mut p = off + 2;
                let covs = |me: &mut Self, p: usize, n: usize| -> Vec<u32> {
                    (0..n).map(|i| me.set(coverage(d, off + u16_at(d, p + i * 2)))).collect()
                };
                let subst_count;
                if chain {
                    let nb = count_at(d, p, 2);
                    rule.back = covs(self, p + 2, nb);
                    p += 2 + nb * 2;
                    let ni = count_at(d, p, 2);
                    rule.input = covs(self, p + 2, ni);
                    p += 2 + ni * 2;
                    let nl = count_at(d, p, 2);
                    rule.look = covs(self, p + 2, nl);
                    p += 2 + nl * 2;
                    subst_count = u16_at(d, p);
                    p += 2;
                } else {
                    let ni = fit(d, u16_at(d, p), p + 4, 2);
                    subst_count = u16_at(d, p + 2);
                    rule.input = covs(self, p + 4, ni);
                    p += 4 + ni * 2;
                }
                rule.actions = self.actions(p, subst_count);
                if damage() == sound {
                    out.push(Subtable::Chain(rule));
                }
            }
            _ => {}
        }
    }
}

/// Read a binary `GSUB` table (`d` is the table's bytes) into `model`. `names[gid]` is the glyph name.
pub fn import_gsub(d: &[u8], names: &[String], model: &mut LayoutModel) {
    if d.len() < 10 || u16_at(d, 0) != 1 {
        return;
    }
    start_table(d);
    let ll = u16_at(d, 8);
    let mut imp = Importer { d, names, sets: std::mem::take(&mut model.sets), interned: HashMap::new(), vary: None };
    let mut lookups = Vec::new();
    if ll != 0 {
        for i in 0..count_at(d, ll, 2) {
            let lo = ll + u16_at(d, ll + 2 + i * 2);
            let (mut kind, flag, n) = (u16_at(d, lo), u16_at(d, lo + 2) as u16, count_at(d, lo + 4, 2));
            let mut subtables = Vec::new();
            let raw = kind;
            for s in 0..n {
                let so = lo + u16_at(d, lo + 6 + s * 2);
                if raw == 7 {
                    // The real type of an extension lookup is in its subtables.
                    kind = u16_at(d, so + 2);
                    imp.subtable(so + u32_at(d, so + 4), kind, &mut subtables);
                } else {
                    imp.subtable(so, raw, &mut subtables);
                }
            }
            let mark_set = if flag & 0x10 != 0 { Some(u16_at(d, lo + 6 + n * 2) as u16) } else { None };
            lookups.push(Lookup { kind: if kind == 5 { 6 } else { kind as u16 }, flag, mark_set, subtables });
        }
    }
    let (features, langsys) = read_features_scripts(d);
    model.sets = imp.sets;
    model.lookups = lookups;
    model.features = features;
    model.langsys = langsys;
}

/// The names of stylistic sets and character variants, by way of the `name` table.
pub fn read_set_names(d: &[u8], name: impl Fn(u16) -> Option<String>) -> BTreeMap<String, String> {
    let fl = u16_at(d, 6);
    let mut out = BTreeMap::new();
    for i in 0..if fl == 0 { 0 } else { count_at(d, fl, 6) } {
        let tag = tag_at(d, fl + 2 + i * 6);
        let at = fl + u16_at(d, fl + 6 + i * 6);
        let params = u16_at(d, at);
        if params > 0 && (tag.starts_with("ss") || tag.starts_with("cv")) {
            if let Some(n) = name(u16_at(d, at + params + 2) as u16).filter(|n| !n.trim().is_empty()) {
                out.insert(tag, n);
            }
        }
    }
    out
}

/// Read the feature list and script list shared by `GSUB` and `GPOS`.
pub(crate) fn read_features_scripts(d: &[u8]) -> (Vec<(String, Vec<u16>)>, Vec<LangSys>) {
    let (sl, fl) = (u16_at(d, 4), u16_at(d, 6));
    let mut features = Vec::new();
    if fl != 0 {
        for i in 0..count_at(d, fl, 6) {
            let fo = fl + u16_at(d, fl + 2 + i * 6 + 4);
            let ids = (0..count_at(d, fo + 2, 2)).map(|k| u16_at(d, fo + 4 + k * 2) as u16).collect();
            features.push((tag_at(d, fl + 2 + i * 6), ids));
        }
    }
    let mut langsys = Vec::new();
    if sl != 0 {
        let mut read_ls = |script: &str, lang: &str, off: usize| {
            let req = u16_at(d, off + 2);
            langsys.push(LangSys {
                script: script.to_string(),
                lang: lang.to_string(),
                required: if req == 0xFFFF { None } else { Some(req as u16) },
                features: (0..count_at(d, off + 4, 2)).map(|k| u16_at(d, off + 6 + k * 2) as u16).collect(),
            });
        };
        for i in 0..count_at(d, sl, 6) {
            let script = tag_at(d, sl + 2 + i * 6);
            let so = sl + u16_at(d, sl + 2 + i * 6 + 4);
            if u16_at(d, so) != 0 {
                read_ls(&script, "dflt", so + u16_at(d, so));
            }
            for k in 0..count_at(d, so + 2, 6) {
                let rec = so + 4 + k * 6;
                read_ls(&script, &tag_at(d, rec), so + u16_at(d, rec + 4));
            }
        }
    }
    (features, langsys)
}

/// Read `GDEF` glyph classes, mark attachment classes and mark glyph sets.
pub fn import_gdef(d: &[u8], names: &[String], model: &mut LayoutModel) {
    if d.len() < 12 || u16_at(d, 0) != 1 {
        return;
    }
    start_table(d);
    let named = |m: BTreeMap<u16, u16>| -> BTreeMap<String, u16> {
        m.into_iter().filter_map(|(g, c)| names.get(g as usize).map(|n| (n.clone(), c))).collect()
    };
    model.glyph_class = named(class_def(d, u16_at(d, 4)));
    model.mark_attach = named(class_def(d, u16_at(d, 10)));
    model.mark_sets.clear();
    if u16_at(d, 2) >= 2 && d.len() >= 14 {
        let ms = u16_at(d, 12);
        if ms != 0 && u16_at(d, ms) == 1 {
            for i in 0..count_at(d, ms + 2, 4) {
                let cov = coverage(d, ms + u32_at(d, ms + 4 + i * 4));
                model.mark_sets.push(cov.iter().filter_map(|&g| names.get(g as usize).cloned()).collect());
            }
        }
    }
}

// =============================================================================
// Writing
// =============================================================================

pub(crate) fn p16(b: &mut Vec<u8>, v: usize) {
    b.extend_from_slice(&(v as u16).to_be_bytes());
}

pub(crate) fn p32(b: &mut Vec<u8>, v: usize) {
    b.extend_from_slice(&(v as u32).to_be_bytes());
}

pub(crate) fn ptag(b: &mut Vec<u8>, tag: &str) {
    let mut t = [b' '; 4];
    for (i, c) in tag.bytes().take(4).enumerate() {
        t[i] = c;
    }
    b.extend_from_slice(&t);
}

/// Coverage for sorted, unique glyph ids, in whichever format is smaller.
pub(crate) fn encode_coverage(gids: &[u16]) -> Vec<u8> {
    let mut ranges: Vec<(u16, u16)> = Vec::new();
    for &g in gids {
        match ranges.last_mut() {
            Some(r) if r.1 as u32 + 1 == g as u32 => r.1 = g,
            _ => ranges.push((g, g)),
        }
    }
    let mut out = Vec::new();
    if ranges.len() * 6 < gids.len() * 2 {
        p16(&mut out, 2);
        p16(&mut out, ranges.len());
        let mut idx = 0usize;
        for (s, e) in ranges {
            p16(&mut out, s as usize);
            p16(&mut out, e as usize);
            p16(&mut out, idx);
            idx += (e - s) as usize + 1;
        }
    } else {
        p16(&mut out, 1);
        p16(&mut out, gids.len());
        for &g in gids {
            p16(&mut out, g as usize);
        }
    }
    out
}

const SUBTABLE_LIMIT: usize = 60_000;

pub(crate) struct Encoder<'a> {
    pub(crate) model: &'a LayoutModel,
    pub(crate) gid: &'a BTreeMap<String, u16>,
}

impl<'a> Encoder<'a> {
    pub(crate) fn g(&self, name: &str) -> Option<u16> {
        self.gid.get(name).copied()
    }

    pub(crate) fn set_gids(&self, id: u32) -> Vec<u16> {
        let mut v: Vec<u16> = self
            .model
            .sets
            .get(id as usize)
            .map(|s| s.iter().filter_map(|n| self.g(n)).collect())
            .unwrap_or_default();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Coverage offsets for a list of sets, appending each distinct coverage to `tail` once.
    fn coverages(&self, ids: &[u32], base: usize, tail: &mut Vec<u8>, seen: &mut Vec<(u32, usize)>) -> Option<Vec<usize>> {
        let mut offs = Vec::with_capacity(ids.len());
        for &id in ids {
            if let Some(&(_, o)) = seen.iter().find(|(i, _)| *i == id) {
                offs.push(o);
                continue;
            }
            let gids = self.set_gids(id);
            if gids.is_empty() {
                return None;
            }
            let o = base + tail.len();
            tail.extend_from_slice(&encode_coverage(&gids));
            seen.push((id, o));
            offs.push(o);
        }
        Some(offs)
    }

    /// One contextual rule as a chaining-context format 3 subtable (same bytes in `GSUB` and `GPOS`).
    pub(crate) fn chain_bytes(&self, rule: &ChainRule, lookup_count: usize) -> Option<Vec<u8>> {
        if rule.input.is_empty() {
            return None;
        }
        let actions: Vec<&(u16, u16)> =
            rule.actions.iter().filter(|a| (a.1 as usize) < lookup_count).collect();
        let head = 2 + 2 + rule.back.len() * 2 + 2 + rule.input.len() * 2 + 2 + rule.look.len() * 2 + 2 + actions.len() * 4;
        let mut tail = Vec::new();
        let mut seen = Vec::new();
        let (Some(bo), Some(io), Some(lo)) = (
            self.coverages(&rule.back, head, &mut tail, &mut seen),
            self.coverages(&rule.input, head, &mut tail, &mut seen),
            self.coverages(&rule.look, head, &mut tail, &mut seen),
        ) else {
            return None;
        };
        if head + tail.len() > 0xFFFF {
            return None;
        }
        let mut b = Vec::new();
        p16(&mut b, 3);
        for list in [&bo, &io, &lo] {
            p16(&mut b, list.len());
            for &o in list {
                p16(&mut b, o);
            }
        }
        p16(&mut b, actions.len());
        for a in actions {
            p16(&mut b, a.0 as usize);
            p16(&mut b, a.1 as usize);
        }
        b.extend_from_slice(&tail);
        Some(b)
    }

    fn subtable(&self, st: &Subtable, out: &mut Vec<Vec<u8>>) {
        match st {
            Subtable::Single(pairs) => {
                let mut m: BTreeMap<u16, u16> = BTreeMap::new();
                for (a, b) in pairs {
                    if let (Some(a), Some(b)) = (self.g(a), self.g(b)) {
                        m.entry(a).or_insert(b);
                    }
                }
                let all: Vec<(u16, u16)> = m.into_iter().collect();
                for chunk in all.chunks(20_000) {
                    let mut b = Vec::new();
                    p16(&mut b, 2);
                    p16(&mut b, 6 + chunk.len() * 2);
                    p16(&mut b, chunk.len());
                    for &(_, to) in chunk {
                        p16(&mut b, to as usize);
                    }
                    b.extend_from_slice(&encode_coverage(&chunk.iter().map(|p| p.0).collect::<Vec<_>>()));
                    out.push(b);
                }
            }
            Subtable::Multiple(rows) | Subtable::Alternate(rows) => {
                let mut m: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
                for (a, to) in rows {
                    let ids: Vec<u16> = to.iter().filter_map(|n| self.g(n)).collect();
                    if let (Some(a), true) = (self.g(a), ids.len() == to.len()) {
                        m.entry(a).or_insert(ids);
                    }
                }
                let all: Vec<(u16, Vec<u16>)> = m.into_iter().collect();
                let mut start = 0usize;
                while start < all.len() {
                    let (mut end, mut size) = (start, 6usize);
                    while end < all.len() && size + 6 + all[end].1.len() * 2 < SUBTABLE_LIMIT {
                        size += 6 + all[end].1.len() * 2;
                        end += 1;
                    }
                    if end == start {
                        break;
                    }
                    let chunk = &all[start..end];
                    let mut b = Vec::new();
                    let mut body = Vec::new();
                    let head = 6 + chunk.len() * 2;
                    let mut offs = Vec::new();
                    for (_, to) in chunk {
                        offs.push(head + body.len());
                        p16(&mut body, to.len());
                        for &t in to {
                            p16(&mut body, t as usize);
                        }
                    }
                    p16(&mut b, 1);
                    p16(&mut b, head + body.len());
                    p16(&mut b, chunk.len());
                    for o in offs {
                        p16(&mut b, o);
                    }
                    b.extend_from_slice(&body);
                    b.extend_from_slice(&encode_coverage(&chunk.iter().map(|p| p.0).collect::<Vec<_>>()));
                    out.push(b);
                    start = end;
                }
            }
            Subtable::Ligature(ligs) => {
                let mut m: BTreeMap<u16, Vec<(Vec<u16>, u16)>> = BTreeMap::new();
                for (comps, lig) in ligs {
                    let ids: Vec<u16> = comps.iter().filter_map(|n| self.g(n)).collect();
                    if let (true, Some(l)) = (ids.len() == comps.len() && !ids.is_empty(), self.g(lig)) {
                        m.entry(ids[0]).or_default().push((ids[1..].to_vec(), l));
                    }
                }
                let all: Vec<(u16, Vec<(Vec<u16>, u16)>)> = m.into_iter().collect();
                let set_size = |s: &Vec<(Vec<u16>, u16)>| 4 + s.iter().map(|(r, _)| 6 + r.len() * 2).sum::<usize>();
                let mut start = 0usize;
                while start < all.len() {
                    let (mut end, mut size) = (start, 6usize);
                    while end < all.len() && size + set_size(&all[end].1) + 4 < SUBTABLE_LIMIT {
                        size += set_size(&all[end].1) + 4;
                        end += 1;
                    }
                    if end == start {
                        break;
                    }
                    let chunk = &all[start..end];
                    let head = 6 + chunk.len() * 2;
                    let mut body = Vec::new();
                    let mut offs = Vec::new();
                    for (_, set) in chunk {
                        offs.push(head + body.len());
                        let mut sb = Vec::new();
                        let mut lig_body = Vec::new();
                        let sh = 2 + set.len() * 2;
                        p16(&mut sb, set.len());
                        for (rest, lig) in set {
                            p16(&mut sb, sh + lig_body.len());
                            p16(&mut lig_body, *lig as usize);
                            p16(&mut lig_body, rest.len() + 1);
                            for &c in rest {
                                p16(&mut lig_body, c as usize);
                            }
                        }
                        body.extend_from_slice(&sb);
                        body.extend_from_slice(&lig_body);
                    }
                    let mut b = Vec::new();
                    p16(&mut b, 1);
                    p16(&mut b, head + body.len());
                    p16(&mut b, chunk.len());
                    for o in offs {
                        p16(&mut b, o);
                    }
                    b.extend_from_slice(&body);
                    b.extend_from_slice(&encode_coverage(&chunk.iter().map(|p| p.0).collect::<Vec<_>>()));
                    out.push(b);
                    start = end;
                }
            }
            Subtable::Chain(rule) => out.extend(self.chain_bytes(rule, self.model.lookups.len())),
            Subtable::Reverse { back, look, map } => {
                let mut m: BTreeMap<u16, u16> = BTreeMap::new();
                for (a, b) in map {
                    if let (Some(a), Some(b)) = (self.g(a), self.g(b)) {
                        m.entry(a).or_insert(b);
                    }
                }
                if m.is_empty() {
                    return;
                }
                let head = 2 + 2 + 2 + back.len() * 2 + 2 + look.len() * 2 + 2 + m.len() * 2;
                let mut tail = encode_coverage(&m.keys().copied().collect::<Vec<_>>());
                let mut seen = Vec::new();
                let (Some(bo), Some(lo)) = (
                    self.coverages(back, head, &mut tail, &mut seen),
                    self.coverages(look, head, &mut tail, &mut seen),
                ) else {
                    return;
                };
                if head + tail.len() > 0xFFFF {
                    return;
                }
                let mut b = Vec::new();
                p16(&mut b, 1);
                p16(&mut b, head);
                for list in [&bo, &lo] {
                    p16(&mut b, list.len());
                    for &o in list {
                        p16(&mut b, o);
                    }
                }
                p16(&mut b, m.len());
                for &to in m.values() {
                    p16(&mut b, to as usize);
                }
                b.extend_from_slice(&tail);
                out.push(b);
            }
        }
    }
}

/// Compile the structured substitutions to a binary `GSUB` table.
pub fn encode_gsub_model(model: &LayoutModel, gid: &BTreeMap<String, u16>) -> Option<Vec<u8>> {
    if !model.has_gsub() {
        return None;
    }
    let enc = Encoder { model, gid };
    let lookups: Vec<(u16, u16, Option<u16>, Vec<Vec<u8>>)> = model
        .lookups
        .iter()
        .map(|l| {
            let mut subs = Vec::new();
            for st in &l.subtables {
                enc.subtable(st, &mut subs);
            }
            (l.kind.max(1), l.flag, l.mark_set, subs)
        })
        .collect();

    assemble_table(lookups, 7, &model.features, &model.langsys, &model.set_names)
}

/// Lookup list (with extension subtables when 16-bit offsets would not reach), feature list and
/// script list, joined into a `GSUB` or `GPOS` table.
pub(crate) fn assemble_table(
    lookups: Vec<(u16, u16, Option<u16>, Vec<Vec<u8>>)>,
    ext_kind: u16,
    features: &[(String, Vec<u16>)],
    langsys: &[LangSys],
    set_names: &BTreeMap<String, String>,
) -> Option<Vec<u8>> {
    // Lookup list. Extension subtables are used when 16-bit offsets would not reach.
    let header = |n: usize, has_set: bool| 6 + n * 2 + if has_set { 2 } else { 0 };
    let direct: usize = lookups.iter().map(|l| header(l.3.len(), l.2.is_some()) + l.3.iter().map(Vec::len).sum::<usize>()).sum();
    let extension = direct + 2 + lookups.len() * 2 > 60_000;
    let mut list = Vec::new();
    let mut bodies: Vec<Vec<u8>> = Vec::new();
    if extension {
        let heads: usize = lookups.iter().map(|l| header(l.3.len(), l.2.is_some()) + l.3.len() * 8).sum();
        if 2 + lookups.len() * 2 + heads > 0xFFFF {
            return None;
        }
        let list_len = 2 + lookups.len() * 2 + heads;
        let mut data_off = list_len; // from the start of the lookup list
        let mut pos = 2 + lookups.len() * 2;
        let mut data = Vec::new();
        for (kind, flag, set, subs) in &lookups {
            let h = header(subs.len(), set.is_some());
            let mut b = Vec::new();
            p16(&mut b, ext_kind as usize);
            p16(&mut b, *flag as usize);
            p16(&mut b, subs.len());
            for i in 0..subs.len() {
                p16(&mut b, h + i * 8);
            }
            if let Some(s) = set {
                p16(&mut b, *s as usize);
            }
            for (i, sub) in subs.iter().enumerate() {
                let rec = pos + h + i * 8;
                p16(&mut b, 1);
                p16(&mut b, *kind as usize);
                p32(&mut b, data_off - rec);
                data_off += sub.len();
                data.extend_from_slice(sub);
            }
            pos += b.len();
            bodies.push(b);
        }
        bodies.push(data);
    } else {
        for (kind, flag, set, subs) in &lookups {
            let h = header(subs.len(), set.is_some());
            let mut b = Vec::new();
            p16(&mut b, *kind as usize);
            p16(&mut b, *flag as usize);
            p16(&mut b, subs.len());
            let mut o = h;
            for sub in subs {
                p16(&mut b, o);
                o += sub.len();
            }
            if let Some(s) = set {
                p16(&mut b, *s as usize);
            }
            for sub in subs {
                b.extend_from_slice(sub);
            }
            bodies.push(b);
        }
    }
    p16(&mut list, lookups.len());
    let mut o = 2 + lookups.len() * 2;
    for b in bodies.iter().take(lookups.len()) {
        p16(&mut list, o);
        o += b.len();
    }
    for b in &bodies {
        list.extend_from_slice(b);
    }

    // Feature list.
    let mut feats = Vec::new();
    let fhead = 2 + features.len() * 6;
    let mut fbody = Vec::new();
    p16(&mut feats, features.len());
    for (tag, ids) in features {
        ptag(&mut feats, tag);
        p16(&mut feats, fhead + fbody.len());
        let ids: Vec<&u16> = ids.iter().filter(|i| (**i as usize) < lookups.len()).collect();
        let label = set_names.keys().position(|k| k == tag);
        p16(&mut fbody, if label.is_some() { 4 + ids.len() * 2 } else { 0 });
        p16(&mut fbody, ids.len());
        for i in ids {
            p16(&mut fbody, *i as usize);
        }
        if let Some(i) = label {
            // `ssXX` has two numbers; `cvXX` has more, all unused but the label.
            p16(&mut fbody, 0);
            p16(&mut fbody, 1000 + i);
            if tag.starts_with("cv") {
                (0..5).for_each(|_| p16(&mut fbody, 0));
            }
        }
    }
    feats.extend_from_slice(&fbody);

    // Script list.
    let mut by_script: BTreeMap<&str, Vec<&LangSys>> = BTreeMap::new();
    for ls in langsys {
        by_script.entry(ls.script.as_str()).or_default().push(ls);
    }
    let ls_bytes = |ls: &LangSys| {
        let ids: Vec<&u16> = ls.features.iter().filter(|i| (**i as usize) < features.len()).collect();
        let mut b = Vec::new();
        p16(&mut b, 0);
        p16(&mut b, ls.required.map(|r| r as usize).unwrap_or(0xFFFF));
        p16(&mut b, ids.len());
        for i in ids {
            p16(&mut b, *i as usize);
        }
        b
    };
    let mut scripts = Vec::new();
    let shead = 2 + by_script.len() * 6;
    let mut sbody = Vec::new();
    p16(&mut scripts, by_script.len());
    for (tag, list) in &by_script {
        ptag(&mut scripts, tag);
        p16(&mut scripts, shead + sbody.len());
        let default = list.iter().find(|l| l.lang == "dflt");
        let mut others: Vec<&&LangSys> = list.iter().filter(|l| l.lang != "dflt").collect();
        others.sort_by(|a, b| a.lang.cmp(&b.lang));
        let head = 4 + others.len() * 6;
        let mut tbl = Vec::new();
        let mut body = Vec::new();
        match default {
            Some(d) => {
                p16(&mut tbl, head);
                body.extend_from_slice(&ls_bytes(d));
            }
            None => p16(&mut tbl, 0),
        }
        p16(&mut tbl, others.len());
        for l in others {
            ptag(&mut tbl, &l.lang);
            p16(&mut tbl, head + body.len());
            body.extend_from_slice(&ls_bytes(l));
        }
        sbody.extend_from_slice(&tbl);
        sbody.extend_from_slice(&body);
    }
    scripts.extend_from_slice(&sbody);

    if 10 + scripts.len() + feats.len() > 0xFFFF {
        return None;
    }
    let mut out = Vec::new();
    p16(&mut out, 1);
    p16(&mut out, 0);
    p16(&mut out, 10);
    p16(&mut out, 10 + scripts.len());
    p16(&mut out, 10 + scripts.len() + feats.len());
    out.extend_from_slice(&scripts);
    out.extend_from_slice(&feats);
    out.extend_from_slice(&list);
    Some(out)
}

/// `GDEF` 1.2 from imported classes: glyph classes, mark attachment classes, mark glyph sets.
pub fn encode_gdef_model(model: &LayoutModel, gid: &BTreeMap<String, u16>) -> Option<Vec<u8>> {
    if model.glyph_class.is_empty() {
        return None;
    }
    let class_def = |m: &BTreeMap<String, u16>| -> Vec<u8> {
        let mut e: Vec<(u16, u16)> = m.iter().filter_map(|(n, &c)| gid.get(n).map(|&g| (g, c))).collect();
        e.sort_unstable();
        let mut ranges: Vec<(u16, u16, u16)> = Vec::new();
        for (g, c) in e {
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
    };
    let classes = class_def(&model.glyph_class);
    let attach = if model.mark_attach.is_empty() { Vec::new() } else { class_def(&model.mark_attach) };
    let mut sets = Vec::new();
    if !model.mark_sets.is_empty() {
        let head = 4 + model.mark_sets.len() * 4;
        let mut body = Vec::new();
        p16(&mut sets, 1);
        p16(&mut sets, model.mark_sets.len());
        for s in &model.mark_sets {
            let mut g: Vec<u16> = s.iter().filter_map(|n| gid.get(n).copied()).collect();
            g.sort_unstable();
            g.dedup();
            p32(&mut sets, head + body.len());
            body.extend_from_slice(&encode_coverage(&g));
        }
        sets.extend_from_slice(&body);
    }
    let mut out = Vec::new();
    p16(&mut out, 1);
    p16(&mut out, 2);
    p16(&mut out, 14);
    p16(&mut out, 0);
    p16(&mut out, 0);
    p16(&mut out, if attach.is_empty() { 0 } else { 14 + classes.len() });
    p16(&mut out, if sets.is_empty() { 0 } else { 14 + classes.len() + attach.len() });
    out.extend_from_slice(&classes);
    out.extend_from_slice(&attach);
    out.extend_from_slice(&sets);
    if out.len() > 0xFFFF + sets.len() {
        return None;
    }
    Some(out)
}

// =============================================================================
// Text form for the project file
// =============================================================================

fn join(names: &[String]) -> String {
    names.join(" ")
}

fn ids(v: &[u32]) -> String {
    v.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ")
}

/// Line-based text form: one record per line, glyph names separated by spaces.
pub fn layout_to_text(m: &LayoutModel) -> String {
    let mut s = String::new();
    for (n, c) in &m.glyph_class {
        s.push_str(&format!("gc {} {}\n", n, c));
    }
    for (n, c) in &m.mark_attach {
        s.push_str(&format!("ma {} {}\n", n, c));
    }
    for set in &m.mark_sets {
        s.push_str(&format!("ms {}\n", join(set)));
    }
    for set in &m.sets {
        s.push_str(&format!("set {}\n", join(set)));
    }
    for (tag, n) in &m.set_names {
        s.push_str(&format!("fn {} {}\n", tag, n.replace('\n', " ")));
    }
    for (tag, l) in &m.features {
        s.push_str(&format!("ft {} {}\n", tag.replace(' ', "_"), l.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ")));
    }
    for ls in &m.langsys {
        s.push_str(&format!(
            "ls {} {} {} {}\n",
            ls.script.replace(' ', "_"),
            ls.lang.replace(' ', "_"),
            ls.required.map(|r| r.to_string()).unwrap_or_else(|| "-".into()),
            ls.features.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ")
        ));
    }
    for l in &m.lookups {
        s.push_str(&format!("lk {} {} {}\n", l.kind, l.flag, l.mark_set.map(|r| r.to_string()).unwrap_or_else(|| "-".into())));
        for st in &l.subtables {
            match st {
                Subtable::Single(p) => {
                    s.push_str("s");
                    for (a, b) in p {
                        s.push_str(&format!(" {} {}", a, b));
                    }
                }
                Subtable::Multiple(r) | Subtable::Alternate(r) => {
                    s.push_str(if matches!(st, Subtable::Multiple(_)) { "m" } else { "a" });
                    for (a, to) in r {
                        s.push_str(&format!(" {} {} |", a, join(to)));
                    }
                }
                Subtable::Ligature(l) => {
                    s.push_str("l");
                    for (comps, lig) in l {
                        s.push_str(&format!(" {} {} |", lig, join(comps)));
                    }
                }
                Subtable::Chain(r) => {
                    let acts: Vec<String> = r.actions.iter().map(|(a, b)| format!("{}:{}", a, b)).collect();
                    s.push_str(&format!("c {} ; {} ; {} ; {}", ids(&r.back), ids(&r.input), ids(&r.look), acts.join(" ")));
                }
                Subtable::Reverse { back, look, map } => {
                    s.push_str(&format!("r {} ; {} ;", ids(back), ids(look)));
                    for (a, b) in map {
                        s.push_str(&format!(" {} {}", a, b));
                    }
                }
            }
            s.push('\n');
        }
    }
    crate::gpos::to_text(m, &mut s);
    s
}

pub fn layout_from_text(text: &str) -> LayoutModel {
    let mut m = LayoutModel::default();
    let strings = |t: &[&str]| -> Vec<String> { t.iter().map(|s| s.to_string()).collect() };
    let nums = |t: &[&str]| -> Vec<u32> { t.iter().filter_map(|s| s.parse().ok()).collect() };
    let pairs = |t: &[&str]| -> Vec<(String, String)> { t.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].to_string(), c[1].to_string())).collect() };
    for line in text.lines() {
        let t: Vec<&str> = line.split(' ').filter(|s| !s.is_empty()).collect();
        let Some((&head, rest)) = t.split_first() else { continue };
        match head {
            "gc" | "ma" if rest.len() == 2 => {
                let c = rest[1].parse().unwrap_or(0);
                if head == "gc" {
                    m.glyph_class.insert(rest[0].to_string(), c);
                } else {
                    m.mark_attach.insert(rest[0].to_string(), c);
                }
            }
            "fn" if rest.len() >= 2 => {
                m.set_names.insert(rest[0].to_string(), line.splitn(3, ' ').nth(2).unwrap_or("").to_string());
            }
            "ms" => m.mark_sets.push(strings(rest)),
            "set" => m.sets.push(strings(rest)),
            "ft" if !rest.is_empty() => {
                m.features.push((rest[0].replace('_', " "), nums(&rest[1..]).into_iter().map(|v| v as u16).collect()))
            }
            "ls" if rest.len() >= 3 => m.langsys.push(LangSys {
                script: rest[0].replace('_', " "),
                lang: rest[1].replace('_', " "),
                required: rest[2].parse().ok(),
                features: nums(&rest[3..]).into_iter().map(|v| v as u16).collect(),
            }),
            "lk" if rest.len() == 3 => m.lookups.push(Lookup {
                kind: rest[0].parse().unwrap_or(1),
                flag: rest[1].parse().unwrap_or(0),
                mark_set: rest[2].parse().ok(),
                subtables: Vec::new(),
            }),
            "s" | "m" | "a" | "l" | "c" | "r" => {
                let Some(lk) = m.lookups.last_mut() else { continue };
                let st = match head {
                    "s" => Subtable::Single(pairs(rest)),
                    "m" | "a" => {
                        let rows: Vec<(String, Vec<String>)> = rest
                            .split(|s| *s == "|")
                            .filter(|g| !g.is_empty())
                            .map(|g| (g[0].to_string(), strings(&g[1..])))
                            .collect();
                        if head == "m" {
                            Subtable::Multiple(rows)
                        } else {
                            Subtable::Alternate(rows)
                        }
                    }
                    "l" => Subtable::Ligature(
                        rest.split(|s| *s == "|").filter(|g| g.len() >= 2).map(|g| (strings(&g[1..]), g[0].to_string())).collect(),
                    ),
                    "c" => {
                        let parts: Vec<&[&str]> = rest.split(|s| *s == ";").collect();
                        if parts.len() != 4 {
                            continue;
                        }
                        Subtable::Chain(ChainRule {
                            back: nums(parts[0]),
                            input: nums(parts[1]),
                            look: nums(parts[2]),
                            actions: parts[3]
                                .iter()
                                .filter_map(|a| a.split_once(':'))
                                .filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
                                .collect(),
                        })
                    }
                    _ => {
                        let parts: Vec<&[&str]> = rest.splitn(3, |s| *s == ";").collect();
                        if parts.len() != 3 {
                            continue;
                        }
                        Subtable::Reverse { back: nums(parts[0]), look: nums(parts[1]), map: pairs(parts[2]) }
                    }
                };
                lk.subtables.push(st);
            }
            _ => {
                crate::gpos::parse_line(&mut m, head, rest);
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (LayoutModel, BTreeMap<String, u16>, Vec<String>) {
        let names: Vec<String> = [".notdef", "f", "i", "f_i", "a", "a.alt", "a.sc", "x", "y", "comb"].iter().map(|s| s.to_string()).collect();
        let gid: BTreeMap<String, u16> = names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        let s = |v: &[&str]| -> Vec<String> { v.iter().map(|x| x.to_string()).collect() };
        let mut m = LayoutModel::default();
        m.sets = vec![s(&["x", "y"]), s(&["a"]), s(&["f", "i"])];
        m.lookups = vec![
            Lookup { kind: 1, flag: 0, mark_set: None, subtables: vec![Subtable::Single(vec![("a".into(), "a.alt".into())])] },
            Lookup { kind: 4, flag: 8, mark_set: None, subtables: vec![Subtable::Ligature(vec![(s(&["f", "i"]), "f_i".into())])] },
            Lookup { kind: 2, flag: 0, mark_set: None, subtables: vec![Subtable::Multiple(vec![("f_i".into(), s(&["f", "i"]))])] },
            Lookup { kind: 3, flag: 0, mark_set: None, subtables: vec![Subtable::Alternate(vec![("a".into(), s(&["a.alt", "a.sc"]))])] },
            Lookup {
                kind: 6,
                flag: 16,
                mark_set: Some(0),
                subtables: vec![Subtable::Chain(ChainRule { back: vec![0], input: vec![1], look: vec![2, 0], actions: vec![(0, 0)] })],
            },
            Lookup { kind: 8, flag: 0, mark_set: None, subtables: vec![Subtable::Reverse { back: vec![0], look: vec![], map: vec![("a".into(), "a.sc".into())] }] },
        ];
        m.features = vec![("calt".into(), vec![4, 5]), ("liga".into(), vec![1]), ("salt".into(), vec![0, 2, 3])];
        m.langsys = vec![
            LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: vec![0, 1, 2] },
            LangSys { script: "latn".into(), lang: "dflt".into(), required: Some(1), features: vec![0, 2] },
            LangSys { script: "latn".into(), lang: "TRK ".into(), required: None, features: vec![0] },
        ];
        m.glyph_class = names.iter().skip(1).map(|n| (n.clone(), if n == "comb" { 3 } else if n == "f_i" { 2 } else { 1 })).collect();
        m.mark_attach.insert("comb".into(), 1);
        m.mark_sets = vec![s(&["comb"])];
        (m, gid, names)
    }

    #[test]
    fn every_lookup_type_survives_compile_and_import() {
        let (m, gid, names) = sample();
        let gsub = encode_gsub_model(&m, &gid).expect("gsub");
        let gdef = encode_gdef_model(&m, &gid).expect("gdef");
        let mut back = LayoutModel::default();
        import_gdef(&gdef, &names, &mut back);
        import_gsub(&gsub, &names, &mut back);
        assert_eq!(back.glyph_class, m.glyph_class);
        assert_eq!(back.mark_attach, m.mark_attach);
        assert_eq!(back.mark_sets, m.mark_sets);
        assert_eq!(back.features, m.features);
        let mut want = m.langsys.clone();
        want.sort_by(|a, b| (&a.script, a.lang != "dflt", &a.lang).cmp(&(&b.script, b.lang != "dflt", &b.lang)));
        assert_eq!(back.langsys, want);
        assert_eq!(back.lookups.len(), m.lookups.len());
        // Set ids are renumbered on import, so compare contextual rules by their glyph sets.
        let sets = |model: &LayoutModel, v: &[u32]| -> Vec<Vec<String>> { v.iter().map(|&i| model.sets[i as usize].clone()).collect() };
        for (a, b) in m.lookups.iter().zip(&back.lookups) {
            assert_eq!((a.kind, a.flag, a.mark_set), (b.kind, b.flag, b.mark_set));
            match (&a.subtables[0], &b.subtables[0]) {
                (Subtable::Chain(x), Subtable::Chain(y)) => {
                    assert_eq!(sets(&m, &x.back), sets(&back, &y.back));
                    assert_eq!(sets(&m, &x.input), sets(&back, &y.input));
                    assert_eq!(sets(&m, &x.look), sets(&back, &y.look));
                    assert_eq!(x.actions, y.actions);
                }
                (Subtable::Reverse { back: xb, map: xm, .. }, Subtable::Reverse { back: yb, map: ym, .. }) => {
                    assert_eq!(sets(&m, xb), sets(&back, yb));
                    assert_eq!(xm, ym);
                }
                (x, y) => assert_eq!(x, y),
            }
        }
    }

    #[test]
    fn text_form_round_trips_and_missing_glyphs_are_dropped_on_export() {
        let (m, mut gid, names) = sample();
        assert_eq!(layout_from_text(&layout_to_text(&m)), m);
        gid.remove("a.sc");
        let gsub = encode_gsub_model(&m, &gid).expect("gsub");
        let mut back = LayoutModel::default();
        import_gsub(&gsub, &names, &mut back);
        assert_eq!(back.lookups.len(), m.lookups.len(), "lookup indices must stay stable");
        assert!(back.lookups[3].subtables.iter().all(|s| matches!(s, Subtable::Alternate(r) if r.is_empty())) || back.lookups[3].subtables.is_empty());
    }

    #[test]
    fn large_tables_switch_to_extension_lookups() {
        let names: Vec<String> = (0..9000).map(|i| format!("g{}", i)).collect();
        let gid: BTreeMap<String, u16> = names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        let mut m = LayoutModel::default();
        for k in 0..12 {
            let rows = (0..4000).map(|i| (format!("g{}", i), vec![format!("g{}", i + 1 + k), format!("g{}", i + 2)])).collect();
            m.lookups.push(Lookup { kind: 2, flag: 0, mark_set: None, subtables: vec![Subtable::Multiple(rows)] });
        }
        m.features = vec![("ccmp".into(), (0..12).collect())];
        m.langsys = vec![LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: vec![0] }];
        let gsub = encode_gsub_model(&m, &gid).expect("gsub");
        assert!(gsub.len() > 0x10000);
        let mut back = LayoutModel::default();
        import_gsub(&gsub, &names, &mut back);
        assert_eq!(back.lookups, m.lookups);
    }
}
