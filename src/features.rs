//! Readable view of the OpenType layout rules in [`LayoutModel`], and simple editing:
//! what the Features page shows and the `list_features` / `add_rule` / `remove_feature`
//! scripting commands use.

use crate::gpos::{Anchor, PosSubtable, Val};
use crate::gsub::{ChainRule, LangSys, LayoutModel, Lookup, Subtable};
use crate::model::FontProject;

/// One feature record of the font.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureEntry {
    /// `true` for positioning (`GPOS`), `false` for substitution (`GSUB`).
    pub pos: bool,
    /// Index into `features` / `pos_features`.
    pub index: usize,
    pub tag: String,
    pub lookups: Vec<u16>,
    /// `script/lang` systems that use it.
    pub scripts: Vec<String>,
}

/// Every feature record: substitution first, then positioning.
pub fn feature_list(model: &LayoutModel) -> Vec<FeatureEntry> {
    let mut out = Vec::new();
    for (pos, feats, langs) in [(false, &model.features, &model.langsys), (true, &model.pos_features, &model.pos_langsys)] {
        for (index, (tag, lookups)) in feats.iter().enumerate() {
            let mut scripts: Vec<String> = langs
                .iter()
                .filter(|l| l.features.contains(&(index as u16)) || l.required == Some(index as u16))
                .map(|l| if l.lang == "dflt" { l.script.trim().to_string() } else { format!("{}/{}", l.script.trim(), l.lang.trim()) })
                .collect();
            scripts.dedup();
            out.push(FeatureEntry { pos, index, tag: tag.clone(), lookups: lookups.clone(), scripts });
        }
    }
    out
}

/// Plain name of a registered feature tag.
pub fn feature_name(tag: &str) -> &'static str {
    match tag {
        "aalt" => "Access All Alternates",
        "abvm" => "Above-base Mark Positioning",
        "abvs" => "Above-base Substitutions",
        "akhn" => "Akhand",
        "blwf" => "Below-base Forms",
        "blwm" => "Below-base Mark Positioning",
        "blws" => "Below-base Substitutions",
        "c2sc" => "Small Capitals From Capitals",
        "calt" => "Contextual Alternates",
        "case" => "Case-Sensitive Forms",
        "ccmp" => "Glyph Composition / Decomposition",
        "clig" => "Contextual Ligatures",
        "cpsp" => "Capital Spacing",
        "curs" => "Cursive Positioning",
        "dist" => "Distances",
        "dlig" => "Discretionary Ligatures",
        "dnom" => "Denominators",
        "fina" => "Terminal Forms",
        "frac" => "Fractions",
        "half" => "Half Forms",
        "haln" => "Halant Forms",
        "init" => "Initial Forms",
        "isol" => "Isolated Forms",
        "kern" => "Kerning",
        "liga" => "Standard Ligatures",
        "lnum" => "Lining Figures",
        "locl" => "Localized Forms",
        "mark" => "Mark Positioning",
        "medi" => "Medial Forms",
        "mkmk" => "Mark to Mark Positioning",
        "nukt" => "Nukta Forms",
        "numr" => "Numerators",
        "onum" => "Oldstyle Figures",
        "ordn" => "Ordinals",
        "pnum" => "Proportional Figures",
        "pres" => "Pre-base Substitutions",
        "psts" => "Post-base Substitutions",
        "rkrf" => "Rakar Forms",
        "rlig" => "Required Ligatures",
        "rphf" => "Reph Form",
        "salt" => "Stylistic Alternates",
        "sinf" => "Scientific Inferiors",
        "smcp" => "Small Capitals",
        "subs" => "Subscript",
        "sups" => "Superscript",
        "tnum" => "Tabular Figures",
        "vatu" => "Vattu Variants",
        "zero" => "Slashed Zero",
        t if t.starts_with("ss") && t[2..].chars().all(|c| c.is_ascii_digit()) => "Stylistic Set",
        t if t.starts_with("cv") && t[2..].chars().all(|c| c.is_ascii_digit()) => "Character Variant",
        _ => "",
    }
}

fn set_text(model: &LayoutModel, id: u32) -> String {
    let Some(set) = model.sets.get(id as usize) else { return "[?]".to_string() };
    match set.len() {
        1 => set[0].clone(),
        n if n <= 6 => format!("[{}]", set.join(" ")),
        n => format!("[{} … +{}]", set[..5].join(" "), n - 5),
    }
}

