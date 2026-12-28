//! Shaping, one step at a time: which lookup runs in which order, which rule matches at which
//! glyph, and the glyphs with their positions before and after it.
//!
//! The rules are read back from the compiled font, so they are the ones other programs see. The
//! order of features and the matching follow HarfBuzz. The first glyphs of a run and the check of
//! the last ones come from the shaper that draws the text in the app; where the two differ, the
//! run says so. Syllables are reordered for the Indic scripts, Khmer, Myanmar and the scripts of
//! the Universal Shaping Engine. Not covered: Egyptian hieroglyph clusters, Hangul jamo features,
//! stretching marks (`stch`), and marks placed without any rule of the font.

use crate::gpos::{Anchor, MarkRec, PosSubtable, Val};
use crate::gsub::{u16_at, u32_at, ChainRule, LayoutModel, Subtable};
use crate::model::FontProject;
use crate::proof::ShapeOptions;
use std::collections::{BTreeMap, HashMap, HashSet};

mod indic;
mod plan;
pub mod report;
mod syllabic;
mod table;

pub use report::{lines, Run, Step};

const MAX_DEPTH: usize = 64;
const MAX_GLYPHS: usize = 4000;
/// Rules applied from inside other rules, in one run.
const MAX_CALLS: usize = 20_000;

// Glyph classes as lookup flags see them.
const BASE: u16 = 2;
const LIGATURE: u16 = 4;
const MARK: u16 = 8;

/// A glyph of the run while it is shaped.
#[derive(Debug, Clone, Default)]
struct G {
    gid: u16,
    /// The character it stands for, or came from.
    ch: u32,
    class: u16,
    attach_class: u16,
    substituted: bool,
    ligated: bool,
    multiplied: bool,
    lig_id: u8,
    lig_base: bool,
    /// Component, or how many of them for a ligature.
    lig_comp: u8,
    mask: u64,
    syllable: u8,
    cat: u8,
    pos: u8,
    ignorable: bool,
    hidden: bool,
    /// Width of a space the font does not have.
    width: Option<i32>,
    adv: i32,
    dx: i32,
    dy: i32,
    /// Distance to the glyph this one is attached to, 0 for none.
    chain: isize,
    cursive: bool,
    /// Place in the run before the step.
    src: usize,
}

impl G {
    fn is_mark(&self) -> bool {
        self.class & MARK != 0
    }
    fn comp(&self) -> u8 {
        if self.lig_base { 0 } else { self.lig_comp }
    }
    fn comps(&self) -> u8 {
        if self.class & LIGATURE != 0 && self.lig_base { self.lig_comp } else { 1 }
    }
    fn set_comp(&mut self, id: u8, comp: u8) {
        (self.lig_id, self.lig_base, self.lig_comp) = (id, false, comp & 15);
    }
    fn formed_ligature(&self) -> bool {
        self.ligated && !self.multiplied
    }
}

/// One rule that matched.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub lookup: u16,
    /// Subtable from 1: the number of the rule for contextual lookups.
    pub rule: usize,
    /// 0 for a lookup of a feature, more when another rule called it.
    pub depth: usize,
    /// Place in the run before the step.
    pub at: usize,
    pub text: String,
    /// Glyphs the lookup flags told to look past.
    pub skipped: Vec<String>,
}

/// The layout rules of a compiled font, ready to be applied.
pub struct Shaping {
    font: Vec<u8>,
    /// The same font without a lookup, for the glyphs a run starts with.
    bare: Vec<u8>,
    names: Vec<String>,
    gids: HashMap<String, u16>,
    cmap: HashMap<u32, u16>,
    m: LayoutModel,
    sets: Vec<HashSet<u16>>,
    mark_sets: Vec<HashSet<u16>>,
    classes: HashMap<u16, (u16, u16)>,
    widths: Vec<i32>,
}

pub(crate) fn table(font: &[u8], tag: &[u8; 4]) -> Option<(usize, usize)> {
    (0..u16_at(font, 4)).map(|i| 12 + i * 16).find(|r| font.get(*r..r + 4) == Some(tag)).map(|r| (u32_at(font, r + 8), u32_at(font, r + 12)))
}

/// How a lookup is applied: what the plan says and what its flags skip.
#[derive(Clone, Copy)]
struct How {
    pos: bool,
    mask: u64,
    alt: u32,
    zwnj: bool,
    zwj: bool,
    per_syllable: bool,
    random: bool,
    rtl: bool,
    lookup: u16,
    flag: u16,
    mark_set: Option<u16>,
    depth: usize,
}

/// The run and what happens to it.
#[derive(Default)]
struct Buf {
    g: Vec<G>,
    idx: usize,
    /// Glyphs added or removed so far by the running lookup.
    shift: isize,
    serial: u8,
    calls: usize,
    seed: u64,
    found: Vec<Match>,
}

