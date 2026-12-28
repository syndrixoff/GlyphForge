//! Syllables of Khmer, Myanmar and the scripts of the Universal Shaping Engine (Sinhala, Tibetan,
//! Javanese and others): the first glyphs, the syllables, and the glyphs moved where the rules
//! expect them. After the OpenType script development specifications and HarfBuzz.

use super::plan::{Kind, Pause, Plan};
use super::table::{CLASS, COMPOSE, MARKS, NONSPACING, ORDER, SPLIT};
use super::*;
use std::collections::BTreeSet;

// Syllable types, in the low four bits of `G::syllable`.
const VIRAMA_END: u8 = 1;
const SAKOT_END: u8 = 2;
const STANDARD: u8 = 3;
const BROKEN: u8 = 4;
const SYMBOL: u8 = 7;
const OTHER: u8 = 8;

/// The rules of a syllable over the letters of `table::CLASS`, the longest match first.
const USE: &[(u8, &str)] = &[
    (VIRAMA_END, "[Rs]?[BG]m*M*(([HvIk]B|S)m*M*)*IZ?"),
    (SAKOT_END, "[Rs]?[BG]m*M*(([HvIk]B|S)m*M*)*d?a?b?c?(4*1*2*3*|H)v?8*5*6*7*(kB)*kZ?"),
    (STANDARD, "[Rs]?[BG]m*M*(([HvIk]B|S)m*M*)*d?a?b?c?(4*1*2*3*|H)v?8*5*6*7*(kB)*f*g*h*(y*Y*|z?)Z?"),
    (5, "N(nN)*nZ?"),
    (6, "N(nN)*Z?"),
    (SYMBOL, "[OG](m*M*(([HvIk]B|S)m*M*)*d?a?b?c?(4*1*2*3*|H)v?8*5*6*7*(kB)*(f*g*h*(y*Y*|z?)|k)|x+X*|X+|m*M*(([HvIk]B|S)m*M*)*I)?Z?"),
    (BROKEN, "R?(m*M*(([HvIk]B|S)m*M*)*d?a?b?c?(4*1*2*3*|H)v?8*5*6*7*(kB)*(f*g*h*(y*Y*|z?)|k)|x+X*|X+|m*M*(([HvIk]B|S)m*M*)*I|(nN)*n|(nN)+)Z?"),
];

/// Coeng and letter pairs, then signs: `[jz]?R` is a register shifter.
const KHMER: &[(u8, &str)] = &[
    (0, "([CrV]([jz]?R)?|P|D)R?(H[CrV]([jz]?R)?)*(H|([jz]*X)*4?([jz]*X)*2?([jz]*X)*([jz]?1)?([jz]*X)*3?([jz]*X)*(H[CrV])?Y*)"),
    (BROKEN, "R?(H[CrV]([jz]?R)?)*(H|([jz]*X)*4?([jz]*X)*2?([jz]*X)*([jz]?1)?([jz]*X)*3?([jz]*X)*(H[CrV])?Y*)"),
];

const MYANMAR: &[(u8, &str)] = &[
    (0, "(raH|s)?[CrIGD]v?(H[CrI]v?)*(H|a*y?a?m?((wh?l?|hl?|l)a?)?(4v?)*1*2*A*(ba?)?(3h?l?a*1*A*(ba?)?)*(S|tA*b?a?)*[jz]?)"),
    (BROKEN, "(raH)?v?(H[CrI]v?)*(H|a*y?a?m?((wh?l?|hl?|l)a?)?(4v?)*1*2*A*(ba?)?(3h?l?a*1*A*(ba?)?)*(S|tA*b?a?)*[jz]?)"),
];

/// Places a match can have reached.
type Ends = BTreeSet<usize>;

struct Pattern<'a> {
    rule: &'a [u8],
    kinds: &'a [u8],
}

