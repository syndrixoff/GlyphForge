//! The Indic part of shaping: syllables, the glyphs in the order the rules expect, and the last
//! reordering after the basic forms. After the OpenType specifications and HarfBuzz, for the nine
//! scripts from Devanagari to Malayalam.

use super::plan::{Pause, Plan};
use super::*;

/// From a code point on: kind and place of each character. Kinds: `c` consonant, `R` ra, `v`
/// vowel, `n` nukta, `h` halant, `m` vowel sign, `t` one after its consonant, `s` modifier,
/// `a` accent, `p` placeholder, `r` register shifter, `f` encoded reph, `k` medial, `y` symbol,
/// `S` consonant with stacker, `.` anything else. Places are the `PLACE_` numbers in base 16.
const TABLE: &[(u32, &str, &str)] = &[
    (0x0900, "ssssvvvvvvvvvvvvvvvvvcccccccccccccccccccccccccccRcccccccccmmnymmmmmmmmmmmmmmmhmm.aassmmmccccccccvvmm..pppppppppp..vvvvvvcccccccc",
     "dddd44444444444444444444444444444444444444444444444444444499ed929999999999999829edddd999444444444499ee4444444444ee44444444444444"),
    (0x0980, "psss.vvvvvvvv..vv..vvcccccccccccccccccccc.ccccccR.c...cccc..nymmmmmmm..mm..mmhc........m....cc.cvvmm..ppppppppppRc..........p.s.",
     "4ddde44444444ee44ee4444444444444444444444e4444444e4eee4444eeedc2c9999ee22eecc84eeeeeeeeceeee44e44499ee444444444444eeeeeeeeee4ede"),
    (0x0A00, ".sss.vvvvvv....vv..vvcccccccccccccccccccc.ccccccR.cc.cc.cc..n.mmtmm....mm..mmh...m.......cccc.c.......ppppppppppsscc.k..........",
     "eddde444444eeee44ee4444444444444444444444e4444444e44e44e44eeeec2ccceeeecceecc8eee8eeeeeee4444e4eeeeeee4444444444dd44e4eeeeeeeeee"),
    (0x0A80, ".sss.vvvvvvvvv.vvv.vvcccccccccccccccccccc.ccccccR.cc.ccccc..nymmmmmmmm.mmm.mmh..................vvmm..pppppppppp.........canannn",
     "eddde444444444e444e4444444444444444444444e4444444e44e44444eeedc2ccccc9e99cecc8eeeeeeeeeeeeeeeeee44ccee4444444444eeeeeeeee4dedeee"),
    (0x0B00, ".sss.vvvvvvvv..vv..vvcccccccccccccccccccc.ccccccR.cc.ccccc..nymmmmmmm..mm..mmh.......nmm....cc.cvvmm..pppppppppp.c..............",
     "e7dde44444444ee44ee4444444444444444444444e4444444e44e44444eeedc5c9999ee25eecc8eeeeeeee5ceeee44e44499ee4444444444e4eeeeeeeeeeeeee"),
    (0x0B80, "..s..vvvvvv...vvv.vvvc...cc.c.cc...cc...ccc...ccRccccccccc....mmmmm...mmm.mmmh.........m..............pppppppppp................",
     "eedee444444eee444e4444eee44e4e44eee44eee444eee444444444444eeeecc9cceee222eccc6eeeeeeeeeceeeeeeeeeeeeee4444444444eeeeeeeeeeeeeeee"),
    (0x0C00, "sssssvvvvvvvv.vvv.vvvcccccccccccccccccccc.ccccccRccccccccc..nymmmmmmm.mmm.mmmh.......mm.ccc..c..vvmm..pppppppppp................",
     "ddddd44444444e444e44444444444444444444444e4444444444444444eeed7777799e777e7776eeeeeee77e444ee4ee4477ee4444444444eeeeeeeeeeeeeeee"),
    (0x0C80, "psss.vvvvvvvv.vvv.vvvcccccccccccccccccccc.ccccccRccc.ccccc..nymmmmmmm.mmm.mmmh.......mm......cc.vvmm..pppppppppp.SSs............",
     "4ddde44444444e444e44444444444444444444444e4444444444e44444eeed7777799e799e9976eeeeeee99eeeeee44e4477ee4444444444e44deeeeeeeeeeee"),
    (0x0D00, "sssspvvvvvvvv.vvv.vvvcccccccccccccccccccccccccccRccccccccccmmymmmmmmm.mmm.mmmhf.....cccm.......vvvmm..pppppppppp..........cccccc",
     "dddd444444444e444e4444444444444444444444444444444444444444499dccccccce222eccc6eeeeee444ceeeeeee444ccee4444444444eeeeeeeeee444444"),
    (0x1CD0, "aaa.aaaaaaaaaaaaaaaaaaaaayyyyayyyyccaccaaap.....",
     "dddedddddddddddddddddddddddddddddd44d44ddd4eeeee"),
    (0xA8E0, "aaaaaaaaaaaaaaaaaayyyyyy......vm",
     "ddddddddddddddddddddddddeeeeee49"),
];

