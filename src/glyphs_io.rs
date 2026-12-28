//! Glyphs source files: the single-file `.glyphs` (format 2 and 3) and the `.glyphspackage`
//! folder. Reads every master, outlines (lines, cubic and quadratic curves), components,
//! anchors, kerning with its groups, axes and feature code; writes format 3.

use crate::model::{Anchor, Contour, DesignAxis, Element, FontMetrics, FontProject, Glyph, GlyphLayer, Hint, MasterDef, Node, NodeKind, Pt, Stroke};
use crate::hints::HintSettings;
use crate::tt_hinter::BlueZone;
use crate::smart::{GlyphAxis, Place, Smart};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// A value of the old-style (OpenStep) property list that Glyphs writes.
#[derive(Debug, Clone, PartialEq)]
pub enum Plist {
    Str(String),
    Arr(Vec<Plist>),
    Dict(Vec<(String, Plist)>),
}

impl Plist {
    pub(crate) fn get(&self, key: &str) -> Option<&Plist> {
        match self {
            Plist::Dict(d) => d.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub(crate) fn str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Plist::Str(s)) => Some(s.as_str()),
            _ => None,
        }
    }
    pub(crate) fn num(&self, key: &str) -> Option<f32> {
        self.str(key).and_then(|s| s.trim().parse().ok())
    }
    pub(crate) fn arr(&self, key: &str) -> &[Plist] {
        match self.get(key) {
            Some(Plist::Arr(a)) => a,
            _ => &[],
        }
    }
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Plist::Str(s) => Some(s),
            _ => None,
        }
    }
    pub(crate) fn as_num(&self) -> Option<f32> {
        self.as_str().and_then(|s| s.trim().parse().ok())
    }
}

struct Parser<'a> {
    s: &'a [u8],
    p: usize,
    /// Mark quoted strings that look like numbers or data, to write them quoted again.
    keep: bool,
}

/// The mark of [`parse_plist_keeping`].
pub(crate) const QUOTED: char = '\u{1}';

impl Parser<'_> {
    fn ws(&mut self) {
        loop {
            while self.p < self.s.len() && self.s[self.p].is_ascii_whitespace() {
                self.p += 1;
            }
            if self.s[self.p..].starts_with(b"//") {
                while self.p < self.s.len() && self.s[self.p] != b'\n' {
                    self.p += 1;
                }
            } else if self.s[self.p..].starts_with(b"/*") {
                while self.p < self.s.len() && !self.s[self.p..].starts_with(b"*/") {
                    self.p += 1;
                }
                self.p = (self.p + 2).min(self.s.len());
            } else {
                return;
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Plist, String> {
        self.ws();
        if depth > 64 {
            return Err("property list is nested too deeply".to_string());
        }
        match self.s.get(self.p).copied() {
            None => Err("unexpected end of file".to_string()),
            Some(b'{') => {
                self.p += 1;
                let mut d = Vec::new();
                loop {
                    self.ws();
                    match self.s.get(self.p).copied() {
                        Some(b'}') => {
                            self.p += 1;
                            return Ok(Plist::Dict(d));
                        }
                        None => return Err("unclosed { in property list".to_string()),
                        _ => {}
                    }
                    let key = self.string()?;
                    self.ws();
                    if self.s.get(self.p) != Some(&b'=') {
                        return Err(format!("expected = after `{}` at byte {}", key, self.p));
                    }
                    self.p += 1;
                    let v = self.value(depth + 1)?;
                    self.ws();
                    if self.s.get(self.p) == Some(&b';') {
                        self.p += 1;
                    }
                    d.push((key, v));
                }
            }
            Some(b'(') => {
                self.p += 1;
                let mut a = Vec::new();
                loop {
                    self.ws();
                    match self.s.get(self.p).copied() {
                        Some(b')') => {
                            self.p += 1;
                            return Ok(Plist::Arr(a));
                        }
                        Some(b',') => {
                            self.p += 1;
                        }
                        None => return Err("unclosed ( in property list".to_string()),
                        _ => a.push(self.value(depth + 1)?),
                    }
                }
            }
            _ => Ok(Plist::Str(self.string()?)),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.ws();
        if self.s.get(self.p) == Some(&b'"') {
            self.p += 1;
            let mut out: Vec<u8> = Vec::new();
            while let Some(&c) = self.s.get(self.p) {
                self.p += 1;
                match c {
                    b'"' => {
                        let s = String::from_utf8_lossy(&out).into_owned();
                        let bare = s.starts_with('<') || s.bytes().all(|b| b.is_ascii_digit() || b"+-.e".contains(&b)) && s.parse::<f64>().is_ok();
                        return Ok(if self.keep && bare { format!("{QUOTED}{s}") } else { s });
                    }
                    b'\\' => {
                        let e = self.s.get(self.p).copied().unwrap_or(b'\\');
                        self.p += 1;
                        match e {
                            b'n' => out.push(b'\n'),
                            b't' => out.push(b'\t'),
                            b'r' => out.push(b'\r'),
                            b'U' | b'u' => {
                                let hex: String = self.s[self.p..(self.p + 4).min(self.s.len())].iter().map(|&b| b as char).collect();
                                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                                    out.extend_from_slice(ch.to_string().as_bytes());
                                    self.p += 4;
                                }
                            }
                            b'0'..=b'7' => {
                                let mut v = (e - b'0') as u32;
                                for _ in 0..2 {
                                    match self.s.get(self.p) {
                                        Some(&d) if (b'0'..=b'7').contains(&d) => {
                                            v = v * 8 + (d - b'0') as u32;
                                            self.p += 1;
                                        }
                                        _ => break,
                                    }
                                }
                                out.push(v as u8);
                            }
                            other => out.push(other),
                        }
                    }
                    other => out.push(other),
                }
            }
            Err("unclosed string in property list".to_string())
        } else {
            let start = self.p;
            // Binary data: `<0fa1 22>`.
            if self.s.get(self.p) == Some(&b'<') {
                let end = self.s[self.p..].iter().position(|&c| c == b'>').ok_or("unclosed < in property list")?;
                self.p += end + 1;
                return Ok(String::from_utf8_lossy(&self.s[start..self.p]).into_owned());
            }
            while let Some(&c) = self.s.get(self.p) {
                if c.is_ascii_whitespace() || matches!(c, b'=' | b';' | b',' | b'(' | b')' | b'{' | b'}' | b'"') {
                    break;
                }
                self.p += 1;
            }
            if self.p == start {
                return Err(format!("unexpected `{}` at byte {}", self.s[start] as char, start));
            }
            Ok(String::from_utf8_lossy(&self.s[start..self.p]).into_owned())
        }
    }
}

/// Parse an OpenStep property list.
pub fn parse_plist(src: &str) -> Result<Plist, String> {
    Parser { s: src.as_bytes(), p: 0, keep: false }.value(0)
}

/// [`parse_plist`] that remembers which values were quoted, to write them back.
pub(crate) fn parse_plist_keeping(src: &str) -> Result<Plist, String> {
    Parser { s: src.as_bytes(), p: 0, keep: true }.value(0)
}

pub(crate) fn pair(v: Option<&Plist>) -> Option<(f32, f32)> {
    match v? {
        Plist::Arr(a) if a.len() >= 2 => Some((a[0].as_num()?, a[1].as_num()?)),
        // Format 2: "{x, y}"
        Plist::Str(s) => {
            let nums: Vec<f32> = s.trim_matches(|c| c == '{' || c == '}').split(',').filter_map(|t| t.trim().parse().ok()).collect();
            (nums.len() >= 2).then(|| (nums[0], nums[1]))
        }
        _ => None,
    }
}

/// `(x, y, type, smooth)` of one node in either format.
fn node(v: &Plist) -> Option<(f32, f32, char, bool)> {
    match v {
        Plist::Arr(a) if a.len() >= 3 => {
            let t = a[2].as_str()?;
            Some((a[0].as_num()?, a[1].as_num()?, t.chars().next()?, t.len() > 1 && t.ends_with('s')))
        }
        Plist::Str(s) => {
            let mut it = s.split_whitespace();
            let (x, y) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
            let t = match it.next()? {
                "LINE" => 'l',
                "CURVE" => 'c',
                "QCURVE" => 'q',
                _ => 'o',
            };
            Some((x, y, t, it.next() == Some("SMOOTH")))
        }
        _ => None,
    }
}

fn contour(path: &Plist) -> Option<Contour> {
    let raw: Vec<(f32, f32, char, bool)> = path.arr("nodes").iter().filter_map(node).collect();
    if raw.is_empty() {
        return None;
    }
    let n = raw.len();
    let mut nodes: Vec<Node> = Vec::with_capacity(n);
    for i in 0..n {
        let (x, y, t, smooth) = raw[i];
        let kind = if t == 'o' {
            // An off-curve point belongs to the next on-curve point's segment.
            let next = (1..n).map(|k| raw[(i + k) % n].2).find(|c| *c != 'o').unwrap_or('c');
            if next == 'q' { NodeKind::OffCurveQuad } else { NodeKind::OffCurveCubic }
        } else if smooth {
            NodeKind::Smooth
        } else {
            NodeKind::Corner
        };
        nodes.push(Node { pt: Pt::new(x, y), kind, selected: false, name: None });
    }
    let closed = path.str("closed").map(|c| c != "0").unwrap_or(true);
    // Glyphs keeps the start point of a closed path last.
    if closed && nodes.last().map(|nd| nd.is_on_curve()).unwrap_or(false) {
        nodes.rotate_right(1);
    } else if let Some(first_on) = nodes.iter().position(|nd| nd.is_on_curve()) {
        nodes.rotate_left(first_on);
    }
    Some(Contour::new(nodes, closed))
}

/// Key of a glyph's user data: the parts it is rebuilt from.
pub(crate) const RECIPE: &str = "glyphforge.recipe";
/// The same for TrueType hint commands.
pub(crate) const TT_COMMANDS: &str = "glyphforge.ttCommands";

/// Metrics formulas of a glyph or a layer, under the names of format 3 or 2.
fn metric_keys(v: &Plist) -> crate::links::Keys {
    [("metricLeft", "leftMetricsKey"), ("metricRight", "rightMetricsKey"), ("metricWidth", "widthMetricsKey")].map(|(new, old)| v.str(new).or_else(|| v.str(old)).filter(|s| !s.is_empty()).map(String::from))
}

fn metric_text(keys: &crate::links::Keys) -> String {
    ["metricLeft", "metricRight", "metricWidth"].iter().zip(keys).filter_map(|(k, v)| Some(format!("{} = {};\n", k, q(v.as_ref()?)))).collect()
}

/// `vertWidth` is the advance height; `vertOrigin` is how far the top origin lies below the ascender.
fn vertical_from(l: &Plist, m: &crate::model::FontMetrics) -> Option<(f32, f32)> {
    let (height, down) = (l.num("vertWidth"), l.num("vertOrigin"));
    let usual = m.usual_vertical();
    (height.is_some() || down.is_some()).then(|| (height.unwrap_or(usual.0), m.ascender - down.unwrap_or(0.0)))
}

pub(crate) fn layer_from(l: &Plist, master: &str) -> GlyphLayer {
    let mut contours = Vec::new();
    let mut comps: Vec<Element> = Vec::new();
    let mut component = |c: &Plist| {
        let Some(target) = c.str("ref").or_else(|| c.str("name")) else { return };
        let (mut off, mut scale) = (pair(c.get("pos")).unwrap_or((0.0, 0.0)), pair(c.get("scale")).unwrap_or((1.0, 1.0)));
        // Format 2: transform = "{a, b, c, d, x, y}"
        if let Some(t) = c.str("transform") {
            let v: Vec<f32> = t.trim_matches(|ch| ch == '{' || ch == '}').split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if v.len() == 6 {
                scale = (v[0], v[3]);
                off = (v[4], v[5]);
            }
        }
        let mut e = Element::component(target, target, Pt::new(off.0, off.1));
        e.scale = Pt::new(scale.0, scale.1);
        // Values for the axes of a smart glyph.
        if let Some(Plist::Dict(d)) = c.get("piece") {
            e.location = d.iter().filter_map(|(n, v)| Some((n.clone(), v.as_num()?))).collect();
        }
        e.free = c.num("alignment") == Some(-1.0);
        comps.push(e);
    };
    for s in l.arr("shapes") {
        if s.get("ref").is_some() {
            component(s);
        } else if let Some(c) = contour(s) {
            contours.push(c);
        }
    }
    contours.extend(l.arr("paths").iter().filter_map(contour));
    l.arr("components").iter().for_each(&mut component);

    let mut elements = Vec::new();
    if !contours.is_empty() || comps.is_empty() {
        elements.push(Element::outline("Glyphs Outlines", contours));
    }
    elements.extend(comps);
    let mut layer = GlyphLayer::new(master, l.num("width").unwrap_or(600.0), elements);
    crate::effects::set_layer_text(&mut layer, l.get("userData").and_then(|u| u.str(crate::effects::KEY)).unwrap_or(""));
    crate::shapes::restore(&mut layer, l.get("userData").and_then(|u| u.str(crate::shapes::KEY)).unwrap_or(""));
    for a in l.arr("anchors") {
        if let (Some(name), Some((x, y))) = (a.str("name"), pair(a.get("pos")).or_else(|| pair(a.get("position")))) {
            layer.anchors.push(Anchor { name: name.to_string(), pt: Pt::new(x, y) });
        }
    }
    layer.guides = crate::guides::from_glyphs(l);
    for h in l.arr("hints").iter().filter_map(|h| hint_from(h, l)) {
        if !layer.hints.contains(&h) {
            layer.hints.push(h);
        }
    }
    if let Some(b) = l.get("background") {
        let width = |s: &Plist| s.get("attr").and_then(|a| a.num("strokeWidth")).unwrap_or(0.0).max(0.0);
        let paths = b.arr("shapes").iter().chain(b.arr("paths"));
        layer.sketch = paths.filter_map(|s| Some(Stroke { line: contour(s)?, width: width(s) })).collect();
    }
    layer
}

/// Alignment zones and standard stems of a master.
fn master_hinting(root: &Plist, m: &Plist) -> HintSettings {
    let r = |v: f32| v.round().clamp(-16000.0, 16000.0) as i16;
    let mut found: Vec<(f32, f32)> = m.arr("metricValues").iter().map(|v| (v.num("pos").unwrap_or(0.0), v.num("over").unwrap_or(0.0))).collect();
    found.extend(m.arr("alignmentZones").iter().filter_map(|z| pair(Some(z))));
    let mut zones: Vec<BlueZone> = Vec::new();
    for (at, over) in found.into_iter().filter(|z| z.1 != 0.0) {
        // Zones that touch one another are left out, as a font cannot have them.
        let more = [&zones[..], &[BlueZone { flat: r(at), shoot: r(at + over), top: over > 0.0 }]].concat();
        zones = crate::hints::check_zones(more).unwrap_or(zones);
    }
    let across = |h: bool| root.arr("stems").iter().position(|s| (s.str("horizontal") == Some("1")) == h).and_then(|i| m.arr("stemValues").get(i)?.as_num());
    let std = |h: bool, old: &str| across(h).or_else(|| m.arr(old).first().and_then(|v| v.as_num())).map_or(0, r).max(0);
    HintSettings { zones, std_h: std(true, "horizontalStems"), std_v: std(false, "verticalStems") }
}

/// The value of a custom parameter.
fn parameter<'a>(of: &'a Plist, name: &str) -> Option<&'a Plist> {
    of.arr("customParameters").iter().find(|p| p.str("name") == Some(name) && p.str("disabled") != Some("1")).and_then(|p| p.get("value"))
}