/// Walks over the glyphs a lookup looks at.
struct Walk<'a> {
    how: &'a How,
    context: bool,
    syllable: u8,
    flag: u16,
    mark_set: Option<u16>,
}

#[derive(PartialEq, Clone, Copy)]
enum Skip {
    No,
    Maybe,
    Yes,
}

struct Input {
    at: Vec<usize>,
    end: usize,
    comps: u8,
}

pub(crate) use plan::{is_mark, script_of, typed};

impl Shaping {
    /// Pairs of a glyph and a mark that have anchors for each other.
    pub(crate) fn anchored(&self) -> HashSet<(&str, &str)> {
        let mut out = HashSet::new();
        for t in self.m.pos_lookups.iter().flat_map(|l| &l.subtables) {
            let (marks, bases): (_, Vec<&String>) = match t {
                PosSubtable::MarkBase { marks, bases } | PosSubtable::MarkMark { marks, bases } => (marks, bases.iter().map(|b| &b.0).collect()),
                PosSubtable::MarkLig { marks, ligs } => (marks, ligs.iter().map(|b| &b.0).collect()),
                _ => continue,
            };
            out.extend(marks.iter().flat_map(|m| bases.iter().map(move |b| (b.as_str(), m.0.as_str()))));
        }
        out
    }

    /// Whether the font says that this glyph is a mark.
    pub(crate) fn is_mark(&self, name: &str) -> bool {
        self.gids.get(name).and_then(|g| self.classes.get(g)).is_some_and(|c| c.0 == MARK)
    }

    pub fn new(project: &FontProject, master: &str) -> Self {
        let font = crate::ttf_compiler::compile_static_ttf(project, master);
        let names = crate::ttf_compiler::static_glyph_names(project);
        let mut bare = font.clone();
        for tag in [b"GSUB", b"GPOS"] {
            if let Some((at, _)) = table(&font, tag) {
                let list = u16_at(&font, at + 8);
                if list != 0 && at + list + 2 <= bare.len() {
                    bare[at + list..at + list + 2].fill(0);
                }
            }
        }
        let mut m = LayoutModel::default();
        crate::gsub::start_reading();
        let body = |tag: &[u8; 4]| table(&font, tag).and_then(|(a, n)| font.get(a..a + n)).unwrap_or(&[]);
        crate::gsub::import_gdef(body(b"GDEF"), &names, &mut m);
        crate::gsub::import_gsub(body(b"GSUB"), &names, &mut m);
        crate::gpos::import_gpos(body(b"GPOS"), &names, &mut m);
        let gids: HashMap<String, u16> = names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        let ids = |v: &Vec<String>| -> HashSet<u16> { v.iter().filter_map(|n| gids.get(n).copied()).collect() };
        let (hea, hmtx) = (body(b"hhea"), body(b"hmtx"));
        let long = u16_at(hea, 34).max(1);
        let mut classes: HashMap<u16, (u16, u16)> = HashMap::new();
        for (n, c) in &m.glyph_class {
            if let Some(g) = gids.get(n) {
                classes.insert(*g, (match c { 1 => BASE, 2 => LIGATURE, 3 => MARK, _ => 0 }, m.mark_attach.get(n).copied().unwrap_or(0)));
            }
        }
        let cmap = table(&font, b"cmap").map_or_else(BTreeMap::new, |t| crate::importers::read_cmap(&font, t.0, names.len()));
        Self {
            sets: m.sets.iter().map(ids).collect(),
            mark_sets: m.mark_sets.iter().map(ids).collect(),
            widths: (0..names.len()).map(|g| u16_at(hmtx, g.min(long - 1) * 4) as i32).collect(),
            cmap: cmap.into_iter().flat_map(|(g, u)| u.into_iter().map(move |u| (u, g as u16))).collect(),
            classes,
            bare,
            names,
            gids,
            m,
            font,
        }
    }

    fn name(&self, gid: u16) -> &str {
        self.names.get(gid as usize).map_or(".notdef", |n| n)
    }

    fn gid(&self, name: &str) -> u16 {
        self.gids.get(name).copied().unwrap_or(0)
    }

    fn set_class(&self, g: &mut G, guess: u16) {
        if !self.classes.is_empty() {
            (g.class, g.attach_class) = self.classes.get(&g.gid).copied().unwrap_or((0, 0));
        } else if guess != 0 {
            g.class = guess;
        }
    }

    fn put(&self, g: &mut G, to: &str, guess: u16) {
        g.gid = self.gid(to);
        g.substituted = true;
        self.set_class(g, guess);
    }