/// Letters and vowel signs that are made of two characters.
const SPLIT: &[(u32, u32, u32)] = &[
    (0x0929, 0x0928, 0x093C), (0x0931, 0x0930, 0x093C), (0x0934, 0x0933, 0x093C), (0x0958, 0x0915, 0x093C), (0x0959, 0x0916, 0x093C),
    (0x095A, 0x0917, 0x093C), (0x095B, 0x091C, 0x093C), (0x095C, 0x0921, 0x093C), (0x095D, 0x0922, 0x093C), (0x095E, 0x092B, 0x093C),
    (0x095F, 0x092F, 0x093C), (0x09CB, 0x09C7, 0x09BE), (0x09CC, 0x09C7, 0x09D7), (0x09DC, 0x09A1, 0x09BC), (0x09DD, 0x09A2, 0x09BC),
    (0x09DF, 0x09AF, 0x09BC), (0x0A33, 0x0A32, 0x0A3C), (0x0A36, 0x0A38, 0x0A3C), (0x0A59, 0x0A16, 0x0A3C), (0x0A5A, 0x0A17, 0x0A3C),
    (0x0A5B, 0x0A1C, 0x0A3C), (0x0A5E, 0x0A2B, 0x0A3C), (0x0B48, 0x0B47, 0x0B56), (0x0B4B, 0x0B47, 0x0B3E), (0x0B4C, 0x0B47, 0x0B57),
    (0x0B5C, 0x0B21, 0x0B3C), (0x0B5D, 0x0B22, 0x0B3C), (0x0B94, 0x0B92, 0x0BD7), (0x0BCA, 0x0BC6, 0x0BBE), (0x0BCB, 0x0BC7, 0x0BBE),
    (0x0BCC, 0x0BC6, 0x0BD7), (0x0C48, 0x0C46, 0x0C56), (0x0CC0, 0x0CBF, 0x0CD5), (0x0CC7, 0x0CC6, 0x0CD5), (0x0CC8, 0x0CC6, 0x0CD6),
    (0x0CCA, 0x0CC6, 0x0CC2), (0x0CCB, 0x0CCA, 0x0CD5), (0x0D4A, 0x0D46, 0x0D3E), (0x0D4B, 0x0D47, 0x0D3E), (0x0D4C, 0x0D46, 0x0D57),
];

const REPH: u8 = 1;
const PRE_M: u8 = 2;
const PRE_C: u8 = 3;
const BASE_C: u8 = 4;
const AFTER_MAIN: u8 = 5;
const BELOW_C: u8 = 8;
const POST_C: u8 = 11;
const AFTER_POST: u8 = 12;
const SMVD: u8 = 13;
const END: u8 = 14;

const BROKEN: u8 = 4;