fn chain_text(model: &LayoutModel, r: &ChainRule) -> String {
    let mut parts: Vec<String> = r.back.iter().rev().map(|s| set_text(model, *s)).collect();
    for (i, s) in r.input.iter().enumerate() {
        let acts: Vec<String> = r.actions.iter().filter(|a| a.0 as usize == i).map(|a| format!("#{}", a.1)).collect();
        parts.push(format!("{}'{}", set_text(model, *s), if acts.is_empty() { String::new() } else { format!("→{}", acts.join(",")) }));
    }
    parts.extend(r.look.iter().map(|s| set_text(model, *s)));
    parts.join(" ")
}

fn val_text(v: &Val) -> String {
    match v {
        [0, 0, a, 0] => format!("{}", a),
        [x, y, a, b] => format!("<{} {} {} {}>", x, y, a, b),
    }
}

fn anchor_text(a: &Anchor) -> String {
    match a {
        Some((x, y)) => format!("({}, {})", x, y),
        None => "–".to_string(),
    }
}

fn flag_text(flag: u16, mark_set: Option<u16>) -> String {
    let mut f = Vec::new();
    if flag & 1 != 0 {
        f.push("right to left".to_string());
    }
    if flag & 2 != 0 {
        f.push("skips bases".to_string());
    }
    if flag & 4 != 0 {
        f.push("skips ligatures".to_string());
    }
    if flag & 8 != 0 {
        f.push("skips marks".to_string());
    }
    if flag >> 8 != 0 {
        f.push(format!("only mark class {}", flag >> 8));
    }
    if let Some(s) = mark_set {
        f.push(format!("only mark set {}", s));
    }
    if f.is_empty() {
        String::new()
    } else {
        format!(" · {}", f.join(", "))
    }
}

pub(crate) const SUB_KINDS: [&str; 9] = ["", "single", "multiple", "alternate", "ligature", "context", "chained context", "extension", "reverse chained"];
pub(crate) const POS_KINDS: [&str; 10] = ["", "single", "pair", "cursive", "mark to base", "mark to ligature", "mark to mark", "context", "chained context", "extension"];