    /// Whether the lookup flags let a glyph take part.
    fn seen(&self, g: &G, flag: u16, mark_set: Option<u16>) -> bool {
        if g.class & flag & 0x0E != 0 {
            return false;
        }
        if g.is_mark() {
            if flag & 0x10 != 0 {
                return mark_set.and_then(|s| self.mark_sets.get(s as usize)).is_some_and(|s| s.contains(&g.gid));
            }
            if flag >> 8 != 0 {
                return flag >> 8 == g.attach_class;
            }
        }
        true
    }

    fn walk<'a>(&self, b: &Buf, how: &'a How, from: usize, context: bool) -> Walk<'a> {
        let syllable = if how.per_syllable && from == b.idx { b.g.get(from).map_or(0, |g| g.syllable) } else { 0 };
        Walk { how, context, syllable, flag: how.flag, mark_set: how.mark_set }
    }

    fn skip(&self, w: &Walk, g: &G) -> Skip {
        if !self.seen(g, w.flag, w.mark_set) {
            return Skip::Yes;
        }
        let zwnj = w.how.pos || (w.context && w.how.zwnj);
        let zwj = w.context || w.how.zwj;
        if g.ignorable && !g.substituted && (zwnj || g.ch != 0x200C) && (zwj || g.ch != 0x200D) && (w.how.pos || !g.hidden) {
            return Skip::Maybe;
        }
        Skip::No
    }

    /// `Some(true)` when the glyph matches, `None` when it is passed over.
    fn fits(&self, w: &Walk, g: &G, want: Option<&dyn Fn(u16) -> bool>) -> Option<bool> {
        let skip = self.skip(w, g);
        if skip == Skip::Yes {
            return None;
        }
        let maybe = if (!w.context && g.mask & w.how.mask == 0) || (w.syllable != 0 && w.syllable != g.syllable) {
            Some(false)
        } else {
            want.map(|f| f(g.gid))
        };
        match (maybe, skip) {
            (Some(true), _) | (None, Skip::No) => Some(true),
            (_, Skip::No) => Some(false),
            _ => None,
        }
    }

    /// The next glyph after `i` that takes part, if it matches.
    fn next(&self, b: &Buf, w: &Walk, mut i: usize, want: Option<&dyn Fn(u16) -> bool>) -> Option<usize> {
        while i + 1 < b.g.len() {
            i += 1;
            if let Some(ok) = self.fits(w, &b.g[i], want) {
                return ok.then_some(i);
            }
        }
        None
    }

    fn prev(&self, b: &Buf, w: &Walk, mut i: usize, want: Option<&dyn Fn(u16) -> bool>) -> Option<usize> {
        while i > 0 {
            i -= 1;
            if let Some(ok) = self.fits(w, &b.g[i], want) {
                return ok.then_some(i);
            }
        }
        None
    }

    /// Match the glyphs after the first one of a rule.
    fn input(&self, b: &Buf, how: &How, n: usize, want: &dyn Fn(usize, u16) -> bool) -> Option<Input> {
        let w = self.walk(b, how, b.idx, false);
        let first = &b.g[b.idx];
        let (id, comp) = (first.lig_id, first.comp());
        let mut out = Input { at: vec![b.idx], end: b.idx + 1, comps: first.comps() };
        let mut base_skipped = None;
        for k in 1..n {
            let i = self.next(b, &w, *out.at.last()?, Some(&|g| want(k, g)))?;
            let t = &b.g[i];
            // Glyphs on different parts of a ligature do not go together, unless the ligature
            // itself is skipped.
            if id != 0 && comp != 0 {
                if (t.lig_id, t.comp()) != (id, comp) {
                    let skipped = *base_skipped.get_or_insert_with(|| {
                        let base = b.g[..b.idx].iter().rev().take_while(|g| g.lig_id == id).find(|g| g.comp() == 0);
                        base.is_some_and(|g| self.skip(&w, g) == Skip::Yes)
                    });
                    if !skipped {
                        return None;
                    }
                }
            } else if t.lig_id != 0 && t.comp() != 0 && t.lig_id != id {
                return None;
            }
            out.comps = out.comps.saturating_add(t.comps());
            out.at.push(i);
            out.end = i + 1;
        }
        Some(out)
    }

    fn back(&self, b: &Buf, how: &How, n: usize, want: &dyn Fn(usize, u16) -> bool) -> Option<Vec<usize>> {
        let mut w = self.walk(b, how, b.idx, true);
        if b.shift != 0 {
            w.syllable = 0;
        }
        let (mut at, mut i) = (Vec::new(), b.idx);
        for k in 0..n {
            i = self.prev(b, &w, i, Some(&|g| want(k, g)))?;
            at.push(i);
        }
        Some(at)
    }

    fn look(&self, b: &Buf, how: &How, end: usize, n: usize, want: &dyn Fn(usize, u16) -> bool) -> Option<Vec<usize>> {
        let w = self.walk(b, how, end - 1, true);
        let (mut at, mut i) = (Vec::new(), end - 1);
        for k in 0..n {
            i = self.next(b, &w, i, Some(&|g| want(k, g)))?;
            at.push(i);
        }
        Some(at)
    }

    fn in_set(&self, set: u32, gid: u16) -> bool {
        self.sets.get(set as usize).is_some_and(|s| s.contains(&gid))
    }

    fn note(&self, b: &mut Buf, how: &How, rule: usize, text: String, at: &[usize]) {
        let (lo, hi) = (at.iter().min().copied().unwrap_or(0), at.iter().max().copied().unwrap_or(0));
        let skipped = (lo..=hi).filter(|i| !at.contains(i)).map(|i| self.name(b.g[i].gid).to_string()).collect();
        let at = b.g[b.idx].src;
        b.found.push(Match { lookup: how.lookup, rule: rule + 1, depth: how.depth, at, text, skipped });
    }

    fn joined(&self, b: &Buf, at: &[usize]) -> String {
        at.iter().map(|i| self.name(b.g[*i].gid)).collect::<Vec<_>>().join(" ")
    }

    /// Match a contextual rule at the current glyph and run the lookups it names.
    fn chain(&self, b: &mut Buf, how: &How, no: usize, r: &ChainRule) -> bool {
        if !r.input.first().is_some_and(|s| self.in_set(*s, b.g[b.idx].gid)) {
            return false;
        }
        let Some(input) = self.input(b, how, r.input.len(), &|k, g| self.in_set(r.input[k], g)) else { return false };
        let Some(look) = self.look(b, how, input.end, r.look.len(), &|k, g| self.in_set(r.look[k], g)) else { return false };
        let Some(back) = self.back(b, how, r.back.len(), &|k, g| self.in_set(r.back[k], g)) else { return false };
        let mut text = String::new();
        if !back.is_empty() {
            text = format!("after {}: ", self.joined(b, &back.iter().rev().copied().collect::<Vec<_>>()));
        }
        text += &self.joined(b, &input.at);
        if !look.is_empty() {
            text += &format!(" before {}", self.joined(b, &look));
        }
        let acts: Vec<String> = r.actions.iter().map(|a| format!("lookup {} at {}", a.1, input.at.get(a.0 as usize).map_or("?", |i| self.name(b.g[*i].gid)))).collect();
        text += &if acts.is_empty() { ", left as it is".to_string() } else { format!(", runs {}", acts.join(", ")) };
        let all: Vec<usize> = back.iter().chain(&input.at).chain(&look).copied().collect();
        self.note(b, how, no, text, &all);
        self.act(b, how, input, r);
        true
    }

    fn act(&self, b: &mut Buf, how: &How, input: Input, r: &ChainRule) {
        let (mut at, mut end) = (input.at, input.end as isize);
        for (seq, lookup) in &r.actions {
            let k = *seq as usize;
            let old = b.g.len() as isize;
            if k >= at.len() || at[k] as isize >= old {
                continue;
            }
            b.idx = at[k];
            if !self.call(b, how, *lookup) {
                continue;
            }
            let mut delta = b.g.len() as isize - old;
            if delta == 0 {
                continue;
            }
            // The run grew or shrank: glyphs are taken to be added or removed right after this one.
            end += delta;
            if end < at[k] as isize {
                delta += at[k] as isize - end;
                end = at[k] as isize;
            }
            let mut rest: Vec<usize> = at.split_off(k + 1);
            if delta > 0 {
                (0..delta).for_each(|_| at.push(at[at.len() - 1] + 1));
            } else {
                delta = delta.max(-(rest.len() as isize));
                rest.drain(..(-delta) as usize);
            }
            at.extend(rest.into_iter().map(|i| (i as isize + delta).max(0) as usize));
        }
        b.idx = end.clamp(0, b.g.len() as isize) as usize;
    }

    /// Run a lookup named by a rule at the current glyph.
    fn call(&self, b: &mut Buf, how: &How, lookup: u16) -> bool {
        b.calls += 1;
        if how.depth >= MAX_DEPTH || b.calls > MAX_CALLS || b.g.len() > MAX_GLYPHS {
            return false;
        }
        let Some((flag, mark_set)) = self.flags(how.pos, lookup) else { return false };
        self.apply(b, &How { lookup, flag, mark_set, depth: how.depth + 1, ..*how })
    }

    fn flags(&self, pos: bool, lookup: u16) -> Option<(u16, Option<u16>)> {
        let i = lookup as usize;
        if pos { self.m.pos_lookups.get(i).map(|l| (l.flag, l.mark_set)) } else { self.m.lookups.get(i).map(|l| (l.flag, l.mark_set)) }
    }

    /// Apply the first rule of a lookup that matches at the current glyph and move on.
    fn apply(&self, b: &mut Buf, how: &How) -> bool {
        if b.idx >= b.g.len() {
            return false;
        }
        let i = how.lookup as usize;
        if how.pos {
            self.m.pos_lookups[i].subtables.iter().enumerate().any(|(no, st)| self.position(b, how, no, st))
        } else {
            self.m.lookups[i].subtables.iter().enumerate().any(|(no, st)| self.substitute(b, how, no, st))
        }
    }

    fn substitute(&self, b: &mut Buf, how: &How, no: usize, st: &Subtable) -> bool {
        let i = b.idx;
        let from = self.name(b.g[i].gid).to_string();
        match st {
            Subtable::Single(rows) => {
                let Some((_, to)) = rows.iter().find(|r| r.0 == from) else { return false };
                self.note(b, how, no, format!("{from} → {to}"), &[i]);
                self.put(&mut b.g[i], to, 0);
                b.idx += 1;
            }
            Subtable::Multiple(rows) => {
                let Some((_, to)) = rows.iter().find(|r| r.0 == from) else { return false };
                self.note(b, how, no, if to.is_empty() { format!("{from} is removed") } else { format!("{from} → {}", to.join(" ")) }, &[i]);
                if let [one] = to.as_slice() {
                    self.put(&mut b.g[i], one, 0);
                } else {
                    let old = b.g.remove(i);
                    let guess = if old.class & LIGATURE != 0 { BASE } else { 0 };
                    for (k, t) in to.iter().enumerate() {
                        let mut g = old.clone();
                        if old.lig_id == 0 {
                            g.set_comp(0, k as u8);
                        }
                        g.multiplied = true;
                        self.put(&mut g, t, guess);
                        b.g.insert(i + k, g);
                    }
                    b.shift += to.len() as isize - 1;
                }
                b.idx += to.len();
            }
            Subtable::Alternate(rows) => {
                let Some((_, to)) = rows.iter().find(|r| r.0 == from) else { return false };
                let mut pick = how.alt as usize;
                if how.random && pick == 255 && !to.is_empty() {
                    b.seed = b.seed * 48271 % 2147483647;
                    pick = b.seed as usize % to.len() + 1;
                }
                let Some(t) = pick.checked_sub(1).and_then(|k| to.get(k)) else { return false };
                self.note(b, how, no, format!("{from} → {t} (choice {pick} of {})", to.len()), &[i]);
                self.put(&mut b.g[i], t, 0);
                b.idx += 1;
            }
            Subtable::Ligature(rows) => {
                for (parts, to) in rows.iter().filter(|r| r.0.first() == Some(&from)) {
                    if parts.len() == 1 {
                        self.note(b, how, no, format!("{from} → {to}"), &[i]);
                        self.put(&mut b.g[i], to, 0);
                        b.idx += 1;
                        return true;
                    }
                    if let Some(input) = self.input(b, how, parts.len(), &|k, g| self.name(g) == parts[k]) {
                        self.note(b, how, no, format!("{} → {to}", parts.join(" ")), &input.at);
                        self.ligate(b, input, to);
                        return true;
                    }
                }
                return false;
            }
            Subtable::Chain(r) => return self.chain(b, how, no, r),
            Subtable::Reverse { back, look, map } => {
                let Some((_, to)) = map.iter().find(|r| r.0 == from) else { return false };
                if how.depth > 0 {
                    return false;
                }
                let Some(before) = self.back(b, how, back.len(), &|k, g| self.in_set(back[k], g)) else { return false };
                let Some(after) = self.look(b, how, i + 1, look.len(), &|k, g| self.in_set(look[k], g)) else { return false };
                let mut text = format!("{from} → {to}");
                if !before.is_empty() {
                    text += &format!(" after {}", self.joined(b, &before.iter().rev().copied().collect::<Vec<_>>()));
                }
                if !after.is_empty() {
                    text += &format!(" before {}", self.joined(b, &after));
                }
                self.note(b, how, no, text, &before.iter().chain(&[i]).chain(&after).copied().collect::<Vec<_>>());
                self.put(&mut b.g[i], to, 0);
            }
        }
        true
    }

    fn ligate(&self, b: &mut Buf, input: Input, to: &str) {
        let at = &input.at;
        let marks = at[1..].iter().all(|i| b.g[*i].is_mark());
        let on_base = marks && b.g[at[0]].class & BASE != 0;
        let of_marks = marks && b.g[at[0]].is_mark();
        let real = !on_base && !of_marks;
        let mut id = 0;
        while real && id == 0 {
            b.serial = b.serial.wrapping_add(1);
            id = b.serial & 7;
        }
        let first = &mut b.g[at[0]];
        let (mut last_id, mut last_comps) = (first.lig_id, first.comps());
        let mut so_far = last_comps;
        if real {
            (first.lig_id, first.lig_base, first.lig_comp) = (id, true, input.comps & 15);
        }
        (first.ligated, first.multiplied) = (true, false);
        self.put(first, to, if real { LIGATURE } else { 0 });
        // Marks between the parts now belong to a part of the new ligature.
        let place = |g: &mut G, comp: u8, so_far: u8, last: u8| g.set_comp(id, so_far - last + comp.min(last));
        for w in at.windows(2) {
            if real {
                for g in &mut b.g[w[0] + 1..w[1]] {
                    let comp = if g.comp() == 0 { last_comps } else { g.comp() };
                    place(g, comp, so_far, last_comps);
                }
            }
            let g = &b.g[w[1]];
            (last_id, last_comps) = (g.lig_id, g.comps());
            so_far = so_far.saturating_add(last_comps);
        }
        if !of_marks && last_id != 0 {
            for g in &mut b.g[input.end..] {
                if g.lig_id != last_id || g.comp() == 0 {
                    break;
                }
                place(g, g.comp(), so_far, last_comps);
            }
        }
        for i in at[1..].iter().rev() {
            b.g.remove(*i);
        }
        b.idx = input.end - (at.len() - 1);
        b.shift -= at.len() as isize - 1;
    }

    fn position(&self, b: &mut Buf, how: &How, no: usize, st: &PosSubtable) -> bool {
        let i = b.idx;
        let me = self.name(b.g[i].gid);
        let add = |g: &mut G, v: &Val| {
            g.dx += v[0] as i32;
            g.dy += v[1] as i32;
            g.adv += v[2] as i32;
        };
        match st {
            PosSubtable::Single(rows) => {
                let Some((_, v)) = rows.iter().find(|r| r.0 == me) else { return false };
                self.note(b, how, no, format!("{me}: {}", said(v)), &[i]);
                add(&mut b.g[i], v);
                b.idx += 1;
            }
            PosSubtable::Pair(_) | PosSubtable::PairClass { .. } => {
                let covered = match st {
                    PosSubtable::Pair(rows) => rows.iter().any(|r| r.0 == me),
                    PosSubtable::PairClass { first, .. } => first.iter().any(|s| self.in_set(*s, b.g[i].gid)),
                    _ => false,
                };
                if !covered {
                    return false;
                }
                let Some(j) = self.next(b, &self.walk(b, how, i, false), i, None) else { return false };
                let other = self.name(b.g[j].gid);
                let (v, w) = match st {
                    PosSubtable::Pair(rows) => match rows.iter().find(|r| r.0 == me && r.1 == other) {
                        Some(r) => (r.2, r.3),
                        None => return false,
                    },
                    PosSubtable::PairClass { first, second, values } => {
                        let row = first.iter().position(|s| self.in_set(*s, b.g[i].gid)).unwrap_or(0);
                        let col = second.iter().position(|s| self.in_set(*s, b.g[j].gid)).map_or(0, |c| c + 1);
                        match values.get(row * (second.len() + 1) + col) {
                            Some(v) => *v,
                            None => return false,
                        }
                    }
                    _ => return false,
                };
                if v != [0; 4] || w != [0; 4] {
                    let tail = if w == [0; 4] { String::new() } else { format!(", {other}: {}", said(&w)) };
                    self.note(b, how, no, format!("{me} {other}: {}{tail}", said(&v)), &[i, j]);
                }
                add(&mut b.g[i], &v);
                add(&mut b.g[j], &w);
                b.idx = if w == [0; 4] { j } else { j + 1 };
            }
            PosSubtable::Cursive(rows) => {
                let of = |n: &str| rows.iter().find(|r| r.0 == n);
                let Some((_, Some(entry), _)) = of(me) else { return false };
                let Some(j) = self.prev(b, &self.walk(b, how, i, false), i, None) else { return false };
                let Some((left, _, Some(exit))) = of(self.name(b.g[j].gid)) else { return false };
                self.note(b, how, no, format!("exit of {left} ({}, {}) meets entry of {me} ({}, {})", exit.0, exit.1, entry.0, entry.1), &[j, i]);
                self.attach_cursive(b, how, j, *entry, *exit);
                b.idx += 1;
            }
            PosSubtable::MarkMark { marks, bases } => {
                let Some(mark) = marks.iter().find(|r| r.0 == me) else { return false };
                return self.mark_on_mark(b, how, no, mark, bases);
            }
            PosSubtable::MarkBase { marks, bases } => {
                let Some(mark) = marks.iter().find(|r| r.0 == me) else { return false };
                let w = Walk { flag: 8, mark_set: None, ..self.walk(b, how, 0, false) };
                let Some(j) = (0..i).rev().find(|&j| {
                    self.fits(&w, &b.g[j], None) == Some(true) && (first_part(&b.g, j) || bases.iter().any(|r| r.0 == self.name(b.g[j].gid)))
                }) else { return false };
                let base = self.name(b.g[j].gid).to_string();
                let Some((_, row)) = bases.iter().find(|r| r.0 == base) else { return false };
                return self.attach(b, how, no, mark, row, j, &base);
            }
            PosSubtable::MarkLig { marks, ligs } => {
                let Some(mark) = marks.iter().find(|r| r.0 == me) else { return false };
                let w = Walk { flag: 8, mark_set: None, ..self.walk(b, how, 0, false) };
                let Some(j) = (0..i).rev().find(|&j| self.fits(&w, &b.g[j], None) == Some(true)) else { return false };
                let lig = self.name(b.g[j].gid);
                let Some((_, parts)) = ligs.iter().find(|r| r.0 == lig).filter(|r| !r.1.is_empty()) else { return false };
                let (id, g) = (b.g[j].lig_id, &b.g[i]);
                let own = if id != 0 && id == g.lig_id && g.comp() > 0 { (g.comp() as usize).min(parts.len()) } else { parts.len() };
                return self.attach(b, how, no, mark, &parts[own - 1], j, &format!("part {own} of {} of {lig}", parts.len()));
            }
            PosSubtable::Chain(r) => return self.chain(b, how, no, r),
        }
        true
    }

    fn mark_on_mark(&self, b: &mut Buf, how: &How, no: usize, mark: &MarkRec, bases: &[(String, Vec<Anchor>)]) -> bool {
        let i = b.idx;
        let mut w = self.walk(b, how, i, false);
        w.flag &= !0x0E;
        let Some(j) = self.prev(b, &w, i, None).filter(|j| b.g[*j].is_mark()) else { return false };
        let (x, y) = (&b.g[i], &b.g[j]);
        let together = if x.lig_id == y.lig_id { x.lig_id == 0 || x.comp() == y.comp() } else { (x.lig_id > 0 && x.comp() == 0) || (y.lig_id > 0 && y.comp() == 0) };
        let base = self.name(y.gid).to_string();
        let Some((_, row)) = bases.iter().find(|r| together && r.0 == base) else { return false };
        self.attach(b, how, no, mark, row, j, &base)
    }

    #[allow(clippy::too_many_arguments)]
    fn attach(&self, b: &mut Buf, how: &How, no: usize, mark: &MarkRec, row: &[Anchor], j: usize, on: &str) -> bool {
        let Some(Some(to)) = row.get(mark.1 as usize) else { return false };
        let i = b.idx;
        self.note(b, how, no, format!("{} ({}, {}) on {on} ({}, {})", mark.0, mark.2 .0, mark.2 .1, to.0, to.1), &[j, i]);
        let g = &mut b.g[i];
        (g.dx, g.dy) = (to.0 as i32 - mark.2 .0 as i32, to.1 as i32 - mark.2 .1 as i32);
        (g.chain, g.cursive) = (j as isize - i as isize, false);
        b.idx += 1;
        true
    }

    fn attach_cursive(&self, b: &mut Buf, how: &How, i: usize, entry: (i16, i16), exit: (i16, i16)) {
        let (j, g) = (b.idx, &mut b.g);
        if how.rtl {
            let d = exit.0 as i32 + g[i].dx;
            g[i].adv -= d;
            g[i].dx -= d;
            g[j].adv = entry.0 as i32 + g[j].dx;
        } else {
            g[i].adv = exit.0 as i32 + g[i].dx;
            let d = entry.0 as i32 + g[j].dx;
            g[j].adv -= d;
            g[j].dx -= d;
        }
        let up = entry.1 as i32 - exit.1 as i32;
        let (child, parent, up) = if how.flag & 1 != 0 { (i, j, up) } else { (j, i, -up) };
        turn_chain(g, child, parent);
        g[child].cursive = true;
        g[child].chain = parent as isize - child as isize;
        g[child].dy = up;
        if g[parent].chain == -g[child].chain {
            (g[parent].chain, g[parent].dy) = (0, 0);
        }
    }

    /// Run one lookup over the whole run. The matches are in `b.found`.
    fn run_lookup(&self, b: &mut Buf, how: &How) {
        b.shift = 0;
        let backwards = !how.pos && self.m.lookups[how.lookup as usize].kind == 8;
        let takes = |g: &G| g.mask & how.mask != 0 && self.seen(g, how.flag, how.mark_set);
        if backwards {
            for i in (0..b.g.len()).rev() {
                b.idx = i;
                if takes(&b.g[i]) {
                    self.apply(b, how);
                }
            }
            return;
        }
        b.idx = 0;
        while b.idx < b.g.len() && b.g.len() <= MAX_GLYPHS && b.calls <= MAX_CALLS {
            if !takes(&b.g[b.idx]) || !self.apply(b, how) {
                b.idx += 1;
            }
        }
    }

    /// Whether a lookup has a rule for exactly these glyphs.
    fn would(&self, lookup: u16, glyphs: &[u16], no_context: bool) -> bool {
        let Some(l) = self.m.lookups.get(lookup as usize) else { return false };
        let names: Vec<&str> = glyphs.iter().map(|g| self.name(*g)).collect();
        let one = names.len() == 1;
        l.subtables.iter().any(|st| match st {
            Subtable::Single(r) => one && r.iter().any(|r| r.0 == names[0]),
            Subtable::Multiple(r) | Subtable::Alternate(r) => one && r.iter().any(|r| r.0 == names[0]),
            Subtable::Reverse { map, .. } => one && map.iter().any(|r| r.0 == names[0]),
            Subtable::Ligature(r) => r.iter().any(|r| r.0.len() == names.len() && r.0.iter().zip(&names).all(|(a, b)| a == b)),
            Subtable::Chain(r) => (!no_context || (r.back.is_empty() && r.look.is_empty())) && r.input.len() == glyphs.len() && r.input.iter().zip(glyphs).all(|(s, g)| self.in_set(*s, *g)),
        })
    }
}

