//! Joining scripts such as Arabic, Syriac and N'Ko: how letters join, and the `isol`, `fina`,
//! `medi`, `init` and `rlig` features made from glyph names (`beh-ar.init`, `uni0628.init`,
//! `lam_alef-ar.fina`) and from the code points of Arabic presentation forms.

use crate::gsub::{LangSys, LayoutModel, Lookup, Subtable};
use crate::model::FontProject;
use std::collections::{BTreeMap, BTreeSet};

/// Unicode joining types by code point: D joins on both sides, R only to the letter before it,
/// L only to the one after it, C always, T is skipped, U never joins, - is not assigned.
/// From ArabicShaping.txt, Unicode 18.
const JOINING: &[(u32, &str)] = &[
    (0x0620, "DURRRRDRDRDDDDDRRRRDDDDDDDDDDDDDCDDDDDDDRDD"),
    (0x066E, "DD-RRRURRRDDDDDDDDDDDDDDDDRRRRRRRRRRRRRRRRRRDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDRDDRRRRRRRRRDRDRDDRR-R-------U"),
    (0x06EE, "RR----------DDD--D"),
    (0x070F, "TR-DDDRRRRRDDDDRDDDDDDDDDRDRDRDDR"),
    (0x074D, "RDDDDDDDDDDDRRRDDDDDDDDDDDDDDDRRDDDDRDRRDDDRRDDDDDD"),
    (0x07CA, "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD"),
    (0x07FA, "C"),
    (0x0840, "RDDDDDRRDRDDDDDDDDDDRDRRR-------DUDDDDURDRR-----RRRRRRRRRRRRRRRRRRRCCCDUUDDDDDRDUU"),
    (0x08A0, "DDDDDDDDDDRRRURDDRRDDDDDDRDDDDDDDDDDDDDDD"),
    (0x08E2, "U"),
    (0x1806, "UD--C---U"),
    (0x1820, "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD-------UUUUUTTDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD-D"),
    (0xA840, "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDLU"),
    (0x10AC0, "DDDDDRURURRUULRRRRRDDDDLDDDDDRDDDRUUR------DDDDR"),
    (0x10B80, "DRDRRRDDDRDDRDRRDR"),
    (0x10BA9, "RRRRDDU"),
    (0x10D00, "LDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDRD"),
    (0x10EC2, "RDD-DD"),
    (0x10ED9, "LLLLLLLLLLLLLLLLLLLLLL"),
    (0x10F30, "DDDRDDDDDDDDDDDDDDDDDU-----------DDDR"),
    (0x10F70, "DDDDRRDDDDDDDDDDDD"),
    (0x10FB0, "DUDDRRRUDRRDDRDDUDRRDUUUURDL"),
    (0x1E900, "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD-------T"),
];