/// Lines describing one feature: a heading per lookup, then one line per rule.
/// Stops after `limit` lines with a closing "more" line.
pub fn feature_lines(model: &LayoutModel, entry: &FeatureEntry, limit: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for &li in &entry.lookups {
        let mut lines: Vec<String> = Vec::new();
        if entry.pos {
            let Some(l) = model.pos_lookups.get(li as usize) else { continue };
            out.push(format!(
                "Lookup {} · {}{}{}",
                li,
                POS_KINDS.get(l.kind as usize).copied().unwrap_or("?"),
                if l.kern { " · follows the Kerning page" } else { "" },
                flag_text(l.flag, l.mark_set)
            ));
            for st in &l.subtables {
                match st {
                    PosSubtable::Single(v) => lines.extend(v.iter().map(|(g, val)| format!("{}  {}", g, val_text(val)))),
                    PosSubtable::Pair(v) => lines.extend(v.iter().map(|(a, b, v1, v2)| {
                        if v2.iter().all(|x| *x == 0) {
                            format!("{} {}  {}", a, b, val_text(v1))
                        } else {
                            format!("{} {}  {} {}", a, b, val_text(v1), val_text(v2))
                        }
                    })),
                    PosSubtable::PairClass { first, second, values } => {
                        let cols = second.len() + 1;
                        for (r, f) in first.iter().enumerate() {
                            for (c, s) in second.iter().enumerate() {
                                let Some((v1, v2)) = values.get(r * cols + c + 1) else { continue };
                                if v1.iter().chain(v2.iter()).all(|x| *x == 0) {
                                    continue;
                                }
                                lines.push(format!("{} {}  {}", set_text(model, *f), set_text(model, *s), val_text(v1)));
                            }
                        }
                    }
                    PosSubtable::Cursive(v) => {
                        lines.extend(v.iter().map(|(g, en, ex)| format!("{}  entry {}  exit {}", g, anchor_text(en), anchor_text(ex))))
                    }
                    PosSubtable::MarkBase { marks, bases } | PosSubtable::MarkMark { marks, bases } => {
                        lines.extend(marks.iter().map(|(g, c, a)| format!("mark {}  class {}  at ({}, {})", g, c, a.0, a.1)));
                        lines.extend(bases.iter().map(|(g, a)| format!("base {}  {}", g, a.iter().map(anchor_text).collect::<Vec<_>>().join(" "))));
                    }
                    PosSubtable::MarkLig { marks, ligs } => {
                        lines.extend(marks.iter().map(|(g, c, a)| format!("mark {}  class {}  at ({}, {})", g, c, a.0, a.1)));
                        lines.extend(ligs.iter().map(|(g, comps)| {
                            let parts: Vec<String> = comps.iter().map(|a| a.iter().map(anchor_text).collect::<Vec<_>>().join(" ")).collect();
                            format!("ligature {}  {}", g, parts.join(" | "))
                        }));
                    }
                    PosSubtable::Chain(r) => lines.push(chain_text(model, r)),
                }
            }
        } else {
            let Some(l) = model.lookups.get(li as usize) else { continue };
            out.push(format!("Lookup {} · {}{}", li, SUB_KINDS.get(l.kind as usize).copied().unwrap_or("?"), flag_text(l.flag, l.mark_set)));
            for st in &l.subtables {
                match st {
                    Subtable::Single(v) => lines.extend(v.iter().map(|(a, b)| format!("{} → {}", a, b))),
                    Subtable::Multiple(v) => lines.extend(v.iter().map(|(a, b)| format!("{} → {}", a, b.join(" ")))),
                    Subtable::Alternate(v) => lines.extend(v.iter().map(|(a, b)| format!("{} → one of {}", a, b.join(" | ")))),
                    Subtable::Ligature(v) => lines.extend(v.iter().map(|(a, b)| format!("{} → {}", a.join(" "), b))),
                    Subtable::Chain(r) => lines.push(chain_text(model, r)),
                    Subtable::Reverse { back, look, map } => {
                        let b: Vec<String> = back.iter().rev().map(|s| set_text(model, *s)).collect();
                        let l: Vec<String> = look.iter().map(|s| set_text(model, *s)).collect();
                        lines.extend(map.iter().map(|(x, y)| format!("{} {}' {} → {} (reverse)", b.join(" "), x, l.join(" "), y).trim().to_string()));
                    }
                }
            }
        }
        if lines.is_empty() {
            lines.push("(no rules)".to_string());
        }
        for l in lines {
            if out.len() >= limit {
                out.push("… more rules not shown".to_string());
                return out;
            }
            out.push(format!("   {}", l));
        }
    }
    out
}