impl Pattern<'_> {
    fn any(&self, i: &mut usize, at: &Ends) -> Ends {
        let mut out = self.sequence(i, at);
        while self.rule.get(*i) == Some(&b'|') {
            *i += 1;
            out.extend(self.sequence(i, at));
        }
        out
    }

    fn sequence(&self, i: &mut usize, at: &Ends) -> Ends {
        let mut now = at.clone();
        while !matches!(self.rule.get(*i), None | Some(b'|' | b')')) {
            now = self.item(i, &now);
        }
        now
    }

    fn atom(&self, i: &mut usize, at: &Ends) -> Ends {
        let step = |set: &[u8]| at.iter().filter(|k| self.kinds.get(**k).is_some_and(|c| set.contains(c))).map(|k| k + 1).collect();
        let c = self.rule[*i];
        *i += 1;
        match c {
            b'(' => {
                let out = self.any(i, at);
                *i += 1;
                out
            }
            b'[' => {
                let from = *i;
                while self.rule[*i] != b']' {
                    *i += 1;
                }
                *i += 1;
                step(&self.rule[from..*i - 1])
            }
            _ => step(&[c]),
        }
    }

    fn item(&self, i: &mut usize, at: &Ends) -> Ends {
        let from = *i;
        let mut out = self.atom(i, at);
        let after = self.rule.get(*i).copied();
        match after {
            Some(b'?') => out.extend(at),
            Some(b'*' | b'+') => {
                let mut new = out.clone();
                while !new.is_empty() {
                    let next = self.atom(&mut from.clone(), &new);
                    new = &next - &out;
                    out.extend(&new);
                }
                if after == Some(b'*') {
                    out.extend(at);
                }
            }
            _ => return out,
        }
        *i += 1;
        out
    }
}

/// The longest syllable from `from` on: where it ends and what it is.
fn longest(rules: &[(u8, &str)], kinds: &[u8], from: usize) -> (usize, u8) {
    let mut best = (from, OTHER);
    for (what, rule) in rules {
        let p = Pattern { rule: rule.as_bytes(), kinds };
        if let Some(end) = p.any(&mut 0, &Ends::from([from])).last().filter(|e| **e > best.0) {
            best = (*end, *what);
        }
    }
    // Joiners alone ask for no dotted circle.
    if best.1 == BROKEN && kinds[from..best.0].iter().all(|k| b"jz".contains(k)) {
        best.1 = OTHER;
    }
    if best.0 == from { (from + 1, OTHER) } else { best }
}

fn within<T: Copy>(t: &[T], u: u32, range: impl Fn(T) -> (u32, u32)) -> Option<T> {
    let i = t.partition_point(|r| range(*r).1 < u);
    t.get(i).copied().filter(|r| range(*r).0 <= u)
}

pub fn nonspacing(u: u32) -> bool {
    within(NONSPACING, u, |r| r).is_some()
}

/// A mark of any kind, spacing ones too.
fn is_mark_at_all(u: u32) -> bool {
    within(MARKS, u, |r| r).is_some()
}

/// Order of marks after the same letter.
fn order(u: u32) -> u8 {
    within(ORDER, u, |r| (r.0, r.1)).map_or(0, |r| r.2)
}

fn class(kind: Kind, u: u32) -> u8 {
    if kind != Kind::Universal {
        match u {
            0x200C => return b'z',
            0x200D => return b'j',
            0x25CC => return b'D',
            0xA0 | 0xD7 | 0x2D | 0x30..=0x39 | 0x2010..=0x2015 => return if kind == Kind::Khmer { b'P' } else { b'G' },
            0xFE00..=0xFE0F => return if kind == Kind::Khmer { b'O' } else { b'v' },
            _ => {}
        }
    }
    within(CLASS, u, |r| (r.0, r.1)).map_or(b'O', |r| r.2)
}

/// A vowel letter and a sign that together look like another letter: a dotted circle parts them.
fn looks_like_other(a: u32, b: u32) -> bool {
    matches!(
        (a, b),
        (0xD85, 0xDCF..=0xDD1) | (0xD8B | 0xD8F | 0xD94, 0xDDF) | (0xD8D, 0xDD8) | (0xD91, 0xDCA | 0xDD9 | 0xDDA | 0xDDC..=0xDDE) | (0x11005, 0x11038) | (0x1100B, 0x1103E) | (0x1100F, 0x11042)
            | (0x11481, 0x114B0) | (0x1148B | 0x1148D, 0x114BA) | (0x114AA, 0x114B5 | 0x114B6) | (0x11600 | 0x11601, 0x11639 | 0x1163A)
            | (0x11680, 0x116AD | 0x116B4 | 0x116B5) | (0x11686, 0x116B2)
    )
}