/// Arabic presentation forms: first code point, letter, and how many of isolated, final,
/// initial and medial follow each other.
const PRESENTATION: &[(u32, u32, usize)] = &[
    (0xFB50, 0x0671, 2), (0xFB52, 0x067B, 4), (0xFB56, 0x067E, 4), (0xFB5A, 0x0680, 4), (0xFB5E, 0x067A, 4),
    (0xFB62, 0x067F, 4), (0xFB66, 0x0679, 4), (0xFB6A, 0x06A4, 4), (0xFB6E, 0x06A6, 4), (0xFB72, 0x0684, 4),
    (0xFB76, 0x0683, 4), (0xFB7A, 0x0686, 4), (0xFB7E, 0x0687, 4), (0xFB82, 0x068D, 2), (0xFB84, 0x068C, 2),
    (0xFB86, 0x068E, 2), (0xFB88, 0x0688, 2), (0xFB8A, 0x0698, 2), (0xFB8C, 0x0691, 2), (0xFB8E, 0x06A9, 4),
    (0xFB92, 0x06AF, 4), (0xFB96, 0x06B3, 4), (0xFB9A, 0x06B1, 4), (0xFB9E, 0x06BA, 2), (0xFBA0, 0x06BB, 4),
    (0xFBA4, 0x06C0, 2), (0xFBA6, 0x06C1, 4), (0xFBAA, 0x06BE, 4), (0xFBAE, 0x06D2, 2), (0xFBB0, 0x06D3, 2),
    (0xFBD3, 0x06AD, 4), (0xFBD7, 0x06C7, 2), (0xFBD9, 0x06C6, 2), (0xFBDB, 0x06C8, 2), (0xFBDE, 0x06CB, 2),
    (0xFBE0, 0x06C5, 2), (0xFBE2, 0x06C9, 2), (0xFBE4, 0x06D0, 4), (0xFBFC, 0x06CC, 4), (0xFE81, 0x0622, 2),
    (0xFE83, 0x0623, 2), (0xFE85, 0x0624, 2), (0xFE87, 0x0625, 2), (0xFE89, 0x0626, 4), (0xFE8D, 0x0627, 2),
    (0xFE8F, 0x0628, 4), (0xFE93, 0x0629, 2), (0xFE95, 0x062A, 4), (0xFE99, 0x062B, 4), (0xFE9D, 0x062C, 4),
    (0xFEA1, 0x062D, 4), (0xFEA5, 0x062E, 4), (0xFEA9, 0x062F, 2), (0xFEAB, 0x0630, 2), (0xFEAD, 0x0631, 2),
    (0xFEAF, 0x0632, 2), (0xFEB1, 0x0633, 4), (0xFEB5, 0x0634, 4), (0xFEB9, 0x0635, 4), (0xFEBD, 0x0636, 4),
    (0xFEC1, 0x0637, 4), (0xFEC5, 0x0638, 4), (0xFEC9, 0x0639, 4), (0xFECD, 0x063A, 4), (0xFED1, 0x0641, 4),
    (0xFED5, 0x0642, 4), (0xFED9, 0x0643, 4), (0xFEDD, 0x0644, 4), (0xFEE1, 0x0645, 4), (0xFEE5, 0x0646, 4),
    (0xFEE9, 0x0647, 4), (0xFEED, 0x0648, 2), (0xFEEF, 0x0649, 2), (0xFEF1, 0x064A, 4),
];

/// Code points of each script and its OpenType tag.
const SCRIPTS: &[(u32, u32, &str)] = &[
    (0x0600, 0x06FF, "arab"),
    (0x0700, 0x074F, "syrc"),
    (0x0750, 0x077F, "arab"),
    (0x07C0, 0x07FF, "nko "),
    (0x0840, 0x085F, "mand"),
    (0x0860, 0x086F, "syrc"),
    (0x0870, 0x08FF, "arab"),
    (0x1800, 0x18AF, "mong"),
    (0xA840, 0xA877, "phag"),
    (0x10AC0, 0x10AFF, "mani"),
    (0x10B80, 0x10BAF, "phlp"),
    (0x10D00, 0x10D3F, "rohg"),
    (0x10EC0, 0x10EFF, "arab"),
    (0x10F30, 0x10F6F, "sogd"),
    (0x10F70, 0x10FAF, "ougr"),
    (0x10FB0, 0x10FDF, "chrs"),
    (0x1E900, 0x1E95F, "adlm"),
];

/// Marks of the right-to-left and joining scripts (general category Mn).
const MARKS: &[(u32, u32)] = &[
    (0x0591, 0x05BD), (0x05BF, 0x05BF), (0x05C1, 0x05C2), (0x05C4, 0x05C5), (0x05C7, 0x05C7), (0x0610, 0x061A),
    (0x064B, 0x065F), (0x0670, 0x0670), (0x06D6, 0x06DC), (0x06DF, 0x06E4), (0x06E7, 0x06E8), (0x06EA, 0x06ED),
    (0x0711, 0x0711), (0x0730, 0x074A), (0x07A6, 0x07B0), (0x07EB, 0x07F3), (0x07FD, 0x07FD), (0x0816, 0x0819),
    (0x081B, 0x0823), (0x0825, 0x0827), (0x0829, 0x082D), (0x0859, 0x085B), (0x0897, 0x089F), (0x08CA, 0x08E1),
    (0x08E3, 0x08FF), (0x180B, 0x180D), (0x180F, 0x180F), (0x1885, 0x1886), (0x18A9, 0x18A9), (0x10AE5, 0x10AE6),
    (0x10D24, 0x10D27), (0x10ECB, 0x10ECF), (0x10EF0, 0x10EFF), (0x10F46, 0x10F50), (0x10F82, 0x10F85), (0x1E944, 0x1E94A),
];