/// A property of a Glyphs 3 font, in the default language or English before any other.
fn property<'a>(root: &'a Plist, key: &str) -> Option<&'a str> {
    let p = root.arr("properties").iter().find(|p| p.str("key") == Some(key))?;
    let values = p.arr("values");
    let best = ["dflt", "ENG"].iter().find_map(|l| values.iter().find(|v| v.str("language") == Some(l))).or(values.first());
    p.str("value").or(best.and_then(|v| v.str("value")))
}

/// Designer, copyright, licence, vendor and the like: properties in format 3, keys of the font or
/// custom parameters in format 2.
fn read_info(root: &Plist, project: &mut FontProject) {
    let text = |new: &str, old: &str, ufo: &str| property(root, new).or_else(|| root.str(old)).or_else(|| [old, ufo].iter().find_map(|k| parameter(root, k)?.as_str())).unwrap_or("").to_string();
    project.designer = text("designers", "designer", "openTypeNameDesigner");
    for f in crate::font_info::FIELDS {
        project.info.set_name(f.name_id, &text(f.glyphs, f.glyphs2, f.ufo));
    }
    project.info.set_vendor(&text("vendorID", "vendorID", "openTypeOS2VendorID"));
    let either = |a: &str, b: &str| parameter(root, a).or_else(|| parameter(root, b));
    project.info.fs_type = either("fsType", "openTypeOS2Type").map(|v| match v {
        Plist::Arr(a) => crate::font_info::from_bits(a.iter().filter_map(|b| b.as_num())),
        _ => crate::font_info::from_bits(v.as_num()),
    });
    project.info.keep_names = parameter(root, "Don't use Production Names").is_some_and(|v| v.as_num() == Some(1.0));
    project.info.grid = crate::grid::from_glyphs(root);
    project.info.typo_metrics = parameter(root, "Use Typo Metrics").map(|v| v.as_num() == Some(1.0));
    project.info.wws = parameter(root, "Has WWS Names").is_some_and(|v| v.as_num() == Some(1.0));
    let class = |k: &str, ufo: &str, most: f32| either(k, ufo).and_then(|v| v.as_num()).filter(|v| (1.0..=most).contains(v)).map(|v| v as u16);
    project.info.weight_class = class("weightClass", "openTypeOS2WeightClass", 1000.0);
    project.info.width_class = class("widthClass", "openTypeOS2WidthClass", 9.0);
}

/// Font-wide custom parameters for [`read_info`].
fn info_parameters(project: &FontProject) -> Vec<String> {
    let info = &project.info;
    let mut out = Vec::new();
    let mut put = |k: &str, v: String| out.push(format!("{{\nname = {};\nvalue = {};\n}}", q(k), v));
    if let Some(on) = info.typo_metrics {
        put("Use Typo Metrics", (on as u8).to_string());
    }
    if info.keep_names {
        put("Don't use Production Names", "1".to_string());
    }
    if info.wws {
        put("Has WWS Names", "1".to_string());
    }
    if let Some(v) = info.fs_type {
        put("fsType", format!("(\n{}\n)", crate::font_info::bits(v).iter().map(|b| b.to_string()).collect::<Vec<_>>().join(",\n")));
    }
    // Where no axis tells them.
    let style = crate::ttf_compiler::Style::of(project, &project.default_master_name());
    let axis = |tag: &str| project.axes.iter().any(|a| a.tag == tag);
    if !axis("wght") && style.weight_class != 400 {
        put("weightClass", style.weight_class.to_string());
    }
    if !axis("wdth") && style.width_class != 5 {
        put("widthClass", style.width_class.to_string());
    }
    out
}

/// The `properties` list with the texts about the font.
fn properties_text(project: &FontProject) -> String {
    let mut all: Vec<(&str, String)> = crate::font_info::FIELDS.iter().filter_map(|f| Some((f.glyphs, project.info.names.get(&f.name_id)?.clone()))).collect();
    all.push(("designers", project.designer.trim().to_string()));
    all.push(("vendorID", project.info.vendor_id.clone()));
    all.extend(crate::font_info::version_more(&project.version).map(|v| ("versionString", v)));
    all.retain(|p| !p.1.is_empty());
    let one = |(k, v): &(&str, String)| {
        // Names with an s can be in many languages.
        let value = if k.ends_with('s') { format!("values = (\n{{\nlanguage = dflt;\nvalue = {};\n}}\n)", q(v)) } else { format!("value = {}", q(v)) };
        format!("{{\nkey = {};\n{};\n}}", k, value)
    };
    if all.is_empty() { String::new() } else { format!("properties = (\n{}\n);\n", all.iter().map(one).collect::<Vec<_>>().join(",\n")) }
}

/// Line metrics of a master as custom parameters.
fn line_parameters(project: &FontProject, m: &FontMetrics) -> String {
    let all = [
        ("typoAscender", Some(m.typo_ascender)),
        ("typoDescender", Some(m.typo_descender)),
        ("typoLineGap", Some(m.typo_line_gap)),
        ("hheaAscender", m.hhea_ascender),
        ("hheaDescender", m.hhea_descender),
        ("hheaLineGap", m.hhea_line_gap),
        ("winAscent", m.win_ascent),
        ("winDescent", m.win_descent),
        ("underlinePosition", project.underline.map(|u| u.0)),
        ("underlineThickness", project.underline.map(|u| u.1)),
    ];
    let all: Vec<String> = all.iter().filter_map(|(k, v)| Some(format!("{{\nname = {};\nvalue = {};\n}}", k, n((*v)?)))).collect();
    format!("customParameters = (\n{}\n);\n", all.join(",\n"))
}

