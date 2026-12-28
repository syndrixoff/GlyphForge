//! The style attributes table `STAT`: a name for every place on the axes that has one, so that
//! applications can put style names together and sort the family.

use crate::gsub::{u16_at, u32_at};
use crate::model::{DesignAxis, FontProject};

/// Left out of a style name when there are other parts (`Bold`, not `Regular Bold`).
const ELIDABLE: u16 = 2;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stat {
    /// Tag, name and place in a style name.
    pub axes: Vec<(String, String, u16)>,
    pub values: Vec<StatValue>,
    /// The style name when every part is left out.
    pub fallback: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatValue {
    pub name: String,
    pub flags: u16,
    /// Axis (a number in [`Stat::axes`]) and value; more than one names a place on several axes.
    pub at: Vec<(usize, f32)>,
    pub kind: StatKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StatKind {
    Point,
    /// Everything between two values.
    Range(f32, f32),
    /// The value that a Bold or Italic button leads to.
    Linked(f32),
}

fn fixed(d: &[u8], at: usize) -> f32 {
    (u32_at(d, at) as u32 as i32 as f64 / 65536.0) as f32
}

/// Read a table; `name` looks up the `name` table.
pub fn parse(d: &[u8], name: impl Fn(u16) -> Option<String>) -> Option<Stat> {
    if d.len() < 18 || u16_at(d, 0) != 1 {
        return None;
    }
    let (size, axes, values) = (u16_at(d, 4), u16_at(d, 6), u16_at(d, 12));
    let (axes_at, values_at) = (u32_at(d, 8), u32_at(d, 14));
    let mut out = Stat::default();
    for i in 0..axes {
        let o = axes_at + i * size;
        let tag = String::from_utf8_lossy(d.get(o..o + 4)?).into_owned();
        out.axes.push((tag.clone(), name(u16_at(d, o + 4) as u16).unwrap_or(tag), u16_at(d, o + 6) as u16));
    }
    for i in 0..values {
        let o = values_at + u16_at(d, values_at + i * 2);
        let format = u16_at(d, o);
        // Format 4 counts its axes where the others name theirs.
        let (one, flags) = (u16_at(d, o + 2), u16_at(d, o + 4) as u16);
        let Some(name) = name(u16_at(d, o + 6) as u16) else { continue };
        let v = |n: usize| fixed(d, o + 8 + n * 4);
        let (at, kind) = match format {
            1 => (vec![(one, v(0))], StatKind::Point),
            2 => (vec![(one, v(0))], StatKind::Range(v(1), v(2))),
            3 => (vec![(one, v(0))], StatKind::Linked(v(1))),
            4 if one > 0 => ((0..one).map(|k| (u16_at(d, o + 8 + k * 6), fixed(d, o + 10 + k * 6))).collect(), StatKind::Point),
            _ => continue,
        };
        if at.iter().all(|a| a.0 < axes) {
            out.values.push(StatValue { name, flags, at, kind });
        }
    }
    if d.len() >= 20 && u16_at(d, 2) > 0 {
        out.fallback = name(u16_at(d, 18) as u16).unwrap_or_default();
    }
    if out.fallback.is_empty() {
        out.fallback = "Regular".into();
    }
    Some(out)
}

impl Stat {
    /// The table; `id` gives the number of a name.
    pub fn encode(&self, mut id: impl FnMut(&str) -> u16) -> Vec<u8> {
        let mut w: Vec<u8> = Vec::new();
        let p16 = |w: &mut Vec<u8>, v: u16| w.extend(v.to_be_bytes());
        let pfix = |w: &mut Vec<u8>, v: f32| w.extend(((v as f64 * 65536.0).round() as i32).to_be_bytes());
        let values_at = 20 + self.axes.len() * 8;
        [1, 2, 8, self.axes.len() as u16].into_iter().for_each(|v| p16(&mut w, v));
        w.extend(if self.axes.is_empty() { 0 } else { 20u32 }.to_be_bytes());
        p16(&mut w, self.values.len() as u16);
        w.extend(if self.values.is_empty() { 0 } else { values_at as u32 }.to_be_bytes());
        p16(&mut w, id(&self.fallback));
        for (tag, name, order) in &self.axes {
            w.extend(tag.bytes().chain(std::iter::repeat(b' ')).take(4));
            p16(&mut w, id(name));
            p16(&mut w, *order);
        }
        let mut body: Vec<u8> = Vec::new();
        for v in &self.values {
            p16(&mut w, (self.values.len() * 2 + body.len()) as u16);
            let several = v.at.len() > 1;
            let format = match v.kind {
                _ if several => 4,
                StatKind::Point => 1,
                StatKind::Range(..) => 2,
                StatKind::Linked(_) => 3,
            };
            let second = if several { v.at.len() } else { v.at[0].0 };
            [format, second as u16, v.flags, id(&v.name)].into_iter().for_each(|v| p16(&mut body, v));
            for (axis, value) in &v.at {
                if several {
                    p16(&mut body, *axis as u16);
                }
                pfix(&mut body, *value);
            }
            match v.kind {
                StatKind::Range(a, b) => [a, b].into_iter().for_each(|v| pfix(&mut body, v)),
                StatKind::Linked(a) => pfix(&mut body, a),
                StatKind::Point => {}
            }
        }
        w.extend(body);
        w
    }

    fn axis(&self, tag: &str) -> Option<usize> {
        self.axes.iter().position(|a| a.0 == tag)
    }

    /// Take over the axes of `from` that are missing here, and every value on them.
    pub fn add_other_axes(&mut self, from: Stat) {
        let old = self.axes.len();
        self.axes.extend(from.axes.iter().filter(|a| !self.axes.iter().any(|x| x.0 == a.0)).cloned().collect::<Vec<_>>());
        for mut v in from.values {
            for p in &mut v.at {
                p.0 = self.axis(&from.axes[p.0].0).unwrap_or(0);
            }
            if v.at.iter().any(|p| p.0 >= old) {
                self.values.push(v);
            }
        }
    }

    /// Does a value name this place on the axis?
    pub fn names(&self, tag: &str, v: f32) -> bool {
        let Some(a) = self.axis(tag) else { return false };
        self.values.iter().any(|x| match x.kind {
            StatKind::Range(lo, hi) => x.at[0].0 == a && (lo..=hi).contains(&v),
            _ => x.at.iter().any(|p| p.0 == a && (p.1 - v).abs() < 0.01),
        })
    }
}

/// Usual names of the places on an axis.
fn usual(tag: &str, v: f32) -> Option<&'static str> {
    let list: &[(f32, &str)] = match tag {
        "wght" => &[(100.0, "Thin"), (200.0, "ExtraLight"), (300.0, "Light"), (400.0, "Regular"), (500.0, "Medium"), (600.0, "SemiBold"), (700.0, "Bold"), (800.0, "ExtraBold"), (900.0, "Black"), (1000.0, "ExtraBlack")],
        "wdth" => &[(50.0, "UltraCondensed"), (62.5, "ExtraCondensed"), (75.0, "Condensed"), (87.5, "SemiCondensed"), (100.0, "Normal"), (112.5, "SemiExpanded"), (125.0, "Expanded"), (150.0, "ExtraExpanded"), (200.0, "UltraExpanded")],
        "ital" => &[(0.0, "Roman"), (1.0, "Italic")],
        _ => &[],
    };
    list.iter().find(|l| (l.0 - v).abs() < 0.01).map(|l| l.1)
}

fn plain(name: &str) -> bool {
    ["regular", "normal", "roman", "default"].contains(&name.to_lowercase().as_str())
}

/// Is this word a usual name on the axis?
fn belongs(tag: &str, word: &str) -> bool {
    let w = word.to_lowercase();
    match tag {
        "wght" => ["thin", "hairline", "light", "book", "regular", "medium", "bold", "black", "heavy"].iter().any(|k| w.ends_with(k)),
        "wdth" => ["condensed", "compressed", "narrow", "normal", "expanded", "extended", "wide"].iter().any(|k| w.ends_with(k)),
        "ital" | "slnt" => ["italic", "oblique", "slanted", "roman", "upright"].contains(&w.as_str()),
        "opsz" => ["display", "text", "caption", "headline", "micro", "deck", "small", "poster"].contains(&w.as_str()) || w.ends_with("pt"),
        _ => false,
    }
}

/// The parts of a style name; `Semi` and its like stay with the next word.
fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for w in name.split_whitespace() {
        match out.last_mut().filter(|_| open) {
            Some(last) => *last = format!("{} {}", last, w),
            None => out.push(w.to_string()),
        }
        open = ["semi", "demi", "extra", "ultra"].contains(&w.to_lowercase().as_str());
    }
    out
}