fn kind(u: u32) -> (u8, u8) {
    match u {
        0x200C => return (b'z', END),
        0x200D => return (b'j', END),
        0x25CC => return (b'd', BASE_C),
        0xA0 | 0xD7 | 0x2D | 0x30..=0x39 | 0x2010..=0x2015 | 0x2022 | 0x25FB..=0x25FE => return (b'p', BASE_C),
        0xB2 | 0xB3 | 0x2074 | 0x2082..=0x2084 => return (b's', SMVD),
        _ => {}
    }
    let Some((from, kinds, places)) = TABLE.iter().find(|t| (t.0..t.0 + t.1.len() as u32).contains(&u)) else { return (b'.', END) };
    let i = (u - from) as usize;
    (kinds.as_bytes()[i], (places.as_bytes()[i] as char).to_digit(16).unwrap_or(14) as u8)
}

pub fn is_mark(u: u32) -> bool {
    u >= 0x900 && matches!(kind(u).0, b'm' | b't' | b'n' | b'h' | b's' | b'a' | b'k')
}

/// Order of marks after the same letter.
fn rank(u: u32) -> u8 {
    match u {
        0x93C | 0x9BC | 0xA3C | 0xABC | 0xB3C | 0xC3C | 0xCBC => 7,
        0x94D | 0x9CD | 0xA4D | 0xACD | 0xB4D | 0xBCD | 0xC4D | 0xCCD | 0xD3B | 0xD3C | 0xD4D => 9,
        0x1CD4 | 0x1CE2..=0x1CE8 => 1,
        0x952 | 0x1CD5..=0x1CD9 | 0x1CDC..=0x1CDF | 0x1CED => 220,
        0x316..=0x319 | 0x31C..=0x320 | 0x323..=0x326 | 0x329..=0x333 => 220,
        0x300..=0x314 | 0x33D..=0x344 | 0x951 | 0x953 | 0x954 | 0x9FE | 0x1CD0..=0x1CD2 | 0x1CDA | 0x1CDB | 0x1CE0 | 0x1CF4 | 0x1CF8 | 0x1CF9 | 0xA8E0..=0xA8F1 => 230,
        _ => 0,
    }
}

/// Letter and vowel sign that together look like another letter: a dotted circle parts them.
fn looks_like_other(a: u32, b: u32) -> bool {
    matches!(
        (a, b),
            (0x905, 0x93A | 0x93B | 0x93E | 0x945 | 0x946 | 0x949 | 0x94A | 0x94B | 0x94C | 0x94F | 0x956 | 0x957)
            | (0x906, 0x93A | 0x945 | 0x946 | 0x947 | 0x948)
            | (0x909, 0x941)
            | (0x90F, 0x945 | 0x946 | 0x947)
            | (0x985, 0x9BE)
            | (0x98B, 0x9C3)
            | (0x98C, 0x9E2)
            | (0xA05, 0xA3E | 0xA48 | 0xA4C)
            | (0xA72, 0xA3F | 0xA40 | 0xA47)
            | (0xA73, 0xA41 | 0xA42 | 0xA4B)
            | (0xA85, 0xABE | 0xAC5 | 0xAC7 | 0xAC8 | 0xAC9 | 0xACB | 0xACC)
            | (0xAC5, 0xABE)
            | (0xB05, 0xB3E)
            | (0xB0F | 0xB13, 0xB57)
            | (0xC12, 0xC4C | 0xC55)
            | (0xC3F | 0xC46 | 0xC4A, 0xC55)
            | (0xC89 | 0xC8B, 0xCBE)
            | (0xC92, 0xCCC)
            | (0xD07 | 0xD09, 0xD57)
            | (0xD0E, 0xD46)
            | (0xD12, 0xD3E | 0xD57)
    )
}

fn split(s: &Shaping, u: u32, out: &mut Vec<u32>) -> bool {
    let has = |u: u32| s.cmap.contains_key(&u);
    // These stay whole.
    let Some((_, a, b)) = SPLIT.iter().find(|t| t.0 == u && !matches!(u, 0x931 | 0x9DC | 0x9DD | 0xB94)) else { return false };
    if !has(*b) {
        return false;
    }
    if !split(s, *a, out) {
        if !has(*a) {
            return false;
        }
        out.push(*a);
    }
    out.push(*b);
    true
}