/// Take a sign apart, all the way down; false when the font lacks a part.
fn split(s: &Shaping, u: u32, out: &mut Vec<u32>) -> bool {
    let has = |u: u32| s.cmap.contains_key(&u);
    let Some(&(_, a, b)) = SPLIT.iter().find(|t| t.0 == u) else { return false };
    if !has(b) {
        return false;
    }
    if !split(s, a, out) {
        if !has(a) {
            return false;
        }
        out.push(a);
    }
    // Some Khmer signs keep themselves as the second part.
    if b == u || !split(s, b, out) {
        out.push(b);
    }
    true
}

/// The first glyphs of a run: signs of two parts are taken apart and marks sorted.
pub fn first(s: &Shaping, text: &str, plan: &Plan) -> Vec<G> {
    let mut chars = Vec::new();
    let circle = plan.kind == Kind::Universal && s.cmap.contains_key(&0x25CC);
    let mut before = 0;
    for c in text.chars() {
        if circle && looks_like_other(before, c as u32) {
            chars.push(0x25CC);
        }
        before = c as u32;
        if !split(s, before, &mut chars) {
            chars.push(before);
        }
    }
    let mut i = 0;
    while i < chars.len() {
        let n = chars[i..].iter().take_while(|u| order(**u) != 0).count();
        chars[i..i + n].sort_by_key(|u| order(*u));
        i += n + 1;
    }
    let mut out: Vec<u32> = Vec::new();
    for u in chars {
        let whole = out.last().and_then(|a| COMPOSE.iter().find(|t| (t.1, t.2) == (*a, u) && s.cmap.contains_key(&t.0)));
        match (whole, out.last_mut()) {
            (Some(t), Some(last)) => *last = t.0,
            _ => out.push(u),
        }
    }
    out.into_iter()
        .map(|u| {
            let mut g = s.glyph(u, s.cmap.get(&u).copied().unwrap_or(0), plan.start);
            g.cat = class(plan.kind, u);
            g
        })
        .collect()
}

fn syllables(g: &[G]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < g.len() {
        let n = g[i..].iter().take_while(|x| x.syllable == g[i].syllable).count();
        out.push((i, i + n));
        i += n;
    }
    out
}

fn find(plan: &Plan, tag: &str, g: &mut [G]) {
    let rules = match plan.kind {
        Kind::Khmer => KHMER,
        Kind::Myanmar => MYANMAR,
        _ => USE,
    };
    // The universal rules look past joiners of glyphs, and a non-joiner before a mark.
    let seen: Vec<usize> = (0..g.len())
        .filter(|i| plan.kind != Kind::Universal || (g[*i].cat != b'C' && !(g[*i].cat == b'Z' && g[i + 1..].iter().find(|x| x.cat != b'C').is_some_and(|x| is_mark_at_all(x.ch)))))
        .collect();
    let kinds: Vec<u8> = seen.iter().map(|i| g[*i].cat).collect();
    // Joiners at the very start belong to no syllable.
    let (mut k, mut serial, mut from) = (0, 1u8, seen.first().copied().unwrap_or(g.len()));
    g[..from].iter_mut().for_each(|g| g.syllable = 0);
    while k < kinds.len() {
        let (end, what) = longest(rules, &kinds, k);
        let to = seen.get(end).copied().unwrap_or(g.len());
        g[from..to].iter_mut().for_each(|g| g.syllable = serial << 4 | what);
        serial = if serial == 15 { 1 } else { serial + 1 };
        (k, from) = (end, to);
    }
    if plan.kind != Kind::Universal {
        return;
    }
    // A repha is one letter or up to three glyphs at the start of a syllable.
    for (a, e) in syllables(g) {
        let n = if g[a].syllable == 0 { 0 } else if g[a].cat == b'R' { 1 } else { 3.min(e - a) };
        g[a..a + n].iter_mut().for_each(|g| g.mask |= plan.bit("rphf"));
    }
    // Forms of whole syllables, for scripts that are not joined letter by letter.
    if matches!(tag, "mong" | "nko " | "mand" | "adlm" | "phag" | "rohg" | "mani" | "phlp" | "sogd" | "ougr" | "chrs" | "syrc") {
        return;
    }
    let mut last: Option<(usize, usize, bool)> = None; // place of the syllable before, and whether it ends a word so far
    for (a, e) in syllables(g) {
        if g[a].syllable == 0 {
            continue;
        }
        if g[a].syllable & 15 == OTHER {
            last = None;
            continue;
        }
        if let Some((from, to, alone)) = last {
            let (old, new) = if alone { (plan.bit("isol"), plan.bit("init")) } else { (plan.bit("fina"), plan.bit("medi")) };
            g[from..to].iter_mut().for_each(|g| g.mask = g.mask & !old | new);
        }
        let form = plan.bit(if last.is_some() { "fina" } else { "isol" });
        g[a..e].iter_mut().for_each(|g| g.mask |= form);
        last = Some((a, e, last.is_none()));
    }
}

