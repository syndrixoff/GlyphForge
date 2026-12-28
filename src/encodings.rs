//! Encodings of the Font Map: numbered slots that each name a character or a glyph. A few usual
//! ones are built in; others are read from a text file.

use crate::model::{FontProject, Glyph, GlyphLayer};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// What can be asked for by name; anything else is a file.
pub const STANDARD: [(&str, &str); 4] = [("latin1", "Latin-1"), ("win1252", "Windows 1252"), ("macroman", "Mac Roman"), ("adobe", "Adobe Standard")];

const MOST_SLOTS: usize = 65_536;
const MOST_BYTES: u64 = 4 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub code: u32,
    /// The glyph name the encoding gives, or the usual name of its character.
    pub name: String,
    pub unicode: Option<u32>,
    /// The encoding names the glyph; otherwise it names the character.
    pub by_name: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Encoding {
    pub title: String,
    pub slots: Vec<Slot>,
}

const WIN1252: [u32; 32] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019,
    0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
];

/// Mac OS Roman from 0x80.
const MAC_ROMAN: [u32; 128] = [
    0x00C4, 0x00C5, 0x00C7, 0x00C9, 0x00D1, 0x00D6, 0x00DC, 0x00E1, 0x00E0, 0x00E2, 0x00E4, 0x00E3,
    0x00E5, 0x00E7, 0x00E9, 0x00E8, 0x00EA, 0x00EB, 0x00ED, 0x00EC, 0x00EE, 0x00EF, 0x00F1, 0x00F3,
    0x00F2, 0x00F4, 0x00F6, 0x00F5, 0x00FA, 0x00F9, 0x00FB, 0x00FC, 0x2020, 0x00B0, 0x00A2, 0x00A3,
    0x00A7, 0x2022, 0x00B6, 0x00DF, 0x00AE, 0x00A9, 0x2122, 0x00B4, 0x00A8, 0x2260, 0x00C6, 0x00D8,
    0x221E, 0x00B1, 0x2264, 0x2265, 0x00A5, 0x00B5, 0x2202, 0x2211, 0x220F, 0x03C0, 0x222B, 0x00AA,
    0x00BA, 0x03A9, 0x00E6, 0x00F8, 0x00BF, 0x00A1, 0x00AC, 0x221A, 0x0192, 0x2248, 0x2206, 0x00AB,
    0x00BB, 0x2026, 0x00A0, 0x00C0, 0x00C3, 0x00D5, 0x0152, 0x0153, 0x2013, 0x2014, 0x201C, 0x201D,
    0x2018, 0x2019, 0x00F7, 0x25CA, 0x00FF, 0x0178, 0x2044, 0x20AC, 0x2039, 0x203A, 0xFB01, 0xFB02,
    0x2021, 0x00B7, 0x201A, 0x201E, 0x2030, 0x00C2, 0x00CA, 0x00C1, 0x00CB, 0x00C8, 0x00CD, 0x00CE,
    0x00CF, 0x00CC, 0x00D3, 0x00D4, 0xF8FF, 0x00D2, 0x00DA, 0x00DB, 0x00D9, 0x0131, 0x02C6, 0x02DC,
    0x00AF, 0x02D8, 0x02D9, 0x02DA, 0x00B8, 0x02DD, 0x02DB, 0x02C7,
];

/// The usual glyph name of a character: of the built-in names, then of Adobe Standard.
fn name_of(u: u32) -> String {
    let name = crate::glyph_db::canonical_name_for_unicode(u);
    if !name.starts_with("uni") {
        return name;
    }
    let standard = crate::postscript::STANDARD_ENCODING.iter().find(|n| **n != ".notdef" && crate::postscript::unicode_for_ps_name(n) == Some(u));
    standard.map_or(name, |n| n.to_string())
}

fn character(code: u32, u: u32) -> Slot {
    Slot { code, name: name_of(u), unicode: Some(u), by_name: false }
}

fn named(code: u32, name: &str) -> Slot {
    Slot { code, name: name.into(), unicode: crate::postscript::unicode_for_ps_name(name), by_name: true }
}

