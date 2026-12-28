//! Proofs as PDF pages. Letters are drawn as outlines, so the file needs no font: each glyph is
//! stored once in font units and placed where the shaper puts it.

use crate::color_paint::{apply, Affine, Part, Shader};
use crate::model::FontProject;
use crate::proof::{contours, rows, set_rows, ShapeOptions, Shaper};
use std::collections::BTreeMap;

const MARGIN: f32 = 42.0;
/// Pixels on a side of the picture that fills a gradient.
const SHADES: usize = 256;
const STAY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Numbered objects of the file, from 1.
#[derive(Default)]
struct File {
    objects: Vec<Vec<u8>>,
}

impl File {
    fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        self.objects.push(body.into());
        self.objects.len()
    }

    fn stream(&mut self, entries: &str, data: &[u8]) -> usize {
        let packed = crate::brotli::zlib(data);
        let mut body = format!("<< {} /Filter /FlateDecode /Length {} >>\nstream\n", entries, packed.len()).into_bytes();
        body.extend_from_slice(&packed);
        body.extend_from_slice(b"\nendstream");
        self.add(body)
    }

    fn write(self, root: usize, info: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut places = Vec::new();
        for (i, o) in self.objects.iter().enumerate() {
            places.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let table = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1).as_bytes());
        for p in &places {
            out.extend_from_slice(format!("{:010} 00000 n \n", p).as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root {} 0 R /Info {} 0 R >>\nstartxref\n{}\n%%EOF\n", places.len() + 1, root, info, table).as_bytes());
        out
    }
}

fn n(v: f32) -> String {
    let t = format!("{:.4}", v);
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.into() }
}

fn matrix(m: &Affine) -> String {
    m.iter().map(|v| n(*v)).collect::<Vec<_>>().join(" ")
}

/// Text for the document information, any script.
fn title(text: &str) -> String {
    let hex: String = text.encode_utf16().map(|u| format!("{:04X}", u)).collect();
    format!("<FEFF{}>", hex)
}

/// A string for the page captions; `None` when Helvetica cannot show it.
fn caption(text: &str) -> Option<String> {
    text.chars().all(|c| matches!(c, ' '..='~')).then(|| format!("({})", text.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)")))
}

/// The path of a glyph as PDF operators, and its box. Quadratic curves become the same cubic ones.
fn path(project: &FontProject, master: &str, glyph: &str, place: &Affine) -> (String, [f32; 4]) {
    let all = contours(project, master, glyph);
    let text = crate::contour_ops::to_path(&all.iter().collect::<Vec<_>>());
    let mut words = text.split(' ').filter(|w| !w.is_empty());
    let (mut out, mut at) = (String::new(), (0.0, 0.0));
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    while let Some(op) = words.next() {
        let mut point = || {
            let mut v = || words.next().and_then(|w| w.parse::<f32>().ok()).unwrap_or(0.0);
            let p = apply(place, (v(), v()));
            b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
            p
        };
        let (points, op) = match op {
            "M" => (vec![point()], "m"),
            "L" => (vec![point()], "l"),
            "C" => (vec![point(), point(), point()], "c"),
            "Q" => {
                let (q, e) = (point(), point());
                let near = |p: (f32, f32)| (p.0 + (q.0 - p.0) * 2.0 / 3.0, p.1 + (q.1 - p.1) * 2.0 / 3.0);
                (vec![near(at), near(e), e], "c")
            }
            _ => (Vec::new(), "h"),
        };
        points.iter().for_each(|p| out.push_str(&format!("{} {} ", n(p.0), n(p.1))));
        out.push_str(op);
        out.push('\n');
        at = points.last().copied().unwrap_or(at);
    }
    (out, if b[0] > b[2] { [0.0; 4] } else { b })
}

/// What one drawing uses, by name.
#[derive(Default)]
struct Used {
    things: BTreeMap<String, usize>,
    fades: BTreeMap<String, usize>,
}

impl Used {
    fn dictionary(&self) -> String {
        let list = |m: &BTreeMap<String, usize>| m.iter().map(|(k, v)| format!("/{} {} 0 R", k, v)).collect::<Vec<_>>().join(" ");
        format!("/XObject << {} >> /ExtGState << {} >>", list(&self.things), list(&self.fades))
    }
}

struct Maker<'a> {
    project: &'a FontProject,
    master: &'a str,
    opt: &'a ShapeOptions,
    file: File,
    /// Object of each glyph; `None` for blank ones.
    glyphs: BTreeMap<String, Option<usize>>,
    plain: BTreeMap<String, Option<usize>>,
    fades: BTreeMap<u32, usize>,
}

