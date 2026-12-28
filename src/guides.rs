//! Guides of the font, of one master and of one glyph: their angle, how files write them, and
//! the actions on them.

use crate::font_info::element_len;
use crate::formats_io::{extract_xml_attr, xml_escape, xml_plist};
use crate::glyphs_io::Plist;
use crate::model::{FontProject, Guide, GuideOrientation, Pt};

impl Guide {
    /// A line through `at`; the angle runs counter-clockwise from the baseline.
    pub fn line(name: &str, at: Pt, angle: f32) -> Guide {
        let mut g = Guide { name: name.into(), tag: None, origin: at, angle_deg: 0.0, orientation: GuideOrientation::Horizontal, is_font_guide: false, locked: false, master: None, source: String::new() };
        g.turn(angle);
        g
    }

    /// Both ways along a line are the same, so the angle is kept from 0 up to 180.
    pub fn turn(&mut self, angle: f32) {
        let a = if angle.is_finite() { (angle.rem_euclid(180.0) * 100.0).round() / 100.0 } else { 0.0 };
        self.angle_deg = if a >= 180.0 { 0.0 } else { a };
        self.orientation = match self.angle_deg {
            0.0 => GuideOrientation::Horizontal,
            90.0 => GuideOrientation::Vertical,
            _ => GuideOrientation::Diagonal,
        };
    }

    /// Direction along the line.
    pub fn along(&self) -> Pt {
        match self.orientation {
            GuideOrientation::Horizontal => Pt::new(1.0, 0.0),
            GuideOrientation::Vertical => Pt::new(0.0, 1.0),
            GuideOrientation::Diagonal => Pt::new(self.angle_deg.to_radians().cos(), self.angle_deg.to_radians().sin()),
        }
    }

    /// The point of the line next to `p`.
    pub fn nearest(&self, p: Pt) -> Pt {
        let (d, v) = (self.along(), p.sub(self.origin));
        self.origin.add(d.scale(v.x * d.x + v.y * d.y))
    }

    /// Whether the font guide belongs to this master.
    pub fn shows_in(&self, master: &str) -> bool {
        self.master.as_deref().is_none_or(|m| m == master)
    }

    fn same_line(&self, o: &Guide) -> bool {
        (self.name.as_str(), self.origin, self.angle_deg, self.locked) == (o.name.as_str(), o.origin, o.angle_deg, o.locked)
    }
}

/// Guides that every full master has become guides of the whole font.
pub fn join_masters(p: &mut FontProject) {
    let names: Vec<String> = p.masters.iter().filter(|m| !m.partial).map(|m| m.name.clone()).collect();
    let mut out: Vec<Guide> = Vec::new();
    for g in std::mem::take(&mut p.font_guides) {
        if out.iter().any(|o| o.master.is_none() && o.same_line(&g)) {
            continue;
        }
        out.push(g);
        let Some(last) = out.last().cloned() else { continue };
        if last.master.is_some() && names.iter().all(|n| out.iter().any(|o| o.same_line(&last) && o.master.as_ref() == Some(n))) {
            let first = out.iter().position(|o| o.same_line(&last)).unwrap_or(0);
            out[first].master = None;
            let mut i = 0;
            out.retain(|o| {
                i += 1;
                i - 1 == first || !o.same_line(&last)
            });
        }
    }
    p.font_guides = out;
}

/// The font guides a file writes for one master.
pub fn of_master<'a>(p: &'a FontProject, master: &'a str) -> impl Iterator<Item = &'a Guide> {
    p.font_guides.iter().filter(move |g| g.tag.as_deref() != Some("metrics") && g.shows_in(master))
}

// ---- UFO ----------------------------------------------------------------------------