/// The first glyphs of a run: vowel signs of two parts are taken apart, marks sorted, letters with
/// a nukta put together where the font has them.
pub fn first(s: &Shaping, text: &str, start: u64) -> Vec<G> {
    let mut chars = Vec::new();
    let circle = s.cmap.contains_key(&0x25CC);
    let typed: Vec<char> = text.chars().collect();
    for (i, &c) in typed.iter().enumerate() {
        let before = |n: usize| i.checked_sub(n).map_or(0, |i| typed[i] as u32);
        if circle && (looks_like_other(before(1), c as u32) || (before(2), before(1), c as u32) == (0x930, 0x94D, 0x907)) {
            chars.push(0x25CC);
        }
        if !split(s, c as u32, &mut chars) {
            chars.push(c as u32);
        }
    }
    if chars.first().is_some_and(|u| super::plan::is_mark(*u)) && circle {
        chars.insert(0, 0x25CC);
    }
    let mut i = 0;
    while i < chars.len() {
        let n = chars[i..].iter().take_while(|u| rank(**u) != 0).count();
        chars[i..i + n].sort_by_key(|u| rank(*u));
        i += n + 1;
    }
    let mut out: Vec<u32> = Vec::new();
    let mut base = 0;
    for u in chars {
        let free = out.len() == base + 1 || out.last().is_some_and(|p| rank(*p) < rank(u));
        if is_mark(u) && free && !out.is_empty() && !is_mark(out[base]) {
            let whole = SPLIT.iter().find(|t| (t.1, t.2) == (out[base], u) && matches!(t.0, 0x929 | 0x931 | 0x934 | 0x9DF | 0xB94));
            if let Some(w) = whole.filter(|w| s.cmap.contains_key(&w.0)) {
                out[base] = w.0;
                continue;
            }
        }
        out.push(u);
        if rank(u) == 0 {
            base = out.len() - 1;
        }
    }
    out.into_iter()
        .map(|u| {
            let mut g = s.glyph(u, s.cmap.get(&u).copied().unwrap_or(0), start);
            (g.cat, g.pos) = kind(u);
            g
        })
        .collect()
}

/// Places a match can have reached.
type Ends = std::collections::BTreeSet<usize>;

struct Grammar<'a>(&'a [u8]);

impl Grammar<'_> {
    fn one(&self, at: &Ends, kinds: &str) -> Ends {
        at.iter().filter(|i| self.0.get(**i).is_some_and(|c| kinds.as_bytes().contains(c))).map(|i| i + 1).collect()
    }
    fn seq(&self, at: &Ends, kinds: &[&str]) -> Ends {
        kinds.iter().fold(at.clone(), |a, k| match k.strip_suffix('?') {
            Some(k) => &self.one(&a, k) | &a,
            None => self.one(&a, k),
        })
    }
    fn many(&self, at: &Ends, f: impl Fn(&Ends) -> Ends) -> Ends {
        let (mut all, mut new) = (at.clone(), at.clone());
        while !new.is_empty() {
            new = &f(&new) - &all;
            all.extend(&new);
        }
        all
    }
    fn modifier(&self, at: &Ends) -> Ends {
        let a = at | &self.seq(at, &["z?", "r"]);
        &a | &self.seq(&a, &["n", "n?"])
    }
    fn letter(&self, at: &Ends) -> Ends {
        self.modifier(&self.seq(at, &["cR", "j?"]))
    }
    fn halant(&self, at: &Ends) -> Ends {
        let a = self.seq(at, &["jz?", "h"]);
        &a | &self.seq(&a, &["j", "n?"])
    }
    fn end(&self, at: &Ends) -> Ends {
        let a = at | &self.seq(at, &["jz?", "s", "s?", "z?"]);
        self.many(&a, |a| self.one(a, "a"))
    }
    fn tail(&self, at: &Ends) -> Ends {
        let a = self.many(at, |a| self.letter(&self.halant(a)));
        let a = self.seq(&a, &["k?"]);
        let halants = &self.halant(&a) | &self.seq(&a, &["h", "z"]);
        let signs = self.many(&a, |a| {
            let z = self.many(a, |a| self.one(a, "jz"));
            self.seq(&(&self.one(&z, "m") | &self.seq(&z, &["s?", "t"])), &["n?", "h?"])
        });
        self.end(&(&halants | &signs))
    }
    /// The longest syllable from `i` on: where it ends and what it is.
    fn syllable(&self, i: usize) -> (usize, u8) {
        let at = Ends::from([i]);
        let reph = &self.seq(&at, &["R", "h"]) | &self.one(&at, "f");
        let maybe_reph = &reph | &at;
        let vowel = self.modifier(&self.one(&maybe_reph, "v"));
        let holder = &self.seq(&at, &["fS?", "p"]) | &self.one(&maybe_reph, "d");
        let all = [
            self.tail(&self.letter(&self.seq(&at, &["fS?"]))),
            &self.one(&vowel, "j") | &self.tail(&vowel),
            self.tail(&self.modifier(&holder)),
            self.end(&self.seq(&at, &["y", "n?"])),
            self.tail(&self.modifier(&maybe_reph)),
        ];
        let mut best = (i, 5);
        for (k, ends) in all.iter().enumerate() {
            if let Some(e) = ends.last().filter(|e| **e > best.0) {
                best = (*e, k as u8);
            }
        }
        if best.0 == i { (i + 1, 5) } else { best }
    }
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