/// The features, in the order shapers apply them, with other endings seen in glyph names.
const FORMS: [(&str, &str); 7] = [("isol", "iso"), ("fina", "fin"), ("fin2", ""), ("fin3", ""), ("medi", "med"), ("med2", ""), ("init", "ini")];

pub fn is_mark(cp: u32) -> bool {
    MARKS.iter().any(|r| (r.0..=r.1).contains(&cp))
}

/// How a letter joins; `None` for characters without a joining type.
pub fn joining_type(cp: u32) -> Option<char> {
    let (start, types) = JOINING.iter().rev().find(|r| r.0 <= cp)?;
    types.as_bytes().get((cp - start) as usize).map(|b| *b as char).filter(|c| *c != '-')
}

/// OpenType tag of a joining script.
pub fn script_of(cp: u32) -> Option<&'static str> {
    SCRIPTS.iter().find(|r| (r.0..=r.1).contains(&cp)).map(|r| r.2)
}

fn is_lam(cp: u32) -> bool {
    matches!(cp, 0x0644 | 0x06B5..=0x06B8 | 0x076A | 0x08A6 | 0x08C7)
}

fn is_alef(cp: u32) -> bool {
    matches!(cp, 0x0622 | 0x0623 | 0x0625 | 0x0627 | 0x0671..=0x0673 | 0x0675 | 0x0773 | 0x0774 | 0x0870..=0x0882)
}

/// The form and the letters an Arabic presentation form stands for.
pub(crate) fn presentation(cp: u32) -> Option<(&'static str, Vec<u32>)> {
    const ORDER: [&str; 4] = ["isol", "fina", "init", "medi"];
    if (0xFEF5..=0xFEFC).contains(&cp) {
        let i = (cp - 0xFEF5) as usize;
        return Some((ORDER[i % 2], vec![0x0644, [0x0622, 0x0623, 0x0625, 0x0627][i / 2]]));
    }
    if let 0xFBE8 | 0xFBE9 = cp {
        return Some((ORDER[(cp - 0xFBE8) as usize + 2], vec![0x0649]));
    }
    let (start, letter, n) = PRESENTATION.iter().rev().find(|r| r.0 <= cp)?;
    let i = (cp - start) as usize;
    (i < *n).then(|| (ORDER[i], vec![*letter]))
}

/// Whether shapers ever ask for this form of a letter.
fn takes(cp: u32, form: &str) -> bool {
    if matches!(form, "fin2" | "fin3" | "med2") {
        return cp == 0x0710; // Syriac alaph
    }
    match joining_type(cp) {
        Some('D' | 'C') => true,
        Some('R') => matches!(form, "isol" | "fina"),
        Some('L') => matches!(form, "isol" | "init"),
        _ => false,
    }
}

/// `beh-ar.init` -> `beh-ar` and `init`.
pub(crate) fn split_form(name: &str) -> Option<(&str, &'static str)> {
    let (base, end) = name.rsplit_once('.')?;
    let form = FORMS.iter().find(|f| f.0.eq_ignore_ascii_case(end) || (!f.1.is_empty() && f.1.eq_ignore_ascii_case(end)))?;
    (!base.is_empty()).then_some((base, form.0))
}

/// The joining letter a glyph stands for; an alternate such as `heh-ar.urd` stands for its base.
pub(crate) fn letter(p: &FontProject, name: &str) -> Option<u32> {
    let own = p.glyphs.get(name).and_then(|g| g.all_unicodes().into_iter().find(|c| joining_type(*c).is_some()));
    own.or_else(|| letter(p, name.rsplit_once('.').filter(|n| !n.0.is_empty())?.0))
}

