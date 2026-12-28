//! Keeping what a Glyphs file says and a project has no place for: backup layers, notes,
//! categories, user data, custom parameters, unused kerning groups and the like.
//!
//! The text of the file is kept. To save, it is read again and written as it would be without any
//! edit (`base`), and that is compared with what the project writes now (`new`). Where the two
//! agree the file keeps its own words; where they differ, `new` wins. Items of lists are matched
//! by name or id, so an item nothing here reads stays in its list.

use crate::glyphs_io::{parse_plist_keeping, q, Plist, QUOTED};
use crate::model::FontProject;
use std::collections::{BTreeMap, BTreeSet};

/// The Glyphs file a project was read from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Source {
    pub text: String,
    /// Name and id of each master in that file.
    pub ids: Vec<(String, String)>,
}

/// Parts that only make sense together.
const TOGETHER: [&[&str]; 2] = [&["classes", "featurePrefixes", "features"], &["kerning", "kerningLTR"]];

fn text_of(v: &Plist) -> &str {
    v.as_str().map_or("", |s| s.trim_start_matches(QUOTED))
}

fn field<'a>(v: &'a Plist, key: &str) -> &'a str {
    v.get(key).map_or("", text_of)
}

fn number(v: &Plist) -> f32 {
    text_of(v).parse().unwrap_or(0.0)
}

fn dict(v: &Plist) -> &[(String, Plist)] {
    match v {
        Plist::Dict(d) => d,
        _ => &[],
    }
}

fn list(v: Option<&Plist>) -> &[Plist] {
    match v {
        Some(Plist::Arr(a)) => a,
        _ => &[],
    }
}

fn set(v: &mut Plist, key: &str, value: Option<Plist>) {
    let Plist::Dict(d) = v else { return };
    match (d.iter().position(|e| e.0 == key), value) {
        (Some(i), Some(value)) => d[i].1 = value,
        (Some(i), None) => {
            d.remove(i);
        }
        (None, Some(value)) => d.push((key.to_string(), value)),
        (None, None) => {}
    }
}

/// Number the repeats of a name, so that each item has one of its own.
fn numbered(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    names.map(|n| {
        let k = seen.entry(n.clone()).or_default();
        *k += 1;
        format!("{n}#{k}")
    })
    .collect()
}

struct Merge {
    /// Ids of the masters the project writes.
    masters: BTreeSet<String>,
    /// Name of each glyph now -> its name in the file; empty for a glyph that was not in it.
    names: BTreeMap<String, String>,
    /// Glyphs made of colour layers of the file that are now glyphs of their own, since they
    /// were edited or are used elsewhere: the colour layers refer to them.
    redrawn: BTreeSet<String>,
}

/// Is this layer a colour layer?
fn is_color(l: &Plist) -> bool {
    l.get("attr").is_some_and(|a| a.get("colorPalette").is_some() || a.get("color").is_some())
}

impl Merge {
    /// Does anything here refer to a redrawn colour layer?
    fn mentions(&self, key: &str, v: &Plist) -> bool {
        match v {
            Plist::Dict(d) => d.iter().any(|(k, v)| self.mentions(k, v)),
            Plist::Arr(a) => a.iter().any(|v| self.mentions(key, v)),
            Plist::Str(_) if key == "ref" => self.redrawn.contains(text_of(v)),
            Plist::Str(_) if key == crate::source_colors::LINES => text_of(v).lines().any(|l| self.redrawn.contains(l.split(' ').next().unwrap_or(""))),
            Plist::Str(_) => false,
        }
    }

    fn untouched(&self, key: &str, base: Option<&Plist>, new: Option<&Plist>) -> bool {
        base == new && (self.redrawn.is_empty() || !new.is_some_and(|v| self.mentions(key, v)))
    }

    fn source_name(&self, name: &str) -> String {
        match self.names.get(name) {
            Some(s) if s.is_empty() => format!("\u{2}{name}"),
            Some(s) => s.clone(),
            None => name.to_string(),
        }
    }

    fn layer_id(&self, l: &Plist) -> String {
        let (id, of) = (field(l, "layerId"), field(l, "associatedMasterId"));
        if self.masters.contains(id) && (of.is_empty() || of == id) {
            return format!("master {id}");
        }
        let attr = l.get("attr");
        let has = |k: &str| attr.and_then(|a| a.get(k));
        let name = field(l, "name");
        let braces = name.split_once('{').and_then(|n| n.1.split_once('}')).map(|n| n.0);
        if let Some(c) = has("coordinates") {
            format!("brace {of} {:?}", list(Some(c)).iter().map(number).collect::<Vec<_>>())
        } else if let Some(at) = braces {
            format!("brace {of} {:?}", at.split(',').map(|v| v.trim().parse().unwrap_or(0.0)).collect::<Vec<f32>>())
        } else if let Some(rules) = has("axisRules") {
            let one = |r: &Plist| (r.get("min").map(number), r.get("max").map(number));
            format!("rules {of} {:?}", list(Some(rules)).iter().map(one).collect::<Vec<_>>())
        } else if has("colorPalette").is_some() || has("color").is_some() {
            format!("color {of}")
        } else if let Some(p) = l.get("partSelection") {
            format!("part {of} {:?}", dict(p).iter().map(|(k, v)| (k, number(v))).collect::<BTreeMap<_, _>>())
        } else {
            format!("id {id}")
        }
    }