/// UFO: only x is an upright line, only y a level one, and both go with an angle.
fn from_ufo(name: Option<String>, x: Option<f32>, y: Option<f32>, angle: Option<f32>, source: &str) -> Option<Guide> {
    let fine = |v: Option<f32>| v.is_none_or(|v| v.is_finite());
    if !(fine(x) && fine(y) && fine(angle)) {
        return None;
    }
    let (at, turn) = match (x, y) {
        (Some(x), None) => (Pt::new(x, 0.0), 90.0),
        (None, Some(y)) => (Pt::new(0.0, y), 0.0),
        (Some(x), Some(y)) => (Pt::new(x, y), angle.unwrap_or(0.0)),
        (None, None) => return None,
    };
    Some(Guide { source: source.to_string(), ..Guide::line(&name.unwrap_or_default(), at, turn) })
}

fn tag_guide(tag: &str) -> Option<Guide> {
    let n = |k: &str| extract_xml_attr(tag, k).and_then(|v| v.trim().parse::<f32>().ok());
    from_ufo(extract_xml_attr(tag, "name"), n("x"), n("y"), n("angle"), tag)
}

fn dict_guide(xml: &str) -> Option<Guide> {
    let d = xml_plist(xml);
    from_ufo(d.str("name").map(String::from), d.num("x"), d.num("y"), d.num("angle"), xml)
}

/// Take the guidelines out of the tags kept from a `.glif` file. Ones that make no line stay.
pub fn take_tags(tags: &mut String) -> Vec<Guide> {
    let (mut out, mut from) = (Vec::new(), 0);
    while let Some(i) = tags[from..].find("<guideline").map(|i| i + from) {
        let Some(len) = element_len(&tags[i..]) else { break };
        match tag_guide(&tags[i..i + len]) {
            Some(g) => {
                out.push(g);
                // With the spaces before it and the line end after it.
                let start = tags[..i].trim_end_matches(' ').len();
                let end = i + len + usize::from(tags[i + len..].starts_with('\n'));
                tags.replace_range(start..end, "");
                from = start;
            }
            None => from = i + len,
        }
    }
    out
}

/// Take the font guidelines out of the entries of `fontinfo.plist`.
pub fn take_info(info: &mut Vec<(String, String)>) -> Vec<Guide> {
    let Some(i) = info.iter().position(|e| e.0 == "guidelines") else { return Vec::new() };
    let xml = &info[i].1;
    let (mut out, mut from) = (Vec::new(), 0);
    while let Some(at) = xml[from..].find("<dict").map(|i| i + from) {
        let Some(len) = element_len(&xml[at..]) else { break };
        out.extend(dict_guide(&xml[at..at + len]).map(|g| Guide { is_font_guide: true, ..g }));
        from = at + len;
    }
    info.remove(i);
    out
}

/// Older projects have the guides of their UFO only among what was kept from it.
pub fn adopt_kept(p: &mut FontProject) {
    let mut found: Vec<(String, Vec<Guide>)> = Vec::new();
    for (master, data) in p.info.ufo.iter_mut() {
        let old = data.info.iter().any(|e| e.0 == "guidelines") || data.glyphs.values().any(|g| g.tags.contains("<guideline"));
        if !old {
            continue;
        }
        let data = std::sync::Arc::make_mut(data);
        found.push((master.clone(), take_info(&mut data.info)));
        for (name, g) in data.glyphs.iter_mut() {
            let guides = take_tags(&mut g.tags);
            if let Some(l) = p.glyphs.get_mut(name).and_then(|g| g.layers.get_mut(master)) {
                l.guides.extend(guides);
            }
        }
    }
    let any = !found.is_empty();
    p.font_guides.extend(found.into_iter().flat_map(|(m, g)| g.into_iter().map(move |g| Guide { master: Some(m.clone()), ..g })));
    if any {
        join_masters(p);
    }
}

/// The values UFO has for a guide: x, y and angle.
fn ufo_values(g: &Guide) -> Vec<(&'static str, f32)> {
    match g.orientation {
        GuideOrientation::Vertical => vec![("x", g.origin.x)],
        GuideOrientation::Horizontal => vec![("y", g.origin.y)],
        GuideOrientation::Diagonal => vec![("x", g.origin.x), ("y", g.origin.y), ("angle", g.angle_deg)],
    }
}

