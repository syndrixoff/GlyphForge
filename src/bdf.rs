//! BDF bitmap fonts: written from the outlines at chosen pixel sizes, and read as pictures to
//! draw over.

use crate::export::{Batch, Done};
use crate::model::{Background, FontProject, Pt};
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;

const MOST_BYTES: usize = 32 << 20;
const SMALLEST: u32 = 4;
const LARGEST: u32 = 200;
/// Pixels on a side of one glyph, and of all glyphs of a file together.
const MOST_SIDE: usize = 1024;
const MOST_PIXELS: usize = 40_000_000;

/// One glyph as dots, rows from the top. `x` and `y` place the lower left corner from the origin.
struct Dots {
    name: String,
    code: Option<u32>,
    advance: i32,
    w: usize,
    h: usize,
    x: i32,
    y: i32,
    on: Vec<bool>,
}

fn draw(p: &FontProject, master: &str, name: &str, scale: f32) -> Result<Dots, String> {
    let layer = crate::instances::layer_at(p, name, master);
    let advance = layer.map_or(0.0, |l| l.advance_width);
    let mut dots = Dots { name: name.into(), code: None, advance: (advance * scale).round() as i32, w: 0, h: 0, x: 0, y: 0, on: Vec::new() };
    let points: Vec<Pt> = crate::proof::contours(p, master, name).iter().flat_map(|c| crate::geometry::flatten_contour(c, 12)).collect();
    let Some(first) = points.first() else { return Ok(dots) };
    let b = points.iter().fold([first.x, first.y, first.x, first.y], |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]).map(|v| v * scale);
    let (x0, y0, x1, y1) = (b[0].floor(), b[1].floor(), b[2].ceil(), b[3].ceil());
    if !(x1 - x0 <= MOST_SIDE as f32 && y1 - y0 <= MOST_SIDE as f32 && x0.abs() < 1e6 && y0.abs() < 1e6) {
        return Err(format!("`{}` is too large for a bitmap: check its points", name));
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut full = vec![false; w * h];
    // A pixel is on when at least half of it is covered.
    crate::proof::cover(p, master, &[(name.to_string(), 0.0, 0.0)], &[scale, 0.0, 0.0, -scale, -x0, y1], w, h, |i, a| full[i] = a >= 128);
    let lit = |i: usize| full[i];
    let rows: Vec<usize> = (0..h).filter(|y| (0..w).any(|x| lit(y * w + x))).collect();
    let cols: Vec<usize> = (0..w).filter(|x| (0..h).any(|y| lit(y * w + x))).collect();
    let (Some(&top), Some(&bottom), Some(&left), Some(&right)) = (rows.first(), rows.last(), cols.first(), cols.last()) else { return Ok(dots) };
    (dots.w, dots.h) = (right + 1 - left, bottom + 1 - top);
    (dots.x, dots.y) = (x0 as i32 + left as i32, y1 as i32 - bottom as i32 - 1);
    dots.on = (top..=bottom).flat_map(|y| (left..=right).map(move |x| y * w + x)).map(lit).collect();
    Ok(dots)
}

/// A word of a font name, which may not hold the separators of the long name.
fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_graphic() && !"-*?,\"".contains(c) || c == ' ' { c } else { '_' }).collect()
}