impl Maker<'_> {
    /// An outline that takes the colour it is used with.
    fn outline(&mut self, name: &str) -> Option<usize> {
        if let Some(o) = self.plain.get(name) {
            return *o;
        }
        let (mut p, b) = path(self.project, self.master, name, &STAY);
        let made = if p.is_empty() {
            None
        } else {
            p.push('f');
            Some(self.file.stream(&format!("/Type /XObject /Subtype /Form /BBox [{}]", b.map(n).join(" ")), p.as_bytes()))
        };
        self.plain.insert(name.to_string(), made);
        made
    }

    fn fade(&mut self, used: &mut Used, opacity: f32) -> String {
        let k = (opacity.clamp(0.0, 1.0) * 1000.0).round() as u32;
        let file = &mut self.file;
        let id = *self.fades.entry(k).or_insert_with(|| file.add(format!("<< /Type /ExtGState /ca {} /CA {} >>", n(k as f32 / 1000.0), n(k as f32 / 1000.0))));
        used.fades.insert(format!("F{}", k), id);
        format!("/F{} gs ", k)
    }

    /// How what follows mixes with what is below it.
    fn blend(&mut self, used: &mut Used, mode: Option<&str>) -> String {
        let Some(mode) = mode else { return String::new() };
        let id = self.file.add(format!("<< /Type /ExtGState /BM /{} >>", mode));
        used.fades.insert(format!("B{}", mode), id);
        format!("/B{} gs ", mode)
    }

    /// A gradient, as a picture seen through the outline.
    fn shaded(&mut self, used: &mut Used, part: &Part, shader: &Shader) -> String {
        let (outline, b) = path(self.project, self.master, &part.glyph, &part.place);
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        if outline.is_empty() || w <= 0.0 || h <= 0.0 {
            return String::new();
        }
        let (mut rgb, mut alpha) = (Vec::with_capacity(SHADES * SHADES * 3), Vec::with_capacity(SHADES * SHADES));
        for i in 0..SHADES * SHADES {
            let at = |k: usize| (k as f32 + 0.5) / SHADES as f32;
            let c = shader.at(b[0] + w * at(i % SHADES), b[3] - h * at(i / SHADES));
            rgb.extend(c[..3].iter().map(|v| (v * 255.0).round() as u8));
            alpha.push((c[3] * 255.0).round() as u8);
        }
        let head = format!("/Type /XObject /Subtype /Image /Width {0} /Height {0} /BitsPerComponent 8 /Interpolate true", SHADES);
        let mask = if alpha.iter().all(|a| *a == 255) { String::new() } else { format!(" /SMask {} 0 R", self.file.stream(&format!("{} /ColorSpace /DeviceGray", head), &alpha)) };
        let id = self.file.stream(&format!("{} /ColorSpace /DeviceRGB{}", head, mask), &rgb);
        used.things.insert(format!("I{}", id), id);
        format!("q\n{}W n\n{} 0 0 {} {} {} cm /I{} Do Q\n", outline, n(w), n(h), n(b[0]), n(b[1]), id)
    }

    /// The picture of a glyph at its largest size.
    fn picture(&mut self, name: &str) -> Option<usize> {
        let upm = self.project.masters.iter().find(|m| m.name == self.master)?.metrics.upm;
        let p = crate::color_fonts::picture(self.project, name, upm, f32::MAX)?;
        let rgb: Vec<u8> = p.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
        let alpha: Vec<u8> = p.rgba.chunks_exact(4).map(|c| c[3]).collect();
        let head = format!("/Type /XObject /Subtype /Image /Width {} /Height {} /BitsPerComponent 8 /Interpolate true", p.size.0, p.size.1);
        let mask = self.file.stream(&format!("{} /ColorSpace /DeviceGray", head), &alpha);
        let id = self.file.stream(&format!("{} /ColorSpace /DeviceRGB /SMask {} 0 R", head, mask), &rgb);
        let mut used = Used::default();
        used.things.insert(format!("I{}", id), id);
        let b = p.bounds();
        Some(self.drawing(&format!("q {} 0 0 {} {} {} cm /I{} Do Q\n", n(b[2] - b[0]), n(b[3] - b[1]), n(b[0]), n(b[1]), id), &used, b))
    }

    fn part(&mut self, used: &mut Used, part: &Part) -> String {
        let shader = Shader::new(part, &self.project.color, self.opt.palette, self.opt.ink, &STAY);
        let Shader::Solid(c) = shader else { return self.shaded(used, part, &shader) };
        let Some(id) = self.outline(&part.glyph).filter(|_| c[3] > 0.0) else { return String::new() };
        used.things.insert(format!("G{}", id), id);
        let fade = if c[3] < 1.0 { self.fade(used, c[3]) } else { String::new() };
        format!("q {} cm {}{} {} {} rg /G{} Do Q\n", matrix(&part.place), fade, n(c[0]), n(c[1]), n(c[2]), id)
    }

    /// A drawing in font units, painted as one picture.
    fn drawing(&mut self, content: &str, used: &Used, b: [f32; 4]) -> usize {
        self.file.stream(&format!("/Type /XObject /Subtype /Form /BBox [{}] /Group << /S /Transparency >> /Resources << {} >>", b.map(n).join(" "), used.dictionary()), content.as_bytes())
    }

    fn glyph(&mut self, name: &str) -> Option<usize> {
        if let Some(o) = self.glyphs.get(name) {
            return *o;
        }
        let made = match crate::instances::colors_at(self.project, name, self.master) {
            None => match self.picture(name) {
                Some(id) => Some(id),
                None => self.outline(name),
            },
            Some(parts) => {
                let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                for p in parts.iter() {
                    let (text, o) = path(self.project, self.master, &p.glyph, &p.place);
                    if !text.is_empty() {
                        b = [b[0].min(o[0]), b[1].min(o[1]), b[2].max(o[2]), b[3].max(o[3])];
                    }
                }
                let (mut content, mut used) = (String::new(), Used::default());
                for group in parts.chunk_by(|a, b| a.group == b.group) {
                    let mode = group[0].blend.pdf_name().filter(|_| group[0].group != 0);
                    if group[0].group != 0 && (group[0].opacity < 1.0 || mode.is_some()) {
                        let mut own = Used::default();
                        let inner: String = group.iter().map(|p| self.part(&mut own, p)).collect();
                        let id = self.drawing(&inner, &own, b);
                        used.things.insert(format!("G{}", id), id);
                        let fade = self.fade(&mut used, group[0].opacity) + &self.blend(&mut used, mode);
                        content.push_str(&format!("q {}/G{} Do Q\n", fade, id));
                    } else {
                        for p in group {
                            let drawn = self.part(&mut used, p);
                            match self.blend(&mut used, p.blend.pdf_name()) {
                                mode if mode.is_empty() => content.push_str(&drawn),
                                mode => content.push_str(&format!("q {}{}Q\n", mode, drawn)),
                            }
                        }
                    }
                }
                (b[0] <= b[2]).then(|| self.drawing(&content, &used, b))
            }
        };
        self.glyphs.insert(name.to_string(), made);
        made
    }
}