/// `<guideline …/>` for a `.glif` file: as it was read while it is the same line.
pub fn ufo_tag(g: &Guide) -> String {
    let old = tag_guide(&g.source);
    if old.as_ref().is_some_and(|o| o.same_line(&Guide { locked: false, ..g.clone() })) {
        return g.source.clone();
    }
    let mut s: String = ufo_values(g).iter().map(|(k, v)| format!(" {k}=\"{v}\"")).collect();
    if !g.name.is_empty() {
        s.push_str(&format!(" name=\"{}\"", xml_escape(&g.name)));
    }
    for k in ["color", "identifier"] {
        if let Some(v) = old.as_ref().and_then(|_| extract_xml_attr(&g.source, k)) {
            s.push_str(&format!(" {k}=\"{}\"", xml_escape(&v)));
        }
    }
    format!("<guideline{s}/>")
}

/// The `guidelines` value of `fontinfo.plist`.
pub fn ufo_info<'a>(guides: impl Iterator<Item = &'a Guide>) -> Option<String> {
    let all: Vec<String> = guides
        .map(|g| {
            let old = dict_guide(&g.source);
            if old.as_ref().is_some_and(|o| o.same_line(&Guide { locked: false, ..g.clone() })) {
                return g.source.clone();
            }
            let mut s: String = ufo_values(g).iter().map(|(k, v)| format!("<key>{k}</key><real>{v}</real>")).collect();
            let text = |k: &str, v: &str| format!("<key>{k}</key><string>{}</string>", xml_escape(v));
            if !g.name.is_empty() {
                s.push_str(&text("name", &g.name));
            }
            let was = old.map(|_| xml_plist(&g.source));
            for k in ["color", "identifier"] {
                s.extend(was.as_ref().and_then(|w| w.str(k)).map(|v| text(k, v)));
            }
            format!("<dict>{s}</dict>")
        })
        .collect();
    (!all.is_empty()).then(|| format!("<array>{}</array>", all.concat()))
}

// ---- Glyphs and Fontra --------------------------------------------------------------

/// The guides of a master or a layer in a Glyphs file of either format.
pub fn from_glyphs(d: &Plist) -> Vec<Guide> {
    d.arr("guides")
        .iter()
        .chain(d.arr("guideLines"))
        .map(|g| {
            let (x, y) = crate::glyphs_io::pair(g.get("pos").or_else(|| g.get("position"))).unwrap_or((0.0, 0.0));
            let line = Guide::line(g.str("name").unwrap_or(""), Pt::new(x, y), g.num("angle").unwrap_or(0.0));
            Guide { locked: g.num("locked") == Some(1.0), ..line }
        })
        .filter(|g| g.origin.x.is_finite() && g.origin.y.is_finite())
        .collect()
}

pub fn glyphs_text<'a>(guides: impl Iterator<Item = &'a Guide>) -> String {
    use crate::glyphs_io::{n, q};
    let all: String = guides
        .map(|g| {
            let angle = if g.angle_deg == 0.0 { String::new() } else { format!("angle = {};\n", n(g.angle_deg)) };
            let locked = if g.locked { "locked = 1;\n" } else { "" };
            let name = if g.name.is_empty() { String::new() } else { format!("name = {};\n", q(&g.name)) };
            format!("{{\n{angle}{locked}{name}pos = ({},{});\n}},\n", n(g.origin.x), n(g.origin.y))
        })
        .collect();
    if all.is_empty() { all } else { format!("guides = (\n{all});\n") }
}

// ---- Actions ------------------------------------------------------------------------

/// Whose guides an action means, told by its first word.
fn whose<'a>(p: &'a mut FontProject, scope: &str, glyphs: &[String]) -> Result<Vec<&'a mut Vec<Guide>>, String> {
    match scope {
        "font" => Ok(vec![&mut p.font_guides]),
        "glyph" => {
            if let Some(n) = glyphs.iter().find(|n| !p.glyphs.contains_key(*n)) {
                return Err(format!("no glyph named `{n}`"));
            }
            Ok(p.glyphs.iter_mut().filter(|(n, _)| glyphs.contains(n)).flat_map(|(_, g)| g.layers.values_mut()).map(|l| &mut l.guides).collect())
        }
        _ => Err("start with `font` or `glyph`".into()),
    }
}