    /// The names of the items of a list; `now` for the list the project writes.
    fn ids(&self, key: &str, items: &[Plist], now: bool) -> Vec<String> {
        numbered(items.iter().map(|v| match key {
            "glyphs" if now => self.source_name(field(v, "glyphname")),
            "glyphs" => field(v, "glyphname").to_string(),
            "layers" => self.layer_id(v),
            "fontMaster" => field(v, "id").to_string(),
            "instances" => format!("{}|{}", field(v, "type"), field(v, "name")),
            "customParameters" => format!("{}|{}", field(v, "name"), field(v, "disabled")),
            "properties" => field(v, "key").to_string(),
            "metrics" | "stems" => format!("{}|{}|{}|{}", field(v, "type"), field(v, "name"), field(v, "filter"), field(v, "horizontal")),
            "metricValues" | "stemValues" => field(v, "__id").to_string(),
            "anchors" => field(v, "name").to_string(),
            _ => String::new(),
        }))
    }

    /// The value to write, where the file says `old`, would be written untouched as `base`, and
    /// the project now writes `new`.
    fn value(&self, key: &str, old: Option<&Plist>, base: Option<&Plist>, new: Option<&Plist>) -> Option<Plist> {
        if self.untouched(key, base, new) {
            return old.cloned();
        }
        let new = new?;
        let Some(old) = old else { return Some(new.clone()) };
        Some(match (old, new) {
            (Plist::Dict(_), Plist::Dict(_)) => self.dict(old, base.unwrap_or(&Plist::Dict(Vec::new())), new),
            (Plist::Arr(o), Plist::Arr(n)) => {
                let b = list(base);
                match key {
                    "shapes" => Plist::Arr(self.shapes(o, b, n)),
                    // Hints of other kinds are not read, so they are not in what is written.
                    "hints" => Plist::Arr(n.iter().chain(o.iter().filter(|h| !matches!(field(h, "type"), "" | "Stem" | "TopGhost" | "BottomGhost"))).cloned().collect()),
                    "glyphs" | "layers" | "fontMaster" | "instances" | "customParameters" | "properties" | "metrics" | "stems" | "metricValues" | "stemValues" | "anchors" => Plist::Arr(self.items(key, o, b, n)),
                    _ => new.clone(),
                }
            }
            _ => new.clone(),
        })
    }

    fn dict(&self, old: &Plist, base: &Plist, new: &Plist) -> Plist {
        let apart: Vec<&str> = TOGETHER.iter().filter(|g| g.iter().any(|k| base.get(k) != new.get(k))).flat_map(|g| g.iter().copied()).collect();
        let mut keys: Vec<&str> = dict(old).iter().map(|e| e.0.as_str()).collect();
        keys.extend(dict(new).iter().map(|e| e.0.as_str()).filter(|k| old.get(k).is_none()));
        let mut out = Vec::new();
        for k in keys {
            let v = if apart.contains(&k) {
                new.get(k).cloned()
            } else if k == "nodes" && base.get(k) != new.get(k) {
                Some(Plist::Arr(with_node_data(list(old.get(k)), list(new.get(k)))))
            } else {
                self.value(k, old.get(k), base.get(k), new.get(k))
            };
            out.extend(v.map(|v| (k.to_string(), v)));
        }
        Plist::Dict(out)
    }

    fn items(&self, key: &str, old: &[Plist], base: &[Plist], new: &[Plist]) -> Vec<Plist> {
        let (o, b, n) = (self.ids(key, old, false), self.ids(key, base, false), self.ids(key, new, true));
        let index = |ids: &[String]| ids.iter().enumerate().map(|(i, s)| (s.clone(), i)).collect::<BTreeMap<_, _>>();
        let (oi, bi) = (index(&o), index(&b));
        let mut out: Vec<Plist> = new
            .iter()
            .zip(&n)
            .filter_map(|(item, id)| match oi.get(id) {
                Some(&at) => self.value("", Some(&old[at]), bi.get(id).map(|&i| &base[i]), Some(item)),
                // What the writer adds to an untouched file stays out of it.
                None if bi.get(id).is_some_and(|&i| self.untouched("", Some(&base[i]), Some(item))) && !(key == "glyphs" && self.redrawn.contains(field(item, "glyphname"))) => None,
                None => Some(item.clone()),
            })
            .collect();
        // What was never read stays.
        let new_ids: BTreeSet<&String> = n.iter().collect();
        for (item, id) in old.iter().zip(&o) {
            let gone = key == "layers" && ![field(item, "associatedMasterId"), field(item, "layerId")].iter().any(|m| self.masters.contains(*m));
            if !bi.contains_key(id) && !new_ids.contains(id) && !gone && key != "anchors" {
                out.push(item.clone());
            }
        }
        out
    }