/// Pages with `text` at `size` points, or a waterfall of sizes. An empty text stands for a
/// sample of the script or language. Also gives notes on what is not shown as asked.
pub fn proof(project: &FontProject, master: &str, text: &str, size: f32, opt: &ShapeOptions) -> Result<(Vec<u8>, usize, String), String> {
    let (text, note) = opt.text_for(project, text)?;
    let mut notes: Vec<String> = Some(note).filter(|s| !s.is_empty()).into_iter().collect();
    let (pw, ph) = opt.page_size();
    // Small pages have small margins, and a waterfall has room for the sizes on the left.
    let margin = MARGIN.min(pw.min(ph) * 0.1);
    let side = if opt.sizes.is_empty() { 0.0 } else { 34.0 };
    let room = pw - 2.0 * margin - side;
    let width = opt.width.unwrap_or(room).min(room);
    let shaper = Shaper::new(project, master);
    let set = rows(project, master, &shaper, &text, size, opt, Some(width))?;
    let (lines, ..) = set_rows(project, master, &shaper, &set, opt)?;
    let deep = ph - 2.0 * margin - 14.0;
    if let Some(l) = lines.iter().find(|l| l.height > deep) {
        return Err(format!("a line of {} points does not fit on the page: use a smaller size or a larger page", n(l.px)));
    }
    let wide = lines.iter().filter(|l| l.advance * l.scale > room + 0.5).count();
    if wide > 0 {
        notes.push(format!("{} line(s) run over the edge of the page: use a smaller size or a larger page", wide));
    }

    let mut make = Maker { project, master, opt, file: File::default(), glyphs: BTreeMap::new(), plain: BTreeMap::new(), fades: BTreeMap::new() };
    let mut pages: Vec<(String, Used)> = vec![Default::default()];
    let (mut start, mut last) = (0.0, 0.0);
    let ink = opt.ink.map(|v| n(v as f32 / 255.0)).join(" ");
    for l in &lines {
        if l.top + l.height - start > deep + 0.01 {
            pages.push(Default::default());
            (start, last) = (l.top, 0.0);
        }
        let Some((content, used)) = pages.last_mut() else { break };
        let base = ph - margin - (l.base - start);
        if side > 0.0 && l.px != last {
            content.push_str(&format!("BT 0.5 g /H 7 Tf {} {} Td ({} pt) Tj ET\n", n(margin), n(base), n(l.px)));
            last = l.px;
        }
        content.push_str(&format!("{} rg\n", ink));
        let left = margin + side + if l.rtl { width - l.advance * l.scale } else { 0.0 };
        for (name, x, y) in &l.placed {
            let Some(id) = make.glyph(name) else { continue };
            used.things.insert(format!("G{}", id), id);
            content.push_str(&format!("q {0} 0 0 {0} {1} {2} cm /G{3} Do Q\n", format_args!("{:.7}", l.scale), n(left + x * l.scale), n(base + y * l.scale), id));
        }
    }

    let count = pages.len();
    let label = [project.family_name.as_str(), master].join(" ");
    let font = make.file.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    // The page tree comes after the pages: a content stream and a page for each, then the tree.
    let tree = make.file.objects.len() + 2 * count + 1;
    let mut kids = String::new();
    for (i, (mut content, used)) in pages.into_iter().enumerate() {
        let foot = caption(&format!("{}  {}/{}", label, i + 1, count)).or_else(|| caption(&format!("{}/{}", i + 1, count))).unwrap_or_default();
        content.push_str(&format!("BT 0.5 g /H 7 Tf {} {} Td {} Tj ET\n", n(margin), n(margin * 0.6), foot));
        let stream = make.file.stream("", content.as_bytes());
        let page = make.file.add(format!(
            "<< /Type /Page /Parent {} 0 R /MediaBox [0 0 {} {}] /Contents {} 0 R /Group << /S /Transparency /CS /DeviceRGB >> /Resources << /Font << /H {} 0 R >> {} >> >>",
            tree, n(pw), n(ph), stream, font, used.dictionary()
        ));
        kids.push_str(&format!("{} 0 R ", page));
    }
    let tree = make.file.add(format!("<< /Type /Pages /Count {} /Kids [{}] >>", count, kids.trim_end()));
    let root = make.file.add(format!("<< /Type /Catalog /Pages {} 0 R >>", tree));
    let info = make.file.add(format!("<< /Title {} /Producer (GlyphForge) >>", title(&label)));
    Ok((make.file.write(root, info), count, notes.join("; ")))
}