/// Build a project from a parsed font dictionary (the root of a `.glyphs` file).
pub fn project_from_plist(root: &Plist) -> Result<FontProject, String> {
    if !matches!(root, Plist::Dict(_)) {
        return Err("Not a Glyphs file: the top level is not a dictionary".to_string());
    }
    let v3 = root.num(".formatVersion").unwrap_or(2.0) >= 3.0;
    let upm = root.num("unitsPerEm").unwrap_or(1000.0);
    let mut project = FontProject::new(root.str("familyName").or_else(|| root.str("familyNames")).unwrap_or("Imported Glyphs"));
    project.font_guides.clear();
    read_info(root, &mut project);
    project.glyphs.clear();
    project.masters.clear();
    project.axes.clear();
    if let (Some(major), minor) = (root.num("versionMajor"), root.num("versionMinor").unwrap_or(0.0)) {
        // A longer version text counts when it says more than the two numbers.
        let long = property(root, "versionString").or(parameter(root, "versionString").and_then(|v| v.as_str())).map(crate::font_info::version_text);
        project.version = long.unwrap_or_else(|| crate::font_info::version_from(major.max(0.0) as u32, minor.max(0.0) as u32));
    }

    // Axes: declared in format 3, implied by the master values in format 2.
    let mut axes: Vec<(String, String)> = root
        .arr("axes")
        .iter()
        .map(|a| {
            let name = a.str("name").unwrap_or("Axis").to_string();
            let tag = a.str("tag").map(|t| t.to_string()).unwrap_or_else(|| name.chars().take(4).collect::<String>().to_lowercase());
            (tag, name)
        })
        .collect();
    let masters_src = root.arr("fontMaster");
    if masters_src.is_empty() {
        return Err("This Glyphs file has no masters".to_string());
    }
    let v2_values = |m: &Plist| [m.num("weightValue").unwrap_or(100.0), m.num("widthValue").unwrap_or(100.0), m.num("customValue").unwrap_or(0.0)];
    if !v3 && axes.is_empty() {
        for (i, (tag, name)) in [("wght", "Weight"), ("wdth", "Width"), ("XXXX", "Custom")].iter().enumerate() {
            let vals: Vec<f32> = masters_src.iter().map(|m| v2_values(m)[i]).collect();
            if vals.iter().any(|v| (v - vals[0]).abs() > 0.01) {
                axes.push((tag.to_string(), name.to_string()));
            }
        }
    }
    let metric_types: Vec<String> = root.arr("metrics").iter().map(|m| m.str("type").unwrap_or("").to_string()).collect();

    let mut ids: Vec<(String, String)> = Vec::new(); // (master id, master name)
    for m in masters_src {
        let id = m.str("id").unwrap_or("").to_string();
        let mut name = m.str("name").map(|s| s.to_string()).unwrap_or_else(|| {
            let parts: Vec<&str> = ["weight", "width", "custom"].iter().filter_map(|k| m.str(k)).filter(|s| *s != "Regular").collect();
            if parts.is_empty() { "Regular".to_string() } else { parts.join(" ") }
        });
        while ids.iter().any(|(_, n)| *n == name) {
            name.push_str(" 2");
        }
        let metric = |kind: &str, old_key: &str, default: f32| -> f32 {
            metric_types
                .iter()
                .position(|t| t == kind)
                .and_then(|i| m.arr("metricValues").get(i))
                // A value without a position is at zero.
                .map(|v| v.num("pos").unwrap_or(0.0))
                .or_else(|| m.num(old_key))
                .unwrap_or(default)
        };
        let (asc, desc) = (metric("ascender", "ascender", (upm * 0.8).round()), metric("descender", "descender", -(upm * 0.2).round()));
        // Line metrics of the master, or of the whole font.
        let line = |k: &str| parameter(m, k).or_else(|| parameter(root, k)).and_then(|v| v.as_num()).filter(|v| v.is_finite());
        if ids.is_empty() || name == "Regular" {
            project.underline = line("underlinePosition").zip(line("underlineThickness")).or(project.underline);
        }
        let metrics = FontMetrics {
            upm,
            ascender: asc,
            descender: desc,
            cap_height: metric("cap height", "capHeight", (upm * 0.7).round()),
            x_height: metric("x-height", "xHeight", (upm * 0.5).round()),
            italic_angle: metric("italic angle", "italicAngle", 0.0),
            typo_ascender: line("typoAscender").unwrap_or(asc),
            typo_descender: line("typoDescender").unwrap_or(desc),
            typo_line_gap: line("typoLineGap").unwrap_or(0.0),
            hhea_ascender: line("hheaAscender"),
            hhea_descender: line("hheaDescender"),
            hhea_line_gap: line("hheaLineGap"),
            win_ascent: line("winAscent"),
            win_descent: line("winDescent"),
        };
        let values: Vec<f32> = if v3 || !m.arr("axesValues").is_empty() {
            m.arr("axesValues").iter().filter_map(|v| v.as_num()).collect()
        } else {
            let all = v2_values(m);
            axes.iter().map(|(tag, _)| all[match tag.as_str() { "wght" => 0, "wdth" => 1, _ => 2 }]).collect()
        };
        let mut location: BTreeMap<String, f32> = axes.iter().enumerate().map(|(i, (tag, _))| (tag.clone(), values.get(i).copied().unwrap_or(0.0))).collect();
        if axes.is_empty() {
            location.insert("wght".to_string(), project.info.weight_class.map_or(400.0, f32::from));
        }
        let hinting = master_hinting(root, m);
        if !hinting.is_empty() {
            project.hinting.insert(name.clone(), hinting);
        }
        project.font_guides.extend(crate::guides::from_glyphs(m).into_iter().map(|g| crate::model::Guide { is_font_guide: true, master: Some(name.clone()), ..g }));
        project.masters.push(MasterDef { name: name.clone(), location, metrics, partial: false });
        ids.push((id, name));
    }
    crate::guides::join_masters(&mut project);
    // The default sits on the master called Regular, or the first one.
    let origin = project.masters.iter().position(|m| m.name == "Regular").unwrap_or(0);
    for (tag, name) in &axes {
        let vals: Vec<f32> = project.masters.iter().map(|m| m.location[tag]).collect();
        let (min, max) = (vals.iter().copied().fold(f32::MAX, f32::min), vals.iter().copied().fold(f32::MIN, f32::max));
        if max > min {
            project.axes.push(DesignAxis { tag: tag.clone(), name: name.clone(), min, default: vals[origin], max });
        }
    }

    // Vertical text: set for the font, or for its masters, of which the first counts.
    let set = |at: &Plist, k: &str| {
        let names = [format!("vheaVert{k}"), format!("vheaVertTypo{k}"), format!("openTypeVheaVertTypo{k}")];
        at.arr("customParameters").iter().find(|p| p.str("name").is_some_and(|n| names.iter().any(|x| x == n))).and_then(|p| p.num("value"))
    };
    let first = masters_src.get(origin);
    project.vhea = FontProject::vhea_from(upm, ["Ascender", "Descender", "LineGap"].map(|k| first.and_then(|m| set(m, k)).or_else(|| set(root, k))));

    // Masters are placed in design values; "Axis Mappings" lists user = design per axis.
    let mappings = root.arr("customParameters").iter().find(|p| p.str("name") == Some("Axis Mappings")).and_then(|p| p.get("value"));
    let mut design_to_user: BTreeMap<String, Vec<(f32, f32)>> = BTreeMap::new();
    for a in &mut project.axes {
        let Some(Plist::Dict(pairs)) = mappings.and_then(|m| m.get(&a.tag)) else { continue };
        let mut m: Vec<(f32, f32)> = pairs.iter().filter_map(|(u, d)| Some((u.parse().ok()?, d.as_num()?))).collect();
        if m.len() < 2 {
            continue;
        }
        m.sort_by(|a, b| a.0.total_cmp(&b.0));
        let user = |v: f32| (crate::designspace_io::mapped(&m, v, true) * 1000.0).round() / 1000.0;
        (a.min, a.default, a.max) = (user(a.min), user(a.default), user(a.max));
        for master in &mut project.masters {
            if let Some(v) = master.location.get_mut(&a.tag) {
                *v = user(*v);
            }
        }
        if let Some(map) = crate::designspace_io::axis_map(a, &m) {
            project.axis_maps.insert(a.tag.clone(), map);
        }
        design_to_user.insert(a.tag.clone(), m);
    }

    // Glyphs
    let mut left_groups: BTreeMap<String, Vec<String>> = BTreeMap::new(); // glyph's right side: first of a pair
    let mut right_groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let tags: Vec<String> = axes.iter().map(|a| a.0.clone()).collect();
    let spans = project.axes.clone();
    let mut brackets: Vec<(String, Brackets)> = Vec::new();
    for g in root.arr("glyphs") {
        let Some(name) = g.str("glyphname") else { continue };
        let mut unis: Vec<u32> = match g.get("unicode") {
            Some(Plist::Arr(a)) => a.iter().filter_map(|v| v.as_str()).filter_map(|s| if v3 { s.parse().ok() } else { u32::from_str_radix(s, 16).ok() }).collect(),
            Some(Plist::Str(s)) => s.split(',').filter_map(|t| if v3 { t.trim().parse().ok() } else { u32::from_str_radix(t.trim(), 16).ok() }).collect(),
            _ => Vec::new(),
        };
        unis.dedup();
        let mut glyph = Glyph::new(name, unis.first().copied());
        glyph.meta.source_name = name.to_string();
        glyph.meta.skip_export = g.str("export") == Some("0");
        glyph.meta.production = g.str("production").unwrap_or("").to_string();
        glyph.extra_unicodes = unis.iter().skip(1).copied().collect();
        glyph.links.keys = metric_keys(g);
        glyph.links.recipe = g.get("userData").and_then(|u| u.str(RECIPE)).map(String::from);
        glyph.tt_commands = crate::tt_commands::Commands::from_text(g.get("userData").and_then(|u| u.str(TT_COMMANDS)).unwrap_or(""));
        glyph.snapshots = crate::project_io::snapshots_from_text(name, g.get("userData").and_then(|u| u.str(crate::project_io::SNAPSHOTS)).unwrap_or(""), &mut project.notes);
        glyph.tags = g.arr("tags").iter().filter_map(|t| t.as_str().map(String::from)).collect();
        let own = |links: &mut crate::links::Links, l: &Plist, master: &str| {
            let keys = metric_keys(l);
            if keys.iter().any(Option::is_some) {
                links.own.insert(master.to_string(), keys);
            }
        };
        glyph.smart = smart_axes(g, &ids[origin].0);
        let mut elsewhere = 0;
        let mut swaps = Brackets::new();
        let rules = |l: &Plist| bracket_ranges(l, &tags, &spans, &design_to_user, v3);
        // A master layer may itself be for a range only; the usual drawing is then a layer without limits.
        let mut turned: BTreeMap<&str, &str> = BTreeMap::new();
        for (id, _) in &ids {
            let mut blank = g.arr("layers").iter().filter(|l| l.str("associatedMasterId") == Some(id) && l.str("layerId") != Some(id) && rules(l).is_some_and(|r| r.is_empty())).filter_map(|l| l.str("layerId"));
            let limited = g.arr("layers").iter().any(|l| l.str("layerId") == Some(id) && rules(l).is_some_and(|r| !r.is_empty()));
            if let (true, Some(b), None) = (limited, blank.next(), blank.next()) {
                turned.insert(b, id.as_str());
                turned.insert(id.as_str(), b);
            }
        }
        for l in g.arr("layers") {
            // Backup and colour layers carry an associatedMasterId: they are not masters.
            let Some(lid) = l.str("layerId") else { continue };
            let usual = turned.get(lid).copied().unwrap_or(lid);
            let of = if turned.contains_key(lid) && usual != lid && !ids.iter().any(|i| i.0 == usual) { Some(lid) } else { l.str("associatedMasterId") };
            if let (false, Some((_, mname)), Some(ranges)) = (ids.iter().any(|(id, _)| id == usual), ids.iter().find(|(id, _)| of == Some(id)), rules(l).filter(|r| !r.is_empty())) {
                let from = l.get("userData").and_then(|u| u.str(SWAP)).map(String::from);
                let drawn = (mname.clone(), layer_from(l, mname), from);
                match swaps.iter_mut().find(|s| s.0 == ranges) {
                    Some(s) if s.1.iter().any(|d| d.0 == drawn.0) => {}
                    Some(s) => s.1.push(drawn),
                    None => swaps.push((ranges, vec![drawn])),
                }
                continue;
            }
            let lid = usual;
            // Drawn at an end of the glyph's own axes.
            if let Some(at) = poles(g, l, &glyph.smart).filter(|at| *at != glyph.smart.default_place()) {
                let of = ids.iter().find(|(id, _)| Some(id.as_str()) == l.str("associatedMasterId") || id == lid).filter(|i| i.0 != lid && brace_place(l).is_none());
                match of.map(|(_, m)| (m, glyph.smart.key(m, &at))) {
                    Some((_, key)) if glyph.layers.contains_key(&key) => {}
                    Some((_, key)) => {
                        glyph.layers.insert(key.clone(), layer_from(l, &key));
                        glyph.smart.places.insert(key, at);
                    }
                    None => elsewhere += 1,
                }
                if !ids.iter().any(|i| i.0 == lid) {
                    continue;
                }
            }
            if let Some((_, mname)) = ids.iter().find(|(id, _)| id == lid) {
                let mut layer = layer_from(l, mname);
                layer.vertical = project.masters.iter().find(|m| m.name == *mname).and_then(|m| vertical_from(l, &m.metrics));
                own(&mut glyph.links, l, mname);
                glyph.layers.insert(mname.clone(), layer);
            } else if let Some(at) = brace_place(l).filter(|_| l.str("associatedMasterId").is_some()) {
                // A brace layer is a drawing at a place of its own: a master for a few glyphs.
                let location: BTreeMap<String, f32> = axes
                    .iter()
                    .enumerate()
                    .map(|(i, (tag, _))| {
                        let v = at.get(i).copied().unwrap_or_else(|| project.axes.iter().find(|a| a.tag == *tag).map_or(0.0, |a| crate::designspace_io::bend(&project, a, a.default)));
                        (tag.clone(), design_to_user.get(tag).map_or(v, |m| (crate::designspace_io::mapped(m, v, true) * 1000.0).round() / 1000.0))
                    })
                    .collect();
                let there = |m: &&MasterDef| project.axes.iter().all(|a| (m.location.get(&a.tag).copied().unwrap_or(a.default) - location[&a.tag]).abs() < 0.01);
                let mname = match project.masters.iter().find(there) {
                    Some(m) => m.name.clone(),
                    None => {
                        let m = MasterDef { name: format!("{{{}}}", at.iter().map(|v| n(*v)).collect::<Vec<_>>().join(", ")), location, metrics: project.masters[origin].metrics.clone(), partial: true };
                        project.masters.push(m.clone());
                        m.name
                    }
                };
                let mut layer = layer_from(l, &mname);
                layer.vertical = project.masters.iter().find(|m| m.name == mname).and_then(|m| vertical_from(l, &m.metrics));
                if !glyph.layers.contains_key(&mname) {
                    own(&mut glyph.links, l, &mname);
                }
                glyph.layers.entry(mname).or_insert(layer);
            }
        }
        if let Some(k) = g.str("kernRight").or_else(|| g.str("rightKerningGroup")) {
            left_groups.entry(k.to_string()).or_default().push(name.to_string());
        }
        if let Some(k) = g.str("kernLeft").or_else(|| g.str("leftKerningGroup")) {
            right_groups.entry(k.to_string()).or_default().push(name.to_string());
        }
        if elsewhere > 0 {
            project.notes.push(format!("{}: {} smart layer(s) are between the masters, or the masters are at other ends of its axes: not used as such", name, elsewhere));
        }
        if !swaps.is_empty() {
            brackets.push((name.to_string(), swaps));
        }
        glyph.settle_vertical(&project.masters, &ids[origin].1);
        project.glyph_order.push(name.to_string());
        project.glyphs.insert(name.to_string(), glyph);
    }
    brackets.into_iter().for_each(|(name, found)| add_brackets(&mut project, &name, found));
    crate::smart::fill_all(&mut project);

    // Named instances, placed in design values.
    let mut off = 0;
    for i in root.arr("instances").iter().filter(|i| i.str("type") != Some("variable") && !project.axes.is_empty()) {
        if i.str("exports") == Some("0") || i.str("active") == Some("0") {
            off += 1;
            continue;
        }
        let old = |new: &str, old: &str, usual: f32| i.num(new).or_else(|| i.num(old)).unwrap_or(usual);
        let implied = [old("interpolationWeight", "weightValue", 100.0), old("interpolationWidth", "widthValue", 100.0), old("interpolationCustom", "customValue", 0.0)];
        let values = i.arr("axesValues");
        let at = project.axes.iter().map(|a| {
            let k = tags.iter().position(|t| *t == a.tag).unwrap_or(0);
            let implied = implied[match a.tag.as_str() { "wght" => 0, "wdth" => 1, _ => 2 }];
            let v = if v3 || !values.is_empty() { values.get(k).and_then(|v| v.as_num()).unwrap_or(0.0) } else { implied };
            (a.tag.clone(), design_to_user.get(&a.tag).map_or(v, |m| (crate::designspace_io::mapped(m, v, true) * 1000.0).round() / 1000.0))
        });
        project.instances.push((i.str("name").unwrap_or("Regular").to_string(), at.collect()));
    }
    if off > 0 {
        project.notes.push(format!("{} instance(s) that are switched off were left out", off));
    }

    crate::source_colors::read_glyphs(root, &mut project, &ids, origin);

    // Kerning groups become classes; a right-side group with other members is kept as `X.kern2`.
    let mut right_name: BTreeMap<String, String> = BTreeMap::new();
    for (k, members) in &left_groups {
        project.kerning_classes.insert(k.clone(), members.clone());
    }
    for (k, members) in &right_groups {
        let class = match project.kerning_classes.get(k) {
            Some(existing) if existing != members => format!("{}.kern2", k),
            _ => k.clone(),
        };
        project.kerning_classes.insert(class.clone(), members.clone());
        right_name.insert(k.clone(), class);
    }
    let kerning = root.get("kerningLTR").or_else(|| root.get("kerning"));
    let master_kerning = kerning.and_then(|k| k.get(&ids[origin].0).or_else(|| match k {
        Plist::Dict(d) => d.first().map(|(_, v)| v),
        _ => None,
    }));
    let read = |firsts: &Plist| -> BTreeMap<(String, String), i32> {
        let mut out = BTreeMap::new();
        let Plist::Dict(firsts) = firsts else { return out };
        for (first, seconds) in firsts {
            let Plist::Dict(seconds) = seconds else { continue };
            let l = match first.strip_prefix("@MMK_L_") {
                Some(k) => format!("@{}", k),
                None => first.clone(),
            };
            for (second, value) in seconds {
                let r = match second.strip_prefix("@MMK_R_") {
                    Some(k) => format!("@{}", right_name.get(k).map(|s| s.as_str()).unwrap_or(k)),
                    None => second.clone(),
                };
                if let Some(v) = value.as_num() {
                    out.insert((l.clone(), r), v.round() as i32);
                }
            }
        }
        out
    };
    if let Some(k) = master_kerning {
        project.kerning_pairs = read(k);
        for (_, (id, name)) in ids.iter().enumerate().filter(|(i, _)| *i != origin) {
            // A master that is not listed has no kerning of its own to say so: it follows.
            if let Some(k) = kerning.and_then(|all| all.get(id)) {
                project.add_master_kerning(name, &read(k));
            }
        }
    }

    // Feature code, put back together as one feature file.
    let mut fea = String::new();
    for c in root.arr("classes") {
        if let (Some(n), Some(code)) = (c.str("name"), c.str("code")) {
            fea.push_str(&format!("@{} = [{}];\n", n, code.split_whitespace().collect::<Vec<_>>().join(" ")));
        }
    }
    for p in root.arr("featurePrefixes") {
        if let Some(code) = p.str("code") {
            fea.push_str(code.trim_end());
            fea.push('\n');
        }
    }
    for f in root.arr("features") {
        if let (Some(tag), Some(code)) = (f.str("tag").or_else(|| f.str("name")), f.str("code")) {
            fea.push_str(&format!("feature {} {{\n{}\n}} {};\n", tag, code.trim_end(), tag));
        }
    }
    project.opentype_fea = fea;
    let own = |k: &str| root.get("userData").and_then(|u| u.str(k)).unwrap_or("");
    project.filters = crate::filters::from_text(own(crate::filters::FILTERS));
    project.profiles = crate::export::from_text(own(crate::export::PROFILES), &mut project.notes);
    let ids = ids.into_iter().map(|(id, name)| (name, id)).collect();
    project.info.glyphs = Some(std::sync::Arc::new(crate::glyphs_keep::Source { text: String::new(), ids }));
    Ok(project)
}