/// Add a rule to the feature `tag`, creating the feature when the font has none with that tag.
///
/// * `f i -> f_i` ligature · `a -> a.alt` single · `f_i -> f i` multiple
/// * `a -> a.alt | a.ss01` alternates · `A V = -60` kerning pair (goes to the project's kerning)
/// * `sub a' b by c`, `pos ...`, `ignore ...` any rule in feature code form
pub fn add_rule(project: &mut FontProject, tag: &str, text: &str) -> Result<String, String> {
    let named = tag.len() == 4 && (tag.starts_with("ss") || tag.starts_with("cv"));
    if let (true, Some(n)) = (named, text.trim().strip_prefix("name ")) {
        let n = n.trim().trim_matches('"').trim();
        if !project.layout.features.iter().any(|f| f.0 == tag) {
            return Err(format!("the font has no feature {}: add a rule first", tag));
        }
        if n.is_empty() {
            project.layout.set_names.remove(tag);
            return Ok(format!("{} has no name", tag));
        }
        project.layout.set_names.insert(tag.to_string(), n.to_string());
        return Ok(format!("{} is called {}", tag, n));
    }
    let tag = tag.trim();
    if tag.len() != 4 || !tag.is_ascii() {
        return Err(format!("`{}` is not a feature tag: use four letters, such as liga", tag));
    }
    let known = |project: &FontProject, names: &[&str]| -> Result<(), String> {
        match names.iter().find(|n| !project.glyphs.contains_key(**n)) {
            Some(n) => Err(format!("There is no glyph named `{}` in this font", n)),
            None => Ok(()),
        }
    };
    // Rules in feature code form reach everything else: contexts, marks, lookup flags, classes.
    let first = text.split(|c: char| c.is_whitespace() || c == '@').next().unwrap_or("");
    if matches!(first, "sub" | "rsub" | "pos" | "enum" | "ignore" | "lookupflag" | "lookup" | "script" | "language" | "markClass") {
        let end = if text.trim_end().ends_with([';', '}']) { "" } else { ";" };
        let (marks, rest): (Vec<&str>, Vec<&str>) = text.split_inclusive(';').partition(|s| s.trim_start().starts_with("markClass"));
        let code = format!("{}\n{}\nfeature {} {{\n{}{}\n}} {};\n", crate::fea::source_text(project, true), marks.concat(), tag, rest.concat(), end, tag);
        let before = project.layout.rule_count();
        crate::fea::replace(project, &code)?;
        return Ok(format!("{}: {} rules added", tag, project.layout.rule_count().saturating_sub(before)));
    }
    if let Some((lhs, rhs)) = text.split_once('=') {
        let names: Vec<&str> = lhs.split_whitespace().collect();
        let value: i16 = rhs.trim().parse().map_err(|_| format!("`{}` is not a whole number", rhs.trim()))?;
        let [a, b] = names.as_slice() else {
            return Err("A kerning pair needs two glyph names, such as: A V = -60".to_string());
        };
        known(project, &names)?;
        project.kerning_pairs.insert((a.to_string(), b.to_string()), value as _);
        return Ok(format!("Kerning {} {} set to {}", a, b, value));
    }
    let (lhs, rhs) = text
        .split_once("->")
        .or_else(|| text.split_once('→'))
        .ok_or("Write a rule as: f i -> f_i   (or  a -> a.alt,  a -> x | y,  A V = -60)")?;
    let from: Vec<&str> = lhs.split_whitespace().collect();
    let alternates = rhs.contains('|');
    let to: Vec<&str> = rhs.split(|c: char| c.is_whitespace() || c == '|').filter(|s| !s.is_empty()).collect();
    if from.is_empty() || to.is_empty() {
        return Err("A rule needs glyph names on both sides of ->".to_string());
    }
    known(project, &from)?;
    known(project, &to)?;
    let s = |v: &[&str]| -> Vec<String> { v.iter().map(|x| x.to_string()).collect() };
    let (kind, subtable, what) = if alternates {
        if from.len() != 1 {
            return Err("Alternates replace one glyph: a -> x | y".to_string());
        }
        (3, Subtable::Alternate(vec![(from[0].to_string(), s(&to))]), "alternate")
    } else if from.len() > 1 {
        if to.len() != 1 {
            return Err("A ligature rule ends in one glyph: f i -> f_i".to_string());
        }
        (4, Subtable::Ligature(vec![(s(&from), to[0].to_string())]), "ligature")
    } else if to.len() > 1 {
        (2, Subtable::Multiple(vec![(from[0].to_string(), s(&to))]), "multiple")
    } else {
        (1, Subtable::Single(vec![(from[0].to_string(), to[0].to_string())]), "single")
    };

    let model = &mut project.layout;
    let feature_ids: Vec<usize> = model.features.iter().enumerate().filter(|(_, f)| f.0 == tag).map(|(i, _)| i).collect();
    // Extend a lookup this feature already owns alone, when it has the same kind and no filter.
    let own = feature_ids.first().and_then(|&fi| {
        model.features[fi].1.iter().copied().find(|&li| {
            let l = &model.lookups[li as usize];
            let shared = model.features.iter().filter(|f| f.0 != tag).any(|f| f.1.contains(&li))
                || model.lookups.iter().flat_map(|l| l.subtables.iter()).any(|st| matches!(st, Subtable::Chain(r) if r.actions.iter().any(|a| a.1 == li)));
            l.kind == kind && l.flag == 0 && l.mark_set.is_none() && l.subtables.len() == 1 && !shared
        })
    });
    if let Some(li) = own {
        let st = &mut model.lookups[li as usize].subtables[0];
        match (st, subtable) {
            (Subtable::Single(v), Subtable::Single(n)) => {
                v.retain(|r| r.0 != n[0].0);
                v.extend(n);
            }
            (Subtable::Multiple(v), Subtable::Multiple(n)) | (Subtable::Alternate(v), Subtable::Alternate(n)) => {
                v.retain(|r| r.0 != n[0].0);
                v.extend(n);
            }
            (Subtable::Ligature(v), Subtable::Ligature(n)) => {
                v.retain(|r| r.0 != n[0].0);
                v.extend(n);
                // Longer matches must come first for a shared first glyph.
                v.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
            }
            _ => {}
        }
        return Ok(format!("Added a {} rule to {} (lookup {})", what, tag, li));
    }
    let li = model.lookups.len() as u16;
    model.lookups.push(Lookup { kind, flag: 0, mark_set: None, subtables: vec![subtable] });
    if feature_ids.is_empty() {
        let fi = model.features.len() as u16;
        model.features.push((tag.to_string(), vec![li]));
        if model.langsys.is_empty() {
            for script in ["DFLT", "latn"] {
                model.langsys.push(LangSys { script: script.to_string(), lang: "dflt".to_string(), required: None, features: Vec::new() });
            }
        }
        for l in &mut model.langsys {
            l.features.push(fi);
        }
        Ok(format!("Created feature {} with a {} rule (lookup {})", tag, what, li))
    } else {
        for fi in feature_ids {
            model.features[fi].1.push(li);
        }
        Ok(format!("Added a {} rule to {} (new lookup {})", what, tag, li))
    }
}

