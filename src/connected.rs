//! Which glyphs join their neighbours: forms of joining scripts such as Arabic, and letters that
//! hang from one headline such as Devanagari. Spacing and kerning must leave those sides alone.

use crate::autofit::is_mark;
use crate::gsub::Subtable;
use crate::joining::{joining_type, letter, presentation, split_form};
use crate::model::FontProject;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Joined {
    /// Joins the letter before it and the one after it, in reading order.
    pub before: bool,
    pub after: bool,
    /// The letter it stands for.
    pub code: Option<u32>,
}

/// The glyphs that join on some side; others are not in the list.
pub struct Connected(BTreeMap<String, Joined>);

/// Scripts whose letters hang from a line that runs on: Devanagari, Bengali, Gurmukhi.
fn headline(c: u32) -> bool {
    matches!(c, 0x900..=0xA7F | 0xA8E0..=0xA8FF) && char::from_u32(c).is_some_and(char::is_alphabetic)
}

fn of_form(form: &str) -> Option<(bool, bool)> {
    Some(match form {
        "init" => (false, true),
        "medi" | "med2" => (true, true),
        "fina" | "fin2" | "fin3" => (true, false),
        _ => return None,
    })
}

/// The letter in a glyph name and the sides that join: `beh.init`, `beh.init.thin`,
/// `lam.medi_alef.fina`.
fn named(name: &str) -> Option<(&str, (bool, bool))> {
    let form = |part: &'_ str| -> Option<(usize, (bool, bool))> {
        let ends = part.match_indices('.').map(|(i, _)| i).skip(1).chain([part.len()]);
        ends.filter_map(|end| split_form(&part[..end])).find_map(|(b, f)| Some((b.len(), of_form(f)?)))
    };
    let first = name.split('_').next()?;
    // In a ligature of forms the first says how it begins and the last how it ends.
    if let (true, Some((n, a)), Some((_, z))) = (first.len() < name.len(), form(first), form(name.rsplit('_').next()?)) {
        return Some((&name[..n], (a.0, z.1)));
    }
    form(name).map(|(n, f)| (&name[..n], f))
}

/// The pairs of a one-to-many lookup in which one letter stays, with or without marks.
fn one_of_many<'a>(p: &FontProject, s: &'a Subtable) -> Vec<(&'a String, &'a String)> {
    let Subtable::Multiple(m) = s else { return Vec::new() };
    let one = |(from, to): &'a (String, Vec<String>)| {
        let mut letters = to.iter().filter(|n| !is_mark(p, n));
        Some((from, letters.next()?)).filter(|_| letters.next().is_none())
    };
    m.iter().filter_map(one).collect()
}

impl Connected {
    pub fn new(p: &FontProject) -> Self {
        let mut out: BTreeMap<String, Joined> = BTreeMap::new();
        for (name, g) in &p.glyphs {
            let codes = g.all_unicodes();
            let line = codes.iter().any(|c| headline(*c)) || codes.is_empty() && ["-deva", "-beng", "-guru"].iter().any(|e| name.split('.').next().is_some_and(|n| n.ends_with(e)));
            if line || codes.contains(&0x640) {
                out.insert(name.clone(), Joined { before: true, after: true, code: codes.first().copied() });
            } else if let Some((form, of)) = codes.iter().find_map(|c| presentation(*c)) {
                if let Some((before, after)) = of_form(form) {
                    out.insert(name.clone(), Joined { before, after, code: of.last().copied() });
                }
            } else if let Some((base, (before, after))) = named(name) {
                let code = letter(p, base).or_else(|| crate::glyph_db::unicode_for_name(base).filter(|c| joining_type(*c).is_some()));
                if code.is_some() {
                    out.insert(name.clone(), Joined { before, after, code });
                }
            }
        }
        // What the features make, whatever it is called.
        let singles = |i: &u16| {
            let all = p.layout.lookups.get(*i as usize).map_or(&[][..], |l| &l.subtables);
            all.iter().filter_map(|s| if let Subtable::Single(m) = s { Some(m) } else { None }).flatten()
        };
        for (form, lookups) in &p.layout.features {
            let Some((before, after)) = of_form(form) else { continue };
            for (from, to) in lookups.iter().flat_map(singles).filter(|(a, b)| a != b) {
                if let Some(code) = letter(p, from) {
                    out.entry(to.clone()).or_insert(Joined { before, after, code: Some(code) });
                }
            }
            for (from, to) in lookups.iter().flat_map(|i| p.layout.lookups.get(*i as usize)).flat_map(|l| &l.subtables).flat_map(|s| one_of_many(p, s)) {
                if let Some(code) = letter(p, from).filter(|_| from != to) {
                    out.entry(to.clone()).or_insert(Joined { before, after, code: Some(code) });
                }
            }
        }
        // Alternates and ligatures join as what they are made from.
        for _ in 0..4 {
            let count = out.len();
            for s in p.layout.lookups.iter().flat_map(|l| &l.subtables) {
                match s {
                    Subtable::Single(m) => m.iter().for_each(|(a, b)| pass(&mut out, a, a, b)),
                    Subtable::Alternate(m) => m.iter().for_each(|(a, all)| all.iter().for_each(|b| pass(&mut out, a, a, b))),
                    Subtable::Ligature(m) => m.iter().for_each(|(parts, b)| {
                        if let (Some(a), Some(z)) = (parts.first(), parts.last()) {
                            pass(&mut out, a, z, b);
                        }
                    }),
                    Subtable::Multiple(_) => one_of_many(p, s).into_iter().for_each(|(a, b)| pass(&mut out, a, a, b)),
                    _ => {}
                }
            }
            if out.len() == count {
                break;
            }
        }
        out.retain(|n, j| (j.before || j.after) && p.glyphs.contains_key(n) && !is_mark(p, n));
        Connected(out)
    }