    /// Paths and components, matched by what they draw.
    fn shapes(&self, old: &[Plist], base: &[Plist], new: &[Plist]) -> Vec<Plist> {
        let kind = |s: &Plist, now: bool| match s.get("ref") {
            Some(r) if now => self.source_name(text_of(r)),
            Some(r) => text_of(r).to_string(),
            None => String::new(),
        };
        let points = |s: &Plist| list(s.get("nodes")).iter().map(|n| list(Some(n)).iter().take(2).map(number).collect::<Vec<_>>()).collect::<Vec<_>>();
        let pair = |from: &[Plist], new: &[Plist]| -> Vec<Option<usize>> {
            let mut used = vec![false; from.len()];
            let mut out = vec![None; new.len()];
            for exact in [true, false] {
                for (i, s) in new.iter().enumerate() {
                    if out[i].is_some() {
                        continue;
                    }
                    let found = (0..from.len()).find(|&j| !used[j] && kind(&from[j], false) == kind(s, true) && (!exact || (points(&from[j]) == points(s) && from[j].get("pos") == s.get("pos"))));
                    if let Some(j) = found {
                        (used[j], out[i]) = (true, Some(j));
                    }
                }
            }
            out
        };
        let (o, b) = (pair(old, new), pair(base, new));
        new.iter().zip(o.iter().zip(b)).filter_map(|(s, (o, b))| match o {
            Some(o) => self.value("", Some(&old[*o]), b.map(|b| &base[b]), Some(s)),
            None => Some(s.clone()),
        })
        .collect()
    }
}

/// New nodes, with the names and user data the old ones at the same places had.
fn with_node_data(old: &[Plist], new: &[Plist]) -> Vec<Plist> {
    let at = |n: &Plist| list(Some(n)).iter().take(2).map(number).collect::<Vec<_>>();
    new.iter()
        .map(|n| {
            let more = old.iter().find(|o| list(Some(o)).len() > 3 && at(o) == at(n)).map(|o| list(Some(o))[3].clone());
            match (n, more) {
                (Plist::Arr(v), Some(m)) if v.len() == 3 => Plist::Arr(v.iter().cloned().chain([m]).collect()),
                _ => n.clone(),
            }
        })
        .collect()
}

/// Put the id of its metric and stem beside each value of a master, so that they stay together.
fn join_values(merge: &Merge, root: &mut Plist) {
    for (names, values) in [("metrics", "metricValues"), ("stems", "stemValues")] {
        let ids = merge.ids(names, list(root.get(names)), false);
        let masters: Vec<Plist> = list(root.get("fontMaster")).to_vec();
        let joined = masters.into_iter().map(|mut m| {
            if m.get(values).is_some() {
                let more = (ids.len()..).map(|i| format!("extra {i}"));
                let all = list(m.get(values)).iter().zip(ids.iter().cloned().chain(more)).map(|(v, id)| {
                    let mut d = match v {
                        Plist::Dict(d) => d.clone(),
                        other => vec![("__value".to_string(), other.clone())],
                    };
                    d.push(("__id".to_string(), Plist::Str(id)));
                    Plist::Dict(d)
                });
                let all = Plist::Arr(all.collect());
                set(&mut m, values, Some(all));
            }
            m
        });
        let joined = Plist::Arr(joined.collect());
        if root.get("fontMaster").is_some() {
            set(root, "fontMaster", Some(joined));
        }
    }
}

/// The reverse of [`join_values`], in the order of the merged metrics.
fn split_values(merge: &Merge, root: &mut Plist) {
    for (names, values) in [("metrics", "metricValues"), ("stems", "stemValues")] {
        let ids = merge.ids(names, list(root.get(names)), false);
        let masters: Vec<Plist> = list(root.get("fontMaster")).to_vec();
        let split = masters.into_iter().map(|mut m| {
            if m.get(values).is_some() {
                let all = list(m.get(values));
                // Values no metric names stay at the end.
                let extra = all.iter().map(|v| field(v, "__id")).filter(|i| i.starts_with("extra "));
                let mut back: Vec<Option<&Plist>> = ids.iter().map(String::as_str).chain(extra).map(|id| all.iter().find(|v| field(v, "__id") == id)).collect();
                // A list shorter than the metrics stays so.
                while back.last() == Some(&None) {
                    back.pop();
                }
                let back = back.into_iter().map(|found| match found.map(|v| (v.get("__value"), v)) {
                    Some((Some(plain), _)) => plain.clone(),
                    Some((None, v)) => Plist::Dict(dict(v).iter().filter(|e| e.0 != "__id").cloned().collect()),
                    None if names == "stems" => Plist::Str("0".into()),
                    None => Plist::Dict(Vec::new()),
                });
                let back = Plist::Arr(back.collect());
                set(&mut m, values, Some(back));
            }
            m
        });
        let split = Plist::Arr(split.collect());
        if root.get("fontMaster").is_some() {
            set(root, "fontMaster", Some(split));
        }
    }
}

