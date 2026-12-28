//! Release checks of a whole font, after the common points of the Google Fonts checks. They are a
//! first pass, not the Fontbakery or Fontspector suite.

use crate::model::FontProject;

/// Names, joined, with a count of those left out.
fn list<S: AsRef<str>>(names: &[S]) -> String {
    let shown: Vec<&str> = names.iter().take(8).map(AsRef::as_ref).collect();
    let more = names.len() - shown.len();
    if more == 0 { shown.join(", ") } else { format!("{} and {} more", shown.join(", "), more) }
}

/// The widest advance a font file can hold.
pub const MAX_WIDTH: f32 = 65535.0;
/// Points are kept within this distance of the origin on export.
pub const MAX_COORD: f32 = 32000.0;
/// The same for a variable OTF, whose points are stored with their changes.
pub const MAX_COORD_CFF2: f32 = 16000.0;

/// Code points that more than one glyph claims, with those glyphs. Only one of them can be typed.
pub fn shared_code_points(project: &FontProject) -> Vec<(u32, Vec<&str>)> {
    let mut by: std::collections::BTreeMap<u32, Vec<&str>> = Default::default();
    for (n, g) in &project.glyphs {
        for u in g.all_unicodes().iter().collect::<std::collections::BTreeSet<_>>() {
            by.entry(*u).or_default().push(n);
        }
    }
    by.into_iter().filter(|(_, g)| g.len() > 1).collect()
}

fn shared_lines(project: &FontProject) -> Vec<String> {
    shared_code_points(project).iter().map(|(u, g)| format!("U+{u:04X} belongs to {}: only one of them can be typed", list(g))).collect()
}

/// Values that do not fit in a font file and are changed on export, in one master or in all.
pub fn out_of_range(project: &FontProject, master: Option<&str>, max_coord: f32) -> Vec<String> {
    let mut out = Vec::new();
    let (mut wide, mut far, mut apart) = (Vec::new(), Vec::new(), Vec::new());
    for (n, g) in &project.glyphs {
        // A static export falls back to another master where a glyph has none.
        let layers: Vec<_> = match master {
            Some(m) => g.layers.get_key_value(m).or_else(|| g.layers.iter().next()).into_iter().collect(),
            None => g.layers.iter().filter(|(m, _)| project.masters.iter().any(|d| d.name == **m)).collect(),
        };
        if layers.iter().any(|(_, l)| !(-0.5..=MAX_WIDTH).contains(&l.advance_width)) {
            wide.push(n);
        }
        let bounds: Vec<_> = layers.iter().filter_map(|(m, l)| crate::ttf_compiler::flatten_layer_components(project, l, m).bounds()).collect();
        if bounds.iter().any(|b| b.0.min(b.1) < -max_coord || b.2.max(b.3) > max_coord) {
            far.push(n);
        } else if bounds.iter().any(|b| b.2 - b.0 > 32767.0 || b.3 - b.1 > 32767.0) {
            apart.push(n);
        }
    }
    if !wide.is_empty() {
        out.push(format!("the width is not between 0 and {MAX_WIDTH} and is changed on export: {}", list(&wide)));
    }
    if !far.is_empty() {
        out.push(format!("points further than {max_coord} units from the origin are moved on export: {}", list(&far)));
    }
    if !apart.is_empty() {
        out.push(format!("the outline is more than 32767 units across and is bent on export: {}", list(&apart)));
    }
    let mut pairs: Vec<String> = std::iter::once(&project.kerning_pairs).chain(project.master_kerning.values()).flatten().filter(|(_, v)| i16::try_from(**v).is_err()).map(|((l, r), v)| format!("{l} {r} ({v})")).collect();
    pairs.sort();
    pairs.dedup();
    if !pairs.is_empty() {
        out.push(format!("kerning beyond 32767 units is cut on export: {}", list(&pairs)));
    }
    out
}

/// What an exported font file will not say as the project does.
pub fn export_warnings(project: &FontProject, master: Option<&str>, max_coord: f32) -> Vec<String> {
    // Exports of the whole design space make no master: instances matter there.
    let instances = if master.is_none() { crate::instances::left_out(project) } else { Vec::new() };
    out_of_range(project, master, max_coord).into_iter().chain(shared_lines(project)).chain(instances).collect()
}


