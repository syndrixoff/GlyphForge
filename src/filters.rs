//! Free text tags on glyphs, and searches made of conditions, which can be saved as filters.
//!
//! A search is words that must all hold: `script:arabic tag:"needs review" not width:>600`.
//! `or` between two groups takes either. A word without a colon looks in the glyph name, the
//! code point and the character.

use crate::model::{FontProject, Glyph};

/// A named search, kept in the project.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedFilter {
    pub name: String,
    pub query: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Cond {
    Text(String),
    Name(String),
    /// Code of the script; `None` for characters that belong to none.
    Script(Option<&'static str>),
    /// `None`: any tag.
    Tag(Option<String>),
    Colour(Option<[u8; 4]>),
    Width(f32, f32),
    Issue(String),
    Saved(Query),
    /// A condition that is not typed to its end yet.
    Open,
}

/// Groups of which one must hold; in a group every condition, or its opposite, must.
#[derive(Debug, Clone, PartialEq)]
pub struct Query(Vec<Vec<(bool, Cond)>>);

const HELP: &str = "conditions are name:*.sc script:arabic tag:text colour:red width:>600 width:400..600 issue:any filter:name, with `not` before one and `or` between groups";

/// What the audits report, and three that sum up: `any`, `empty`, `masters`.
const ISSUES: [&str; 15] = [
    "ANY", "EMPTY", "MASTERS", "OPEN_CONTOUR", "DEGENERATE_AREA", "ZERO_SEGMENT", "ZERO_HANDLE", "WRONG_DIRECTION", "COLLINEAR", "KINK", "MISSING_EXTREME",
    "NEAR_LEVEL_HANDLE", "NEAR_LEVEL_LINE", "OVERLAP", "TINY_SEGMENT",
];

/// Words of a search. The flag is set for a word that was quoted, which is never an operator.
pub(crate) fn words(text: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let (mut now, mut quoted, mut within) = (String::new(), false, false);
    for c in text.chars().chain([' ']) {
        match c {
            // A quote alone is a search for that character.
            '"' if within || !text.trim().eq("\"") => (within, quoted) = (!within, true),
            c if c.is_whitespace() && !within => {
                if !now.is_empty() {
                    out.push((std::mem::take(&mut now), quoted));
                }
                quoted = false;
            }
            c => now.push(c),
        }
    }
    if !now.trim().is_empty() {
        out.push((now.trim().to_string(), true));
    }
    out
}

fn width(text: &str) -> Option<(f32, f32)> {
    let num = |s: &str| s.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    // Widths are compared to a hundredth.
    const E: f32 = 0.005;
    if let Some((a, b)) = text.split_once("..") {
        return Some((num(a)? - E, num(b)? + E));
    }
    for (sign, low, high) in [(">=", Some(-E), None), ("<=", None, Some(E)), (">", Some(E), None), ("<", None, Some(-E))] {
        if let Some(v) = text.strip_prefix(sign) {
            let v = num(v)?;
            return Some((low.map_or(f32::MIN, |d| v + d), high.map_or(f32::MAX, |d| v + d)));
        }
    }
    num(text).map(|v| (v - E, v + E))
}

fn cond(p: &FontProject, word: &str, depth: usize) -> Result<Cond, String> {
    let Some((key, value)) = word.split_once(':') else { return Ok(Cond::Text(word.to_lowercase())) };
    let value = value.trim();
    let low = value.to_lowercase();
    Ok(match key.to_ascii_lowercase().as_str() {
        "name" if !value.is_empty() => Cond::Name(value.to_string()),
        "tag" => Cond::Tag(Some(low).filter(|v| !v.is_empty())),
        "label" | "colour" | "color" => match low.as_str() {
            "" | "any" => Cond::Colour(None),
            v => Cond::Colour(Some(crate::actions::LABELS.iter().find(|l| l.0 == v).ok_or_else(|| format!("no colour `{}`; there is: {}", value, crate::actions::LABELS.map(|l| l.0).join(" ")))?.1)),
        },
        "script" if low == "none" => Cond::Script(None),
        "script" => Cond::Script(Some(crate::samples::script(&low).ok_or_else(|| format!("no script `{}`; there is: none {}", value, crate::samples::script_names().join(" ")))?)),
        "width" => width(value).map(|w| Cond::Width(w.0, w.1)).ok_or_else(|| format!("`{}` is not a width; write 600, >600, <=600 or 400..600", value))?,
        "issue" => {
            let code = low.replace(['-', ' '], "_").to_uppercase();
            if !ISSUES.contains(&code.as_str()) {
                return Err(format!("no issue `{}`; there is: {}", value, ISSUES.map(|i| i.to_lowercase().replace('_', "-")).join(" ")));
            }
            Cond::Issue(code)
        }
        "filter" => {
            let f = p.filters.iter().find(|f| f.name.to_lowercase() == low).ok_or_else(|| format!("no saved filter `{}`", value))?;
            if depth > 8 {
                return Err(format!("the filter `{}` is made of itself", f.name));
            }
            Cond::Saved(parse(p, &f.query, true, depth + 1)?)
        }
        _ => return Err(format!("`{}` is not a condition; {}", word, HELP)),
    })
}

const KEYS: [&str; 9] = ["name", "tag", "label", "colour", "color", "script", "width", "issue", "filter"];

fn parse(p: &FontProject, text: &str, strict: bool, depth: usize) -> Result<Query, String> {
    let words = words(text);
    let mut groups = vec![Vec::new()];
    let mut not = false;
    for (i, (w, quoted)) in words.iter().enumerate() {
        let last = i + 1 == words.len();
        if !quoted && !last && w.eq_ignore_ascii_case("not") {
            not = !not;
            continue;
        }
        if !quoted && !last && !not && w.eq_ignore_ascii_case("or") && groups.last().is_some_and(|g| !g.is_empty()) {
            groups.push(Vec::new());
            continue;
        }
        let c = match cond(p, w, depth) {
            Err(e) if strict => return Err(e),
            Err(_) if w.split_once(':').is_some_and(|k| KEYS.contains(&k.0.to_ascii_lowercase().as_str())) => Cond::Open,
            Err(_) => Cond::Text(w.to_lowercase()),
            Ok(c) => c,
        };
        if let Some(g) = groups.last_mut() {
            g.push((std::mem::take(&mut not), c));
        }
    }
    if strict && groups[0].is_empty() {
        return Err(format!("the search is empty; {}", HELP));
    }
    Ok(Query(groups))
}

impl Query {
    /// A search as it is being typed: what is not understood is looked for as text.
    pub fn typed(p: &FontProject, text: &str) -> Query {
        parse(p, text, false, 0).unwrap_or(Query(vec![Vec::new()]))
    }

    /// A search that must be right in every condition.
    pub fn strict(p: &FontProject, text: &str) -> Result<Query, String> {
        parse(p, text, true, 0)
    }

    pub fn holds(&self, p: &FontProject, g: &Glyph, master: &str) -> bool {
        self.0.iter().any(|all| all.iter().all(|(not, c)| *c == Cond::Open || c.holds(p, g, master) != *not))
    }
}

/// `*` stands for any text, `?` for one character.
fn glob(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut i, mut k, mut star) = (0, 0, None);
    while k < t.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, k));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == t[k]) {
            (i, k) = (i + 1, k + 1);
        } else if let Some((si, sk)) = star {
            star = Some((si, sk + 1));
            (i, k) = (si + 1, sk + 1);
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// The code point that tells the script of a glyph: its own, or that of the letter its name
/// starts from (`beh-ar.init`, `f_i`).
fn code_of(p: &FontProject, g: &Glyph) -> Option<u32> {
    let known = |n: &str| p.glyphs.get(n).and_then(|g| g.unicode).or_else(|| crate::glyph_db::unicode_for_name(n));
    let base = g.name.split_once('.').map_or(g.name.as_str(), |b| b.0);
    g.unicode.or_else(|| known(base)).or_else(|| known(base.split('_').next()?))
}

/// Nothing is drawn where something should be.
pub fn is_blank(g: &Glyph, l: &crate::model::GlyphLayer) -> bool {
    let white = g.name == ".notdef" || g.name == "space" || g.unicode.and_then(char::from_u32).is_some_and(|c| c.is_whitespace() || c.is_control() || matches!(c as u32, 0x200B..=0x200F | 0xFEFF));
    !white && l.all_contours().is_empty() && !l.elements.iter().any(|e| e.component_ref.is_some())
}

impl Cond {
    fn holds(&self, p: &FontProject, g: &Glyph, master: &str) -> bool {
        match self {
            Cond::Open => true,
            Cond::Saved(q) => q.holds(p, g, master),
            Cond::Name(n) => glob(n, &g.name),
            Cond::Tag(None) => !g.tags.is_empty(),
            Cond::Tag(Some(t)) => g.tags.iter().any(|have| if t.contains(['*', '?']) { glob(t, &have.to_lowercase()) } else { have.to_lowercase() == *t }),
            Cond::Colour(c) => g.mark_color.is_some() && (c.is_none() || g.mark_color == *c),
            Cond::Script(s) => code_of(p, g).and_then(crate::samples::script_of) == *s,
            Cond::Width(a, b) => crate::instances::layer_at(p, &g.name, master).is_some_and(|l| (*a..=*b).contains(&l.advance_width)),
            Cond::Issue(code) => {
                let Some(l) = g.layers.get(master).or_else(|| g.layers.values().next()) else { return matches!(code.as_str(), "ANY" | "EMPTY") };
                let broken = |c: &str| crate::geometry::audit_glyph_problems(l).iter().any(|i| c == "ANY" || i.code == c);
                match code.as_str() {
                    "EMPTY" => is_blank(g, l),
                    "MASTERS" => !crate::variations::why_incompatible(p, g).is_empty(),
                    "ANY" => is_blank(g, l) || broken("ANY"),
                    c => broken(c) || crate::audit::marks(l).iter().any(|m| m.code == c),
                }
            }
            Cond::Text(q) => {
                let code = g.unicode.is_some_and(|cp| format!("{:04x}", cp).contains(q.as_str()) || char::from_u32(cp).is_some_and(|c| c.to_string().to_lowercase().contains(q.as_str())));
                code || g.name.to_lowercase().contains(q.as_str())
            }
        }
    }
}

/// The glyphs that a search finds, in glyph order.
pub fn find(p: &FontProject, text: &str, master: &str) -> Result<Vec<String>, String> {
    let q = Query::strict(p, text)?;
    Ok(p.ordered_glyphs().into_iter().filter(|(_, g)| q.holds(p, g, master)).map(|(n, _)| n.clone()).collect())
}

/// `tag, tag where search`: the tags, and the glyphs found when there is a search.
fn tags_and_place(p: &FontProject, text: &str) -> Result<(Vec<String>, Option<Vec<String>>), String> {
    let (tags, found) = match text.split_once(" where ") {
        Some((t, q)) => (t, Some(find(p, q, &p.default_master_name())?)),
        None => (text, None),
    };
    let mut out: Vec<String> = Vec::new();
    for t in tags.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if t.contains('"') || t.chars().any(char::is_control) {
            return Err(format!("the tag `{}` has a quote or a line break in it", t));
        }
        if !out.iter().any(|o| o.to_lowercase() == t.to_lowercase()) {
            out.push(t.to_string());
        }
    }
    if out.is_empty() {
        return Err("needs a tag, or several with commas between them".into());
    }
    Ok((out, found))
}