/// Is this a place and no name, such as `wght900`?
fn spelled_out(axes: &[DesignAxis], word: &str) -> bool {
    axes.iter().any(|a| word.strip_prefix(a.tag.as_str()).is_some_and(|v| v.trim_start_matches('=').parse::<f32>().is_ok()))
}

/// Names for the places on the axes, taken from the names of whole styles.
pub fn derive(axes: &[DesignAxis], styles: &[(String, Vec<f32>)]) -> Stat {
    let mut out = Stat { fallback: "Regular".into(), ..Stat::default() };
    // Parts of a style name in the usual order: size, others, width, weight, slope.
    let rank = |tag: &str| ["opsz", "", "wdth", "wght", "ital", "slnt"].iter().position(|t| *t == tag).unwrap_or(1);
    let mut order: Vec<usize> = (0..axes.len()).collect();
    order.sort_by_key(|i| rank(&axes[*i].tag));
    let place = |i: usize| order.iter().position(|o| *o == i).unwrap_or(i) as u16;
    out.axes = axes.iter().enumerate().map(|(i, a)| (a.tag.clone(), a.name.clone(), place(i))).collect();
    let mut styles: Vec<(Vec<String>, &Vec<f32>)> = styles.iter().map(|(n, at)| (words(n).into_iter().filter(|w| !spelled_out(axes, w)).collect(), at)).collect();
    // A slope that the whole font has is no part of any name on its axes.
    let sloped = |w: &String| belongs("ital", w) && !plain(w);
    let slope = styles.first().and_then(|s| s.0.iter().find(|w| sloped(w)).cloned()).filter(|w| styles.iter().all(|s| s.0.contains(w)) && !axes.iter().any(|a| a.tag == "ital" || a.tag == "slnt"));
    if let Some(w) = &slope {
        styles.iter_mut().for_each(|s| s.0.retain(|x| x != w));
    }
    let same = |a: f32, b: f32| (a - b).abs() < 0.01;
    // What all styles at a place have in common.
    let common = |a: usize, v: f32| -> Vec<String> {
        let mut here = styles.iter().filter(|s| same(s.1[a], v));
        let first = here.next().map(|s| s.0.clone()).unwrap_or_default();
        here.fold(first, |c, s| c.into_iter().filter(|w| s.0.contains(w)).collect())
    };
    for (a, axis) in axes.iter().enumerate() {
        let mut places: Vec<f32> = styles.iter().map(|s| s.1[a]).collect();
        places.push(axis.default);
        places.sort_by(f32::total_cmp);
        places.dedup_by(|x, y| same(*x, *y));
        for v in places {
            // A word that also marks a place on another axis goes to the axis it is usual on, else to
            // the first one that leaves its default.
            let mine = |w: &String| {
                let rivals: Vec<usize> = (0..axes.len()).filter(|b| *b != a && styles.iter().filter(|s| same(s.1[a], v)).any(|s| common(*b, s.1[*b]).contains(w))).collect();
                if rivals.is_empty() || belongs(&axis.tag, w) {
                    return !(0..axes.len()).any(|b| b != a && belongs(&axes[b].tag, w));
                }
                let away = |b: usize| styles.iter().any(|s| same(s.1[a], v) && s.0.contains(w) && !same(s.1[b], axes[b].default));
                !rivals.iter().any(|b| belongs(&axes[*b].tag, w) || away(*b) && (*b < a || !away(a)))
            };
            let name = common(a, v).into_iter().filter(mine).collect::<Vec<_>>().join(" ");
            let at_default = same(v, axis.default);
            let (name, elidable) = if name.is_empty() {
                // A style that leaves the default on this axis alone still names it.
                let alone = styles.iter().find(|s| !at_default && same(s.1[a], v) && (0..axes.len()).all(|b| b == a || same(s.1[b], axes[b].default)));
                let word = alone.map(|s| s.0.join(" ")).filter(|n| !n.is_empty()).or_else(|| usual(&axis.tag, v).map(String::from));
                let word = word.unwrap_or_else(|| match axis.tag.as_str() {
                    "opsz" => format!("{}pt", v),
                    _ if at_default => "Default".into(),
                    _ => format!("{} {}", axis.name, v),
                });
                // Nothing said this weight or width: only its usual name does, if it has one.
                let quiet = plain(&word) || (at_default && usual(&axis.tag, v).is_none());
                (word, quiet)
            } else {
                let quiet = plain(&name);
                (name, quiet)
            };
            let bold = axis.tag == "wght" && same(v, 400.0) && styles.iter().any(|s| same(s.1[a], 700.0));
            let kind = if bold { StatKind::Linked(700.0) } else if axis.tag == "ital" && v == 0.0 && axis.max >= 1.0 { StatKind::Linked(1.0) } else { StatKind::Point };
            out.values.push(StatValue { name, flags: if elidable { ELIDABLE } else { 0 }, at: vec![(a, v)], kind });
        }
    }
    if let Some(w) = slope {
        out.axes.push(("ital".into(), "Italic".into(), axes.len() as u16));
        out.values.push(StatValue { name: w, flags: 0, at: vec![(axes.len(), 1.0)], kind: StatKind::Point });
    }
    out
}