/// A dotted circle carries the signs of a syllable without a letter.
fn circles(s: &Shaping, plan: &Plan, g: &mut Vec<G>) {
    let Some(gid) = s.cmap.get(&0x25CC).copied() else { return };
    for (a, e) in syllables(g).into_iter().rev().filter(|r| g[r.0].syllable & 15 == BROKEN).collect::<Vec<_>>() {
        let at = a + g[a..e].iter().take_while(|g| g.cat == b'R' && plan.kind == Kind::Universal).count();
        let mut c = s.glyph(0x25CC, gid, g[a].mask);
        (c.cat, c.syllable, c.src) = (if plan.kind == Kind::Universal { b'B' } else { b'D' }, g[a].syllable, g[a].src);
        g.insert(at, c);
    }
}

/// Move the glyph at `from` back to `to`.
fn back(g: &mut [G], from: usize, to: usize) {
    g[to..=from].rotate_right(1);
}

fn khmer(plan: &Plan, g: &mut [G]) {
    let below = plan.bit("blwf") | plan.bit("abvf") | plan.bit("pstf");
    g.iter_mut().skip(1).for_each(|g| g.mask |= below);
    let mut coengs = 0;
    for i in 1..g.len() {
        if g[i].cat == b'H' && coengs <= 2 && i + 1 < g.len() {
            coengs += 1;
            // Coeng and ro go before the base.
            if g[i + 1].cat == b'r' {
                g[i..i + 2].iter_mut().for_each(|g| g.mask |= plan.bit("pref"));
                g[..i + 2].rotate_right(2);
                g[i + 2..].iter_mut().for_each(|g| g.mask |= plan.bit("cfar"));
                coengs = 3;
            }
        } else if g[i].cat == b'4' {
            back(g, i, 0);
        }
    }
}