/// The actions of this file: tags of the named glyphs, and saved filters.
pub(crate) fn run_action(p: &mut FontProject, id: &str, text: &str, glyphs: &[String]) -> Result<String, String> {
    match id {
        "tag_add" | "tag_remove" => {
            let (tags, found) = tags_and_place(p, text)?;
            let names = found.as_deref().unwrap_or(glyphs);
            if let Some(n) = names.iter().find(|n| !p.glyphs.contains_key(*n)) {
                return Err(format!("no glyph named `{}`", n));
            }
            let mut n = 0;
            for g in names {
                let Some(g) = p.glyphs.get_mut(g) else { continue };
                let before = g.tags.clone();
                let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
                if id == "tag_add" {
                    let new: Vec<String> = tags.iter().filter(|t| !g.tags.iter().any(|h| same(h, t))).cloned().collect();
                    g.tags.extend(new);
                } else {
                    g.tags.retain(|h| !tags.iter().any(|t| t == "*" || same(h, t)));
                }
                n += usize::from(g.tags != before);
            }
            Ok(format!("{} {}: {} of {} glyph(s) changed", if id == "tag_add" { "Tagged" } else { "Untagged" }, tags.join(", "), n, names.len()))
        }
        "save_filter" => {
            let (name, query) = text.split_once('=').map(|(n, q)| (n.trim(), q.trim())).filter(|(n, _)| !n.is_empty()).ok_or("needs `name = conditions`")?;
            if name.contains('"') || name.chars().any(char::is_control) {
                return Err("a filter name has no quotes or line breaks".into());
            }
            let rest: Vec<SavedFilter> = p.filters.iter().filter(|f| f.name.to_lowercase() != name.to_lowercase()).cloned().collect();
            let at = p.filters.iter().position(|f| f.name.to_lowercase() == name.to_lowercase()).unwrap_or(rest.len());
            let old = std::mem::replace(&mut p.filters, rest);
            p.filters.insert(at, SavedFilter { name: name.to_string(), query: query.to_string() });
            match find(p, &format!("filter:\"{}\"", name), &p.default_master_name()) {
                Ok(found) => Ok(format!("Filter {} finds {} glyph(s)", name, found.len())),
                Err(e) => {
                    p.filters = old;
                    Err(e)
                }
            }
        }
        _ => {
            let name = text.trim().to_lowercase();
            let at = p.filters.iter().position(|f| f.name.to_lowercase() == name).ok_or_else(|| format!("no saved filter `{}`", text.trim()))?;
            Ok(format!("Removed the filter {}", p.filters.remove(at).name))
        }
    }
}

