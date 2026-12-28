//! Kerning groups, the kerning two glyphs really get, and which way a pair runs.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{pair_through_classes, FontProject};

type Pair = (String, String);

/// Characters of scripts written right to left. Digits of those scripts run left to right.
fn right_to_left(c: u32) -> bool {
    matches!(c, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
        && !matches!(c, 0x600..=0x605 | 0x60C | 0x660..=0x669 | 0x66B | 0x66C | 0x6DD | 0x6F0..=0x6F9 | 0x8E2)
}

/// The direction of a character; `None` for spaces, punctuation and signs, which take any.
fn of_char(c: u32) -> Option<bool> {
    if right_to_left(c) {
        return Some(true);
    }
    char::from_u32(c).filter(|c| c.is_alphanumeric()).map(|_| false)
}

/// The direction of each glyph that has one.
pub struct Directions(BTreeMap<String, bool>);

impl Directions {
    pub fn new(p: &FontProject) -> Self {
        let mut out = BTreeMap::new();
        for (name, g) in &p.glyphs {
            if let Some(d) = own_direction(p, name, g.all_unicodes().first().copied(), 0) {
                out.insert(name.clone(), d);
            }
        }
        // Glyphs that only substitutions reach go the way of what they are made from.
        for _ in 0..4 {
            let before = out.len();
            for st in p.layout.lookups.iter().flat_map(|l| &l.subtables) {
                use crate::gsub::Subtable as S;
                let mut pass = |from: &str, to: &str| {
                    if let Some(&d) = out.get(from) {
                        out.entry(to.to_string()).or_insert(d);
                    }
                };
                match st {
                    S::Single(v) => v.iter().for_each(|(a, b)| pass(a, b)),
                    S::Multiple(v) | S::Alternate(v) => v.iter().for_each(|(a, b)| b.iter().for_each(|b| pass(a, b))),
                    S::Ligature(v) => v.iter().for_each(|(a, b)| a.iter().take(1).for_each(|a| pass(a, b))),
                    S::Reverse { map, .. } => map.iter().for_each(|(a, b)| pass(a, b)),
                    S::Chain(_) => {}
                }
            }
            if out.len() == before {
                break;
            }
        }
        Directions(out)
    }

    pub fn glyph(&self, name: &str) -> Option<bool> {
        self.0.get(name).copied()
    }

    fn side(&self, p: &FontProject, key: &str) -> Option<bool> {
        match p.kerning_class(key) {
            Some(m) if key.starts_with('@') => m.iter().find_map(|m| self.glyph(m)),
            _ => self.glyph(key),
        }
    }

    /// Whether the first glyph of the pair stands to the right of the second. Sides are glyph
    /// names or `@group`.
    pub fn pair(&self, p: &FontProject, left: &str, right: &str) -> bool {
        let (a, b) = (self.side(p, left), self.side(p, right));
        (a == Some(true) || b == Some(true)) && a != Some(false) && b != Some(false)
    }
}

fn own_direction(p: &FontProject, name: &str, code: Option<u32>, deep: usize) -> Option<bool> {
    if let Some(c) = code {
        return of_char(c);
    }
    let base = name.split('.').next().unwrap_or(name);
    if ["-ar", "-fa", "-hb", "-he", "-syr", "-nko", "-adlm"].iter().any(|s| base.ends_with(s)) {
        return Some(true);
    }
    if deep > 4 || base.is_empty() {
        return None;
    }
    let part = base.split('_').next().unwrap_or(base);
    if part != name {
        let code = p.glyphs.get(part).and_then(|g| g.unicode).or_else(|| crate::glyph_db::unicode_for_name(part));
        return own_direction(p, part, code, deep + 1);
    }
    crate::glyph_db::unicode_for_name(name).and_then(of_char)
}

impl FontProject {
    /// The pair that gives `left` before `right` its kerning: their own, or one of their groups.
    pub fn kern_source(&self, master: &str, left: &str, right: &str) -> Option<Pair> {
        let found = RefCell::new(None);
        let pair = (left.to_string(), right.to_string());
        pair_through_classes(&pair, &self.classes_of(), |p| {
            let has = self.kerning_pairs.contains_key(p) || self.master_kerning.get(master).is_some_and(|m| m.contains_key(p));
            has.then(|| {
                *found.borrow_mut() = Some(p.clone());
                0
            })
        });
        found.into_inner()
    }

    /// The kerning of two glyphs in a master, through their groups.
    pub fn kern_shown(&self, master: &str, left: &str, right: &str) -> i32 {
        self.kern_source(master, left, right).map_or(0, |p| self.kern_value(master, &p))
    }
}

/// Glyphs to try after `first` on the canvas: those it is kerned with, then common partners of
/// its direction.
pub fn partners(p: &FontProject, first: &str) -> Vec<String> {
    let dirs = Directions::new(p);
    let rtl = dirs.glyph(first) == Some(true);
    let mut out: Vec<String> = Vec::new();
    let classes = p.classes_of();
    let is_first = |k: &str| k == first || classes.get(first).is_some_and(|c| c.iter().any(|c| c == k));
    for (l, r) in p.kerning_pairs.keys().filter(|k| is_first(&k.0)) {
        let member = p.kerning_class(r).filter(|_| r.starts_with('@')).map_or(Some(r), |m| m.first());
        out.extend(member.filter(|m| p.glyphs.contains_key(*m) && !l.is_empty()).cloned());
    }
    if rtl {
        out.extend(p.glyphs.keys().filter(|n| dirs.glyph(n) == Some(true) && p.glyphs[*n].unicode.is_some()).take(12).cloned());
    } else {
        out.extend(["V", "O", "A", "T", "o", "a"].iter().filter(|n| p.glyphs.contains_key(**n)).map(|n| n.to_string()));
    }
    let mut seen = BTreeSet::new();
    out.retain(|n| seen.insert(n.clone()));
    out
}

/// The key a group is kept under, given with or without `@`.
pub fn group_key(p: &FontProject, name: &str) -> Option<String> {
    let bare = name.strip_prefix('@').unwrap_or(name);
    [bare, name].into_iter().find(|k| p.kerning_classes.contains_key(*k)).map(str::to_string)
}

fn check_name(name: &str) -> Result<&str, String> {
    let bare = name.strip_prefix('@').unwrap_or(name);
    let fine = !bare.is_empty() && bare.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    fine.then_some(bare).ok_or_else(|| format!("`{}` is not a group name: letters, digits, . _ and -", name))
}

fn sides_used(p: &FontProject, key: &str) -> [bool; 2] {
    let at = format!("@{}", key);
    let pairs = || p.kerning_pairs.keys();
    [pairs().any(|k| k.0 == at) || key.starts_with("L_"), pairs().any(|k| k.1 == at) || key.starts_with("R_")]
}

/// Put glyphs into a group, which is made if there is none.
pub fn add_to_group(p: &mut FontProject, name: &str, glyphs: &[&str]) -> Result<String, String> {
    let key = match group_key(p, name) {
        Some(k) => k,
        None => check_name(name)?.to_string(),
    };
    if glyphs.is_empty() {
        return Err("name the glyphs of the group".into());
    }
    if let Some(g) = glyphs.iter().find(|g| !p.glyphs.contains_key(**g)) {
        return Err(format!("no glyph named `{}`", g));
    }
    let members = p.kerning_classes.entry(key.clone()).or_default();
    for g in glyphs {
        if !members.iter().any(|m| m == g) {
            members.push(g.to_string());
        }
    }
    let mut msg = format!("Group @{}: {}", key, members.join(" "));
    // A glyph in two groups of the same side gets the kerning of only one of them.
    let mine = sides_used(p, &key);
    for g in glyphs {
        let other = p.kerning_classes.iter().find(|(k, m)| **k != key && m.iter().any(|m| m == g) && sides_used(p, k).iter().zip(mine).any(|(a, b)| *a && (b || mine == [false; 2])));
        if let Some((k, _)) = other {
            msg += &format!("\nnote: {} is also in @{}", g, k);
        }
    }
    Ok(msg)
}

pub fn remove_from_group(p: &mut FontProject, name: &str, glyphs: &[&str]) -> Result<String, String> {
    let key = group_key(p, name).ok_or_else(|| format!("no group named `{}`", name))?;
    let members = p.kerning_classes.get_mut(&key).map(|m| {
        let missing = glyphs.iter().find(|g| !m.iter().any(|x| x == *g)).map(|g| format!("{} is not in @{}", g, key));
        if missing.is_none() {
            m.retain(|x| !glyphs.contains(&x.as_str()));
        }
        (m.join(" "), missing)
    });
    match members {
        Some((_, Some(e))) => Err(e),
        Some((m, None)) if !glyphs.is_empty() => Ok(format!("Group @{}: {}", key, m)),
        _ => Err("name the glyphs to take out".into()),
    }
}

/// Remove a group together with the pairs that name it.
pub fn delete_group(p: &mut FontProject, name: &str) -> Result<String, String> {
    let key = group_key(p, name).ok_or_else(|| format!("no group named `{}`", name))?;
    let at = format!("@{}", key);
    let gone: BTreeSet<Pair> = p.kerning_pairs.keys().chain(p.master_kerning.values().flat_map(|m| m.keys())).filter(|k| k.0 == at || k.1 == at).cloned().collect();
    gone.iter().for_each(|k| p.remove_kern(k));
    p.kerning_classes.remove(&key);
    Ok(format!("Removed group {} and {} pairs that used it", at, gone.len()))
}

pub fn rename_group(p: &mut FontProject, old: &str, new: &str) -> Result<String, String> {
    let key = group_key(p, old).ok_or_else(|| format!("no group named `{}`", old))?;
    let to = check_name(new)?.to_string();
    if group_key(p, &to).is_some() {
        return Err(format!("there is a group named `{}` already", to));
    }
    let (was, is) = (format!("@{}", key), format!("@{}", to));
    let members = p.kerning_classes.remove(&key).unwrap_or_default();
    p.kerning_classes.insert(to, members);
    for pairs in std::iter::once(&mut p.kerning_pairs).chain(p.master_kerning.values_mut()) {
        *pairs = std::mem::take(pairs)
            .into_iter()
            .map(|((mut l, mut r), v)| {
                [&mut l, &mut r].into_iter().filter(|s| **s == was).for_each(|s| s.clone_from(&is));
                ((l, r), v)
            })
            .collect();
    }
    Ok(format!("Renamed {} to {}", was, is))
}

/// Groups, then pairs with their value in `master`; with `filter`, those whose names hold it.
pub fn listing(p: &FontProject, master: &str, filter: &str) -> Vec<String> {
    let want = filter.trim().to_lowercase();
    let hit = |s: &str| s.to_lowercase().contains(&want);
    let dirs = Directions::new(p);
    let mut out = vec![format!("kerning of {}: {} groups, {} pairs", master, p.kerning_classes.len(), p.kerning_pairs.len())];
    for (k, members) in &p.kerning_classes {
        if hit(k) || members.iter().any(|m| hit(m)) {
            out.push(format!("@{}: {}", k.trim_start_matches('@'), members.join(" ")));
        }
    }
    let shown: Vec<&Pair> = p.kerning_pairs.keys().filter(|k| hit(&k.0) || hit(&k.1)).collect();
    for k in shown.iter().take(200) {
        let own = p.master_kerning.get(master).is_some_and(|m| m.contains_key(*k));
        out.push(format!("{} {} {}{}{}", k.0, k.1, p.kern_value(master, k), if own { " (own)" } else { "" }, if dirs.pair(p, &k.0, &k.1) { " right to left" } else { "" }));
    }
    if shown.len() > 200 {
        out.push(format!("and {} more: give a filter", shown.len() - 200));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> FontProject {
        let names: Vec<String> = ["A", "Aacute", "V", "alef-ar", "beh-ar", "beh-ar.init", "period", "odd"].iter().map(|s| s.to_string()).collect();
        let mut p = crate::model::new_blank_font("T", &names);
        p.glyphs.get_mut("alef-ar").unwrap().unicode = Some(0x627);
        p.glyphs.get_mut("beh-ar").unwrap().unicode = Some(0x628);
        p
    }

    #[test]
    fn pairs_of_right_to_left_letters_run_that_way() {
        let p = font();
        let d = Directions::new(&p);
        assert!(d.pair(&p, "alef-ar", "beh-ar") && d.pair(&p, "beh-ar.init", "alef-ar") && d.pair(&p, "period", "beh-ar"));
        assert!(!d.pair(&p, "A", "V") && !d.pair(&p, "period", "period") && !d.pair(&p, "A", "alef-ar"));
    }

    #[test]
    fn groups_are_made_edited_renamed_and_removed_with_their_pairs() {
        let mut p = font();
        add_to_group(&mut p, "@A", &["A", "Aacute"]).unwrap();
        assert!(add_to_group(&mut p, "A", &["nope"]).is_err() && add_to_group(&mut p, "a b", &["A"]).is_err());
        p.kerning_pairs.insert(("@A".into(), "V".into()), -50);
        assert_eq!(p.kern_shown("Regular", "Aacute", "V"), -50);
        assert_eq!(p.kern_source("Regular", "Aacute", "V"), Some(("@A".into(), "V".into())));
        remove_from_group(&mut p, "A", &["Aacute"]).unwrap();
        assert_eq!(p.kern_shown("Regular", "Aacute", "V"), 0);
        assert!(remove_from_group(&mut p, "A", &["Aacute"]).is_err());
        rename_group(&mut p, "A", "L_A").unwrap();
        assert_eq!(p.kern_shown("Regular", "A", "V"), -50);
        assert_eq!(listing(&p, "Regular", "")[1..], ["@L_A: A", "@L_A V -50"]);
        assert_eq!(delete_group(&mut p, "@L_A").unwrap(), "Removed group @L_A and 1 pairs that used it");
        assert!(p.kerning_pairs.is_empty() && p.kerning_classes.is_empty());
    }

    /// Both forms of the compiled kerning, and the feature file, move a right-to-left glyph.
    #[test]
    fn right_to_left_kerning_moves_the_glyph_in_every_output() {
        let mut p = font();
        p.kerning_pairs.insert(("alef-ar".into(), "beh-ar".into()), -80);
        p.kerning_pairs.insert(("A".into(), "V".into()), -50);
        let order: Vec<String> = ["", "A", "V", "alef-ar", "beh-ar"].iter().map(|s| s.to_string()).collect();
        let gid: BTreeMap<String, u16> = order.iter().enumerate().skip(1).map(|(i, n)| (n.clone(), i as u16)).collect();
        let read = |p: &FontProject| {
            let bytes = crate::ot_layout::encode_gpos(p, &gid, None).unwrap();
            let mut back = crate::gsub::LayoutModel::default();
            crate::gpos::import_gpos(&bytes, &order, &mut back);
            let mut out = Vec::new();
            for st in &back.pos_lookups[0].subtables {
                if let crate::gpos::PosSubtable::Pair(v) = st {
                    out.extend(v.iter().map(|(a, b, v, _)| (a.clone(), b.clone(), *v)));
                }
            }
            out.sort();
            out
        };
        let want = vec![("A".to_string(), "V".to_string(), [0, 0, -50, 0]), ("alef-ar".into(), "beh-ar".into(), [-80, 0, -80, 0])];
        assert_eq!(read(&p), want);
        // A glyph in two groups of a side takes the glyph by glyph form.
        add_to_group(&mut p, "one", &["alef-ar"]).unwrap();
        add_to_group(&mut p, "two", &["alef-ar"]).unwrap();
        p.kerning_pairs.insert(("@one".into(), "V".into()), 0);
        p.kerning_pairs.insert(("@one".into(), "@two".into()), 0);
        p.kerning_pairs.insert(("@two".into(), "@one".into()), 0);
        assert_eq!(read(&p), want);
        let fea = crate::opentype::generate_opentype_fea(&p);
        assert!(fea.contains("pos alef-ar beh-ar <-80 0 -80 0>;") && fea.contains("pos A V -50;"), "{}", fea);
    }
}
#[cfg(test)]
mod group_tests {
    use crate::codemode::execute_script;
    use crate::model::FontProject;

    #[test]
    fn groups_are_made_kerned_renamed_and_deleted_from_code_mode() {
        let mut p: FontProject = crate::studio_ui::GlyphForgeApp::new().project;
        p.kerning_pairs.clear();
        p.master_kerning.clear();
        p.kerning_classes.clear();
        let r = execute_script(&mut p, "action(\"kern_group\", \"left_a A\")\naction(\"kern\", \"@left_a O -50\")\naction(\"kern\", \"@left_a O -90 Black\")");
        assert!(r.ok, "{:?} {:?}", r.logs, r.error);
        assert_eq!((p.kern_shown("Regular", "A", "O"), p.kern_shown("Black", "A", "O")), (-50, -90));
        let r = execute_script(&mut p, "action(\"kern_group_rename\", \"left_a round_a\")\nkerning(\"\", \"Black\")");
        assert!(r.ok && r.logs.iter().any(|l| l == "@round_a: A") && r.logs.iter().any(|l| l == "@round_a O -90 (own)"), "{:?} {:?}", r.logs, r.error);
        for bad in ["action(\"kern_group\", \"x nothing\")", "action(\"kern_group_remove\", \"round_a O\")", "action(\"kern_group_delete\", \"gone\")"] {
            let before = p.clone();
            assert!(!execute_script(&mut p, bad).ok, "{bad}");
            assert_eq!(p.kerning_classes, before.kerning_classes);
        }
        assert!(execute_script(&mut p, "action(\"kern_group_delete\", \"round_a\")").ok);
        assert!(p.kerning_classes.is_empty() && p.kerning_pairs.is_empty());
    }
}