/// Remove one feature record. Its lookups stay, since other rules may call them.
pub fn remove_feature(model: &mut LayoutModel, pos: bool, index: usize) -> bool {
    let (feats, langs) = if pos { (&mut model.pos_features, &mut model.pos_langsys) } else { (&mut model.features, &mut model.langsys) };
    if index >= feats.len() {
        return false;
    }
    feats.remove(index);
    let idx = index as u16;
    for l in langs.iter_mut() {
        l.features.retain(|f| *f != idx);
        for f in l.features.iter_mut() {
            if *f > idx {
                *f -= 1;
            }
        }
        l.required = match l.required {
            Some(r) if r == idx => None,
            Some(r) if r > idx => Some(r - 1),
            r => r,
        };
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Glyph;

    fn project() -> FontProject {
        let mut p = FontProject::new("Rules");
        for n in ["f", "i", "l", "f_i", "f_f_i", "a", "a.alt", "a.ss01", "A", "V"] {
            p.glyphs.insert(n.to_string(), Glyph::new(n, None));
        }
        p
    }

    #[test]
    fn rules_are_added_listed_and_removed() {
        let mut p = project();
        p.layout = LayoutModel::default();
        assert!(add_rule(&mut p, "liga", "f i -> f_i").unwrap().starts_with("Created feature liga"));
        // A second ligature joins the same lookup, longest match first.
        add_rule(&mut p, "liga", "f f i -> f_f_i").unwrap();
        add_rule(&mut p, "salt", "a -> a.alt | a.ss01").unwrap();
        add_rule(&mut p, "ss01", "a → a.ss01").unwrap();
        assert_eq!(p.layout.lookups.len(), 3);
        let list = feature_list(&p.layout);
        assert_eq!(list.iter().map(|f| f.tag.as_str()).collect::<Vec<_>>(), ["liga", "salt", "ss01"]);
        assert_eq!(list[0].scripts, ["DFLT", "latn"]);
        let lines = feature_lines(&p.layout, &list[0], 100);
        assert_eq!(lines, ["Lookup 0 · ligature", "   f f i → f_f_i", "   f i → f_i"]);
        assert_eq!(feature_lines(&p.layout, &list[1], 100)[1], "   a → one of a.alt | a.ss01");
        assert_eq!(feature_lines(&p.layout, &list[0], 1).last().unwrap(), "… more rules not shown");

        // The rules compile into a table a shaper can read.
        let gid = p.glyphs.keys().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        assert!(crate::gsub::encode_gsub_model(&p.layout, &gid).unwrap().len() > 40);

        assert!(remove_feature(&mut p.layout, false, 1));
        let list = feature_list(&p.layout);
        assert_eq!(list.iter().map(|f| f.tag.as_str()).collect::<Vec<_>>(), ["liga", "ss01"]);
        assert_eq!(list[1].scripts, ["DFLT", "latn"]);
        assert!(p.layout.langsys.iter().all(|l| l.features == [0, 1]));
    }

    #[test]
    fn bad_rules_say_what_is_wrong() {
        let mut p = project();
        assert!(add_rule(&mut p, "liga", "f q -> f_i").unwrap_err().contains("no glyph named `q`"));
        assert!(add_rule(&mut p, "ligature", "f i -> f_i").unwrap_err().contains("four letters"));
        assert!(add_rule(&mut p, "liga", "f i f_i").is_err());
        assert_eq!(add_rule(&mut p, "kern", "A V = -60").unwrap(), "Kerning A V set to -60");
        assert_eq!(feature_name("ss04"), "Stylistic Set");
        assert_eq!(feature_name("kern"), "Kerning");
    }
}