/// The text of one bitmap font.
pub fn font(p: &FontProject, master: &str, px: u32) -> Result<String, String> {
    let m = &p.master(master).ok_or_else(|| format!("no master named `{}`", master))?.metrics;
    let scale = px as f32 / m.upm.max(1.0);
    let mut names: Vec<(&String, Vec<u32>)> = p.glyphs.iter().map(|(n, g)| (n, g.all_unicodes())).collect();
    names.sort_by_key(|(n, u)| (u.first().copied().unwrap_or(u32::MAX), n.to_string()));
    let mut glyphs = Vec::new();
    let mut pixels = 0;
    for (name, codes) in names {
        let d = draw(p, master, name, scale)?;
        // An empty glyph counts too: each code point writes it once more.
        pixels += (d.on.len() + 100) * codes.len().max(1);
        if pixels > MOST_PIXELS {
            return Err(format!("the font at {} pixels is too large for a bitmap font", px));
        }
        // A glyph of several code points stands once for each.
        for (i, code) in codes.iter().enumerate().skip(1) {
            glyphs.push(Dots { name: format!("{}.{}", d.name, i), code: Some(*code), on: d.on.clone(), ..d });
        }
        glyphs.push(Dots { code: codes.first().copied(), ..d });
    }
    glyphs.sort_by_key(|g| (g.code.unwrap_or(u32::MAX), g.name.clone()));
    let inked = || glyphs.iter().filter(|g| g.w > 0);
    let (left, low) = (inked().map(|g| g.x).min().unwrap_or(0), inked().map(|g| g.y).min().unwrap_or(0));
    let (right, high) = (inked().map(|g| g.x + g.w as i32).max().unwrap_or(0), inked().map(|g| g.y + g.h as i32).max().unwrap_or(0));
    let (ascent, descent) = ((m.ascender * scale).round() as i32, (-m.descender * scale).round() as i32);
    let points = (px as f32 * 72.0 / 75.0).round().max(1.0) as u32;
    let average = (glyphs.iter().map(|g| g.advance as i64 * 10).sum::<i64>() / glyphs.len().max(1) as i64).max(0);
    let (family, weight, slant) = (plain(&p.family_name), plain(master), if m.italic_angle != 0.0 { "I" } else { "R" });
    let properties = [
        format!("FAMILY_NAME \"{}\"", family),
        format!("WEIGHT_NAME \"{}\"", weight),
        format!("SLANT \"{}\"", slant),
        format!("PIXEL_SIZE {}", px),
        format!("POINT_SIZE {}", points * 10),
        "RESOLUTION_X 75".into(),
        "RESOLUTION_Y 75".into(),
        "SPACING \"P\"".into(),
        format!("AVERAGE_WIDTH {}", average),
        "CHARSET_REGISTRY \"ISO10646\"".into(),
        "CHARSET_ENCODING \"1\"".into(),
        format!("FONT_ASCENT {}", ascent),
        format!("FONT_DESCENT {}", descent),
    ];
    let mut out = format!(
        "STARTFONT 2.1\nFONT -GlyphForge-{family}-{weight}-{slant}-Normal--{px}-{}-75-75-P-{average}-ISO10646-1\nSIZE {points} 75 75\nFONTBOUNDINGBOX {} {} {} {}\nSTARTPROPERTIES {}\n{}\nENDPROPERTIES\nCHARS {}\n",
        points * 10,
        right - left,
        high - low,
        left,
        low,
        properties.len(),
        properties.join("\n"),
        glyphs.len()
    );
    for g in &glyphs {
        let name: String = g.name.chars().filter(|c| c.is_ascii_graphic()).collect();
        let code = g.code.map_or(-1, |c| c as i64);
        let swidth = (g.advance as f32 * 1000.0 / px as f32).round() as i32;
        out.push_str(&format!("STARTCHAR {}\nENCODING {}\nSWIDTH {} 0\nDWIDTH {} 0\nBBX {} {} {} {}\nBITMAP\n", if name.is_empty() { "unnamed" } else { &name }, code, swidth, g.advance, g.w, g.h, g.x, g.y));
        for row in g.on.chunks(g.w.max(1)) {
            for byte in row.chunks(8) {
                let v = byte.iter().enumerate().fold(0u8, |v, (i, on)| v | (u8::from(*on) << (7 - i)));
                out.push_str(&format!("{:02X}", v));
            }
            out.push('\n');
        }
        out.push_str("ENDCHAR\n");
    }
    out.push_str("ENDFONT\n");
    Ok(out)
}