struct Script {
    halant: Option<u16>,
    /// Where reph goes.
    reph: u8,
    /// `i` ra + halant, `e` with a joiner after it, `f` a character of its own.
    reph_mode: u8,
    /// Below-base forms also before the base.
    below_first: bool,
}

const AFTER_SUB: u8 = 9;
const BEFORE_SUB: u8 = 7;
const BEFORE_POST: u8 = 10;

fn script(s: &Shaping, tag: &str) -> Script {
    let (halant_ch, reph, reph_mode, below_first) = match tag {
        "deva" => (0x94D, BEFORE_POST, b'i', true),
        "beng" => (0x9CD, AFTER_SUB, b'i', true),
        "guru" => (0xA4D, BEFORE_SUB, b'i', true),
        "gujr" => (0xACD, BEFORE_POST, b'i', true),
        "orya" => (0xB4D, AFTER_MAIN, b'i', true),
        "taml" => (0xBCD, AFTER_POST, b'i', true),
        "telu" => (0xC4D, AFTER_POST, b'e', false),
        "knda" => (0xCCD, AFTER_POST, b'i', false),
        _ => (0xD4D, AFTER_MAIN, b'f', true),
    };
    Script { halant: s.cmap.get(&halant_ch).copied(), reph, reph_mode, below_first }
}

fn is(g: &G, kinds: &str) -> bool {
    !g.ligated && kinds.as_bytes().contains(&g.cat)
}
const CONSONANTS: &str = "cSRkvpd";
const BASES: &str = "cSRvpd";

/// What happens at a pause between two groups of features. Returns a title when there is
/// something to show.
pub fn pause(s: &Shaping, plan: &Plan, tag: &str, p: Pause, b: &mut Buf) -> Option<&'static str> {
    match p {
        Pause::Syllables => {
            let kinds: Vec<u8> = b.g.iter().map(|g| g.cat).collect();
            let (mut i, mut serial) = (0, 1u8);
            while i < kinds.len() {
                let (end, kind) = Grammar(&kinds).syllable(i);
                b.g[i..end].iter_mut().for_each(|g| g.syllable = serial << 4 | kind);
                serial = if serial == 15 { 1 } else { serial + 1 };
                i = end;
            }
            None
        }
        Pause::Reorder => {
            let sc = script(s, tag);
            places(s, plan, tag, &sc, &mut b.g);
            circles(s, &mut b.g);
            for (a, e) in syllables(&b.g) {
                if b.g[a].syllable & 15 != 5 && b.g[a].syllable & 15 != 3 {
                    order(s, plan, tag, &sc, &mut b.g, a, e);
                }
            }
            Some("syllables are put in the order the rules expect")
        }
        Pause::LastReorder => {
            let sc = script(s, tag);
            for (a, e) in syllables(&b.g) {
                last_order(plan, tag, &sc, &mut b.g, a, e);
            }
            Some("vowel signs and reph go to their last place")
        }
        Pause::Clear => {
            b.g.iter_mut().for_each(|g| g.syllable = 0);
            None
        }
        _ => None,
    }
}