/// The table of a variable font with these axes: the imported one, else one made from the named
/// `styles` it exports and the other masters.
pub fn for_font(project: &FontProject, axes: &[DesignAxis], styles: &[(String, Vec<f32>)]) -> Stat {
    // A table with axes alone names no style.
    if let Some(s) = project.stat.as_ref().filter(|s| !s.values.is_empty()) {
        let mut s = s.clone();
        for a in axes {
            match s.axis(&a.tag) {
                Some(i) => s.axes[i].1 = a.name.clone(),
                None => {
                    let next = s.axes.iter().map(|x| x.2 + 1).max().unwrap_or(0);
                    s.axes.push((a.tag.clone(), a.name.clone(), next));
                }
            }
        }
        return s;
    }
    let mut out = derive(axes, styles);
    // Masters between or beyond the named styles; names such as `wght900` say nothing new.
    let at = |m: &crate::model::MasterDef| axes.iter().map(|a| m.location.get(&a.tag).copied().unwrap_or(a.default)).collect();
    let masters: Vec<(String, Vec<f32>)> = project.masters.iter().filter(|m| !m.partial && !m.name.contains(|c: char| c.is_ascii_digit() || c == '=')).map(|m| (m.name.clone(), at(m))).collect();
    let more = derive(axes, &masters);
    for v in more.values.into_iter().filter(|v| v.at[0].0 < axes.len()) {
        if !out.names(&axes[v.at[0].0].tag, v.at[0].1) && !out.values.iter().any(|o| o.name == v.name) {
            out.values.push(v);
        }
    }
    out.values.sort_by(|a, b| a.at[0].0.cmp(&b.at[0].0).then(a.at[0].1.total_cmp(&b.at[0].1)));
    out
}