/// Import a single-file `.glyphs` source.
pub fn import_glyphs_text(src: &str) -> Result<FontProject, String> {
    let mut project = project_from_plist(&parse_plist(src)?)?;
    if let Some(source) = &mut project.info.glyphs {
        std::sync::Arc::make_mut(source).text = src.to_string();
    }
    Ok(project)
}

pub fn import_glyphs_file(path: &Path) -> Result<FontProject, String> {
    let src = fs::read_to_string(path).map_err(|e| format!("read {}: {}", path.display(), e))?;
    import_glyphs_text(&src)
}

/// Import a `.glyphspackage` folder: `fontinfo.plist`, `order.plist` and one file per glyph.
pub fn import_glyphspackage(dir: &Path) -> Result<FontProject, String> {
    let glyphs_dir = dir.join("glyphs");
    if !glyphs_dir.is_dir() {
        return Err(format!("Invalid .glyphspackage: missing glyphs/ in {:?}", dir));
    }
    let info = fs::read_to_string(dir.join("fontinfo.plist")).map_err(|e| format!("read fontinfo.plist: {}", e))?;
    let Plist::Dict(mut root) = parse_plist_keeping(&info)? else {
        return Err("fontinfo.plist is not a dictionary".to_string());
    };
    let mut glyphs: Vec<Plist> = Vec::new();
    let mut files: Vec<_> = fs::read_dir(&glyphs_dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e == "glyph"));
    files.sort();
    for path in &files {
        let txt = fs::read_to_string(path).map_err(|e| e.to_string())?;
        glyphs.push(parse_plist_keeping(&txt).map_err(|e| format!("{}: {}", path.display(), e))?);
    }
    if let Ok(Plist::Arr(order)) = fs::read_to_string(dir.join("order.plist")).map_err(|e| e.to_string()).and_then(|t| parse_plist(&t)) {
        let pos: BTreeMap<&str, usize> = order.iter().enumerate().filter_map(|(i, n)| Some((n.as_str()?, i))).collect();
        glyphs.sort_by_key(|g| g.str("glyphname").and_then(|n| pos.get(n.trim_start_matches(QUOTED)).copied()).unwrap_or(usize::MAX));
    }
    root.push(("glyphs".to_string(), Plist::Arr(glyphs)));
    let mut project = import_glyphs_text(&crate::glyphs_keep::plist_text(&Plist::Dict(root)))?;
    project.read_files = files.iter().filter_map(|f| fs::canonicalize(f).ok()).collect();
    Ok(project)
}

// =============================================================================
// Writing (format 3)
// =============================================================================

pub(crate) fn q(s: &str) -> String {
    let plain = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') && !s.chars().next().unwrap().is_ascii_digit();
    if plain {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
    }
}

pub(crate) fn n(v: f32) -> String {
    if (v - v.round()).abs() < 0.0005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{:.3}", v)
    }
}

/// Axis values of a brace layer: `attr.coordinates`, or `{550, 100}` in its name.
fn brace_place(l: &Plist) -> Option<Vec<f32>> {
    let c = l.get("attr").map(|a| a.arr("coordinates")).unwrap_or_default();
    if !c.is_empty() {
        return Some(c.iter().filter_map(|v| v.as_num()).collect());
    }
    let name = l.str("name")?;
    let inside = name.split_once('{')?.1.split_once('}')?.0;
    inside.split(',').map(|v| v.trim().parse().ok().filter(|v: &f32| v.is_finite())).collect()
}

/// Where a master sits, in design values.
fn design_place(project: &FontProject, m: &MasterDef) -> Vec<String> {
    project.axes.iter().map(|a| n(crate::designspace_io::bend(project, a, m.location.get(&a.tag).copied().unwrap_or(a.default)))).collect()
}

/// The name of a brace layer.
pub(crate) fn brace_name(project: &FontProject, m: &MasterDef) -> String {
    format!("{{{}}}", design_place(project, m).join(", "))
}

fn master_ids(project: &FontProject) -> Vec<(String, String)> {
    // Masters read from a file keep their ids.
    let read = project.info.glyphs.as_ref().map_or(&[][..], |s| &s.ids);
    let mut free = (1..).map(|i| format!("m{:02}", i)).filter(|id| !read.iter().any(|r| r.1 == *id));
    project.masters.iter().map(|m| (read.iter().find(|r| r.0 == m.name).map(|r| r.1.clone()).or_else(|| free.next()).unwrap_or_default(), m.name.clone())).collect()
}

/// A layer of an older file, written as a layer of format 3.
pub(crate) fn rewrite_layer(project: &FontProject, l: &Plist) -> Option<Plist> {
    let of = l.str("associatedMasterId")?;
    let (_, master) = master_ids(project).into_iter().find(|i| i.0 == of)?;
    let layer = layer_from(l, &master);
    let text = format!(
        "{{\nassociatedMasterId = {};\nlayerId = {};\nname = {};\nshapes = (\n{});\nwidth = {};\n}}",
        q(of), q(l.str("layerId")?), q(l.str("name").unwrap_or("")), shapes_text(project, &layer, &master), n(layer.advance_width)
    );
    parse_plist_keeping(&text).ok()
}