/// Consonants with a form below or after others do not become the base.
fn places(s: &Shaping, plan: &Plan, tag: &str, sc: &Script, g: &mut [G]) {
    let Some(h) = sc.halant else { return };
    let no_context = plan.old_indic && tag != "mlym";
    for g in g.iter_mut().filter(|g| g.pos == BASE_C) {
        let has = |f: &str| plan.would(s, f, &[h, g.gid], no_context) || plan.would(s, f, &[g.gid, h], no_context);
        g.pos = if has("blwf") || has("vatu") { BELOW_C } else if has("pstf") || has("pref") { POST_C } else { BASE_C };
    }
}

/// A dotted circle carries the marks of a syllable without a letter.
fn circles(s: &Shaping, g: &mut Vec<G>) {
    let Some(gid) = s.cmap.get(&0x25CC).copied() else { return };
    for (a, e) in syllables(g).into_iter().rev().filter(|r| g[r.0].syllable & 15 == BROKEN).collect::<Vec<_>>() {
        let at = a + g[a..e].iter().take_while(|g| g.cat == b'f').count();
        let mut c = s.glyph(0x25CC, gid, g[a].mask);
        (c.cat, c.pos, c.syllable, c.src) = (b'd', END, g[a].syllable, g[a].src);
        g.insert(at, c);
    }
}