    pub fn get(&self, name: &str) -> Joined {
        self.0.get(name).copied().unwrap_or_default()
    }

    /// Whether its left and its right side join.
    pub fn sides(&self, name: &str) -> [bool; 2] {
        let j = self.get(name);
        // Mongolian and Phags-pa letters lie on their side and run left to right.
        if matches!(j.code, Some(0x1800..=0x18AF | 0xA840..=0xA877)) { [j.before, j.after] } else { [j.after, j.before] }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Joined)> {
        self.0.iter()
    }
}

/// `to` begins like `first` and ends like `last`.
fn pass(out: &mut BTreeMap<String, Joined>, first: &str, last: &str, to: &str) {
    if out.contains_key(to) {
        return;
    }
    let (a, z) = (out.get(first).copied(), out.get(last).copied());
    if a.is_some() || z.is_some() {
        let (a, z) = (a.unwrap_or_default(), z.unwrap_or_default());
        out.insert(to.to_string(), Joined { before: a.before, after: z.after, code: z.code.or(a.code) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Glyph;

    #[test]
    fn forms_and_headline_letters_join() {
        let mut p = FontProject::new("Joined");
        p.glyphs.clear();
        for (n, c) in [("beh", Some(0x628)), ("beh.init", None), ("g7", None), ("beh.fina", None), ("lig", None), ("ka", Some(0x915)), ("ka.alt", None), ("one", Some(0x967)), ("A", Some(0x41)), ("A.init", None), ("tatweel", Some(0x640)), ("beh.init.thin", None), ("lam.init_beh.fina", None), ("m7", None)] {
            p.glyphs.insert(n.into(), Glyph::new(n, c));
        }
        crate::features::add_rule(&mut p, "medi", "beh -> g7").unwrap();
        crate::features::add_rule(&mut p, "rlig", "beh.init beh.fina -> lig").unwrap();
        crate::features::add_rule(&mut p, "ss01", "ka -> ka.alt").unwrap();
        p.layout.lookups.push(crate::gsub::Lookup { kind: 2, flag: 0, mark_set: None, subtables: vec![Subtable::Multiple(vec![("beh".into(), vec!["m7".into()])])] });
        p.layout.features.push(("fina".into(), vec![p.layout.lookups.len() as u16 - 1]));
        let c = Connected::new(&p);
        let joined: Vec<(&str, [bool; 2])> = p.glyphs.keys().map(|n| (n.as_str(), c.sides(n))).filter(|s| s.1 != [false; 2]).collect();
        assert_eq!(joined, [("beh.fina", [false, true]), ("beh.init", [true, false]), ("beh.init.thin", [true, false]), ("g7", [true; 2]), ("ka", [true; 2]), ("ka.alt", [true; 2]), ("m7", [false, true]), ("tatweel", [true; 2])]);
        assert_eq!(c.get("g7").code, Some(0x628));
    }
}