/// The project has no axis on which all masters agree. Put the place on it back into what is
/// written, as the file has it.
fn widen(old: &Plist, base: &mut Plist, new: &mut Plist) {
    if base.get("axes") != new.get("axes") {
        return;
    }
    let tag = |a: &Plist| match field(a, "tag") {
        "" => field(a, "name").chars().take(4).collect::<String>().to_lowercase(),
        t => t.to_string(),
    };
    let have: Vec<String> = list(base.get("axes")).iter().map(tag).collect();
    let at = list(old.get("fontMaster")).first().map_or(&[][..], |m| list(m.get("axesValues")));
    let missing: Vec<(usize, Plist)> = list(old.get("axes")).iter().enumerate().filter(|(_, a)| !have.contains(&tag(a))).map(|(i, _)| (i, at.get(i).cloned().unwrap_or(Plist::Str("0".into())))).collect();
    if missing.is_empty() {
        return;
    }
    fn walk(key: &str, v: &mut Plist, count: usize, missing: &[(usize, Plist)]) {
        match v {
            Plist::Arr(a) if matches!(key, "axesValues" | "coordinates" | "axisRules") => {
                if a.len() == count {
                    for (i, value) in missing {
                        let value = if key == "axisRules" { Plist::Dict(Vec::new()) } else { value.clone() };
                        a.insert((*i).min(a.len()), value);
                    }
                }
            }
            Plist::Arr(a) if matches!(key, "fontMaster" | "instances" | "glyphs" | "layers") => a.iter_mut().for_each(|v| walk("", v, count, missing)),
            Plist::Dict(d) => d.iter_mut().filter(|e| !matches!(e.0.as_str(), "userData" | "shapes")).for_each(|(k, v)| walk(k, v, count, missing)),
            _ => {}
        }
    }
    for root in [base, new] {
        walk("", root, have.len(), &missing);
    }
}

/// Glyphs made of colour layers when the file was read, and now glyphs of their own.
fn redrawn(old: &Plist, base: &Plist, new: &Plist) -> BTreeSet<String> {
    let by_name = |v: &Plist| list(v.get("glyphs")).iter().map(|g| (field(g, "glyphname").to_string(), g.clone())).collect::<BTreeMap<_, _>>();
    let (o, b, n) = (by_name(old), by_name(base), by_name(new));
    let mut out: BTreeSet<String> = b.iter().filter(|(k, g)| !o.contains_key(*k) && n.get(*k).is_some_and(|now| now != *g)).map(|e| e.0.clone()).collect();
    let layers = n.iter().filter(|(k, _)| o.contains_key(*k) || !b.contains_key(*k)).flat_map(|(_, g)| list(g.get("layers")));
    let used = layers.filter(|l| !is_color(l)).flat_map(|l| list(l.get("shapes"))).map(|s| field(s, "ref"));
    out.extend(used.filter(|r| b.contains_key(*r) && !o.contains_key(*r)).map(String::from));
    out
}

/// The font dictionary to save for a project read from a Glyphs file of format 3.
fn merged_3(merge: &Merge, mut old: Plist, mut base: Plist, mut new: Plist) -> Plist {
    for root in [&mut old, &mut base, &mut new] {
        join_values(merge, root);
    }
    let mut out = merge.dict(&old, &base, &new);
    split_values(merge, &mut out);
    out
}

/// Keys of a format 2 file that are read and written anew in format 3.
const OLD_FONT: [&str; 12] = [".appVersion", "copyright", "designer", "designerURL", "manufacturer", "manufacturerURL", "kerning", "familyName", "versionMajor", "versionMinor", "gridLength", "gridSubDivision"];
const OLD_MASTER: [&str; 17] = ["ascender", "capHeight", "descender", "xHeight", "italicAngle", "weight", "width", "custom", "weightValue", "widthValue", "customValue", "horizontalStems", "verticalStems", "alignmentZones", "guideLines", "name", "id"];
const OLD_GLYPH: [&str; 8] = ["export", "production", "glyphname", "unicode", "layers", "leftKerningGroup", "rightKerningGroup", "lastChange"];
const OLD_PARAMETERS: [&str; 25] = [
    "Don't use Production Names",
    "typoAscender", "typoDescender", "typoLineGap", "hheaAscender", "hheaDescender", "hheaLineGap", "winAscent", "winDescent", "underlinePosition", "underlineThickness", "fsType", "openTypeOS2Type",
    "vendorID", "openTypeOS2VendorID", "openTypeNameDesigner", "Use Typo Metrics", "Has WWS Names", "weightClass", "openTypeOS2WeightClass", "widthClass", "openTypeOS2WidthClass", "Axis Mappings", "versionString", "Color Palettes",
];

/// Is a parameter of the font or a master one the project reads and writes anew?
fn read_parameter(p: &Plist) -> bool {
    let name = field(p, "name");
    field(p, "disabled") != "1" && (OLD_PARAMETERS.contains(&name) || name.starts_with("openTypeName") || name.starts_with("vheaVert"))
}