fn order(s: &Shaping, plan: &Plan, tag: &str, sc: &Script, g: &mut [G], start: usize, end: usize) {
    let no_context = plan.old_indic && tag != "mlym";
    if tag == "knda" && start + 3 <= end && is(&g[start], "R") && is(&g[start + 1], "h") && is(&g[start + 2], "j") {
        g.swap(start + 1, start + 2);
    }
    // The base is the last consonant without a form below or after another one.
    let (mut base, mut limit, mut has_reph) = (end, start, false);
    if plan.bit("rphf") != 0 && start + 3 <= end && ((sc.reph_mode == b'i' && !is(&g[start + 2], "jz")) || (sc.reph_mode == b'e' && g[start + 2].cat == b'j')) {
        let ids: Vec<u16> = g[start..start + 3].iter().map(|g| g.gid).collect();
        if plan.would(s, "rphf", &ids[..2], no_context) || (sc.reph_mode == b'e' && plan.would(s, "rphf", &ids, no_context)) {
            limit += 2;
            has_reph = true;
        }
    } else if sc.reph_mode == b'f' && g[start].cat == b'f' {
        limit += 1;
        has_reph = true;
    }
    if has_reph {
        while limit < end && is(&g[limit], "jz") {
            limit += 1;
        }
        base = start;
    }
    let (mut i, mut below) = (end, false);
    loop {
        i -= 1;
        if is(&g[i], BASES) {
            base = i;
            if g[i].pos != BELOW_C && (g[i].pos != POST_C || below) {
                break;
            }
            below |= g[i].pos == BELOW_C;
        } else if start < i && g[i].cat == b'j' && g[i - 1].cat == b'h' {
            break;
        }
        if i <= limit {
            break;
        }
    }
    if has_reph && base == start && limit - base <= 2 {
        has_reph = false;
    }

    g[start..base].iter_mut().for_each(|g| g.pos = g.pos.min(PRE_C));
    if base < end {
        g[base].pos = BASE_C;
    }
    if has_reph {
        g[start].pos = REPH;
    }
    if plan.old_indic {
        // Older fonts expect the first halant after the last consonant.
        if let Some(i) = (base + 1..end).find(|i| g[*i].cat == b'h') {
            let mut j = end - 1;
            while j > i && !is(&g[j], CONSONANTS) && !(tag == "knda" && g[j].cat == b'h') {
                j -= 1;
            }
            if g[j].cat != b'h' && j > i {
                g[i..=j].rotate_left(1);
            }
        }
    }
    // Small marks stay with what is before them.
    let mut last = 0;
    for i in start..end {
        if b"jznrkh".contains(&g[i].cat) {
            g[i].pos = last;
            if g[i].cat == b'h' && last == PRE_M {
                if let Some(j) = (start..i).rev().find(|j| g[*j].pos != PRE_M) {
                    g[i].pos = g[j].pos;
                }
            }
        } else if g[i].pos != SMVD {
            if g[i].cat == b't' && i > start && g[i - 1].cat == b's' {
                g[i - 1].pos = g[i].pos;
            }
            last = g[i].pos;
        }
    }
    let mut last = base;
    for i in base + 1..end {
        if is(&g[i], CONSONANTS) {
            let pos = g[i].pos;
            g[last + 1..i].iter_mut().filter(|g| g.pos < SMVD).for_each(|g| g.pos = pos);
            last = i;
        } else if b"mt".contains(&g[i].cat) {
            last = i;
        }
    }
    g[start..end].sort_by_key(|g| g.pos);
    base = (start..end).find(|i| g[*i].pos == BASE_C).unwrap_or(end);
    let left: Vec<usize> = (start..base).filter(|i| g[*i].pos == PRE_M).collect();
    if let (Some(&a), Some(&z)) = (left.first(), left.last()) {
        if a < z {
            g[a..=z].reverse();
            let mut i = a;
            for j in a..=z {
                if b"mt".contains(&g[j].cat) {
                    g[i..=j].reverse();
                    i = j + 1;
                }
            }
        }
    }

    // Which forms may be made of which glyphs.
    g[start..end].iter_mut().take_while(|g| g.pos == REPH).for_each(|g| g.mask |= plan.bit("rphf"));
    let before = plan.bit("half") | if !plan.old_indic && sc.below_first { plan.bit("blwf") } else { 0 };
    g[start..base].iter_mut().for_each(|g| g.mask |= before);
    if base < end {
        g[base + 1..end].iter_mut().for_each(|g| g.mask |= plan.bit("blwf") | plan.bit("abvf") | plan.bit("pstf"));
    }
    if plan.old_indic && tag == "deva" {
        for i in start..base.saturating_sub(1) {
            if g[i].cat == b'R' && g[i + 1].cat == b'h' && (i + 2 == base || g[i + 2].cat != b'j') {
                g[i].mask |= plan.bit("blwf");
                g[i + 1].mask |= plan.bit("blwf");
            }
        }
    }
    if plan.bit("pref") != 0 && base + 2 < end {
        if let Some(i) = (base + 1..end - 1).find(|i| plan.would(s, "pref", &[g[*i].gid, g[*i + 1].gid], no_context)) {
            g[i].mask |= plan.bit("pref");
            g[i + 1].mask |= plan.bit("pref");
        }
    }
    // A joiner that is not one asks for no half form.
    for i in start + 1..end {
        if is(&g[i], "z") {
            for j in (start..i).rev() {
                g[j].mask &= !plan.bit("half");
                if is(&g[j], CONSONANTS) {
                    break;
                }
            }
        }
    }
}