fn standard(id: &str) -> Option<Vec<Slot>> {
    let ascii = || (0x20..0x7F).map(|c| character(c, c));
    let latin = |from: u32| (from..0x100).map(|c| character(c, c));
    let high = |from: u32, table: &'static [u32]| table.iter().enumerate().filter(|(_, u)| **u != 0).map(move |(i, u)| character(from + i as u32, *u));
    Some(match id {
        "latin1" => ascii().chain(latin(0xA0)).collect(),
        "win1252" => ascii().chain(high(0x80, &WIN1252)).chain(latin(0xA0)).collect(),
        "macroman" => ascii().chain(high(0x80, &MAC_ROMAN)).collect(),
        "adobe" => crate::postscript::STANDARD_ENCODING.iter().enumerate().filter(|(_, n)| **n != ".notdef").map(|(i, n)| named(i as u32, n)).collect(),
        _ => return None,
    })
}

/// A name that a font file can carry: it becomes part of file names and feature code.
fn good_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 127 && !name.starts_with("..") && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn bad_name(name: &str) -> String {
    format!("`{}` is not a glyph name (letters, digits, `.`, `_`, `-`)", name.chars().take(60).collect::<String>())
}

fn number(t: &str) -> Option<u32> {
    let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).or_else(|| t.strip_prefix("U+")).or_else(|| t.strip_prefix("u+"));
    match hex {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => t.parse().ok(),
    }
}

/// Read an encoding file. Each form is understood: a FontLab `.enc` (`name code`), a mapping of
/// the Unicode site (`0x41 0x0041`), a PostScript vector (`/Name [ /a /b ] def`), or one glyph
/// name, `U+XXXX` or character to a line.
pub fn parse(text: &str) -> Result<Vec<Slot>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let bare: String = text.lines().map(|l| l.split('%').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let mut out: Vec<Slot> = Vec::new();
    if let Some((_, rest)) = bare.split_once('[').filter(|(head, _)| head.trim_start().starts_with('/')) {
        let body = rest.split_once(']').ok_or("the encoding vector has no closing `]`")?.0;
        for (i, name) in body.split('/').skip(1).enumerate() {
            let name = name.trim();
            if name != ".notdef" && !name.is_empty() {
                if !good_name(name) {
                    return Err(bad_name(name));
                }
                out.push(named(i as u32, name));
            }
        }
    } else {
        let mut next = 0;
        // Looked for once: a long file must not be searched again at each line.
        let mapping = text.lines().any(|l| l.split_whitespace().take(2).filter(|w| w.starts_with("0x")).count() == 2);
        for (at, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('%') || (line.starts_with('#') && line.len() > 1) {
                continue;
            }
            // A comment after the entry; `#` alone is the character.
            let line = line.split(" #").next().unwrap_or(line).split("\t#").next().unwrap_or(line).split('%').next().unwrap_or(line);
            let words: Vec<&str> = line.split_whitespace().collect();
            let wrong = || format!("line {}: `{}` is not an entry of an encoding", at + 1, line.chars().take(60).collect::<String>());
            let slot = match words[..] {
                [a, b] if a.starts_with("0x") && b.starts_with("0x") => character(number(a).ok_or_else(wrong)?, number(b).ok_or_else(wrong)?),
                // A code of the mapping that stands for nothing.
                [a] if a.starts_with("0x") && mapping => continue,
                [name, code] => named(number(code).ok_or_else(wrong)?, name),
                [one] if one.chars().count() == 1 => character(next, one.chars().next().map_or(0, u32::from)),
                [one] => match number(one).filter(|_| one.starts_with(['0', 'U', 'u']) && (one.starts_with("0x") || one.starts_with("U+") || one.starts_with("u+"))) {
                    Some(u) => character(next, u),
                    None => named(next, one),
                },
                _ => return Err(wrong()),
            };
            if slot.unicode.is_some_and(|u| char::from_u32(u).is_none()) {
                return Err(wrong());
            }
            if slot.by_name && !good_name(&slot.name) {
                return Err(format!("line {}: {}", at + 1, bad_name(&slot.name)));
            }
            next = slot.code.saturating_add(1);
            if slot.name != ".notdef" && !slot.unicode.is_some_and(|u| u < 0x20 || (0x7F..0xA0).contains(&u)) {
                out.push(slot);
            }
            if out.len() > MOST_SLOTS {
                return Err(format!("more than {MOST_SLOTS} entries"));
            }
        }
    }
    if out.is_empty() {
        return Err("the file names no characters or glyphs".into());
    }
    out.truncate(MOST_SLOTS);
    out.sort_by_key(|s| s.code);
    Ok(out)
}