/// Add what `old` says beside `owned` to `new`; custom parameters are matched by name, and
/// `read` says which of them the project writes itself.
fn carry(old: &Plist, new: &mut Plist, owned: &[&str], read: fn(&Plist) -> bool) {
    for (k, v) in dict(old) {
        if owned.contains(&k.as_str()) {
            continue;
        }
        if k == "customParameters" {
            let mut all = list(new.get(k)).to_vec();
            let have: BTreeSet<String> = all.iter().map(|p| field(p, "name").to_string()).collect();
            all.extend(list(Some(v)).iter().filter(|p| !have.contains(field(p, "name")) && !read(p)).cloned());
            if !all.is_empty() {
                set(new, k, Some(Plist::Arr(all)));
            }
        } else if k == "userData" && new.get(k).is_some() {
            let mut data = new.get(k).cloned().unwrap_or(Plist::Dict(Vec::new()));
            carry(v, &mut data, &[], read);
            set(new, k, Some(data));
        } else if new.get(k).is_none() {
            set(new, k, Some(v.clone()));
        }
    }
}

/// An instance of a format 2 file in the words of format 3.
fn instance_3(i: &Plist) -> Plist {
    const WEIGHTS: [(&str, &str); 11] = [("Thin", "100"), ("ExtraLight", "200"), ("UltraLight", "200"), ("Light", "300"), ("Regular", "400"), ("Medium", "500"), ("DemiBold", "600"), ("SemiBold", "600"), ("Bold", "700"), ("ExtraBold", "800"), ("Black", "900")];
    const WIDTHS: [(&str, &str); 9] = [("Ultra Condensed", "1"), ("Extra Condensed", "2"), ("Condensed", "3"), ("SemiCondensed", "4"), ("Medium (normal)", "5"), ("Semi Expanded", "6"), ("Expanded", "7"), ("Extra Expanded", "8"), ("Ultra Expanded", "9")];
    let mut out = i.clone();
    for (key, names) in [("weightClass", &WEIGHTS[..]), ("widthClass", &WIDTHS[..])] {
        if let Some(found) = i.get(key).and_then(|v| names.iter().find(|n| n.0 == text_of(v))) {
            set(&mut out, key, Some(Plist::Str(found.1.to_string())));
        }
    }
    if let Some(active) = i.get("active").cloned() {
        set(&mut out, "active", None);
        set(&mut out, "exports", Some(active));
    }
    out
}

/// Parameters the writer makes itself, or leaves out, kept as the file has them while the project
/// says what it said when read.
fn keep_parameters(old: &Plist, base: &Plist, new: &mut Plist) {
    const NAMES: [&str; 4] = ["weightClass", "widthClass", "openTypeOS2WeightClass", "openTypeOS2WidthClass"];
    let find = |v: &Plist, name: &str| list(v.get("customParameters")).iter().find(|p| field(p, "name") == name).cloned();
    for name in NAMES {
        let Some(was) = find(old, name) else { continue };
        if find(base, name) != find(new, name) {
            continue;
        }
        let mut all: Vec<Plist> = list(new.get("customParameters")).iter().filter(|p| field(p, "name") != name).cloned().collect();
        all.push(was);
        set(new, "customParameters", Some(Plist::Arr(all)));
    }
}

/// Classes, prefixes and features of a format 2 file as they stand, when the code made of them is
/// the code still in the project.
fn keep_code(old: &Plist, base: &Plist, new: &mut Plist) {
    const CODE: [&str; 3] = ["classes", "featurePrefixes", "features"];
    if CODE.iter().any(|k| base.get(k) != new.get(k)) {
        return;
    }
    for key in CODE {
        let mut value = old.get(key).cloned();
        if let (Some(Plist::Arr(all)), "features") = (&mut value, key) {
            for f in all {
                if let Some(name) = f.get("name").cloned() {
                    set(f, "name", None);
                    set(f, "tag", Some(name));
                }
            }
        }
        set(new, key, value);
    }
}