/// One path of a layer with its attributes.
pub(crate) fn path_text(c: &Contour, attr: &str) -> String {
    let len = c.nodes.len();
    let mut items: Vec<String> = (0..len)
        .map(|i| {
            let nd = &c.nodes[i];
            let t = if !nd.is_on_curve() {
                "o".to_string()
            } else {
                let base = match c.nodes[(i + len - 1) % len].kind {
                    NodeKind::OffCurveCubic => "c",
                    NodeKind::OffCurveQuad => "q",
                    _ => "l",
                };
                format!("{}{}", base, if nd.kind == NodeKind::Corner { "" } else { "s" })
            };
            format!("({},{},{})", n(nd.pt.x), n(nd.pt.y), t)
        })
        .collect();
    // The start point of a closed path is written last.
    if c.closed && c.nodes[0].is_on_curve() {
        items.rotate_left(1);
    }
    let attr = if attr.is_empty() { String::new() } else { format!("attr = {{\n{}}};\n", attr) };
    format!("{{\n{}closed = {};\nnodes = (\n{}\n);\n}},\n", attr, if c.closed { 1 } else { 0 }, items.join(",\n"))
}

/// The outlines and components of a layer.
fn shapes_text(project: &FontProject, layer: &GlyphLayer, master: &str) -> String {
    let mut s = String::new();
    for e in layer.elements.iter().filter(|e| e.visible) {
        let part = e.component_ref.as_ref().and_then(|r| project.glyphs.get(r));
        // Values on the axes of its glyph.
        let piece = part.filter(|g| !e.location.is_empty() && crate::smart::fits_glyphs(project, g) && e.location.keys().all(|n| g.smart.axes.iter().any(|a| a.name == *n)));
        // A component placed elsewhere on the axes is written as its outline.
        if !e.location.is_empty() && piece.is_none() {
            let alone = crate::effects::drawn(&GlyphLayer { elements: vec![e.clone()], ..layer.clone() });
            for c in crate::ttf_compiler::resolved_layer_contours(project, &alone, master, 0).iter().filter(|c| !c.nodes.is_empty()) {
                s.push_str(&path_text(c, ""));
            }
            continue;
        }
        if let Some(target) = &e.component_ref {
            s.push_str("{\n");
            if piece.is_some() {
                s.push_str(&format!("piece = {{\n{}}};\n", e.location.iter().map(|(a, v)| format!("{} = {};\n", q(a), n(*v))).collect::<String>()));
            }
            s.push_str(&format!("pos = ({},{});\nref = {};\n", n(e.offset.x), n(e.offset.y), q(target)));
            if (e.scale.x - 1.0).abs() > 1e-4 || (e.scale.y - 1.0).abs() > 1e-4 {
                s.push_str(&format!("scale = ({},{});\n", n(e.scale.x), n(e.scale.y)));
            }
            if e.free {
                s.push_str("alignment = -1;\n");
            }
            s.push_str("},\n");
        }
        // Also what an older project kept in a component element.
        e.contours.iter().filter(|c| !c.nodes.is_empty()).for_each(|c| s.push_str(&path_text(c, "")));
    }
    s
}

/// Key in the `userData` of a bracket layer: the glyph it takes its shape from.
const SWAP: &str = "glyphforge.swap";

/// The bracket layers of a glyph, in every full master.
fn bracket_text(project: &FontProject, name: &str, glyph: &Glyph, ids: &[(String, String)]) -> String {
    let home = project.default_master_name();
    let mut s = String::new();
    for (i, usual) in glyph.layers.get(&home).into_iter().flat_map(|l| &l.bracket_layers).enumerate() {
        let ranges = usual.ranges();
        // One rule for each axis of the font; an end of the axis is no limit.
        let rules: String = project
            .axes
            .iter()
            .map(|a| {
                let end = |k: &str, v: f32, open: bool| if open { String::new() } else { format!("{} = {};\n", k, n(crate::designspace_io::bend(project, a, v))) };
                let (lo, hi) = ranges.iter().find(|r| r.0 == a.tag).map_or((a.min, a.max), |r| (r.1, r.2));
                format!("{{\n{}{}}},\n", end("max", hi, hi >= a.max), end("min", lo, lo <= a.min))
            })
            .collect();
        for ((id, mname), m) in ids.iter().zip(&project.masters).filter(|(_, m)| !m.partial) {
            let own = glyph.layers.get(mname);
            let b = own.and_then(|l| l.bracket_layers.get(i)).unwrap_or(usual);
            let layer = GlyphLayer::new(mname.clone(), b.advance_width, b.elements.clone());
            let anchors: String = own.into_iter().flat_map(|l| &l.anchors).map(|a| format!("{{\nname = {};\npos = ({},{});\n}},\n", q(&a.name), n(a.pt.x), n(a.pt.y))).collect();
            s.push_str(&format!(
                "{{\n{}associatedMasterId = {};\nattr = {{\naxisRules = (\n{});\n}};\nlayerId = {};\nname = {};\nshapes = (\n{});\nuserData = {{\n{} = {};\n}};\nwidth = {};\n}},\n",
                if anchors.is_empty() { anchors } else { format!("anchors = (\n{});\n", anchors) },
                q(id), rules, q(&format!("{}.{}.bracket{}", id, name, i + 1)), q(&format!("{} []", b.name)), shapes_text(project, &layer, &m.name), SWAP, q(&b.name), n(b.advance_width)
            ));
        }
    }
    s
}

/// The ranges by axis tag in which a bracket layer is used, in user values. `None` for other layers;
/// an empty list for one without limits.
fn bracket_ranges(l: &Plist, axes: &[String], spans: &[DesignAxis], maps: &BTreeMap<String, Vec<(f32, f32)>>, v3: bool) -> Option<Vec<(String, f32, f32)>> {
    let mut rules: Vec<(Option<f32>, Option<f32>)> = l.get("attr").map(|a| a.arr("axisRules")).unwrap_or_default().iter().map(|r| (r.num("min"), r.num("max"))).collect();
    if !v3 && rules.is_empty() {
        // Format 2 names them `Bold [600]`, from 600 on, or `Bold ]600]`, up to 600; first axis only.
        let name = l.str("name")?.trim_end().strip_suffix(']')?;
        let (at, value) = name.rfind(['[', ']']).and_then(|i| Some((i, name[i + 1..].trim().parse::<f32>().ok()?)))?;
        rules.push(if name[at..].starts_with('[') { (Some(value), None) } else { (None, Some(value)) });
    }
    if rules.is_empty() {
        return None;
    }
    let user = |tag: &String, v: f32| maps.get(tag).map_or(v, |m| (crate::designspace_io::mapped(m, v, true) * 1000.0).round() / 1000.0);
    let limits = axes.iter().zip(rules).filter(|(_, r)| r.0.is_some() || r.1.is_some());
    Some(limits.map(|(tag, (lo, hi))| {
        let end = |k: fn(&DesignAxis) -> f32| spans.iter().find(|a| a.tag == *tag).map_or(0.0, k);
        (tag.clone(), lo.map_or(end(|a| a.min), |v| user(tag, v)), hi.map_or(end(|a| a.max), |v| user(tag, v)))
    }).collect())
}

/// Bracket layers as read: their ranges, then master, drawing and source glyph of each.
type Brackets = Vec<(Vec<(String, f32, f32)>, Vec<(String, GlyphLayer, Option<String>)>)>;

/// Put the bracket layers of a glyph into the layers of its masters. Every master gets as many;
/// one that has no drawing for a range keeps its usual one there.
fn add_brackets(project: &mut FontProject, name: &str, mut found: Brackets) {
    // Glyphs takes the nearest limit: `[300]` ends where `[600]` starts.
    if found.iter().all(|f| f.1.iter().all(|d| d.2.is_none())) {
        let all: Vec<_> = found.iter().map(|f| f.0.clone()).collect();
        for (ranges, _) in &mut found {
            let [(tag, lo, hi)] = &mut ranges[..] else { continue };
            let (from, to) = (*lo, *hi);
            for o in all.iter().filter_map(|o| if let [o] = &o[..] { Some(o) } else { None }).filter(|o| o.0 == *tag) {
                if o.1 > from && o.1 < to && o.2 >= to {
                    *hi = hi.min(o.1);
                } else if o.2 < to && o.2 > from && o.1 <= from {
                    *lo = lo.max(o.2);
                }
            }
        }
        // The first swap wins where two meet: that is the one starting there.
        found.sort_by(|a, b| b.0[0].1.total_cmp(&a.0[0].1));
    }
    for (i, (ranges, layers)) in found.into_iter().enumerate() {
        // The shape of a glyph of the font: then the masters for a few glyphs have it too.
        let from = layers.first().and_then(|l| l.2.clone()).unwrap_or_else(|| format!("{}.bracket{}", name, i + 1));
        let shape = |l: &GlyphLayer| (l.advance_width, l.elements.iter().map(|e| (e.component_ref.clone(), e.offset, e.scale, e.contours.clone())).collect::<Vec<_>>());
        let same = project.glyphs.get(&from).is_some_and(|g| layers.iter().all(|(m, l, _)| g.layers.get(m).is_some_and(|s| shape(s) == shape(l))));
        if same && crate::actions::add_swap(project, name, &ranges, &from).is_ok() {
            continue;
        }
        let [(tag, lo, hi), more @ ..] = &ranges[..] else { continue };
        let partial: Vec<String> = project.masters.iter().filter(|m| m.partial).map(|m| m.name.clone()).collect();
        let Some(g) = project.glyphs.get_mut(name) else { return };
        for (m, l) in g.layers.iter_mut().filter(|(m, _)| !partial.contains(m)) {
            let drawn = layers.iter().find(|d| d.0 == *m).map_or((l.advance_width, &l.elements), |d| (d.1.advance_width, &d.1.elements));
            let new = crate::model::BracketLayer { name: from.clone(), axis_tag: tag.clone(), min_value: *lo, max_value: *hi, more: more.to_vec(), elements: drawn.1.clone(), advance_width: drawn.0 };
            l.bracket_layers.push(new);
        }
    }
}

/// The axes of a smart glyph. Every one has two ends, and the default is the one where the
/// master is drawn.
fn smart_axes(g: &Plist, master: &str) -> Smart {
    let home = g.arr("layers").iter().find(|l| l.str("layerId") == Some(master));
    let axes = g.arr("partsSettings").iter().filter_map(|a| {
        let name = a.str("name")?.to_string();
        let (low, high) = (a.num("bottomValue").unwrap_or(0.0), a.num("topValue").unwrap_or(100.0));
        let default = if home.and_then(|l| pole(l, &name)) == Some(1) { low } else { high };
        Some(GlyphAxis { name, min: low.min(high), default, max: low.max(high) })
    });
    Smart { axes: axes.filter(|a| a.min < a.max).collect(), places: BTreeMap::new() }
}

/// Which end of an axis a layer is for: 1 the bottom, 2 the top.
fn pole(l: &Plist, axis: &str) -> Option<u8> {
    let of = l.get("partSelection").or_else(|| l.get("userData")?.get("PartSelection"))?;
    of.num(axis).map(|v| v as u8)
}

/// The place of a layer on the axes of its glyph; `None` when it says nothing of it.
fn poles(g: &Plist, l: &Plist, smart: &Smart) -> Option<Place> {
    let ends = |name: &str| g.arr("partsSettings").iter().find(|a| a.str("name") == Some(name)).map(|a| (a.num("bottomValue").unwrap_or(0.0), a.num("topValue").unwrap_or(100.0)));
    let given: Place = smart.axes.iter().filter_map(|a| Some((a.name.clone(), if pole(l, &a.name)? == 1 { ends(&a.name)?.0 } else { ends(&a.name)?.1 }))).collect();
    (!given.is_empty()).then(|| smart.full(&given))
}

/// Which end of every axis a place is at.
fn pole_text(smart: &Smart, at: &Place) -> String {
    let ends: String = smart.axes.iter().map(|a| format!("{} = {};\n", q(&a.name), if at[&a.name] == a.min { 1 } else { 2 })).collect();
    format!("partSelection = {{\n{}}};\n", ends)
}