impl Encoding {
    /// A built-in encoding by its short or full name, else the file at that path.
    pub fn open(what: &str) -> Result<Self, String> {
        let what = what.trim();
        if let Some((id, title)) = STANDARD.iter().find(|s| s.0.eq_ignore_ascii_case(what) || s.1.eq_ignore_ascii_case(what)) {
            return Ok(Self { title: (*title).into(), slots: standard(id).unwrap_or_default() });
        }
        let path = Path::new(what);
        let size = std::fs::metadata(path).map_err(|e| format!("no built-in encoding `{what}` (latin1, win1252, macroman, adobe) and no such file: {e}"))?;
        if !size.is_file() || size.len() > MOST_BYTES {
            return Err(format!("{what} is not a text file of at most {} MB", MOST_BYTES >> 20));
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("{what}: {e}"))?;
        let title = path.file_stem().map_or(what.into(), |s| s.to_string_lossy().into_owned());
        Ok(Self { title, slots: parse(&text).map_err(|e| format!("{what}: {e}"))? })
    }

    /// The glyph of each slot that the font has.
    pub fn filled(&self, project: &FontProject) -> Vec<Option<String>> {
        let mut by_code: HashMap<u32, &str> = HashMap::new();
        for g in project.glyphs.values() {
            for u in g.all_unicodes() {
                by_code.entry(u).or_insert(&g.name);
            }
        }
        self.slots
            .iter()
            .map(|s| {
                let same = project.glyphs.get(&s.name);
                let code = s.unicode.and_then(|u| by_code.get(&u).copied());
                let found = if s.by_name {
                    same.map(|g| g.name.as_str()).or(code)
                } else {
                    // A glyph of the usual name without a code point of its own is the one.
                    code.or_else(|| same.filter(|g| g.all_unicodes().is_empty()).map(|g| g.name.as_str()))
                };
                found.map(String::from)
            })
            .collect()
    }

    /// Create the missing glyphs, empty; `only` is one of them by its code or name. Returns the
    /// names of the new glyphs.
    pub fn add_missing(&self, project: &mut FontProject, only: Option<&str>) -> Result<Vec<String>, String> {
        let have = self.filled(project);
        let only = only.map(str::trim).filter(|o| !o.is_empty());
        let mut wanted = Vec::new();
        let mut known = false;
        for (s, have) in self.slots.iter().zip(&have) {
            let asked = only.is_none_or(|o| s.name == o || number(o) == Some(s.code));
            known |= asked;
            if asked && have.is_none() {
                wanted.push(s);
            }
        }
        if !known {
            return Err(format!("{} has no slot `{}`", self.title, only.unwrap_or_default()));
        }
        let upm = project.masters.first().map_or(1000.0, |m| m.metrics.upm);
        let (mut added, mut seen) = (Vec::new(), BTreeSet::new());
        for s in wanted {
            // The usual name may belong to a glyph of another character.
            let name = match s.unicode {
                Some(u) if project.glyphs.contains_key(&s.name) => format!("uni{u:04X}"),
                _ => s.name.clone(),
            };
            // A character or a name may stand in two slots.
            if project.glyphs.contains_key(&name) || s.unicode.is_some_and(|u| !seen.insert(u)) {
                continue;
            }
            let mut g = Glyph::new(name.clone(), s.unicode);
            for m in &project.masters {
                g.layers.insert(m.name.clone(), GlyphLayer::new(m.name.clone(), (upm * 0.6).round(), Vec::new()));
            }
            crate::actions::add_glyph(project, g);
            added.push(name);
        }
        Ok(added)
    }