pub const ACTIONS: [&str; 3] = ["add_guide", "remove_guide", "list_guides"];

pub(crate) fn run_action(p: &mut FontProject, id: &str, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    if id == "list_guides" {
        let say = |of: &str, g: &Guide| {
            let lock = if g.locked { " locked" } else { "" };
            format!("{of}: {},{} at {}°{lock} {}", g.origin.x, g.origin.y, g.angle_deg, g.name).trim_end().to_string()
        };
        let font = p.font_guides.iter().filter(|g| g.tag.as_deref() != Some("metrics")).map(|g| say(&g.master.as_ref().map_or("font".into(), |m| format!("font, {m}")), g));
        let own = glyphs.iter().filter_map(|n| Some((n, p.glyphs.get(n)?))).flat_map(|(n, g)| g.layers.iter().flat_map(move |(m, l)| l.guides.iter().map(move |g| say(&format!("{n}, {m}"), g))));
        let all: Vec<String> = font.chain(own).collect();
        return Ok(if all.is_empty() { "No guides".into() } else { all.join("\n") });
    }
    let scope = *words.first().ok_or("start with `font` or `glyph`")?;
    if id == "add_guide" {
        let num = |i: usize| words.get(i).and_then(|w| w.parse::<f32>().ok()).filter(|v| v.is_finite() && v.abs() < 1e6).ok_or("needs x, y and an angle");
        let guide = Guide { is_font_guide: scope == "font", ..Guide::line(&words.get(4..).unwrap_or(&[]).join(" "), Pt::new(num(1)?, num(2)?), num(3)?) };
        whose(p, scope, glyphs)?.into_iter().for_each(|l| l.push(guide.clone()));
        return Ok(format!("a line through {},{} at {}°", guide.origin.x, guide.origin.y, guide.angle_deg));
    }
    let name = words[1..].join(" ");
    if name.is_empty() {
        return Err("give the name of a guide, or `all`".into());
    }
    let mut gone = 0;
    for l in whose(p, scope, glyphs)? {
        let had = l.len();
        l.retain(|g| g.tag.as_deref() == Some("metrics") || g.name != name && name != "all");
        gone += had - l.len();
    }
    if gone == 0 { Err(format!("no guide named `{name}`")) } else { Ok(format!("{gone} removed")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        p.font_guides.clear();
        let g = |name: &str, x: f32, y: f32, a: f32| Guide { is_font_guide: true, ..Guide::line(name, Pt::new(x, y), a) };
        p.font_guides = vec![g("over", 0.0, 1490.0, 0.0), Guide { master: Some("Black".into()), ..g("lean", 40.0, 10.0, 78.5) }];
        for l in p.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.guides = vec![Guide::line("stem", Pt::new(300.0, 0.0), 90.0), Guide::line("", Pt::new(12.0, 34.0), 30.0)];
        }
        p
    }

    fn save(p: &FontProject, at: &std::path::Path) {
        if at.extension().is_some_and(|e| e == "gforge") {
            crate::project_io::save_project(p, at).unwrap();
        } else {
            crate::formats_io::save_source(p, "Regular", at).unwrap().unwrap();
        }
    }

    fn lines(p: &FontProject) -> Vec<String> {
        run_action(&mut p.clone(), "list_guides", &[], &["A".into()]).unwrap().lines().map(String::from).collect()
    }

    #[test]
    fn guides_go_through_every_source_format() {
        let p = font();
        let want = lines(&p);
        assert_eq!(want.len(), 2 + 2 * p.masters.len());
        let dir = std::env::temp_dir().join(format!("gf-guides-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["a.gforge", "a.glyphs", "a.glyphspackage", "a.designspace", "a.fontra"] {
            let at = dir.join(file);
            let mut q = p.clone();
            for round in 0..2 {
                save(&q, &at);
                q = crate::formats_io::open_any(&at).unwrap();
                assert_eq!(lines(&q), want, "{file} {round}");
            }
            // A changed one is saved as it is now.
            q.glyphs.get_mut("A").unwrap().layers.get_mut("Black").unwrap().guides[1].turn(45.0);
            q.font_guides.remove(0);
            save(&q, &at);
            assert_eq!(lines(&crate::formats_io::open_any(&at).unwrap()), lines(&q), "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_changed_ufo_guide_keeps_its_colour_and_name() {
        let mut tags = "  <note>n</note>\n  <guideline x=\"3\" color=\"1,0,0,1\" identifier='q'/>\n  <guideline name=\"none\"/>\n".to_string();
        let mut g = take_tags(&mut tags);
        assert_eq!((g.len(), tags.as_str()), (1, "  <note>n</note>\n  <guideline name=\"none\"/>\n"));
        assert!(ufo_tag(&g[0]).contains("identifier='q'"));
        g[0].turn(60.0);
        assert_eq!(ufo_tag(&g[0]), "<guideline x=\"3\" y=\"0\" angle=\"60\" color=\"1,0,0,1\" identifier=\"q\"/>");
        let mut info = vec![("guidelines".to_string(), "<array><dict><key>y</key><real>5</real><key>color</key><string>0,1,0,1</string></dict></array>".to_string())];
        let mut f = take_info(&mut info);
        assert!(info.is_empty() && f[0].origin.y == 5.0);
        f[0].origin.y = 7.0;
        assert_eq!(ufo_info(f.iter()).unwrap(), "<array><dict><key>y</key><real>7</real><key>color</key><string>0,1,0,1</string></dict></array>");
    }

    #[test]
    fn actions_add_list_and_remove_guides_and_the_em_scales_them() {
        let mut p = font();
        let run = |p: &mut FontProject, id: &str, text: &str| crate::actions::run(p, id, text, &["A".into()]);
        run(&mut p, "add_guide", "font 0 700 -170 high line").unwrap();
        assert_eq!(p.font_guides[2].angle_deg, 10.0);
        run(&mut p, "add_guide", "glyph 5 6 90").unwrap();
        assert!(p.glyphs["A"].layers.values().all(|l| l.guides.len() == 3));
        for bad in ["here 1 2 3", "font 1 2", ""] {
            assert!(run(&mut p, "add_guide", bad).is_err());
        }
        let k = 1000.0 / p.masters[0].metrics.upm;
        run(&mut p, "upm", "1000").unwrap();
        assert!((p.font_guides[2].origin.y - 700.0 * k).abs() < 0.01 && (p.glyphs["A"].layers["Thin"].guides[0].origin.x - 300.0 * k).abs() < 0.01);
        run(&mut p, "remove_guide", "font high line").unwrap();
        assert!(run(&mut p, "remove_guide", "font high line").is_err());
        run(&mut p, "remove_guide", "glyph all").unwrap();
        assert!(p.glyphs["A"].layers.values().all(|l| l.guides.is_empty()));
        crate::masters::rename(&mut p, "Black", "Heavy").unwrap();
        assert_eq!(p.font_guides[1].master.as_deref(), Some("Heavy"));
        crate::masters::remove(&mut p, "Heavy").unwrap();
        assert_eq!(p.font_guides.len(), 1);
    }

    #[test]
    fn a_point_is_put_on_the_line() {
        let g = Guide::line("", Pt::new(0.0, 0.0), 45.0);
        assert!(g.nearest(Pt::new(10.0, 0.0)).dist(Pt::new(5.0, 5.0)) < 1e-3);
        assert_eq!((Guide::line("", g.origin, 270.0).orientation, Guide::line("", g.origin, 179.999).angle_deg), (GuideOrientation::Vertical, 0.0));
    }
}