/// The imported table of a font that is static itself.
pub fn for_static(project: &FontProject) -> Option<&Stat> {
    // Two names on one axis belong to a variable font.
    let one_place = |s: &&Stat| (0..s.axes.len()).all(|a| s.values.iter().filter(|v| v.at.len() == 1 && v.at[0].0 == a).count() < 2);
    project.stat.as_ref().filter(one_place).filter(|_| project.axes.is_empty() && project.masters.len() == 1)
}

pub fn to_text(stat: &Option<Stat>) -> String {
    let Some(s) = stat else { return String::new() };
    let mut out = format!("fallback\t{}\n", s.fallback);
    for (tag, name, order) in &s.axes {
        out.push_str(&format!("axis\t{}\t{}\t{}\n", tag, order, name));
    }
    for v in &s.values {
        let at = v.at.iter().map(|(a, v)| format!("{}={}", a, v)).collect::<Vec<_>>().join(" ");
        let kind = match v.kind {
            StatKind::Point => String::new(),
            StatKind::Range(a, b) => format!("range {} {}", a, b),
            StatKind::Linked(a) => format!("linked {}", a),
        };
        out.push_str(&format!("value\t{}\t{}\t{}\t{}\n", at, v.flags, kind, v.name));
    }
    out
}

pub fn from_text(text: &str) -> Option<Stat> {
    let mut out = Stat::default();
    for line in text.lines() {
        let f: Vec<&str> = line.splitn(5, '\t').collect();
        match f.as_slice() {
            ["fallback", name] => out.fallback = name.to_string(),
            ["axis", tag, order, name] => out.axes.push((tag.to_string(), name.to_string(), order.parse().ok()?)),
            ["value", at, flags, kind, name] => {
                let at: Vec<(usize, f32)> = at.split(' ').filter_map(|p| p.split_once('=')).filter_map(|(a, v)| Some((a.parse().ok()?, v.parse().ok()?))).collect();
                let k: Vec<&str> = kind.split(' ').collect();
                let kind = match k.as_slice() {
                    ["range", a, b] => StatKind::Range(a.parse().ok()?, b.parse().ok()?),
                    ["linked", a] => StatKind::Linked(a.parse().ok()?),
                    _ => StatKind::Point,
                };
                if !at.is_empty() && at.iter().all(|a| a.0 < out.axes.len()) {
                    out.values.push(StatValue { name: name.to_string(), flags: flags.parse().ok()?, at, kind });
                }
            }
            _ => {}
        }
    }
    (!out.fallback.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(tag: &str, min: f32, default: f32, max: f32) -> DesignAxis {
        DesignAxis { tag: tag.into(), name: tag.to_uppercase(), min, default, max }
    }

    /// `tag value name` of every value, `*` for the ones left out of style names.
    fn list(s: &Stat) -> Vec<String> {
        s.values.iter().map(|v| format!("{} {} {}{}", s.axes[v.at[0].0].0, v.at[0].1, v.name, if v.flags & ELIDABLE != 0 { "*" } else { "" })).collect()
    }

    fn styles(l: &[(&str, &[f32])]) -> Vec<(String, Vec<f32>)> {
        l.iter().map(|(n, at)| (n.to_string(), at.to_vec())).collect()
    }

    #[test]
    fn names_are_shared_out_between_the_axes() {
        let axes = [axis("wght", 100.0, 400.0, 900.0), axis("wdth", 75.0, 100.0, 100.0)];
        let s = derive(&axes, &styles(&[("Thin", &[100.0, 100.0]), ("Regular", &[400.0, 100.0]), ("Semi Bold", &[600.0, 100.0]), ("Bold", &[700.0, 100.0]), ("Condensed", &[400.0, 75.0]), ("Condensed Bold", &[700.0, 75.0])]));
        assert_eq!(list(&s), ["wght 100 Thin", "wght 400 Regular*", "wght 600 Semi Bold", "wght 700 Bold", "wdth 75 Condensed", "wdth 100 Normal*"]);
        assert_eq!(s.values[1].kind, StatKind::Linked(700.0));
        // Width comes before weight in a style name.
        assert!(s.axes[1].2 < s.axes[0].2);
        // Only corners of the design space are named.
        let s = derive(&axes, &styles(&[("Regular", &[400.0, 100.0]), ("Condensed Black", &[900.0, 75.0])]));
        assert_eq!(list(&s), ["wght 400 Regular*", "wght 900 Black", "wdth 75 Condensed", "wdth 100 Normal*"]);
        // A size axis, and a default that is not the regular style.
        let s = derive(&[axis("opsz", 8.0, 8.0, 144.0), axis("wght", 300.0, 300.0, 700.0)], &styles(&[("Text Light", &[8.0, 300.0]), ("Text Bold", &[8.0, 700.0]), ("Display Light", &[144.0, 300.0]), ("Display Bold", &[144.0, 700.0])]));
        assert_eq!(list(&s), ["opsz 8 Text", "opsz 144 Display", "wght 300 Light", "wght 700 Bold"]);
        // The slope of a whole font is an axis of its own.
        let s = derive(&axes[..1], &styles(&[("Italic", &[400.0]), ("Bold Italic", &[700.0])]));
        assert_eq!(list(&s), ["wght 400 Regular*", "wght 700 Bold", "ital 1 Italic"]);
        // Styles that go by their place get the usual names.
        let s = derive(&axes, &styles(&[("Regular", &[400.0, 100.0]), ("wght900", &[900.0, 100.0]), ("wdth75 wght900", &[900.0, 75.0])]));
        assert_eq!(list(&s), ["wght 400 Regular*", "wght 900 Black", "wdth 75 Condensed", "wdth 100 Normal*"]);
        // An axis nobody named.
        let s = derive(&[axis("GRAD", -1.0, 0.0, 1.0)], &[]);
        assert_eq!(list(&s), ["GRAD 0 Default*"]);
    }

    #[test]
    fn every_format_survives_the_table_and_the_project_file() {
        let v = |name: &str, flags, at: &[(usize, f32)], kind| StatValue { name: name.into(), flags, at: at.to_vec(), kind };
        let s = Stat {
            axes: vec![("wght".into(), "Weight".into(), 1), ("ital".into(), "Slope".into(), 0)],
            values: vec![
                v("Light", 0, &[(0, 300.0)], StatKind::Point),
                v("Book", 3, &[(0, 400.0)], StatKind::Linked(700.0)),
                v("Bold", 0, &[(0, 700.0)], StatKind::Range(650.0, 32768.0)),
                v("Poster", 0, &[(0, 900.0), (1, 1.0)], StatKind::Point),
            ],
            fallback: "Book".into(),
        };
        let mut names: Vec<(u16, String)> = vec![(2, "Regular".into())];
        let table = s.encode(|n| crate::ttf_compiler::name_id(&mut names, n));
        let back = parse(&table, |id| names.iter().find(|n| n.0 == id).map(|n| n.1.clone())).unwrap();
        assert_eq!(back, s);
        assert_eq!(from_text(&to_text(&Some(s.clone()))), Some(s));
        assert_eq!(from_text(&to_text(&None)), None);
    }

    #[test]
    fn exports_agree_and_an_imported_table_is_kept() {
        let mut p = crate::opentype::seed_demo_project();
        p.instances = vec![("Regular".into(), [("wght".to_string(), 400.0)].into()), ("Bold".into(), [("wght".to_string(), 700.0)].into())];
        let read = |d: &[u8]| crate::importers::import_ttf_bytes(d).unwrap().stat.unwrap();
        let ttf = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        let made = read(&ttf);
        assert_eq!(made, read(&crate::ttf_compiler::try_compile_variable_otf(&p).unwrap()));
        assert_eq!(list(&made)[..], ["wght 100 Thin", "wght 400 Regular*", "wght 700 Bold", "wght 900 Black"]);
        // A table that names nothing is no reason to go without names.
        p.stat = Some(Stat { values: Vec::new(), ..made.clone() });
        assert_eq!(read(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()), made);
        let mut own = made;
        own.values.truncate(2);
        own.values[1].name = "Book".into();
        own.fallback = "Book".into();
        p.stat = Some(own.clone());
        let p = crate::project_io::project_from_str(&crate::project_io::project_to_string(&p)).unwrap();
        assert_eq!(read(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()), own);
        assert_eq!(read(&crate::ttf_compiler::try_compile_variable_otf(&p).unwrap()), own);
    }
}