fn glyph_text(project: &FontProject, name: &str, glyph: &Glyph, ids: &[(String, String)]) -> String {
    let mut s = format!("{{\nglyphname = {};\n", q(name));
    // A class used first in a pair names the glyph's right side, and the other way round.
    for (cname, members) in &project.kerning_classes {
        if !members.iter().any(|m| m == name) {
            continue;
        }
        let key = format!("@{}", cname);
        if project.kerning_pairs.keys().any(|(_, r)| *r == key) {
            s.push_str(&format!("kernLeft = {};\n", q(cname.trim_end_matches(".kern2"))));
        }
        if project.kerning_pairs.keys().any(|(l, _)| *l == key) {
            s.push_str(&format!("kernRight = {};\n", q(cname)));
        }
    }
    if glyph.meta.skip_export {
        s.push_str("export = 0;\n");
    }
    if !glyph.meta.production.is_empty() {
        s.push_str(&format!("production = {};\n", q(&glyph.meta.production)));
    }
    let rest = |layer: &GlyphLayer, m: &MasterDef| {
        let mut s = String::new();
        if !layer.anchors.is_empty() {
            s.push_str("anchors = (\n");
            for a in &layer.anchors {
                s.push_str(&format!("{{\nname = {};\npos = ({},{});\n}},\n", q(&a.name), n(a.pt.x), n(a.pt.y)));
            }
            s.push_str(");\n");
        }
        if !layer.sketch.is_empty() {
            let lines: String = layer.sketch.iter().filter(|s| !s.line.nodes.is_empty()).map(|s| path_text(&s.line, &if s.width > 0.0 { format!("strokeWidth = {};\n", n(s.width)) } else { String::new() })).collect();
            s.push_str(&format!("background = {{\nshapes = (\n{});\n}};\n", lines));
        }
        s.push_str(&crate::guides::glyphs_text(layer.guides.iter()));
        if !layer.hints.is_empty() {
            s.push_str(&format!("hints = (\n{});\n", layer.hints.iter().map(hint_text).collect::<String>()));
        }
        let own: String = [(crate::effects::KEY, crate::effects::layer_text(layer)), (crate::shapes::KEY, crate::shapes::file_text(layer))].iter().filter(|o| !o.1.is_empty()).map(|(k, v)| format!("{} = {};\n", q(k), q(v))).collect();
        if !own.is_empty() {
            s.push_str(&format!("userData = {{\n{}}};\n", own));
        }
        if let Some((height, origin)) = layer.vertical.or(glyph.vertical) {
            s.push_str(&format!("vertOrigin = {};\nvertWidth = {};\n", n(m.metrics.ascender - origin), n(height)));
        }
        s
    };
    let smart = crate::smart::fits_glyphs(project, glyph);
    s.push_str("layers = (\n");
    for ((id, mname), m) in ids.iter().zip(&project.masters) {
        // Every glyph needs a layer in every full master.
        let between = if m.partial || glyph.layers.is_empty() { None } else { crate::instances::shape_between(project, name, mname) };
        let Some(layer) = between.as_ref().or_else(|| glyph.layers.get(mname)) else { continue };
        s.push_str("{\n");
        if m.partial {
            let at = design_place(project, m);
            let home = project.default_master_name();
            let main = ids.iter().find(|i| i.1 == home).map_or("m01", |i| i.0.as_str());
            s.push_str(&format!("associatedMasterId = {};\nattr = {{\ncoordinates = (\n{}\n);\n}};\nname = {};\n", q(main), at.join(",\n"), q(&brace_name(project, m))));
        }
        s.push_str(&rest(layer, m));
        if smart && !m.partial {
            s.push_str(&pole_text(&glyph.smart, &glyph.smart.default_place()));
        }
        s.push_str(&format!("layerId = {};\nshapes = (\n", if m.partial { q(&format!("{}.{}", id, name)) } else { q(id) }));
        s.push_str(&shapes_text(project, layer, &m.name));
        s.push_str(&format!(");\n{}width = {};\n}},\n", glyph.links.own.get(mname).map_or(String::new(), metric_text), n(layer.advance_width)));
    }
    // Glyphs wants every drawing on the axes of the glyph in every master.
    let mut places: Vec<&Place> = Vec::new();
    glyph.smart.places.values().filter(|_| smart).for_each(|at| if !places.contains(&at) { places.push(at) });
    for (i, at) in places.into_iter().enumerate() {
        for ((id, mname), m) in ids.iter().zip(&project.masters).filter(|(_, m)| !m.partial) {
            let Some(layer) = crate::smart::shape_at(project, glyph, mname, &m.location, at) else { continue };
            s.push_str(&format!("{{\nassociatedMasterId = {};\nlayerId = {};\nname = {};\n{}{}shapes = (\n{});\nwidth = {};\n}},\n",
                q(id), q(&format!("{}.{}.smart{}", id, name, i + 1)), q(&crate::smart::place_text(at)), rest(&layer, m), pole_text(&glyph.smart, at), shapes_text(project, &layer, mname), n(layer.advance_width)));
        }
    }
    s.push_str(&bracket_text(project, name, glyph, ids));
    s.push_str(&crate::source_colors::glyphs_layers(project, name, ids));
    s.push_str(");\n");
    if smart {
        s.push_str(&format!("partsSettings = (\n{}\n);\n", glyph.smart.axes.iter().map(|a| format!("{{\nbottomValue = {};\nname = {};\ntopValue = {};\n}}", n(a.min), q(&a.name), n(a.max))).collect::<Vec<_>>().join(",\n")));
    }
    s.push_str(&metric_text(&glyph.links.keys));
    if !glyph.tags.is_empty() {
        s.push_str(&format!("tags = (\n{}\n);\n", glyph.tags.iter().map(|t| q(t)).collect::<Vec<_>>().join(",\n")));
    }
    let unis: Vec<u32> = glyph.unicode.into_iter().chain(glyph.extra_unicodes.iter().copied()).collect();
    match unis.as_slice() {
        [] => {}
        [one] => s.push_str(&format!("unicode = {};\n", one)),
        many => s.push_str(&format!("unicode = ({});\n", many.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(","))),
    }
    s.push_str(&crate::source_colors::glyphs_user_data(project, name));
    s.push_str("}");
    s
}

/// A stem, or a ghost for a single edge.
fn hint_text(h: &Hint) -> String {
    let (at, width, kind) = match h.edges() {
        (Some(lo), None) => (lo, 21.0, "BottomGhost"),
        (None, Some(hi)) => (hi, -20.0, "TopGhost"),
        _ => (h.position, h.width, "Stem"),
    };
    format!("{{\n{}place = ({},{});\ntype = {};\n}},\n", if h.is_vertical { "" } else { "horizontal = 1;\n" }, n(at), n(width), kind)
}

/// PostScript hints of a layer. Hints for TrueType have other types and are left out.
fn hint_from(h: &Plist, l: &Plist) -> Option<Hint> {
    let vertical = h.str("horizontal") != Some("1");
    let kind = h.str("type").unwrap_or("Stem");
    // Newer files point at nodes: path and node number.
    let node_at = |k: &str| {
        let (p, i) = pair(h.get(k))?;
        let paths: Vec<&Plist> = l.arr("shapes").iter().chain(l.arr("paths")).collect();
        let (x, y, ..) = node(paths.get(p as usize)?.arr("nodes").get(i as usize)?)?;
        Some(if vertical { x } else { y })
    };
    let (at, width) = match pair(h.get("place")) {
        Some(p) => p,
        None => {
            let a = node_at("origin")?;
            (a, node_at("target").map_or(0.0, |b| b - a))
        }
    };
    match kind {
        "Stem" => Some(Hint::new(vertical, at.min(at + width), width.abs())).filter(|h| h.width > 0.0),
        "TopGhost" => Some(Hint::edge(vertical, at, true)),
        "BottomGhost" => Some(Hint::edge(vertical, at, false)),
        _ => None,
    }
}

/// Metrics a master always has: the name of each and its height.
fn heights(m: &FontMetrics) -> [f32; 6] {
    [m.ascender, m.cap_height, m.x_height, 0.0, m.descender, m.italic_angle]
}

/// The overshoot of each metric of a master, and the zones at other heights.
fn metric_zones(project: &FontProject, m: &MasterDef) -> ([f32; 6], Vec<BlueZone>) {
    let (mut over, mut rest) = ([0.0; 6], Vec::new());
    for z in project.hinting.get(&m.name).into_iter().flat_map(|h| &h.zones) {
        match heights(&m.metrics)[..5].iter().position(|h| *h == z.flat as f32).filter(|i| over[*i] == 0.0) {
            Some(i) => over[i] = z.shoot as f32 - z.flat as f32,
            None => rest.push(*z),
        }
    }
    (over, rest)
}