fn last_order(plan: &Plan, tag: &str, sc: &Script, g: &mut [G], start: usize, end: usize) {
    if let Some(h) = sc.halant {
        for g in g[start..end].iter_mut().filter(|g| g.gid == h && g.ligated && g.multiplied) {
            (g.cat, g.ligated, g.multiplied) = (b'h', false, false);
        }
    }
    let pref = plan.bit("pref");
    let mut try_pref = pref != 0;
    let half_scripts = tag != "mlym" && tag != "taml";

    let mut base = (start..end).find(|i| g[*i].pos >= BASE_C).unwrap_or(end);
    if base < end {
        if try_pref && base + 1 < end {
            if let Some(i) = (base + 1..end).find(|i| g[*i].mask & pref != 0) {
                if !(g[i].substituted && g[i].formed_ligature()) {
                    // The form was not made: the base is here.
                    base = i;
                    while base < end && is(&g[base], "h") {
                        base += 1;
                    }
                    if base < end {
                        g[base].pos = BASE_C;
                    }
                    try_pref = false;
                }
            }
        }
        if tag == "mlym" {
            let mut i = base + 1;
            while i < end {
                while i < end && is(&g[i], "jz") {
                    i += 1;
                }
                if i == end || !is(&g[i], "h") {
                    break;
                }
                i += 1;
                while i < end && is(&g[i], "jz") {
                    i += 1;
                }
                if i < end && is(&g[i], CONSONANTS) && g[i].pos == BELOW_C {
                    base = i;
                    g[base].pos = BASE_C;
                }
                i += 1;
            }
        }
        if start < base && base < end && g[base].pos > BASE_C {
            base -= 1;
        }
    }
    if base == end && start < base && is(&g[base - 1], "j") {
        base -= 1;
    }
    if base < end {
        while start < base && is(&g[base], "nh") {
            base -= 1;
        }
    }

    // Vowel signs before the base move next to it, after the last halant that still shows.
    if start + 1 < end && start < base {
        let mut to = if base == end { (base - 2).max(start) } else { base - 1 };
        if half_scripts {
            loop {
                while to > start && !is(&g[to], "mth") {
                    to -= 1;
                }
                if is(&g[to], "h") && g[to].pos != PRE_M {
                    if to + 1 < end && g[to + 1].cat == b'j' && to > start {
                        to -= 1;
                        continue;
                    }
                } else {
                    to = start;
                }
                break;
            }
        }
        if start < to && g[to].pos != PRE_M {
            for i in (start..to).rev() {
                if i < to && g[i].pos == PRE_M {
                    if i < base && base <= to {
                        base -= 1;
                    }
                    g[i..=to].rotate_left(1);
                    to -= 1;
                }
            }
        }
    }

    if start + 1 < end && g[start].pos == REPH && (g[start].cat == b'f') != g[start].formed_ligature() {
        let to = reph_place(sc, g, start, end, base);
        g[start..=to].rotate_left(1);
        if start < base && base <= to {
            base -= 1;
        }
    }

    if try_pref && base + 1 < end {
        if let Some(i) = (base + 1..end).find(|i| g[*i].mask & pref != 0).filter(|i| g[*i].formed_ligature()) {
            let mut to = base;
            if half_scripts {
                while to > start && !is(&g[to - 1], "mth") {
                    to -= 1;
                }
            }
            if to > start && is(&g[to - 1], "h") && to < end && is(&g[to], "jz") {
                to += 1;
            }
            g[to..=i].rotate_right(1);
        }
    }

    if g[start].pos == PRE_M {
        let inside = start > 0 && char::from_u32(g[start - 1].ch).is_some_and(|c| c.is_alphabetic() || g[start - 1].ignorable || super::plan::is_mark(c as u32));
        if !inside {
            g[start].mask |= plan.bit("init");
        }
    }
}

fn reph_place(sc: &Script, g: &[G], start: usize, end: usize, base: usize) -> usize {
    // After a halant that still shows between reph and the base, if there is one.
    let mut to = start + 1;
    while to < base && !is(&g[to], "h") {
        to += 1;
    }
    if to < base {
        return if to + 1 < base && is(&g[to + 1], "jz") { to + 1 } else { to };
    }
    if sc.reph == AFTER_MAIN || sc.reph == AFTER_SUB {
        to = base;
        while to + 1 < end && if sc.reph == AFTER_MAIN { g[to + 1].pos <= AFTER_MAIN } else { !matches!(g[to + 1].pos, POST_C | AFTER_POST | SMVD) } {
            to += 1;
        }
        if to < end {
            return to;
        }
    }
    to = end - 1;
    while to > start && g[to].pos == SMVD {
        to -= 1;
    }
    if is(&g[to], "h") && base < to {
        let signs = g[base + 1..to].iter().filter(|g| b"mt".contains(&g.cat)).count();
        to = to.saturating_sub(signs).max(start);
    }
    to
}