/// The same for a format 2 file: its words cannot be copied as they are, so only what the project
/// does not read is added to what it writes.
fn merged_2(merge: &Merge, old: &Plist, base: &Plist, mut new: Plist, rewrite: impl Fn(&Plist) -> Option<Plist>) -> Plist {
    carry(old, &mut new, &[&OLD_FONT[..], &["fontMaster", "glyphs", "instances", "features", "featurePrefixes", "classes", "unitsPerEm"]].concat(), read_parameter);
    let of = |key: &str, from: &Plist| -> BTreeMap<String, Plist> { merge.ids(key, list(from.get(key)), false).into_iter().zip(list(from.get(key)).iter().cloned()).collect() };
    let each = |key: &str, new: &mut Plist, f: &dyn Fn(&Plist, &mut Plist)| {
        let old_items = of(key, old);
        let mut items = list(new.get(key)).to_vec();
        let ids = merge.ids(key, &items, true);
        for (item, id) in items.iter_mut().zip(ids) {
            if let Some(o) = old_items.get(&id) {
                f(o, item);
            }
        }
        if !items.is_empty() {
            set(new, key, Some(Plist::Arr(items)));
        }
    };
    each("fontMaster", &mut new, &|o, m| carry(o, m, &OLD_MASTER, read_parameter));
    let base_glyphs = of("glyphs", base);
    each("glyphs", &mut new, &|o, g| {
        carry(o, g, &OLD_GLYPH, |_| false);
        let name = field(o, "glyphname");
        let as_read = base_glyphs.get(&format!("{name}#1"));
        // Groups no kerning pair uses.
        for (was, key) in [("leftKerningGroup", "kernLeft"), ("rightKerningGroup", "kernRight")] {
            if g.get(key).is_none() && as_read.is_some_and(|b| b.get(key).is_none()) {
                set(g, key, o.get(was).cloned());
            }
        }
        let mut layers = list(g.get("layers")).to_vec();
        // Masters the glyph has no layer in stay so, while nothing is drawn there.
        let had: BTreeSet<&str> = list(o.get("layers")).iter().map(|l| field(l, "layerId")).collect();
        let read = as_read.map_or(&[][..], |b| list(b.get("layers")));
        layers.retain(|l| had.contains(field(l, "layerId")) || !merge.masters.contains(field(l, "layerId")) || !read.contains(l));
        let have: BTreeSet<String> = layers.iter().map(|l| field(l, "layerId").to_string()).collect();
        for l in list(o.get("layers")) {
            let (id, of, name) = (field(l, "layerId"), field(l, "associatedMasterId"), field(l, "name"));
            if let Some(master) = layers.iter_mut().find(|m| field(m, "layerId") == id && (of.is_empty() || of == id)) {
                if let Some(data) = l.get("userData") {
                    let mut all = master.get("userData").cloned().unwrap_or(Plist::Dict(Vec::new()));
                    carry(data, &mut all, &[], |_| false);
                    set(master, "userData", Some(all));
                }
                continue;
            }
            // Backup layers; those of places and ranges are written from the project.
            let read = name.ends_with(']') || name.contains('{') || name.starts_with("Color");
            if !read && !have.contains(id) && merge.masters.contains(of) {
                layers.extend(rewrite(l));
            }
        }
        set(g, "layers", Some(Plist::Arr(layers)));
    });
    keep_parameters(old, base, &mut new);
    let mut instances = list(new.get("instances")).to_vec();
    for i in list(old.get("instances")) {
        let i = instance_3(i);
        match instances.iter_mut().find(|n| field(n, "name") == field(&i, "name") && field(n, "type") == field(&i, "type")) {
            // Its place is the project's, on the scale the file is now written in.
            Some(n) => carry(&i, n, &["axesValues", "interpolationWeight", "interpolationWidth", "interpolationCustom"], |_| false),
            None => instances.push(i),
        }
    }
    if !instances.is_empty() {
        set(&mut new, "instances", Some(Plist::Arr(instances)));
    }
    new
}

/// The font dictionary to save, when the project was read from a Glyphs file.
pub(crate) fn merged(project: &FontProject) -> Option<Plist> {
    let source = project.info.glyphs.as_ref()?;
    let old = parse_plist_keeping(&source.text).ok()?;
    let mut new = parse_plist_keeping(&crate::glyphs_io::export_plain_text(project)).ok()?;
    let base = crate::glyphs_io::import_glyphs_text(&source.text).ok()?;
    let mut base = parse_plist_keeping(&crate::glyphs_io::export_plain_text(&base)).ok()?;
    let three = old.num(".formatVersion").unwrap_or(2.0) >= 3.0;
    if three {
        widen(&old, &mut base, &mut new);
    }
    let merge = Merge {
        redrawn: if three { redrawn(&old, &base, &new) } else { BTreeSet::new() },
        masters: list(new.get("fontMaster")).iter().map(|m| field(m, "id").to_string()).collect(),
        names: project.glyphs.iter().map(|(n, g)| {
            // A copy of a glyph that is still there is a new glyph.
            let s = &g.meta.source_name;
            (n.clone(), if s != n && project.glyphs.contains_key(s) { String::new() } else { s.clone() })
        })
        .collect(),
    };
    if !three {
        let rewrite = |l: &Plist| crate::glyphs_io::rewrite_layer(project, l);
        let mut new = merged_2(&merge, &old, &base, new.clone(), rewrite);
        keep_code(&old, &base, &mut new);
        return Some(new);
    }
    Some(merged_3(&merge, old, base, new))
}

/// Line breaks stay as they are, as Glyphs writes them.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A token as a property list writes it.
fn token(s: &str) -> String {
    let number = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b"+-.e".contains(&b)) && s.parse::<f64>().is_ok();
    match s.strip_prefix(QUOTED) {
        Some(s) => quoted(s),
        None if number || (s.starts_with('<') && s.ends_with('>')) => s.to_string(),
        None if s.contains('\n') => quoted(s),
        None => q(s),
    }
}

/// The text of a property list, one entry a line, as Glyphs writes it.
pub(crate) fn plist_text(v: &Plist) -> String {
    let mut out = String::new();
    write(v, &mut out);
    out
}