/// `sizes [folder] in=master`: one file for each size.
pub fn export(p: &FontProject, text: &str, master: &str, dir: &Path) -> Result<Done, String> {
    let p = &*crate::glyph_meta::exported(p);
    let (words, master) = crate::outputs::master_of(p, text, master)?;
    let mut sizes: Vec<u32> = Vec::new();
    let mut rest = words.trim();
    loop {
        let (word, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let Ok(n) = word.trim_end_matches(',').parse::<u32>() else { break };
        if !(SMALLEST..=LARGEST).contains(&n) {
            return Err(format!("needs pixel sizes from {} to {}, not {}", SMALLEST, LARGEST, n));
        }
        if !sizes.contains(&n) {
            sizes.push(n);
        }
        rest = more.trim_start();
    }
    if sizes.is_empty() {
        return Err("needs pixel sizes, such as 12 16 24".into());
    }
    let dir = dir.join(rest.trim_matches('"'));
    let part = |s: &str| s.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect::<String>();
    let (mut batch, mut done) = (Batch::default(), Done::default());
    for px in sizes {
        let text = font(p, &master, px)?;
        let file = dir.join(format!("{}-{}-{}.bdf", part(&p.family_name), part(&master), px));
        batch.add(&file, text.as_bytes())?;
        done.files.push((file, text.len()));
    }
    batch.finish()?;
    done.notes.push("Bitmaps come from the outlines alone, without hinting; kerning, features and colours are not in BDF".into());
    Ok(done)
}

/// A glyph read from a file.
struct Read {
    name: String,
    code: Option<u32>,
    bbx: [i32; 4],
    ink: Vec<u8>,
}

struct Bitmaps {
    pixel_size: f32,
    glyphs: Vec<Read>,
}

fn read(data: &[u8]) -> Result<Bitmaps, String> {
    if data.len() > MOST_BYTES {
        return Err("the BDF file is larger than 32 MB".into());
    }
    let text = String::from_utf8_lossy(data);
    let mut lines = text.lines().map(str::trim);
    if !lines.next().is_some_and(|l| l.starts_with("STARTFONT")) {
        return Err("this is not a BDF file".into());
    }
    let ints = |s: &str| s.split_whitespace().map_while(|w| w.parse::<i32>().ok()).collect::<Vec<_>>();
    let (mut pixel, mut points, mut ascent, mut descent, mut high) = (0, None, 0i32, 0i32, 0);
    let mut glyphs: Vec<Read> = Vec::new();
    let mut now: Option<Read> = None;
    let mut pixels = 0;
    while let Some(line) = lines.next() {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let v = ints(rest);
        match word {
            "PIXEL_SIZE" => pixel = v.first().copied().unwrap_or(0),
            "SIZE" if v.len() >= 3 => points = Some((v[0], v[2])),
            "FONT_ASCENT" => ascent = v.first().copied().unwrap_or(0),
            "FONT_DESCENT" => descent = v.first().copied().unwrap_or(0),
            "FONTBOUNDINGBOX" => high = v.get(1).copied().unwrap_or(0),
            "STARTCHAR" => now = Some(Read { name: rest.trim().into(), code: None, bbx: [0; 4], ink: Vec::new() }),
            "ENCODING" => {
                if let Some(g) = now.as_mut() {
                    g.code = v.first().and_then(|c| u32::try_from(*c).ok());
                }
            }
            "BBX" => {
                if let (Some(g), &[w, h, x, y]) = (now.as_mut(), v.as_slice()) {
                    if !(0..=MOST_SIDE as i32).contains(&w) || !(0..=MOST_SIDE as i32).contains(&h) || x.abs() > 10_000 || y.abs() > 10_000 {
                        return Err(format!("`{}` has a bounding box that cannot be right", g.name));
                    }
                    g.bbx = [w, h, x, y];
                }
            }
            "BITMAP" => {
                let Some(g) = now.as_mut() else { continue };
                let (w, h) = (g.bbx[0] as usize, g.bbx[1] as usize);
                pixels += w * h;
                if pixels > MOST_PIXELS {
                    return Err("the BDF file holds too many pixels".into());
                }
                g.ink = Vec::with_capacity(w * h);
                for _ in 0..h {
                    let row = lines.next().unwrap_or("").as_bytes();
                    if row.len() < w.div_ceil(8) * 2 {
                        return Err(format!("a bitmap row of `{}` is cut off", g.name));
                    }
                    for x in 0..w {
                        let digit = (row[x / 4] as char).to_digit(16).ok_or_else(|| format!("a bitmap row of `{}` is damaged", g.name))?;
                        g.ink.push(if digit & (8 >> (x % 4)) != 0 { 255 } else { 0 });
                    }
                }
            }
            "ENDCHAR" => glyphs.extend(now.take()),
            _ => {}
        }
        if glyphs.len() > 100_000 {
            return Err("the BDF file has too many glyphs".into());
        }
    }
    let by_points = points.map_or(0, |(p, dpi)| (p as i64 * dpi as i64 / 72) as i32);
    let size = [pixel, by_points, ascent.saturating_add(descent), high].into_iter().find(|v| (1..=MOST_SIDE as i32).contains(v));
    let pixel_size = size.ok_or("the BDF file does not say its size")? as f32;
    Ok(Bitmaps { pixel_size, glyphs })
}

/// `path.bdf [replace]`: the bitmaps go behind the glyphs of the same code point, or name.
pub fn background(p: &mut FontProject, text: &str, names: &[String]) -> Result<String, String> {
    let (path, replace) = match text.trim().strip_suffix(" replace") {
        Some(path) => (path.trim(), true),
        None => (text.trim(), false),
    };
    let path = path.trim_matches('"');
    if path.is_empty() {
        return Err("needs a .bdf file".into());
    }
    let fail = |e: std::io::Error| format!("needs a file it can read: {}: {}", path, e);
    if !std::fs::metadata(path).map_err(fail)?.is_file() {
        return Err(format!("needs a file, and {} is not one", path));
    }
    let mut data = Vec::new();
    std::fs::File::open(path).map_err(fail)?.take(MOST_BYTES as u64 + 1).read_to_end(&mut data).map_err(fail)?;
    let font = read(&data).map_err(|e| format!("cannot read {}: {}", path, e))?;
    let unit = p.masters.first().map_or(1000.0, |m| m.metrics.upm) / font.pixel_size;
    let mut by_code = BTreeMap::new();
    let mut by_name = BTreeMap::new();
    for g in font.glyphs.iter().filter(|g| !g.ink.is_empty() && g.ink.len() == (g.bbx[0] * g.bbx[1]) as usize) {
        if let Some(c) = g.code {
            by_code.entry(c).or_insert(g);
        }
        by_name.entry(g.name.as_str()).or_insert(g);
    }
    let (mut set, mut kept, mut none) = (0, 0, 0);
    for name in names {
        let Some(glyph) = p.glyphs.get_mut(name) else { continue };
        let Some(g) = glyph.all_unicodes().iter().find_map(|c| by_code.get(c)).or_else(|| by_name.get(name.as_str())) else {
            none += 1;
            continue;
        };
        if glyph.background.is_some() && !replace {
            kept += 1;
            continue;
        }
        let [w, h, x, y] = g.bbx;
        glyph.background = Some(Background { width: w as usize, height: h as usize, ink: std::sync::Arc::new(g.ink.clone()), left: x as f32 * unit, bottom: y as f32 * unit, top: (y + h) as f32 * unit });
        set += 1;
    }
    if set == 0 && kept == 0 {
        return Err(format!("the BDF file has no bitmap for {}", if names.len() == 1 { format!("`{}`", names[0]) } else { "any of these glyphs".into() }));
    }
    let mut said = format!("Bitmaps of {} pixels behind {} glyph(s)", font.pixel_size, set);
    if kept > 0 {
        said.push_str(&format!("; {} had a picture already, which stays (add `replace` to change it)", kept));
    }
    if none > 0 {
        said.push_str(&format!("; {} have none in the file", none));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Element, Glyph, GlyphLayer};

    fn square() -> FontProject {
        let mut p = FontProject::new("T-1");
        let mut g = Glyph::new("A", Some(0x41));
        g.extra_unicodes = vec![0x391];
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 600.0, vec![Element::outline("o", vec![Contour::rect(100.0, -100.0, 500.0, 700.0)])]));
        p.glyphs.insert("A".into(), g);
        p.glyphs.insert("space".into(), Glyph::new("space", Some(32)));
        p.masters.iter_mut().for_each(|m| (m.metrics.upm, m.metrics.ascender, m.metrics.descender) = (1000.0, 800.0, -200.0));
        p
    }

    #[test]
    fn outlines_become_dots_and_come_back_in_place() {
        let mut p = square();
        let text = font(&p, "Regular", 10).unwrap();
        assert!(text.starts_with("STARTFONT 2.1\nFONT -GlyphForge-T_1-Regular-R-Normal--10-"), "{}", text);
        assert!(text.contains("CHARS 3\n") && text.contains("FONTBOUNDINGBOX 4 8 1 -1\n"), "{}", text);
        assert!(text.contains("STARTCHAR A\nENCODING 65\nSWIDTH 600 0\nDWIDTH 6 0\nBBX 4 8 1 -1\nBITMAP\nF0\n"), "{}", text);
        assert!(text.contains("STARTCHAR A.1\nENCODING 913\n") && text.contains("BBX 0 0 0 0\nBITMAP\nENDCHAR"));
        let file = std::env::temp_dir().join(format!("gf-bdf-{}.bdf", std::process::id()));
        std::fs::write(&file, &text).unwrap();
        let path = file.to_string_lossy().to_string();
        let names = ["A".to_string(), "space".to_string()];
        let said = background(&mut p, &path, &names).unwrap();
        assert!(said.contains("behind 1 glyph") && said.contains("1 have none"), "{}", said);
        let b = p.glyphs["A"].background.clone().unwrap();
        assert_eq!((b.width, b.height, b.left, b.bottom, b.top), (4, 8, 100.0, -100.0, 700.0));
        assert!(b.ink.iter().all(|v| *v == 255));
        assert!(background(&mut p, &path, &names).unwrap().contains("which stays"));
        assert!(background(&mut p, &format!("{} replace", path), &names).unwrap().contains("behind 1"));
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn files_are_written_and_wrong_values_are_refused() {
        let p = square();
        let dir = std::env::temp_dir().join(format!("gf-bdf-out-{}", std::process::id()));
        let done = export(&p, "8, 16 bitmaps in=Regular", "Regular", &dir).unwrap();
        assert_eq!(done.files.len(), 2);
        assert!(dir.join("bitmaps/T-1-Regular-16.bdf").exists());
        std::fs::remove_dir_all(&dir).unwrap();
        for bad in ["", "3", "999", "12 in=Nope"] {
            assert!(export(&p, bad, "Regular", &dir).is_err(), "{}", bad);
        }
        assert!(!dir.exists());
    }

    #[test]
    fn damaged_bitmap_files_are_refused_or_read() {
        let whole = font(&square(), "Regular", 12).unwrap().into_bytes();
        for cut in 0..whole.len() {
            let _ = read(&whole[..cut]);
        }
        assert!(read(b"nothing").is_err());
        assert!(read(b"STARTFONT 2.1\nPIXEL_SIZE 9\nSTARTCHAR a\nBBX 100000 100000 0 0\n").is_err());
        assert!(read(b"STARTFONT 2.1\nPIXEL_SIZE 9\nSTARTCHAR a\nBBX 8 2 0 0\nBITMAP\nZZ\nFF\n").is_err());
    }
}