/// Everything but the glyphs: what a package keeps in `fontinfo.plist`.
fn font_info_text(project: &FontProject, ids: &[(String, String)]) -> String {
    let mut s = String::from(".formatVersion = 3;\n");
    if !project.axes.is_empty() {
        s.push_str("axes = (\n");
        for a in &project.axes {
            s.push_str(&format!("{{\nname = {};\ntag = {};\n}},\n", q(&a.name), q(&a.tag)));
        }
        s.push_str(");\n");
    }
    let maps: String = project
        .axes
        .iter()
        .filter(|a| project.axis_maps.contains_key(&a.tag))
        .map(|a| {
            let pairs: String = crate::designspace_io::design_pairs(project, a).iter().map(|(u, d)| format!("{} = {};\n", q(&n(*u)), n(*d))).collect();
            format!("{} = {{\n{}}};\n", q(&a.tag), pairs)
        })
        .collect();
    let mut parameters = info_parameters(project);
    if !maps.is_empty() {
        parameters.push(format!("{{\nname = \"Axis Mappings\";\nvalue = {{\n{}}};\n}}", maps));
    }
    if let Some((a, d, g)) = project.vhea {
        parameters.extend([("Ascender", a), ("Descender", d), ("LineGap", g)].map(|(k, v)| format!("{{\nname = vheaVert{k};\nvalue = {};\n}}", n(v))));
    }
    parameters.extend(Some(crate::source_colors::glyphs_palettes(&project.color)).filter(|p| !p.is_empty()));
    if !parameters.is_empty() {
        s.push_str(&format!("customParameters = (\n{}\n);\n", parameters.join(",\n")));
    }
    // Zones away from the usual heights are metrics of their own.
    let more = project.masters.iter().map(|m| metric_zones(project, m).1.len()).max().unwrap_or(0);
    let stems = project.hinting.values().any(|h| h.std_h > 0 || h.std_v > 0);
    s.push_str(&format!("familyName = {};\n", q(&project.family_name)));
    let fea = crate::fea::source_text(project, false);
    if !fea.trim().is_empty() {
        s.push_str(&format!("featurePrefixes = (\n{{\ncode = {};\nname = Prefix;\n}}\n);\n", q(fea.trim_end())));
    }
    s.push_str("fontMaster = (\n");
    for ((id, name), m) in ids.iter().zip(&project.masters).filter(|(_, m)| !m.partial) {
        s.push_str("{\n");
        if !project.axes.is_empty() {
            let vals: Vec<String> = project.axes.iter().map(|a| n(crate::designspace_io::bend(project, a, m.location.get(&a.tag).copied().unwrap_or(a.default)))).collect();
            s.push_str(&format!("axesValues = (\n{}\n);\n", vals.join(",\n")));
        }
        s.push_str(&line_parameters(project, &m.metrics));
        s.push_str(&crate::guides::glyphs_text(crate::guides::of_master(project, &m.name)));
        s.push_str(&format!("id = {};\nmetricValues = (\n", q(id)));
        let (over, rest) = metric_zones(project, m);
        let others = (0..more).map(|i| rest.get(i).map_or((0.0, 0.0), |z| (z.flat as f32, z.shoot as f32 - z.flat as f32)));
        for (v, over) in heights(&m.metrics).into_iter().zip(over).chain(others) {
            let line = |k: &str, v: f32| if v == 0.0 { String::new() } else { format!("{} = {};\n", k, n(v)) };
            s.push_str(&format!("{{\n{}{}}},\n", line("over", over), line("pos", v)));
        }
        s.push_str(&format!(");\nname = {};\n", q(name)));
        if stems {
            let h = project.hinting.get(&m.name).cloned().unwrap_or_default();
            s.push_str(&format!("stemValues = (\n{},\n{}\n);\n", h.std_h, h.std_v));
        }
        s.push_str("},\n");
    }
    s.push_str(");\n");
    if !project.instances.is_empty() {
        s.push_str("instances = (\n");
        for (name, at) in &project.instances {
            let values: Vec<String> = project.axes.iter().map(|a| n(crate::designspace_io::bend(project, a, at.get(&a.tag).copied().unwrap_or(a.default)))).collect();
            let weight = at.get("wght").map_or(String::new(), |w| format!("weightClass = {};\n", w.round().clamp(1.0, 1000.0)));
            s.push_str(&format!("{{\naxesValues = (\n{}\n);\nname = {};\n{}}},\n", values.join(",\n"), q(name), weight));
        }
        s.push_str(");\n");
    }
    if !project.kerning_pairs.is_empty() {
        s.push_str("kerningLTR = {\n");
        for ((id, master), _) in ids.iter().zip(&project.masters).filter(|(_, m)| !m.partial) {
        let mut by_first: BTreeMap<String, Vec<(String, i32)>> = BTreeMap::new();
        for pair @ (l, r) in project.kerning_pairs.keys() {
            let first = l.strip_prefix('@').map(|k| format!("@MMK_L_{}", k)).unwrap_or_else(|| l.clone());
            let second = r.strip_prefix('@').map(|k| format!("@MMK_R_{}", k.trim_end_matches(".kern2"))).unwrap_or_else(|| r.clone());
            by_first.entry(first).or_default().push((second, project.kern_value(master, pair)));
        }
            s.push_str(&format!("{} = {{\n", q(id)));
            for (first, seconds) in &by_first {
                s.push_str(&format!("{} = {{\n", q(first)));
                for (second, v) in seconds {
                    s.push_str(&format!("{} = {};\n", q(second), v));
                }
                s.push_str("};\n");
            }
            s.push_str("};\n");
        }
        s.push_str("};\n");
    }
    s.push_str("metrics = (\n{\ntype = ascender;\n},\n{\ntype = \"cap height\";\n},\n{\ntype = \"x-height\";\n},\n{\ntype = baseline;\n},\n{\ntype = descender;\n},\n{\ntype = \"italic angle\";\n}");
    (0..more).for_each(|i| s.push_str(&format!(",\n{{\nname = \"Zone {}\";\n}}", i + 1)));
    s.push_str("\n);\n");
    if stems {
        s.push_str("stems = (\n{\nhorizontal = 1;\nname = Horizontal;\n},\n{\nname = Vertical;\n}\n);\n");
    }
    let upm = project.masters.first().map(|m| m.metrics.upm).unwrap_or(1000.0);
    s.push_str(&properties_text(project));
    s.push_str(&crate::grid::glyphs_text(project.info.grid));
    let (major, minor) = crate::font_info::version_parts(&project.version);
    let own = [(crate::filters::FILTERS, crate::filters::to_text(&project.filters)), (crate::export::PROFILES, crate::export::to_text(&project.profiles))];
    let own: String = own.iter().filter(|o| !o.1.is_empty()).map(|o| format!("{} = {};\n", o.0, q(&o.1))).collect();
    if !own.is_empty() {
        s.push_str(&format!("userData = {{\n{}}};\n", own));
    }
    s.push_str(&format!("unitsPerEm = {};\nversionMajor = {};\nversionMinor = {};\n", n(upm), major, minor));
    s
}

/// The whole project as one `.glyphs` (format 3) file: every master. What the file it was read
/// from says beside is kept (see [`crate::glyphs_keep`]).
pub fn export_glyphs_text(project: &FontProject) -> String {
    crate::glyphs_keep::merged(project).map_or_else(|| export_plain_text(project), |root| format!("{}\n", crate::glyphs_keep::plist_text(&root)))
}

/// The file the project alone makes.
pub(crate) fn export_plain_text(project: &FontProject) -> String {
    let ids = master_ids(project);
    let info = font_info_text(project, &ids);
    // `glyphs` sits between fontMaster and kerning in Glyphs' own key order; any order parses.
    let glyphs: Vec<String> = project.ordered_glyphs().into_iter().map(|(name, g)| glyph_text(project, name, g, &ids)).collect();
    format!("{{\n{}glyphs = (\n{}\n);\n}}\n", info, glyphs.join(",\n"))
}

pub fn export_glyphs_file(project: &FontProject, path: &Path) -> Result<usize, String> {
    crate::export::write_file(path, export_glyphs_text(project).as_bytes())?;
    Ok(project.glyphs.len())
}

fn glyph_file_name(name: &str) -> String {
    // Capitals get an underscore so names stay apart on case-blind disks.
    let mut out = String::new();
    for c in name.chars() {
        match c {
            c if c.is_ascii_uppercase() => {
                out.push(c);
                out.push('_');
            }
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push('_'),
            c => out.push(c),
        }
    }
    format!("{}.glyph", out)
}