/// Estimate a glyph's vertical stem thickness at mid-height via horizontal ray crossings on flattened curves.
fn median_vertical_stem(
    project: &FontProject,
    by_unicode: &std::collections::HashMap<u32, &crate::model::Glyph>,
    master: &str,
    unicodes: &[u32],
) -> Option<f32> {
    let mut stems = Vec::new();
    let mut xs = Vec::new();
    for &u in unicodes {
        let Some(&g) = by_unicode.get(&u) else { continue };
        let Some(layer) = g.layers.get(master).or_else(|| g.layers.values().next()) else { continue };
        let flat = crate::ttf_compiler::flatten_layer_components(project, layer, master);
        let Some((_, y0, _, y1)) = flat.bounds() else { continue };
        let h = y1 - y0;
        if h < 20.0 { continue; }
        let mut polys: Vec<Vec<crate::model::Pt>> = Vec::new();
        for el in flat.elements.iter().filter(|e| e.visible) {
            for c in &el.contours {
                if c.nodes.len() >= 3 {
                    let pts = crate::geometry::flatten_contour(c, 12);
                    if pts.len() >= 3 {
                        polys.push(pts);
                    }
                }
            }
        }
        if polys.is_empty() { continue; }
        for frac in [0.42f32, 0.50, 0.58] {
            let y = y0 + h * frac;
            xs.clear();
            for pts in &polys {
                let n = pts.len();
                for i in 0..n {
                    let a = pts[i];
                    let b = pts[(i + 1) % n];
                    if (a.y <= y && b.y > y) || (b.y <= y && a.y > y) {
                        let t = (y - a.y) / (b.y - a.y);
                        xs.push(a.x + t * (b.x - a.x));
                    }
                }
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            for pair in xs.chunks_exact(2) {
                let w = pair[1] - pair[0];
                if w > 8.0 && w < h * 0.45 {
                    stems.push(w);
                }
            }
        }
    }
    if stems.len() < 4 {
        return None;
    }
    stems.sort_by(|a, b| a.total_cmp(b));
    Some(stems[stems.len() / 2])
}

/// Compare median vertical stem widths across scripts against Latin lowercase/uppercase.
pub fn cross_script_stroke_parity(project: &FontProject) -> Vec<String> {
    let home = project.default_master_name();
    let mut by_unicode: std::collections::HashMap<u32, &crate::model::Glyph> =
        std::collections::HashMap::with_capacity(project.glyphs.len());
    for g in project.glyphs.values() {
        for u in g.all_unicodes() {
            by_unicode.entry(u).or_insert(g);
        }
    }
    let latin: Vec<u32> = "nheoacsdpgbmur".chars().map(|c| c as u32).collect();
    let Some(base) = median_vertical_stem(project, &by_unicode, &home, &latin) else {
        return Vec::new();
    };
    if base < 10.0 {
        return Vec::new();
    }
    let others: &[(&str, &str)] = &[
        ("Greek", "αβγδεζηθικλμνξοπρστυφχψω"),
        ("Cyrillic lowercase", "абвгдежзийклмнопрстуфцчшщ"),
        ("Tamil", "கஙசஞடணதநபமயரலவழளறன"),
        ("Devanagari", "कखगघचछजझटठडढतथदधनपफबभमयरलवशषसह"),
        ("Bengali", "কখগঘচছজঝটঠডঢতথদধনপফবভমযরলশষসহ"),
        ("Malayalam", "കഖഗഘചഛജഝടഠഡഢതഥദധനപഫബഭമയരലവശഷസഹ"),
        ("Telugu", "కఖగఘచఛజఝటఠడఢతథదధనపఫబభమయరలవశషసహ"),
        ("Kannada", "ಕಖಗಘಚಛಜಝಟಠಡಢತಥದಧನಪಫಬಭಮಯರಲವಶಷಸಹ"),
        ("Gujarati", "કખગઘચછજઝટઠડઢતથદધનપફબભમયરલવશષસહ"),
        ("Gurmukhi", "ਕਖਗਘਚਛਜਝਟਠਡਢਤਥਦਧਨਪਫਬਭਮਯਰਲਵਸਹ"),
        ("Oriya", "କଖଗଘଚଛଜଝଟଠଡଢଣତଥଦଧନପଫବଭମଯରଲଶଷସହ"),
        ("Sinhala", "කගචජටඩතදනපබමයරලවශෂසහ"),
        ("Arabic", "ابتثجحخدذرزسشصضطظعغفقكلمنهوي"),
        ("Hebrew", "אבגדהוזחטיכלמנסעפצקרשת"),
        ("Thai", "กขคงจฉชซดตถทธนบปผฝพฟมยรลวสหอ"),
        ("Khmer", "កខគឃងចឆជឈញដឋឌឍណតថទធនបផពភមយរលវសហ"),
        ("Myanmar", "ကခဂဃငစဆဇဈညတထဒဓနပဖဗဘမယရလဝသဟ"),
        ("Lao", "ກຂຄງຈສຊຍດຕຖທນບປຜຝພຟມຢຣລວຫອ"),
        ("Ethiopic", "ሀለሐመሠረሰቀበተነአከወዐዘየደገጠጸፈ"),
        ("Georgian", "აბგდევზთიკლმნოპჟრსტუფქღყშჩცძწჭხჯჰ"),
        ("Armenian", "աբգդեզէըթժիլխկհմնոպսվտր"),
        ("Cherokee", "ᎠᎡᎢᎣᎤᎥᎦᎧᎨᎩᎪᎫᎬᎭᎮᎯᎰᎱᎲᎳᎴᎵ"),
    ];
    let mut warnings = Vec::new();
    for (name, sample) in others {
        let us: Vec<u32> = sample.chars().map(|c| c as u32).collect();
        if let Some(stem) = median_vertical_stem(project, &by_unicode, &home, &us) {
            let pct = ((stem - base) / base) * 100.0;
            if pct.abs() > 10.0 {
                warnings.push(format!(
                    "warn: {name} vertical stems (~{}u) differ by {:+.0}% from Latin (~{}u)",
                    stem.round() as i32,
                    pct,
                    base.round() as i32
                ));
            }
        }
    }
    warnings
}

/// One line per finding, `fail:` for what breaks a release and `warn:` for what to look at.
pub fn check(project: &FontProject) -> Vec<String> {
    let mut out = Vec::new();
    let home = project.default_master_name();
    let layer = |name: &str| project.glyphs.get(name).and_then(|g| g.layers.get(&home).or_else(|| g.layers.values().next()));
    let of = |c: char| project.glyphs.values().find(|g| g.all_unicodes().contains(&(c as u32)));
    let width = |c: char| of(c).and_then(|g| layer(&g.name)).map(|l| l.advance_width);

    if project.family_name.trim().is_empty() || project.family_name.chars().any(|c| !c.is_ascii_alphanumeric() && c != ' ') {
        out.push("fail: the family name should be letters, digits and spaces".into());
    }
    if project.designer.trim().is_empty() {
        out.push("warn: no designer is named".into());
    }
    let names: usize = crate::ttf_compiler::static_names(project, &home).iter().map(|n| n.1.encode_utf16().count() * 2).sum();
    if names > crate::ttf_compiler::NAME_ROOM {
        out.push("fail: the copyright, licence and other texts are too long together: the longest will be left out of the font".into());
    }
    if project.version.split_once('.').is_none_or(|(a, b)| a.parse::<u16>().is_err() || b.is_empty() || !b.chars().all(|c| c.is_ascii_digit())) {
        out.push(format!("warn: the version `{}` is not of the form 1.000", project.version));
    }
    if !project.glyphs.contains_key(".notdef") {
        out.push("warn: no `.notdef` glyph of your own; a box is added on export".into());
    }
    match (width(' '), width('\u{a0}')) {
        (None, _) => out.push("fail: no space (U+0020)".into()),
        (_, None) => out.push("fail: no non-breaking space (U+00A0)".into()),
        (Some(a), Some(b)) if a != b => out.push(format!("fail: space is {a} wide and non-breaking space {b}")),
        _ => {}
    }
    // Basic Latin, when the font is meant to set Latin at all.
    if of('a').is_some() {
        let missing: Vec<String> = ('!'..='~').chain("‘’“”–—…€".chars()).filter(|&c| of(c).is_none()).map(String::from).collect();
        if !missing.is_empty() {
            out.push(format!("warn: basic Latin is missing {}", list(&missing)));
        }
    }
    let digits: Vec<f32> = ('0'..='9').filter_map(width).collect();
    if digits.len() == 10 && digits.iter().any(|w| *w != digits[0]) {
        out.push("warn: the digits have different widths; make them even or offer `tnum`".into());
    }

    let empty: Vec<&String> = project.glyphs.values().filter(|g| g.unicode.is_some_and(|u| char::from_u32(u).is_some_and(|c| !c.is_whitespace() && !c.is_control() && !matches!(u, 0x034F | 0x061C | 0x180E | 0x200B..=0x200F | 0x2028..=0x202F | 0xFE00..=0xFE0F | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB)))).filter(|g| layer(&g.name).is_some_and(|l| l.elements.iter().all(|e| e.contours.is_empty() && e.component_ref.is_none()))).map(|g| &g.name).collect();
    if !empty.is_empty() {
        out.push(format!("fail: encoded but blank: {}", list(&empty)));
    }
    out.extend(shared_lines(project).into_iter().chain(out_of_range(project, None, MAX_COORD)).map(|l| format!("fail: {l}")));
    let open: Vec<&String> = project.glyphs.keys().filter(|n| layer(n).is_some_and(|l| l.elements.iter().filter(|e| e.visible).flat_map(|e| &e.contours).any(|c| !c.closed))).collect();
    if !open.is_empty() {
        out.push(format!("fail: open contours in {}", list(&open)));
    }
    if let Some(w) = crate::ttf_compiler::avar2_warning(project) {
        out.push(format!("warn: {w}"));
    }
    let apart = crate::variations::unmatched(project);
    if !apart.is_empty() && !project.axes.is_empty() {
        out.push(format!("fail: masters do not interpolate in {}", list(&apart)));
    }

    out.extend(crate::collisions::check(project).into_iter().chain(crate::joins::check(project)).map(|l| format!("warn: {l}")));
    out.extend(cross_script_stroke_parity(project));

    let stale = crate::links::stale(project);
    if !stale.is_empty() {
        out.push(format!("warn: metrics formulas or recipes are out of date in {}: run update_links", list(&stale)));
    }

    for m in &project.masters {
        let f = &m.metrics;
        if !(16.0..=16384.0).contains(&f.upm) {
            out.push(format!("fail: {}: {} units per em is outside 16 to 16384", m.name, f.upm));
        }
        let (top, bottom) = project.glyphs.values().filter_map(|g| g.layers.get(&m.name)?.bounds()).fold((0.0f32, 0.0f32), |a, b| (a.0.max(b.3), a.1.min(b.1)));
        let (up, down) = f.win_values();
        if top > up + 0.5 || -bottom > down + 0.5 {
            out.push(format!("warn: {}: outlines reach {} and {}, beyond the Windows ascent {} and descent {}: they may be cut off", m.name, top.round(), bottom.round(), up, down));
        }
        let (asc, desc, gap) = f.hhea_values();
        if asc != f.typo_ascender || desc != f.typo_descender || gap != f.typo_line_gap {
            out.push(format!("warn: {}: the hhea and typo line metrics differ, so line height differs between systems", m.name));
        }
        if gap != 0.0 {
            out.push(format!("warn: {}: the line gap is {}; Google Fonts asks for 0", m.name, gap));
        }
    }
    if out.is_empty() {
        out.push("no findings".into());
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_shared_code_point_and_values_beyond_the_format_are_named() {
        let mut p = crate::opentype::seed_demo_project();
        let run = |p: &mut crate::model::FontProject, id: &str, text: &str| crate::actions::run(p, id, text, &["A".into()]);
        assert!(super::export_warnings(&p, None, super::MAX_COORD).is_empty());
        let said = run(&mut p, "unicode", "004F").unwrap();
        assert!(said.contains("U+004F") && said.contains('O'), "{said}");
        let has = |p: &crate::model::FontProject, what: &str| super::check(p).iter().any(|f| f.starts_with("fail:") && f.contains(what));
        assert!(has(&p, "U+004F belongs to A, O"), "{:?}", super::check(&p));

        for bad in ["-50", "70000"] {
            assert!(run(&mut p, "width", bad).is_err(), "{bad}");
        }
        assert!(run(&mut p, "rsb", "-90000").is_err());
        assert!(run(&mut p, "kern", "A O 40000").is_err());
        run(&mut p, "width", "65535").unwrap();
        assert!(super::out_of_range(&p, None, super::MAX_COORD).is_empty());

        // Values that came from elsewhere are named and end up the same in both formats.
        p.kerning_pairs.insert(("A".into(), "O".into()), 40000);
        for (width, want) in [(70000.0, 65535.0), (-50.0, 0.0), (40000.0, 40000.0)] {
            let l = p.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap();
            l.advance_width = width;
            l.elements[0].contours[0].nodes[0].pt.x = 99999.0;
            for font in [crate::ttf_compiler::compile_static_ttf(&p, "Regular"), crate::otf_cff::compile_static_otf(&p, "Regular")] {
                let back = crate::importers::import_ttf_bytes(&font).unwrap();
                let l = &back.glyphs["A"].layers["Regular"];
                assert_eq!((l.advance_width, l.bounds().unwrap().2), (want, super::MAX_COORD));
            }
        }
        p.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().advance_width = 70000.0;
        for what in ["width", "points further", "kerning beyond"] {
            assert!(has(&p, what), "{what}: {:?}", super::check(&p));
        }
    }

    #[test]
    fn a_missing_space_and_an_open_contour_are_found() {
        let mut p = crate::opentype::seed_demo_project();
        p.glyphs.retain(|_, g| g.unicode != Some(0x20));
        for l in p.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.elements[0].contours[0].closed = false;
        }
        let found = super::check(&p);
        assert!(found.iter().any(|f| f.starts_with("fail: no space")), "{found:?}");
        assert!(found.iter().any(|f| f.starts_with("fail: open contours in A")), "{found:?}");
    }
}