/// The `proof_pdf` action: `path.pdf size options | text`. A bare file name goes into `folder`,
/// and `master` is shown unless the values name one.
pub fn action(project: &FontProject, text: &str, folder: &std::path::Path, master: &str) -> Result<String, String> {
    let (head, words) = text.split_once('|').unwrap_or((text, ""));
    // The first `.pdf` that ends a word: folders may have it in their name.
    let ends = |i: &usize| head[i + 4..].chars().next().is_none_or(|c| c.is_whitespace() || c == '"');
    let end = head.to_ascii_lowercase().match_indices(".pdf").map(|m| m.0).find(ends).ok_or("needs a file name ending in .pdf, such as: proof.pdf 36 waterfall | Hamburg")? + 4;
    let (path, mut rest) = (head[..end].trim().trim_matches('"'), head[end..].trim_start_matches('"').trim().to_string());
    // The master stands last, since its name may have spaces.
    let mut master = master.to_string();
    if let Some(i) = rest.find("in=").filter(|i| *i == 0 || rest[..*i].ends_with(' ')) {
        master = rest[i + 3..].trim().to_string();
        rest.truncate(i);
    }
    let first = rest.split_whitespace().next().unwrap_or("").to_string();
    let size = first.parse::<f32>().ok();
    let options = if size.is_some() { rest.trim_start()[first.len()..].to_string() } else { rest };
    save(project, &master, words.trim(), &folder.join(path).to_string_lossy(), size.unwrap_or(36.0), &options).map(|s| s.0)
}