/// The lam and alef in the name of a ligature, and whether it joins to the letter before it.
fn lam_alef(p: &FontProject, name: &str) -> Option<([u32; 2], bool)> {
    let (body, mut form) = split_form(name).unwrap_or((name, "isol"));
    let hex = body.strip_prefix("uni").filter(|h| h.len() == 8 && h.is_ascii());
    let pair = if let Some(h) = hex {
        [u32::from_str_radix(&h[..4], 16).ok()?, u32::from_str_radix(&h[4..], 16).ok()?]
    } else {
        // Either part may carry a form of its own: `uni0644.medi_uni0627.fina`.
        let (a, b) = body.split_once('_').filter(|n| !n.1.contains('_'))?;
        let a = match split_form(a) {
            Some((a, own)) => {
                form = if own == "medi" { "fina" } else { "isol" };
                a
            }
            None => a,
        };
        let script = b.rfind('-').map_or("", |i| &b[i..]);
        let of = |part: &str| letter(p, part).or_else(|| letter(p, &format!("{}{}", part, script))).or_else(|| crate::glyph_db::unicode_for_name(part));
        [of(a)?, of(b)?]
    };
    (is_lam(pair[0]) && is_alef(pair[1]) && matches!(form, "isol" | "fina")).then_some((pair, form == "fina"))
}

/// Whether two glyphs look the same in every master, so that swapping them does nothing.
fn alike(p: &FontProject, a: &str, b: &str) -> bool {
    let drawn = |n: &str, m: &str| {
        let l = p.glyphs.get(n)?.layers.get(m)?;
        let flat = crate::ttf_compiler::flatten_layer_components(p, l, m);
        Some((l.advance_width, crate::contour_ops::to_path(&flat.all_contours()), l.anchors.clone()))
    };
    p.masters.iter().all(|m| drawn(a, &m.name) == drawn(b, &m.name))
}

/// What the font offers, by script: single forms by feature, and ligatures.
#[derive(Default)]
struct Found {
    forms: BTreeMap<&'static str, BTreeMap<String, String>>,
    /// Letters (lam and alef), final or not, and the ligature.
    ligatures: BTreeMap<(u32, u32, bool), String>,
}

fn find(p: &FontProject, notes: &mut Vec<String>) -> BTreeMap<&'static str, Found> {
    let mut out: BTreeMap<&'static str, Found> = BTreeMap::new();
    let mut coded: BTreeMap<u32, &String> = BTreeMap::new();
    for (n, g) in &p.glyphs {
        g.all_unicodes().into_iter().for_each(|c| {
            coded.entry(c).or_insert(n);
        });
    }
    let mut odd = Vec::new();
    // Names say more than code points, so they come last and win.
    for (n, g) in &p.glyphs {
        let mut codes = g.all_unicodes();
        if codes.is_empty() {
            codes.extend(crate::postscript::unicode_for_ps_name(n));
        }
        for (form, of) in codes.into_iter().filter_map(presentation) {
            let Some(script) = script_of(of[0]) else { continue };
            let f = out.entry(script).or_default();
            if let [lam, alef] = of[..] {
                f.ligatures.insert((lam, alef, form == "fina"), n.clone());
            } else if let Some(base) = coded.get(&of[0]).filter(|b| **b != n && takes(of[0], form)) {
                f.forms.entry(form).or_default().insert(base.to_string(), n.clone());
            }
        }
    }
    // Names without `.isol` come after names with it and win.
    let mut names: Vec<&String> = p.glyphs.keys().collect();
    names.sort_by_key(|n| !n.ends_with(".isol"));
    for n in names {
        if let Some(([lam, alef], fina)) = lam_alef(p, n) {
            out.entry("arab").or_default().ligatures.insert((lam, alef, fina), n.clone());
            continue;
        }
        let Some((base, form)) = split_form(n).filter(|s| p.glyphs.contains_key(s.0)) else { continue };
        let Some((cp, script)) = letter(p, base).and_then(|c| Some((c, script_of(c)?))) else { continue };
        if takes(cp, form) {
            out.entry(script).or_default().forms.entry(form).or_default().insert(base.to_string(), n.clone());
        } else {
            odd.push(n.as_str());
        }
    }
    // Many fonts hold a copy of each letter under the code point of its isolated form.
    for m in out.values_mut().filter_map(|f| f.forms.get_mut("isol")) {
        m.retain(|a, b| !alike(p, a, b));
    }
    out.values_mut().for_each(|f| f.forms.retain(|_, m| !m.is_empty()));
    if !odd.is_empty() {
        notes.push(format!("not used, the letter never takes this form: {}", short(&odd)));
    }
    let mut gaps = Vec::new();
    for f in out.values() {
        let bases: BTreeSet<&String> = f.forms.iter().filter(|(k, _)| **k != "isol").flat_map(|(_, m)| m.keys()).collect();
        for b in bases {
            for form in ["init", "medi", "fina"] {
                if letter(p, b).is_some_and(|c| takes(c, form)) && !f.forms.get(form).is_some_and(|m| m.contains_key(b)) {
                    gaps.push(format!("{}.{}", b, form));
                }
            }
        }
    }
    if !gaps.is_empty() {
        notes.push(format!("no glyph for: {}", short(&gaps)));
    }
    out
}