/// Marks go to the first glyph of several that came from one, unless it holds a mark.
fn first_part(g: &[G], i: usize) -> bool {
    !g[i].multiplied || g[i].comp() == 0 || i == 0 || {
        let p = &g[i - 1];
        p.is_mark() || !p.multiplied || g[i].lig_id != p.lig_id || g[i].comp() != p.comp() + 1
    }
}

/// Let the glyphs that hung on `i` hang the other way round, up to the new parent.
fn turn_chain(g: &mut [G], i: usize, parent: usize) {
    let mut path = Vec::new();
    let mut k = i;
    while g[k].chain != 0 && g[k].cursive && path.len() <= g.len() {
        let c = std::mem::take(&mut g[k].chain);
        let j = (k as isize + c) as usize;
        if j == parent || j >= g.len() {
            break;
        }
        path.push((k, j, c));
        k = j;
    }
    for (k, j, c) in path.into_iter().rev() {
        g[j].dy = -g[k].dy;
        (g[j].chain, g[j].cursive) = (-c, true);
    }
}

/// Positions as they are drawn: attached glyphs follow what they hang on.
fn settle(g: &mut [G], rtl: bool) {
    fn one(g: &mut [G], i: usize, rtl: bool) {
        let c = std::mem::take(&mut g[i].chain);
        let j = (i as isize + c) as usize;
        if c == 0 || j >= g.len() {
            return;
        }
        one(g, j, rtl);
        g[i].dy += g[j].dy;
        if !g[i].cursive {
            g[i].dx += g[j].dx;
            if j < i {
                g[i].dx += if rtl { g[j + 1..=i].iter().map(|k| k.adv).sum::<i32>() } else { -g[j..i].iter().map(|k| k.adv).sum::<i32>() };
            }
        }
    }
    (0..g.len()).for_each(|i| one(g, i, rtl));
}

fn said(v: &Val) -> String {
    let mut out = Vec::new();
    if v[2] != 0 || v[0] == 0 && v[1] == 0 {
        out.push(format!("width {:+}", v[2]));
    }
    if v[0] != 0 || v[1] != 0 {
        out.push(format!("moved by ({}, {})", v[0], v[1]));
    }
    out.join(", ")
}

/// Shape `text` step by step. It is cut where the script or the direction changes, in the order
/// it is read.
pub fn trace(s: &Shaping, project: &FontProject, text: &str, opt: &ShapeOptions) -> Result<Vec<Run>, String> {
    let text = plan::typed(project, text)?;
    if text.trim().is_empty() {
        return Err("type a text to follow through the features".into());
    }
    if text.chars().count() > 400 {
        return Err("at most 400 characters at a time".into());
    }
    Ok(plan::pieces(&text, opt.script.as_deref())?.into_iter().map(|p| s.run(&p, opt)).collect())
}

#[cfg(test)]
mod tests;