/// Write a `.glyphspackage` folder with every master.
pub fn export_glyphspackage(project: &FontProject, dir: &Path) -> Result<usize, String> {
    let glyphs_dir = dir.join("glyphs");
    fs::create_dir_all(&glyphs_dir).map_err(|e| format!("create glyphspackage dirs: {}", e))?;
    // What was there before: files of glyphs in the old order or that were read are ours to remove.
    let listed: std::collections::BTreeSet<String> = match fs::read_to_string(dir.join("order.plist")).map(|t| parse_plist(&t)) {
        Ok(Ok(Plist::Arr(old))) => old.iter().filter_map(|n| n.as_str().map(String::from)).collect(),
        _ => Default::default(),
    };
    let ours = |p: &Path| {
        let read = fs::canonicalize(p).is_ok_and(|p| project.read_files.contains(&p));
        let name = || fs::read_to_string(p).ok().and_then(|t| parse_plist(&t).ok()).and_then(|g| g.str("glyphname").map(String::from));
        read || name().is_some_and(|n| listed.contains(&n))
    };
    let old: Vec<_> = fs::read_dir(&glyphs_dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "glyph") && ours(p)).collect();
    let mut written: BTreeMap<String, String> = BTreeMap::new();
    let ids = master_ids(project);
    let w = |p: std::path::PathBuf, t: String| fs::write(&p, t).map_err(|e| format!("write {}: {}", p.display(), e));
    // With what was kept from the file that was read, where there is such.
    let kept = crate::glyphs_keep::merged(project);
    let entries = kept.as_ref().map_or(&[][..], |r| r.arr("glyphs"));
    let info = match &kept {
        Some(Plist::Dict(root)) => format!("{}\n", crate::glyphs_keep::plist_text(&Plist::Dict(root.iter().filter(|e| e.0 != "glyphs").cloned().collect()))),
        _ => format!("{{\n{}}}\n", font_info_text(project, &ids)),
    };
    w(dir.join("fontinfo.plist"), info)?;
    let mut order = Vec::new();
    for (name, g) in project.ordered_glyphs() {
        let entry = entries.iter().find(|e| e.str("glyphname").is_some_and(|n| n.trim_start_matches(QUOTED) == name.as_str()));
        // One made of a colour layer that is still a layer of its glyph.
        if entry.is_none() && kept.is_some() {
            continue;
        }
        let text = entry.map_or_else(|| glyph_text(project, name, g, &ids), crate::glyphs_keep::plist_text);
        let (file, text) = (glyph_file_name(name), format!("{}\n", text));
        w(glyphs_dir.join(&file), text.clone())?;
        written.insert(file, text);
        order.push(q(name));
    }
    w(dir.join("order.plist"), format!("(\n{}\n)\n", order.join(",\n")))?;
    for f in old {
        let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        // Where capitals do not count, an old name may be the file just written.
        let new = || written.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)).is_some_and(|(_, t)| fs::read_to_string(&f).is_ok_and(|now| now == *t));
        if !written.contains_key(&name) && !new() {
            fs::remove_file(&f).map_err(|e| format!("remove {}: {}", f.display(), e))?;
        }
    }
    Ok(order.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const V2: &str = r#"{
.appVersion = "1361";
familyName = "Two Point";
fontMaster = (
{ ascender = 800; capHeight = 700; descender = -200; id = "A1"; xHeight = 500; weightValue = 40; weight = Light; },
{ ascender = 810; capHeight = 700; descender = -200; id = "B2"; xHeight = 510; weightValue = 180; weight = Bold; }
);
glyphs = (
{
glyphname = A; unicode = 0041; rightKerningGroup = A; leftKerningGroup = A;
layers = (
{ layerId = "A1"; width = 600;
  paths = ( { closed = 1; nodes = ("100 0 LINE", "300 700 LINE", "350 400 OFFCURVE", "450 200 OFFCURVE", "500 0 CURVE SMOOTH"); } );
  anchors = ( { name = top; position = "{300, 700}"; } ); },
{ layerId = "B2"; width = 660;
  paths = ( { closed = 1; nodes = ("80 0 LINE", "330 700 LINE", "380 400 OFFCURVE", "480 200 OFFCURVE", "580 0 CURVE SMOOTH"); } ); },
{ layerId = "X9"; associatedMasterId = "A1"; name = "backup"; width = 1; }
);
},
{
glyphname = Aacute; unicode = 00C1; rightKerningGroup = A;
layers = (
{ layerId = "A1"; width = 600; components = ( { name = A; }, { name = acutecomb; transform = "{1, 0, 0, 1, 120, 150}"; } ); },
{ layerId = "B2"; width = 660; components = ( { name = A; }, { name = acutecomb; transform = "{1, 0, 0, 1, 140, 150}"; } ); }
);
},
{ glyphname = acutecomb; unicode = 0301; layers = ( { layerId = "A1"; width = 0; }, { layerId = "B2"; width = 0; } ); },
{ glyphname = V; unicode = 0056; leftKerningGroup = V; layers = ( { layerId = "A1"; width = 580; }, { layerId = "B2"; width = 640; } ); }
);
kerning = { "A1" = { "@MMK_L_A" = { "@MMK_R_V" = -60; V = -70; }; V = { "@MMK_R_A" = -55; }; }; };
unitsPerEm = 1000;
}"#;

    #[test]
    fn glyphs_2_file_keeps_masters_curves_components_and_kerning() {
        let p = import_glyphs_text(V2).expect("import");
        assert_eq!(p.family_name, "Two Point");
        assert_eq!(p.masters.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Light", "Bold"]);
        assert_eq!(p.axes.len(), 1);
        assert_eq!((p.axes[0].tag.as_str(), p.axes[0].min, p.axes[0].max), ("wght", 40.0, 180.0));
        assert_eq!(p.masters[1].metrics.x_height, 510.0);
        let a = &p.glyphs["A"];
        assert_eq!(a.unicode, Some(0x41));
        assert_eq!(a.layers.len(), 2, "the backup layer is not a master");
        let c = &a.layers["Bold"].elements[0].contours[0];
        // The start point is the last one written; the curve keeps its two handles.
        assert_eq!(c.nodes.iter().map(|n| (n.pt.x, n.kind)).collect::<Vec<_>>(), [
            (580.0, NodeKind::Smooth),
            (80.0, NodeKind::Corner),
            (330.0, NodeKind::Corner),
            (380.0, NodeKind::OffCurveCubic),
            (480.0, NodeKind::OffCurveCubic),
        ]);
        assert_eq!(a.layers["Light"].anchors[0].pt, Pt::new(300.0, 700.0));
        let acute = &p.glyphs["Aacute"].layers["Bold"].elements;
        assert_eq!(acute.len(), 2);
        assert_eq!((acute[1].component_ref.as_deref(), acute[1].offset), (Some("acutecomb"), Pt::new(140.0, 150.0)));
        assert_eq!(p.kerning_classes["A"], ["A", "Aacute"]);
        assert_eq!(p.kerning_classes["A.kern2"], ["A"]);
        assert_eq!(p.kerning_pairs[&("@A".to_string(), "@V".to_string())], -60);
        assert_eq!(p.kerning_pairs[&("@A".to_string(), "V".to_string())], -70);
        assert_eq!(p.kerning_pairs[&("V".to_string(), "@A.kern2".to_string())], -55);
    }

    #[test]
    fn glyphs_3_export_reads_back_the_same() {
        let mut p = import_glyphs_text(V2).expect("import");
        // A quadratic contour and a second code point must survive too.
        let q = Contour::new(
            vec![Node::on(0.0, 0.0, NodeKind::Corner), Node::off_quad(50.0, 100.0), Node::on(100.0, 0.0, NodeKind::Smooth)],
            true,
        );
        for m in ["Light", "Bold"] {
            p.glyphs.get_mut("V").unwrap().layers.get_mut(m).unwrap().elements = vec![Element::outline("o", vec![q.clone()])];
        }
        p.glyphs.get_mut("V").unwrap().extra_unicodes = vec![0x2228];
        p.opentype_fea = "feature liga {\n  sub A V by Aacute;\n} liga;\n".to_string();
        let text = export_glyphs_text(&p);
        assert!(text.contains(".formatVersion = 3;"));
        let back = import_glyphs_text(&text).expect("read back");
        assert_eq!(back.axes, p.axes);
        assert_eq!(back.masters, p.masters);
        assert_eq!(back.kerning_pairs, p.kerning_pairs);
        assert_eq!(back.kerning_classes, p.kerning_classes);
        assert_eq!(back.glyph_order, p.glyph_order);
        for (name, g) in &p.glyphs {
            let b = &back.glyphs[name];
            assert_eq!((b.unicode, &b.extra_unicodes), (g.unicode, &g.extra_unicodes), "{}", name);
            for (m, layer) in &g.layers {
                let bl = &b.layers[m];
                assert_eq!(bl.advance_width, layer.advance_width);
                assert_eq!(bl.anchors, layer.anchors);
                let shape = |l: &GlyphLayer| l.elements.iter().map(|e| (e.component_ref.clone(), e.offset, e.contours.clone())).filter(|e| e.0.is_some() || !e.2.is_empty()).collect::<Vec<_>>();
                assert_eq!(shape(bl), shape(layer), "{} {}", name, m);
            }
        }
        assert!(back.opentype_fea.contains("sub A V by Aacute;"));

        // The package form holds the same font.
        let dir = std::env::temp_dir().join(format!("gf-glyphs-test-{}.glyphspackage", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(export_glyphspackage(&p, &dir).unwrap(), 4);
        let pkg = import_glyphspackage(&dir).expect("package");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(pkg.glyph_order, p.glyph_order);
        assert_eq!(pkg.kerning_pairs, p.kerning_pairs);
        assert_eq!(pkg.glyphs["V"].layers["Bold"].elements[0].contours[0], q);
    }

    #[test]
    fn swaps_and_instances_come_back() {
        let place = |w: f32, d: f32| BTreeMap::from([("wght".to_string(), w), ("wdth".to_string(), d)]);
        let mut p = FontProject::new("Swaps");
        p.axes = vec![DesignAxis { tag: "wght".into(), name: "Weight".into(), min: 300.0, default: 400.0, max: 800.0 }, DesignAxis { tag: "wdth".into(), name: "Width".into(), min: 50.0, default: 100.0, max: 100.0 }];
        p.axis_maps.insert("wght".into(), vec![(-1.0, -1.0), (0.0, 0.0), (0.5, 0.25), (1.0, 1.0)]);
        (p.masters, p.glyphs) = Default::default();
        for (i, (name, at, partial)) in [("Regular", place(400.0, 100.0), false), ("Light", place(300.0, 100.0), false), ("Bold", place(800.0, 100.0), false), ("Narrow", place(400.0, 50.0), false), ("Half", place(600.0, 100.0), true)].into_iter().enumerate() {
            p.masters.push(MasterDef { name: name.into(), location: at, metrics: FontMetrics::default(), partial });
            for (g, w) in [("a", 300.0), ("a.alt", 200.0)] {
                let layer = GlyphLayer::new(name, 500.0, vec![Element::outline("Glyphs Outlines", vec![Contour::rect(50.0, 0.0, w + i as f32 * 10.0, 700.0)])]);
                p.glyphs.entry(g.into()).or_insert_with(|| Glyph::new(g, None)).layers.insert(name.into(), layer);
            }
        }
        crate::actions::add_swap(&mut p, "a", &[("wght".into(), 600.0, 800.0), ("wdth".into(), 50.0, 70.0)], "a.alt").unwrap();
        crate::actions::add_bracket(&mut p, "a", "wght", 300.0, 350.0, "a.alt").unwrap();
        // This one is drawn by hand.
        p.glyphs.get_mut("a").unwrap().layers.iter_mut().filter(|(m, _)| *m != "Half").for_each(|(_, l)| {
            l.bracket_layers[1].name = "drawn".into();
            l.bracket_layers[1].advance_width = 321.0;
        });
        p.glyphs.get_mut("a").unwrap().layers.get_mut("Half").unwrap().bracket_layers.truncate(1);
        p.instances = vec![("Medium".into(), place(500.0, 100.0)), ("Semi Bold Narrow".into(), place(600.0, 60.0))];
        let q = import_glyphs_text(&export_glyphs_text(&p)).unwrap();
        assert_eq!(q.instances, p.instances);
        for (m, l) in &p.glyphs["a"].layers {
            // A master for a few glyphs is named after its place.
            let m = if m == "Half" { &q.masters.last().unwrap().name } else { m };
            assert_eq!(q.glyphs["a"].layers[m].bracket_layers, l.bracket_layers, "{}", m);
        }
        assert_eq!(q.glyphs.len(), 2);
    }

    #[test]
    fn brackets_of_both_formats_are_read() {
        let file = |version: &str, layers: &str| {
            let axes = if version.is_empty() { "" } else { "axes = ({ name = Weight; tag = wght; });" };
            let src = format!("{{ {version} familyName = B; {axes} unitsPerEm = 1000; fontMaster = ({{ id = m1; name = Light; weightValue = 40; axesValues = (40); }}, {{ id = m2; name = Bold; weightValue = 180; axesValues = (180); }});
                instances = ({{ name = Mid; axesValues = (90); interpolationWeight = 90; }}, {{ name = Off; axesValues = (50); exports = 0; }}, {{ name = VF; type = variable; }});
                glyphs = ({{ glyphname = A; layers = ({layers}); }}); }}");
            import_glyphs_text(&src).unwrap()
        };
        let read = |p: &FontProject| -> Vec<(f32, f32, f32, f32)> { p.masters.iter().flat_map(|m| p.glyphs["A"].layers[&m.name].bracket_layers.iter().map(|b| (b.min_value, b.max_value, b.advance_width, p.glyphs["A"].layers[&m.name].advance_width))).collect() };
        let two = file("", "{ layerId = m1; width = 100; }, { layerId = m2; width = 200; }, { layerId = x; associatedMasterId = m1; name = \"Light [120]\"; width = 111; }, { layerId = y; associatedMasterId = m2; name = \"Bold [120]\"; width = 222; }, { layerId = z; associatedMasterId = m2; name = \"[draft]\"; width = 1; }");
        assert_eq!(read(&two), [(120.0, 180.0, 111.0, 100.0), (120.0, 180.0, 222.0, 200.0)]);
        assert_eq!((two.instances.clone(), two.notes.len()), (vec![("Mid".to_string(), [("wght".to_string(), 90.0)].into())], 1));
        // The nearest limit counts.
        let near = file("", "{ layerId = m1; width = 100; }, { layerId = x; associatedMasterId = m1; name = \"[60]\"; width = 111; }, { layerId = y; associatedMasterId = m1; name = \"[120]\"; width = 122; }, { layerId = m2; width = 200; }");
        assert_eq!(read(&near)[..2], [(120.0, 180.0, 122.0, 100.0), (60.0, 120.0, 111.0, 100.0)]);
        // A master without a drawing for the range keeps its usual one.
        let up_to = file("", "{ layerId = m1; width = 100; }, { layerId = m2; width = 200; }, { layerId = x; associatedMasterId = m1; name = \"]60]\"; width = 111; }");
        assert_eq!(read(&up_to), [(40.0, 60.0, 111.0, 100.0), (40.0, 60.0, 200.0, 200.0)]);
        // Format 3, where the master layer is the one with a limit.
        let turned = file(".formatVersion = 3;", "{ layerId = m1; attr = { axisRules = ({ min = 120; }); }; width = 111; }, { layerId = b; associatedMasterId = m1; attr = { axisRules = ({}); }; width = 100; }, { layerId = m2; width = 200; }, { layerId = c; associatedMasterId = m2; attr = { axisRules = ({ min = 120; }); }; width = 222; }");
        assert_eq!(read(&turned), [(120.0, 180.0, 111.0, 100.0), (120.0, 180.0, 222.0, 200.0)]);
    }

    #[test]
    fn a_package_drops_the_files_of_glyphs_that_are_gone() {
        let p = import_glyphs_text(V2).unwrap();
        let dir = std::env::temp_dir().join(format!("gf-left-test-{}.glyphspackage", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        export_glyphspackage(&p, &dir).unwrap();
        // Another program's file name for a glyph, one that no order lists, and files that are none of ours.
        fs::rename(dir.join("glyphs/V_.glyph"), dir.join("glyphs/vee.glyph")).unwrap();
        let stray = "{ glyphname = stray; layers = (); }";
        fs::write(dir.join("glyphs/stray.glyph"), stray).unwrap();
        fs::write(dir.join("glyphs/notes.txt"), "keep").unwrap();
        fs::write(dir.join("top.glyph"), stray).unwrap();
        let names = || {
            let mut n: Vec<String> = fs::read_dir(dir.join("glyphs")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
            n.sort();
            n
        };
        // A font that was never read from here leaves the unlisted file alone.
        let mut fewer = p.clone();
        fewer.glyphs.remove("Aacute");
        export_glyphspackage(&fewer, &dir).unwrap();
        assert_eq!(names(), ["A_.glyph", "V_.glyph", "acutecomb.glyph", "notes.txt", "stray.glyph"]);
        // One that was read from here has the stray glyph, and may delete and rename it.
        let mut q = import_glyphspackage(&dir).unwrap();
        q.glyphs.remove("stray").unwrap();
        crate::actions::run(&mut q, "rename", "Vee", &["V".into()]).unwrap();
        export_glyphspackage(&q, &dir).unwrap();
        assert_eq!(names(), ["A_.glyph", "V_ee.glyph", "acutecomb.glyph", "notes.txt"]);
        assert!(dir.join("top.glyph").exists());
        let back = import_glyphspackage(&dir).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(back.glyphs.keys().collect::<Vec<_>>(), ["A", "Aacute", "Vee", "acutecomb"].iter().filter(|n| **n != "Aacute").collect::<Vec<_>>());
    }

    #[test]
    fn broken_files_are_reported() {
        assert!(import_glyphs_text("{ familyName = X; glyphs = ( { glyphname = A; ").is_err());
        assert!(import_glyphs_text("( a, b )").unwrap_err().contains("not a dictionary"));
        assert!(import_glyphs_text("{ familyName = X; }").unwrap_err().contains("no masters"));
    }
}