fn short<T: AsRef<str>>(names: &[T]) -> String {
    let first: Vec<&str> = names.iter().take(8).map(|n| n.as_ref()).collect();
    if names.len() > 8 { format!("{} and {} more", first.join(", "), names.len() - 8) } else { first.join(", ") }
}

/// Glyphs a lookup starts from.
fn inputs(m: &LayoutModel, lookup: u16, out: &mut BTreeSet<String>) {
    for st in m.lookups.get(lookup as usize).iter().flat_map(|l| &l.subtables) {
        match st {
            Subtable::Single(v) | Subtable::Reverse { map: v, .. } => out.extend(v.iter().map(|r| r.0.clone())),
            Subtable::Multiple(v) | Subtable::Alternate(v) => out.extend(v.iter().map(|r| r.0.clone())),
            Subtable::Ligature(v) => out.extend(v.iter().filter_map(|r| r.0.first().cloned())),
            Subtable::Chain(r) => out.extend(r.input.iter().filter_map(|s| m.sets.get(*s as usize)).flatten().cloned()),
        }
    }
}

/// Add `lookup` to a feature of one language system: to its own feature record when it has one.
fn use_lookup(m: &mut LayoutModel, sys: usize, tag: &str, lookup: u16) {
    let has = m.langsys[sys].features.iter().copied().find(|f| m.features.get(*f as usize).is_some_and(|r| r.0 == tag));
    if let Some(r) = has {
        let l = &mut m.features[r as usize].1;
        if !l.contains(&lookup) {
            l.push(lookup);
        }
        return;
    }
    let same = m.features.iter().position(|f| f.0 == tag && f.1 == [lookup]);
    let at = same.unwrap_or_else(|| {
        m.features.push((tag.to_string(), vec![lookup]));
        m.features.len() - 1
    });
    m.langsys[sys].features.push(at as u16);
}

/// Language systems of a script, made when the font has none for it. A new script starts with
/// the features that applied to it before: those of `DFLT`, or else of `latn`.
fn systems(m: &mut LayoutModel, script: &str) -> Vec<usize> {
    if m.langsys.is_empty() {
        m.langsys.push(LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: Vec::new() });
    }
    if !m.langsys.iter().any(|l| l.script == script) {
        let from = ["DFLT", "latn"].into_iter().find(|s| m.langsys.iter().any(|l| l.script == *s));
        let copies: Vec<LangSys> = m.langsys.iter().filter(|l| Some(l.script.as_str()) == from).map(|l| LangSys { script: script.into(), ..l.clone() }).collect();
        m.langsys.extend(copies);
    }
    if !m.langsys.iter().any(|l| l.script == script && l.lang == "dflt") {
        let like = m.langsys.iter().find(|l| l.script == "DFLT" && l.lang == "dflt").or(m.langsys.iter().find(|l| l.script == script));
        let new = LangSys { script: script.into(), lang: "dflt".into(), ..like.cloned().unwrap_or_default() };
        m.langsys.push(new);
    }
    (0..m.langsys.len()).filter(|i| m.langsys[*i].script == script).collect()
}