fn myanmar(g: &mut [G]) {
    const PRE_M: u8 = 2;
    const PRE_C: u8 = 3;
    const BASE_C: u8 = 4;
    const AFTER_MAIN: u8 = 5;
    const BEFORE_SUB: u8 = 7;
    const BELOW_C: u8 = 8;
    const AFTER_SUB: u8 = 9;
    let end = g.len();
    let letter = |g: &G| !g.ligated && b"CrIGD".contains(&g.cat);
    let kinzi = end >= 3 && g[0].cat == b'r' && g[1].cat == b'a' && g[2].cat == b'H';
    let limit = if kinzi { 3 } else { 0 };
    let base = (limit..end).find(|i| letter(&g[*i])).unwrap_or(if kinzi { 0 } else { limit });
    let mut i = 0;
    while i < limit {
        g[i].pos = AFTER_MAIN;
        i += 1;
    }
    while i < base {
        g[i].pos = PRE_C;
        i += 1;
    }
    if i < end {
        g[i].pos = BASE_C;
        i += 1;
    }
    let mut pos = AFTER_MAIN;
    for i in i..end {
        g[i].pos = match g[i].cat {
            b'm' => PRE_C,
            b'4' => PRE_M,
            b'v' => g[i.saturating_sub(1)].pos,
            b'2' if pos == AFTER_MAIN => {
                pos = BELOW_C;
                pos
            }
            b'A' if pos == BELOW_C => BEFORE_SUB,
            b'2' => pos,
            _ => {
                if pos == BELOW_C {
                    pos = AFTER_SUB;
                }
                pos
            }
        };
    }
    g.sort_by_key(|g| g.pos);
    // Several signs on the left read the other way round, each with what goes with it.
    let left: Vec<usize> = (0..end).filter(|i| g[*i].pos == PRE_M).collect();
    if let (Some(&a), Some(&z)) = (left.first(), left.last()) {
        if a < z {
            g[a..=z].reverse();
            let mut i = a;
            for j in a..=z {
                if g[j].cat == b'4' {
                    g[i..=j].reverse();
                    i = j + 1;
                }
            }
        }
    }
}

/// Repha goes after the base, left signs before it.
fn universal(g: &mut [G]) {
    let halant = |g: &G| !g.ligated && b"HvI".contains(&g.cat);
    let end = g.len();
    if g[0].cat == b'R' && end > 1 {
        for i in 1..end {
            let after = b"fghyYzabcd12345678".contains(&g[i].cat) || halant(&g[i]);
            if after || i == end - 1 {
                g[..=i - usize::from(after)].rotate_left(1);
                break;
            }
        }
    }
    let mut to = 0;
    for i in 0..end {
        if halant(&g[i]) {
            to = i + 1;
        } else if matches!(g[i].cat, b'4' | b'8') && g[i].comp() == 0 && to < i {
            back(g, i, to);
        }
    }
}

/// What happens at a pause between two groups of features. Returns a title when there is
/// something to show.
pub(super) fn pause(s: &Shaping, plan: &Plan, tag: &str, p: Pause, b: &mut Buf) -> Option<&'static str> {
    match p {
        Pause::Syllables => find(plan, tag, &mut b.g),
        // Before the basic forms, whose contexts see the circle.
        Pause::Circles => {
            b.g.iter_mut().for_each(|g| g.substituted = false);
            circles(s, plan, &mut b.g);
            return Some("signs without a letter get a dotted circle");
        }
        Pause::ClearSubst => b.g.iter_mut().for_each(|g| g.substituted = false),
        Pause::RecordRphf => {
            for (a, e) in syllables(&b.g) {
                let rphf = plan.bit("rphf");
                if let Some(g) = b.g[a..e].iter_mut().take_while(|g| g.mask & rphf != 0).find(|g| g.substituted) {
                    g.cat = b'R';
                }
            }
        }
        Pause::RecordPref => {
            for (a, e) in syllables(&b.g) {
                if let Some(g) = b.g[a..e].iter_mut().find(|g| g.substituted) {
                    g.cat = b'4';
                }
            }
        }
        Pause::Reorder => {
            if plan.kind != Kind::Universal {
                circles(s, plan, &mut b.g);
            }
            for (a, e) in syllables(&b.g) {
                let what = if b.g[a].syllable == 0 { OTHER } else { b.g[a].syllable & 15 };
                let g = &mut b.g[a..e];
                match plan.kind {
                    Kind::Khmer if matches!(what, 0 | BROKEN) => khmer(plan, g),
                    Kind::Myanmar if matches!(what, 0 | BROKEN) => myanmar(g),
                    Kind::Universal if matches!(what, VIRAMA_END | SAKOT_END | STANDARD | SYMBOL | BROKEN) => universal(g),
                    _ => {}
                }
            }
            return Some("syllables are put in the order the rules expect");
        }
        Pause::Clear => b.g.iter_mut().for_each(|g| g.syllable = 0),
        Pause::LastReorder | Pause::None => {}
    }
    None
}