/// Write the pages to a file. Gives a line about it and its size.
pub fn save(project: &FontProject, master: &str, text: &str, path: &str, size: f32, options: &str) -> Result<(String, usize), String> {
    let (bytes, pages, note) = proof(project, master, text, size, &ShapeOptions::parse(options)?)?;
    crate::export::write_file(std::path::Path::new(path), &bytes)?;
    Ok((format!("Wrote {} with {} page{}{}", path, pages, if pages == 1 { "" } else { "s" }, if note.is_empty() { note } else { format!("; {}", note) }), bytes.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Element, Glyph, GlyphLayer};

    fn font() -> FontProject {
        let mut p = FontProject::new("T (1)");
        let mut g = Glyph::new("A", Some(0x41));
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 1000.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, 1000.0, 700.0)])]));
        p.glyphs.insert("A".into(), g);
        p
    }

    /// The streams of a file, unpacked, after checking that its table points at every object.
    fn streams(pdf: &[u8]) -> Vec<String> {
        let find = |from: usize, what: &[u8]| pdf[from..].windows(what.len()).position(|w| w == what).map(|i| from + i);
        let tail = String::from_utf8_lossy(&pdf[pdf.len() - 60..]).to_string();
        let table: usize = tail.split("startxref\n").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        let list = String::from_utf8_lossy(&pdf[table..]).to_string();
        for (i, l) in list.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let at: usize = l[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
        }
        let (mut out, mut at) = (Vec::new(), 0);
        while let Some(s) = find(at, b"\nstream\n") {
            let end = find(s, b"\nendstream").unwrap();
            let data = crate::trace::inflate(&pdf[s + 10..end], 10_000_000).unwrap();
            out.push(String::from_utf8_lossy(&data).to_string());
            at = end;
        }
        out
    }

    #[test]
    fn letters_are_outlines_and_long_texts_get_more_pages() {
        let p = font();
        let (pdf, pages, note) = proof(&p, "Regular", "AAA|A", 100.0, &ShapeOptions::default()).unwrap();
        assert_eq!((pages, note.as_str()), (1, ""));
        let s = streams(&pdf);
        assert_eq!(s.len(), 2, "one outline used four times, one page");
        assert!(s[0].contains("1000 0 l") && s[0].ends_with('f'), "{}", s[0]);
        assert_eq!(s[1].matches(" Do Q").count(), 4);
        assert!(s[1].contains("(T \\(1\\) Regular  1/1)"), "{}", s[1]);
        let (pdf, pages, _) = proof(&p, "Regular", &["A"; 40].join("|"), 100.0, &ShapeOptions::default()).unwrap();
        assert!(pages > 4);
        assert_eq!(streams(&pdf).iter().map(|s| s.matches(" Do Q").count()).sum::<usize>(), 40);
        let (pdf, ..) = proof(&p, "Regular", "A", 10.0, &ShapeOptions::parse("waterfall=20,30").unwrap()).unwrap();
        assert!(streams(&pdf)[1].contains("(20 pt)"));
        assert!(proof(&p, "Regular", "A", 1000.0, &ShapeOptions::default()).is_err());
        assert!(proof(&p, "Regular", &"A".repeat(20), 100.0, &ShapeOptions::default()).unwrap().2.contains("run over"));
        assert!(proof(&p, "Nope", "A", 10.0, &ShapeOptions::default()).is_err());
    }

    #[test]
    fn curves_and_colours_are_kept() {
        let mut p = font();
        let a = ["A".to_string()];
        let l = p.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap();
        l.elements[0].contours = crate::contour_ops::parse_path("M 0 0 Q 300 600 600 0 Z").unwrap();
        assert!(path(&p, "Regular", "A", &STAY).0.contains("200 400 400 400 600 0 c"));
        let red = p.color.add_entry([255, 0, 0, 128]).unwrap();
        crate::color_fonts::add_own_layer(&mut p, "A", red).unwrap();
        let (pdf, ..) = proof(&p, "Regular", "A", 50.0, &ShapeOptions::default()).unwrap();
        assert!(streams(&pdf).iter().any(|s| s.contains("/F502 gs 1 0 0 rg")));
        crate::actions::run(&mut p, "color_gradient", "0 linear #000000 #ffffff", &a).unwrap();
        let (pdf, ..) = proof(&p, "Regular", "A", 50.0, &ShapeOptions::default()).unwrap();
        assert!(streams(&pdf).iter().any(|s| s.contains("W n") && s.contains("/I")));
    }

    #[test]
    fn the_action_reads_its_values() {
        let p = font();
        let file = std::env::temp_dir().join(format!("gf proof {}.pdf", std::process::id()));
        let path = file.to_string_lossy();
        let here = std::path::Path::new("");
        let said = action(&p, &format!("{} 20 page=a5 in=Regular | AA|A", path), here, "Nope").unwrap();
        assert!(said.contains("1 page"), "{}", said);
        assert!(std::fs::read(&file).unwrap().starts_with(b"%PDF-1.4"));
        std::fs::remove_file(&file).unwrap();
        assert!(action(&p, "20 | AA", here, "Regular").unwrap_err().contains(".pdf"));
        assert!(action(&p, &format!("{} in=Nope | AA", path), here, "Regular").is_err() && !file.exists());
        // A bare name goes into the folder, which may itself have `.pdf` in its name.
        let dir = std::env::temp_dir().join(format!("gf.pdfs {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        action(&p, "b.pdf | A", &dir, "Regular").unwrap();
        action(&p, &format!("{}/c.pdf | A", dir.display()), here, "Regular").unwrap();
        assert!(dir.join("b.pdf").exists() && dir.join("c.pdf").exists());
        std::fs::remove_dir_all(&dir).unwrap();
        // Options in the place of the size are refused, not ignored.
        let script = |s: &str| crate::codemode::execute_script(&mut p.clone(), &s.replace("FILE", &path)).error.unwrap_or_default();
        assert!(script("proof_pdf(\"A\", \"FILE\", \"waterfall\")").contains("not a size"));
        assert!(script("proof(\"A\", \"FILE\", \"waterfall\")").contains("not a size") && !file.exists());
    }
}