/// Make the joining features. Rules that are there already stay as they are: only letters that
/// no rule of the same feature starts from get one.
pub fn build(p: &mut FontProject) -> Result<String, String> {
    let mut notes = Vec::new();
    let found = find(p, &mut notes);
    if found.values().all(|f| f.forms.is_empty() && f.ligatures.is_empty()) {
        return Err("needs glyphs named after a letter and its form, such as beh-ar.init, uni0628.medi or lam_alef-ar.fina".into());
    }
    let mut work = p.clone();
    let commented = !p.opentype_fea.trim().is_empty() && crate::fea::source_text(p, true) == p.opentype_fea && p.opentype_fea.contains('#');
    crate::fea::adopt(&mut work);
    if work.layout.is_empty() && crate::fea::compile(&work.opentype_fea, &work).is_err() {
        return Err("the feature code has a mistake; correct it first, so that nothing of it is lost".into());
    }
    let m = &mut work.layout;
    let mut said = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    for (script, f) in &found {
        let mut made: BTreeMap<&str, usize> = BTreeMap::new();
        let mut own: BTreeSet<&str> = BTreeSet::new();
        // The same rules are written once and shared by languages.
        let mut written: Vec<(&str, Lookup, u16)> = Vec::new();
        let mut write = |m: &mut LayoutModel, sys: usize, tag: &'static str, lookup: Lookup, rules: usize| {
            let at = written.iter().find(|w| w.0 == tag && w.1 == lookup).map(|w| w.2).unwrap_or_else(|| {
                m.lookups.push(lookup.clone());
                *made.entry(tag).or_default() += rules;
                let at = m.lookups.len() as u16 - 1;
                written.push((tag, lookup, at));
                at
            });
            use_lookup(m, sys, tag, at);
        };
        for sys in systems(m, script) {
            let lookups = |m: &LayoutModel, tag: &str| -> Vec<u16> {
                let rec = m.langsys[sys].features.iter().chain(&m.langsys[sys].required).filter_map(|i| m.features.get(*i as usize));
                rec.filter(|r| tag.is_empty() || r.0 == tag).flat_map(|r| r.1.clone()).collect()
            };
            for (form, _) in FORMS {
                let Some(rules) = f.forms.get(form) else { continue };
                let mut have = BTreeSet::new();
                lookups(m, form).into_iter().for_each(|l| inputs(m, l, &mut have));
                let new: Vec<(String, String)> = rules.iter().filter(|r| !have.contains(r.0)).map(|(a, b)| (a.clone(), b.clone())).collect();
                if new.len() < rules.len() {
                    own.insert(form);
                }
                if !new.is_empty() {
                    let n = new.len();
                    write(m, sys, form, Lookup { kind: 1, subtables: vec![Subtable::Single(new)], ..Default::default() }, n);
                }
            }
            // Ligatures start from the forms the letters have by then.
            let shown = |m: &LayoutModel, cp: u32, form: &str| -> Option<String> {
                let base = p.glyphs.values().find(|g| g.all_unicodes().contains(&cp))?.name.clone();
                let single = lookups(m, form).into_iter().filter_map(|l| m.lookups.get(l as usize)).flat_map(|l| &l.subtables).find_map(|s| match s {
                    Subtable::Single(v) => v.iter().find(|r| r.0 == base).map(|r| r.1.clone()),
                    _ => None,
                });
                Some(single.unwrap_or(base))
            };
            let mut new = Vec::new();
            for ((lam, alef, fina), lig) in &f.ligatures {
                let (Some(a), Some(b)) = (shown(m, *lam, if *fina { "medi" } else { "init" }), shown(m, *alef, "fina")) else { continue };
                let from = vec![a, b];
                let there = lookups(m, "").into_iter().filter_map(|l| m.lookups.get(l as usize)).flat_map(|l| &l.subtables).any(|s| match s {
                    Subtable::Ligature(v) => v.iter().any(|r| r.0 == from || r.1 == *lig),
                    _ => false,
                });
                if there {
                    own.insert("rlig");
                } else {
                    new.push((from, lig.clone()));
                }
            }
            if !new.is_empty() {
                let n = new.len();
                // Vowel marks between the letters do not matter.
                write(m, sys, "rlig", Lookup { kind: 4, flag: 8, mark_set: None, subtables: vec![Subtable::Ligature(new)] }, n);
            }
        }
        if !made.is_empty() {
            said.push(format!("{}: {}", script.trim(), made.iter().map(|(t, n)| format!("{} {}", t, n)).collect::<Vec<_>>().join(", ")));
        }
        if !own.is_empty() {
            kept.push(format!("{} {}", script.trim(), own.into_iter().collect::<Vec<_>>().join(" ")));
        }
    }
    if !kept.is_empty() {
        notes.insert(0, format!("rules already there were kept in {}", kept.join("; ")));
    }
    let first = if said.is_empty() { "Joining features: nothing to add".to_string() } else { format!("Joining rules made for {}", said.join("; ")) };
    if !said.is_empty() {
        if commented {
            notes.push("the feature code is written anew from its rules, without its comments; undo brings them back".into());
        }
        p.layout = work.layout;
    }
    Ok(std::iter::once(first).chain(notes).collect::<Vec<_>>().join(". "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Element, Glyph, GlyphLayer};
    use crate::proof::{ShapeOptions, Shaper};

    fn font(names: &[(&str, u32)]) -> FontProject {
        let mut p = FontProject::new("Join");
        for (n, u) in names {
            let mut g = Glyph::new(*n, (*u > 0).then_some(*u));
            g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 500.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, 400.0, 500.0)])]));
            p.glyphs.insert(n.to_string(), g);
        }
        p
    }

    fn shaped(p: &FontProject, text: &str) -> String {
        let line = Shaper::new(p, "Regular").line(p, "Regular", text, &ShapeOptions::default()).0;
        line.into_iter().map(|g| g.0).collect::<Vec<_>>().join(" ")
    }

    const ARABIC: [(&str, u32); 15] = [
        ("alef-ar", 0x627), ("alef-ar.fina", 0), ("beh-ar", 0x628), ("beh-ar.init", 0), ("beh-ar.medi", 0), ("beh-ar.fina", 0), ("lam-ar", 0x644),
        ("lam-ar.init", 0), ("lam-ar.medi", 0), ("lam-ar.fina", 0), ("lam_alef-ar", 0), ("lam_alef-ar.fina", 0), ("fatha-ar", 0x64E), ("alef-ar.medi", 0), ("a", 0x61),
    ];

    #[test]
    fn letters_join_and_lam_alef_is_one_glyph() {
        let mut p = font(&ARABIC);
        assert_eq!(shaped(&p, "ببب"), "beh-ar beh-ar beh-ar");
        let said = build(&mut p).unwrap();
        assert!(said.contains("arab: fina 3, init 2, medi 2, rlig 2"), "{}", said);
        assert!(said.contains("never takes this form: alef-ar.medi"), "{}", said);
        assert_eq!(shaped(&p, "ببب"), "beh-ar.fina beh-ar.medi beh-ar.init");
        assert_eq!(shaped(&p, "بابلا"), "lam_alef-ar.fina beh-ar.init alef-ar.fina beh-ar.init");
        // A vowel mark on the lam does not stop the ligature.
        assert_eq!(shaped(&p, "لَا"), "fatha-ar lam_alef-ar");
        // Again: everything is there.
        let before = p.layout.clone();
        assert!(build(&mut p).unwrap().contains("nothing to add"));
        assert_eq!(p.layout, before);
    }

    #[test]
    fn rules_written_by_hand_stay() {
        let mut p = font(&ARABIC);
        p.glyphs.insert("beh-ar.mine".into(), Glyph { name: "beh-ar.mine".into(), ..p.glyphs["beh-ar.init"].clone() });
        // The automatic code is not compiled into the layout yet.
        p.opentype_fea = "languagesystem DFLT dflt;\nlanguagesystem arab URD;\nfeature init { sub beh-ar by beh-ar.mine; } init;\nfeature ss01 { sub a by alef-ar; } ss01;".into();
        let said = build(&mut p).unwrap();
        assert!(said.contains("kept in arab init"), "{}", said);
        assert_eq!(shaped(&p, "بب"), "beh-ar.fina beh-ar.mine");
        assert_eq!(shaped(&p, "لب"), "beh-ar.fina lam-ar.init", "letters without a rule get one");
        assert!(p.layout.features.iter().any(|f| f.0 == "ss01"));
        // Mistakes in the code are not thrown away.
        let mut p = font(&ARABIC);
        p.opentype_fea = "feature init { sub beh-ar = x; } init;".into();
        assert!(build(&mut p).unwrap_err().contains("mistake"));
    }

    #[test]
    fn presentation_forms_and_other_scripts() {
        let mut p = font(&[("uni0628", 0x628), ("uniFE91", 0xFE91), ("uniFE92", 0xFE92), ("uniFE90", 0xFE90), ("uni0644", 0x644), ("uniFEDF", 0xFEDF), ("uni0627", 0x627), ("uniFE8E", 0xFE8E), ("uniFEFB", 0xFEFB),
            ("uni07CA", 0x7CA), ("uni07CA.init", 0), ("uni07CA.medi", 0), ("uni07CA.fina", 0), ("uni0710", 0x710), ("uni0710.fin3", 0), ("uni0715", 0x715)]);
        let said = build(&mut p).unwrap();
        assert!(said.contains("nko: ") && said.contains("syrc: fin3 1"), "{}", said);
        assert_eq!(shaped(&p, "ببب لا"), "uniFEFB space uniFE90 uniFE92 uniFE91");
        assert_eq!(shaped(&p, "ߊߊߊ"), "uni07CA.fina uni07CA.medi uni07CA.init");
        assert_eq!(shaped(&p, "ܕܐ"), "uni0710.fin3 uni0715");
        assert!(build(&mut font(&[("a", 0x61)])).is_err());
        // An isolated form is only used when it is drawn differently.
        let mut p = font(&[("beh-ar", 0x628), ("beh-ar.isol", 0), ("beh-ar.init", 0)]);
        assert!(!build(&mut p.clone()).unwrap().contains("isol"));
        p.glyphs.get_mut("beh-ar.isol").unwrap().layers.get_mut("Regular").unwrap().advance_width = 700.0;
        assert!(build(&mut p).unwrap().contains("isol 1"));
    }

    #[test]
    fn the_tables_say_what_unicode_says() {
        for (c, t) in [(0x628, 'D'), (0x627, 'R'), (0x640, 'C'), (0x621, 'U'), (0x6C1, 'D'), (0x710, 'R'), (0x7EA, 'D'), (0x88E, 'R'), (0x1820, 'D'), (0xA872, 'L'), (0x10D00, 'L'), (0x1E900, 'D')] {
            assert_eq!(joining_type(c), Some(t), "{:04X}", c);
        }
        assert_eq!((joining_type(0x41), joining_type(0x670), script_of(0x77F)), (None, None, Some("arab")));
        assert_eq!(presentation(0xFEEC), Some(("medi", vec![0x647])));
        assert_eq!(presentation(0xFEFA), Some(("fina", vec![0x644, 0x625])));
        assert_eq!(presentation(0xFBB2), None);
    }
}