fn write(v: &Plist, out: &mut String) {
    match v {
        Plist::Str(s) => out.push_str(&token(s)),
        Plist::Dict(d) => {
            out.push_str("{\n");
            for (k, v) in d {
                out.push_str(&token(k));
                out.push_str(" = ");
                write(v, out);
                out.push_str(";\n");
            }
            out.push('}');
        }
        Plist::Arr(a) => {
            // Points, nodes and the like stay on one line.
            let short = !a.is_empty() && a.len() <= 4 && a.iter().take(3).all(|v| matches!(v, Plist::Str(_)));
            let (open, between, close) = if short { ("(", ",", ")") } else { ("(\n", ",\n", "\n)") };
            out.push_str(open);
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(between);
                }
                write(v, out);
            }
            out.push_str(close);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::glyphs_io::{export_glyphs_text, import_glyphs_text};

    /// A format 3 file that says much a project has no place for.
    const THREE: &str = r#"{
.appVersion = "3151";
.formatVersion = 3;
customParameters = ({name = panose; value = (2,11,5,2,4,5,4,2,2,4);});
familyName = Kept;
fontMaster = ({id = one; name = Regular;});
glyphs = (
{
category = Letter;
glyphname = A;
note = "draw again";
userData = {com.example.mine = "7";};
kernRight = unused;
layers = (
{layerId = one; userData = {com.example.layer = 1;}; shapes = ({closed = 1; nodes = ((0,0,l),(100,0,l),(50,100,l));}); width = 500;},
{associatedMasterId = one; layerId = old; name = "old version"; shapes = ({closed = 1; nodes = ((0,0,l),(90,0,l),(40,90,l));}); width = 480;}
);
unicode = 65;
},
{glyphname = B; layers = ({layerId = one; width = 400;}); subCategory = Ligature;}
);
unitsPerEm = 1000;
userData = {com.example.font = "yes";};
versionMajor = 1;
versionMinor = 0;
}
"#;

    const KEPT: [&str; 11] = ["name = panose", "category = Letter", "note = \"draw again\"", "com.example.mine", "kernRight = unused", "com.example.layer", "name = \"old version\"", "layerId = old", "subCategory = Ligature", "com.example.font", ".appVersion = \"3151\""];

    fn has_all(text: &str, words: &[&str]) {
        for w in words {
            assert!(text.contains(w), "lost `{w}` in\n{text}");
        }
    }

    #[test]
    fn what_a_glyphs_file_says_beside_is_written_back() {
        let mut p = import_glyphs_text(THREE).unwrap();
        has_all(&export_glyphs_text(&p), &KEPT);
        // An edit takes the place of what was there, and leaves the rest.
        p.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().advance_width = 620.0;
        p.glyphs.get_mut("A").unwrap().name = "Aa".into();
        let a = p.glyphs.remove("A").unwrap();
        p.glyphs.insert("Aa".into(), a);
        p.glyphs.remove("B");
        let text = export_glyphs_text(&p);
        has_all(&text, &KEPT[..8]);
        assert!(text.contains("width = 620") && text.contains("glyphname = Aa") && !text.contains("subCategory"), "{text}");
        let back = import_glyphs_text(&text).unwrap();
        assert_eq!(back.glyphs["Aa"].layers["Regular"].advance_width, 620.0);
    }

    #[test]
    fn export_flags_and_production_names_survive_a_save() {
        let src = r#"{
.appVersion = "3151";
.formatVersion = 3;
familyName = Flags;
fontMaster = ({id = one; name = Regular;});
glyphs = (
{glyphname = _part; export = 0; layers = ({layerId = one; width = 300; shapes = ({closed = 1; nodes = ((0,0,l),(100,0,l),(50,100,l));});});},
{glyphname = beh-ar; production = uni0628; layers = ({layerId = one; width = 400;});}
);
unitsPerEm = 1000;
}"#;
        let p = import_glyphs_text(src).unwrap();
        let text = export_glyphs_text(&p);
        has_all(&text, &["export = 0", "production = uni0628", "beh-ar"]);
        let back = import_glyphs_text(&text).unwrap();
        assert!(back.glyphs["_part"].meta.skip_export, "a part is not exported after a save");
        assert_eq!(back.glyphs["beh-ar"].meta.production, "uni0628");
    }

    #[test]
    fn colour_layers_stay_layers_until_they_are_edited() {
        let file = r#"{ .formatVersion = 3; familyName = C; unitsPerEm = 1000; fontMaster = ({id = m; name = Regular;});
glyphs = ({glyphname = A; layers = ({layerId = m; shapes = ({closed = 1; nodes = ((0,0,l),(100,0,l),(50,100,l));}); width = 500;},
{layerId = c; associatedMasterId = m; attr = {colorPalette = 1;}; shapes = ({closed = 1; nodes = ((0,0,l),(90,0,l),(40,90,l));}); width = 500;}); unicode = 65;}); }"#;
        let move_and_save = |text: &str, glyph: &str| {
            let mut p = import_glyphs_text(text).unwrap();
            crate::actions::run(&mut p, "move", "7 0", &[glyph.to_string()]).unwrap();
            export_glyphs_text(&p)
        };
        let mut text = file.to_string();
        for _ in 0..3 {
            text = move_and_save(&text, "A");
            assert_eq!((text.matches("glyphname").count(), text.matches("colorPalette = 1").count()), (1, 1), "{text}");
        }
        // A colour drawing that was edited becomes a glyph, which the layer refers to.
        for _ in 0..3 {
            text = move_and_save(&text, "A.color0");
            assert_eq!((text.matches("glyphname").count(), text.matches("colorPalette = 1").count(), text.matches("ref = A.color0").count()), (2, 1, 1), "{text}");
        }
        let p = import_glyphs_text(&text).unwrap();
        assert_eq!(p.color.layers["A"][0].glyph, "A.color0");
        assert_eq!(p.glyphs["A.color0"].layers["Regular"].bounds().unwrap().0, 21.0);
        // So does one that another glyph is made of.
        let mut p = import_glyphs_text(file).unwrap();
        let mut g = crate::model::Glyph::new("B", None);
        g.layers.insert("Regular".into(), crate::model::GlyphLayer::new("Regular", 500.0, vec![crate::model::Element::component("A.color0", "A.color0", crate::model::Pt::new(0.0, 0.0))]));
        p.glyphs.insert("B".into(), g);
        assert!(import_glyphs_text(&export_glyphs_text(&p)).unwrap().glyphs.contains_key("A.color0"));
    }

    #[test]
    fn an_axis_all_masters_agree_on_does_not_double_layers() {
        let file = r#"{ .formatVersion = 3; familyName = C; unitsPerEm = 1000; axes = ({name = Width; tag = wdth;},{name = Weight; tag = wght;});
fontMaster = ({axesValues = (5,400); id = m; name = Regular;},{axesValues = (5,700); id = n; name = Bold;});
glyphs = ({glyphname = A; layers = ({layerId = m; width = 500;},{layerId = n; width = 600;},
{layerId = b; associatedMasterId = m; attr = {coordinates = (5,550);}; name = "{5, 550}"; width = 540;}); unicode = 65;}); }"#;
        let mut p = import_glyphs_text(file).unwrap();
        p.glyphs.get_mut("A").unwrap().layers.get_mut("Bold").unwrap().advance_width = 610.0;
        p.instances.push(("Semi".into(), [("wght".to_string(), 600.0)].into()));
        let text = export_glyphs_text(&p);
        assert_eq!((text.matches("layerId").count(), text.matches("(5,550)").count(), text.matches("(5,600)").count()), (3, 1, 1), "{text}");
    }

    #[test]
    fn a_saved_project_and_a_package_keep_it_too() {
        let dir = std::env::temp_dir().join(format!("gf-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = import_glyphs_text(THREE).unwrap();
        let saved = crate::project_io::project_from_str(&crate::project_io::project_to_string(&p)).unwrap();
        has_all(&export_glyphs_text(&saved), &KEPT);
        let package = dir.join("a.glyphspackage");
        crate::glyphs_io::export_glyphspackage(&saved, &package).unwrap();
        let again = crate::glyphs_io::import_glyphspackage(&package).unwrap();
        has_all(&export_glyphs_text(&again), &KEPT);
        let glyph = std::fs::read_to_string(package.join("glyphs/A_.glyph")).unwrap();
        has_all(&glyph, &["draw again", "old version"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_older_file_keeps_it_in_the_newer_format() {
        let two = r#"{
.appVersion = "1361";
classes = ({automatic = 1; code = "A"; name = Up;});
customParameters = ({name = panose; value = (2,11);},{disabled = 1; name = fsType; value = (3);},{name = weightClass; value = 250;});
familyName = Old;
fontMaster = ({ascender = 700; id = one; xHeight = 0;});
glyphs = (
{glyphname = A; note = "n1"; production = uni0041; leftKerningGroup = lonely; layers = (
{layerId = one; paths = ({closed = 1; nodes = ("0 0 LINE","100 0 LINE","50 100 LINE");}); width = 500;},
{associatedMasterId = one; layerId = old; name = "old version"; width = 480;}
); unicode = 0041;}
);
instances = ({name = Light; interpolationWeight = 100; weightClass = Light; isBold = 1; active = 0;});
unitsPerEm = 1000;
}
"#;
        let p = import_glyphs_text(two).unwrap();
        assert_eq!(import_glyphs_text(&export_glyphs_text(&p)).unwrap().masters[0].metrics.x_height, 0.0);
        assert_eq!(p.masters[0].metrics.x_height, 0.0);
        let text = export_glyphs_text(&p);
        has_all(&text, &["automatic = 1", "name = panose", "disabled = 1", "value = 250", "note = n1", "production = uni0041", "kernLeft = lonely", "name = \"old version\"", "isBold = 1", "exports = 0"]);
        // And the file is now one of format 3 that keeps it all.
        let again = export_glyphs_text(&import_glyphs_text(&text).unwrap());
        has_all(&again, &["automatic = 1", "name = panose", "note = n1", "kernLeft = lonely", "name = \"old version\"", "isBold = 1", "exports = 0"]);
    }
}