    /// The slots as text, after a line that counts them.
    pub fn lines(&self, project: &FontProject, missing_only: bool) -> Vec<String> {
        let have = self.filled(project);
        let n = have.iter().flatten().count();
        let mut out = vec![format!("{}: {} slots, {n} filled, {} missing", self.title, self.slots.len(), self.slots.len() - n)];
        for (s, g) in self.slots.iter().zip(have) {
            if missing_only && g.is_some() {
                continue;
            }
            let u = s.unicode.map_or(String::new(), |u| format!(" U+{u:04X}"));
            out.push(format!("  {:#04X}{u} {}", s.code, g.unwrap_or_else(|| format!("{} -- missing", s.name))));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_encodings_have_their_characters_in_place() {
        let of = |id: &str, code: u32| Encoding::open(id).unwrap().slots.iter().find(|s| s.code == code).cloned();
        assert_eq!(Encoding::open("Latin-1").unwrap().slots.len(), 191);
        assert_eq!(Encoding::open("win1252").unwrap().slots.len(), 218);
        assert_eq!(Encoding::open("macroman").unwrap().slots.len(), 223);
        assert_eq!(Encoding::open("adobe").unwrap().slots.len(), 149);
        assert_eq!(of("win1252", 0x80).unwrap().unicode, Some(0x20AC));
        assert_eq!(of("win1252", 0x81), None);
        assert_eq!(of("macroman", 0xD0).unwrap().unicode, Some(0x2013));
        assert_eq!(of("adobe", 0x27).unwrap().name, "quoteright");
        assert_eq!(of("latin1", 0x21).unwrap().name, "exclam");
    }

    #[test]
    fn files_of_each_form_are_read() {
        let got = |t: &str| parse(t).unwrap().iter().map(|s| (s.code, s.name.clone(), s.unicode)).collect::<Vec<_>>();
        assert_eq!(got("%%FONTLAB ENCODING: 1; Mine\n%%GROUP:x\nA 65\nfoo.alt 66 % note\n"), [(65, "A".into(), Some(65)), (66, "foo.alt".into(), None)]);
        assert_eq!(got("# Unicode\n0x41\t0x0041\t# LATIN A\n0x81\t\t# UNDEFINED\n0x0A\t0x000A\n"), [(0x41, "A".into(), Some(65))]);
        assert_eq!(got("% dvips\n/T1 [ /.notdef /A\n/Euro ] def"), [(1, "A".into(), Some(65)), (2, "Euro".into(), Some(0x20AC))]);
        assert_eq!(got("A\nU+0042\n#\nzz.sc"), [(0, "A".into(), Some(65)), (1, "B".into(), Some(66)), (2, "numbersign".into(), Some(35)), (3, "zz.sc".into(), None)]);
        assert!(parse("one two three").unwrap_err().starts_with("line 1"));
        assert!(parse("A x").is_err());
        assert!(parse("% only a comment").is_err());
        for hostile in ["../../x 65", "<y>", "/E [ /a b /c ] def", "\"q\" 66"] {
            assert!(parse(hostile).unwrap_err().contains("not a glyph name"), "{hostile}");
        }
        // Codes alone, many of them, are read in one pass.
        assert_eq!(parse(&"0x41\n".repeat(200_000)).unwrap_err(), format!("more than {MOST_SLOTS} entries"));
    }

    #[test]
    fn missing_glyphs_are_listed_and_added_once() {
        let mut p = crate::opentype::seed_demo_project();
        let e = Encoding::open("latin1").unwrap();
        let before = e.filled(&p).iter().flatten().count();
        assert!(e.lines(&p, false)[0].contains(&format!("{before} filled")));
        assert_eq!(e.add_missing(&mut p, Some("0x21")).unwrap(), ["exclam"]);
        assert!(e.add_missing(&mut p, Some("exclam")).unwrap().is_empty());
        assert!(e.add_missing(&mut p, Some("nothing")).is_err());
        let rest = e.add_missing(&mut p, None).unwrap();
        assert_eq!(rest.len(), 191 - before - 1);
        assert!(e.filled(&p).iter().all(Option::is_some));
        assert_eq!(p.glyphs["exclam"].unicode, Some(0x21));
        assert_eq!(p.glyphs["exclam"].layers.len(), p.masters.len());
    }
}