/// Key of the filters in the `lib` of a UFO, the `userData` of a Glyphs file and Fontra's `customData`.
pub(crate) const FILTERS: &str = "glyphforge.filters";
/// Key of the tags of a glyph where a format has no field for them.
pub(crate) const TAGS: &str = "glyphforge.tags";

/// One filter per line: name, tab, search.
pub fn to_text(filters: &[SavedFilter]) -> String {
    filters.iter().map(|f| format!("{}\t{}", f.name, f.query)).collect::<Vec<_>>().join("\n")
}

pub fn from_text(text: &str) -> Vec<SavedFilter> {
    text.lines().filter_map(|l| l.split_once('\t')).map(|(n, q)| SavedFilter { name: n.to_string(), query: q.to_string() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::run;

    fn font() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        run(&mut p, "new_glyph", "beh-ar 700", &[]).unwrap();
        run(&mut p, "unicode", "0628", &["beh-ar".into()]).unwrap();
        run(&mut p, "new_glyph", "beh-ar.init 300", &[]).unwrap();
        run(&mut p, "duplicate", "A.sc", &["A".into()]).unwrap();
        run(&mut p, "label", "red", &["A".into()]).unwrap();
        run(&mut p, "tag_add", "Draft, needs review", &["A".into(), "O".into()]).unwrap();
        run(&mut p, "tag_remove", "draft", &["O".into()]).unwrap();
        p
    }

    fn found(p: &FontProject, q: &str) -> Vec<String> {
        let mut v = find(p, q, "Regular").unwrap_or_else(|e| panic!("{q}: {e}"));
        v.sort();
        v
    }

    #[test]
    fn conditions_are_combined() {
        let p = font();
        assert_eq!(found(&p, "tag:draft"), ["A"]);
        assert_eq!(found(&p, "tag:\"needs review\""), ["A", "O"]);
        assert_eq!(found(&p, "tag:needs*  not colour:red"), ["O"]);
        assert_eq!(found(&p, "script:arabic"), ["beh-ar", "beh-ar.init"]);
        assert_eq!(found(&p, "script:arab width:<=300"), ["beh-ar.init"]);
        assert_eq!(found(&p, "width:300..700 script:arabic or tag:draft"), ["A", "beh-ar", "beh-ar.init"]);
        assert_eq!(found(&p, "name:*.sc"), ["A.sc"]);
        assert_eq!(found(&p, "name:A"), ["A"]);
        assert_eq!(found(&p, "script:arabic issue:empty").len(), 2);
        let all = p.glyphs.len();
        assert_eq!(found(&p, "tag:").len() + found(&p, "not tag:").len(), all);
        for bad in ["width:wide", "script:elvish", "colour:pinkish", "issue:ugly", "size:3", "filter:none", " "] {
            assert!(find(&p, bad, "Regular").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_plain_search_works_as_before() {
        let p = font();
        let typed = |q: &str| {
            let q = Query::typed(&p, q);
            p.glyphs.values().filter(|g| q.holds(&p, g, "Regular")).map(|g| g.name.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(typed("-ar"), ["beh-ar", "beh-ar.init"]);
        assert_eq!(typed("0628"), ["beh-ar"]);
        assert!(typed("a").contains(&"A") && typed("").len() == p.glyphs.len());
        // A condition that is not finished hides nothing; `or` and `not` alone are text.
        assert_eq!(typed("width:>").len(), p.glyphs.len());
        assert!(typed("or").len() < p.glyphs.len() && typed("not").len() < p.glyphs.len());
        assert!(typed("\"").iter().all(|n| n.contains("quote")));
    }

    #[test]
    fn filters_are_saved_replaced_and_checked() {
        let mut p = font();
        run(&mut p, "save_filter", "To do = tag:draft or issue:empty", &[]).unwrap();
        run(&mut p, "save_filter", "Arabic to do = filter:\"to do\" script:arabic", &[]).unwrap();
        assert_eq!(found(&p, "filter:\"Arabic to do\""), ["beh-ar", "beh-ar.init"]);
        // Neither a wrong search nor one made of itself is kept.
        let before = p.filters.clone();
        assert!(run(&mut p, "save_filter", "To do = width:wide", &[]).is_err());
        assert!(run(&mut p, "save_filter", "To do = filter:\"Arabic to do\"", &[]).unwrap_err().contains("itself"));
        assert_eq!(p.filters, before);
        run(&mut p, "save_filter", "to do = colour:red", &[]).unwrap();
        assert_eq!((p.filters.len(), found(&p, "filter:\"To do\"")), (2, vec!["A".to_string()]));
        run(&mut p, "tag_add", "wide where width:>=700 script:arabic", &["A".into()]).unwrap();
        assert_eq!(found(&p, "tag:wide"), ["beh-ar"]);
        run(&mut p, "tag_remove", "*", &["A".into()]).unwrap();
        assert!(p.glyphs["A"].tags.is_empty());
        run(&mut p, "remove_filter", "TO DO", &[]).unwrap();
        assert_eq!(p.filters.len(), 1);
    }

    #[test]
    fn tags_and_filters_are_in_every_source_format() {
        let mut p = font();
        p.glyphs.get_mut("O").unwrap().tags.push("a, \"b\" & <c>".into());
        run(&mut p, "save_filter", "To do = tag:\"needs review\" not width:<100", &[]).unwrap();
        let dir = std::env::temp_dir().join(format!("gf-tags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["t.gforge", "t.ufo", "t.designspace", "t.glyphs", "t.glyphspackage", "t.fontra"] {
            let path = dir.join(file);
            if file.ends_with("gforge") {
                crate::project_io::save_project(&p, &path).unwrap();
            } else {
                crate::formats_io::save_source(&p, "Regular", &path).unwrap();
            }
            // Twice, as the second save starts from what the first file said.
            let mut back = crate::formats_io::open_any(&path).unwrap();
            assert_eq!(back.filters, p.filters, "{file}");
            for g in ["A", "O", "beh-ar"] {
                assert_eq!(back.glyphs[g].tags, p.glyphs[g].tags, "{file} {g}");
            }
            if !file.ends_with("gforge") {
                run(&mut back, "tag_remove", "*", &["O".into()]).unwrap();
                back.filters.clear();
                let master = back.default_master_name();
                crate::formats_io::save_source(&back, &master, &path).unwrap();
                let again = crate::formats_io::open_any(&path).unwrap();
                assert!(again.glyphs["O"].tags.is_empty() && again.filters.is_empty(), "{file}");
                assert_eq!(again.glyphs["A"].tags, p.glyphs["A"].tags, "{file}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
