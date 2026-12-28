//! Text proofs without a window: shape a line of text with the font's own features and
//! kerning, rasterize it (non-zero fill, 4x4 samples per pixel) and write a grey PNG.

use crate::color_paint::{apply, compose, Affine, BlendMode, Part, Shader};
use crate::geometry::flatten_contour;
use crate::model::FontProject;
use std::collections::BTreeMap;

/// A grey image, one byte per pixel, 255 = paper. Text with colour glyphs also has `rgba`.
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    /// The same picture in colour without a background; empty when nothing has a colour.
    pub rgba: Vec<u8>,
}

/// OpenType features and language for shaping, typed as `ss01 -liga cv01=2 lang=ta`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShapeOptions {
    pub features: Vec<([u8; 4], u32)>,
    pub language: Option<String>,
    /// Palette for colour glyphs, from 0: typed as `palette=1`.
    pub palette: usize,
    /// Colour of the text itself.
    pub ink: [u8; 3],
    /// Script whose sample text is used when there is no text: `script=arabic`.
    pub script: Option<String>,
    /// Sizes of a waterfall: `waterfall` or `waterfall=12,24,48`.
    pub sizes: Vec<f32>,
    /// Break lines at this width, in pixels or points: `width=900`.
    pub width: Option<f32>,
    /// Page of a PDF in points: `page=letter`, `page=400x300`, `landscape`.
    pub page: Option<(f32, f32)>,
}

/// Sizes of a waterfall when none are given.
pub const WATERFALL: [f32; 8] = [10.0, 12.0, 16.0, 20.0, 28.0, 40.0, 56.0, 80.0];
const A4: (f32, f32) = (595.0, 842.0);

impl ShapeOptions {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut out = Self::default();
        let mut landscape = false;
        // Commas may stand between features, and inside a list of sizes.
        let words = text.split_whitespace().flat_map(|w| if w.starts_with("waterfall=") { vec![w] } else { w.split(',').collect() });
        for w in words.filter(|w| !w.is_empty()) {
            let above_0 = |t: &str| t.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
            if let Some(s) = w.strip_prefix("script=") {
                out.script = Some(s.to_string());
                continue;
            }
            if w == "waterfall" {
                out.sizes = WATERFALL.to_vec();
                continue;
            }
            if let Some(l) = w.strip_prefix("waterfall=") {
                out.sizes = l.split([',', '/']).map(above_0).collect::<Option<_>>().ok_or_else(|| format!("`{}` is not a list of sizes, such as waterfall=12,24,48", l))?;
                continue;
            }
            if let Some(v) = w.strip_prefix("width=") {
                out.width = Some(above_0(v).ok_or_else(|| format!("`{}` is not a width", v))?);
                continue;
            }
            if w == "landscape" {
                landscape = true;
                continue;
            }
            if let Some(v) = w.strip_prefix("page=") {
                out.page = Some(match v.to_ascii_lowercase().as_str() {
                    "a3" => (842.0, 1191.0),
                    "a4" => A4,
                    "a5" => (420.0, 595.0),
                    "letter" => (612.0, 792.0),
                    o => o.split_once('x').and_then(|(a, b)| Some((above_0(a)?, above_0(b)?))).filter(|p| p.0 >= 72.0 && p.1 >= 72.0 && p.0 <= 14400.0 && p.1 <= 14400.0).ok_or_else(|| format!("`{}` is not a page: a3, a4, a5, letter or width x height in points, such as 400x300", v))?,
                });
                continue;
            }
            if let Some(l) = w.strip_prefix("lang=") {
                out.language = Some(l.to_string());
                continue;
            }
            if let Some(n) = w.strip_prefix("palette=") {
                out.palette = n.parse().map_err(|_| format!("`{}` is not a palette number", n))?;
                continue;
            }
            let (w, off) = w.strip_prefix('-').map_or((w.trim_start_matches('+'), false), |r| (r, true));
            let (tag, value) = w.split_once('=').unwrap_or((w, "1"));
            let tag: [u8; 4] = tag.as_bytes().try_into().map_err(|_| format!("`{}` is not a feature: use four letters, such as ss01 or -liga", tag))?;
            let value = value.parse().map_err(|_| format!("`{}` is not a feature value", value))?;
            out.features.push((tag, if off { 0 } else { value }));
        }
        if landscape {
            let (w, h) = out.page.unwrap_or(A4);
            out.page = Some((w.max(h), w.min(h)));
        }
        Ok(out)
    }

    pub fn page_size(&self) -> (f32, f32) {
        self.page.unwrap_or(A4)
    }

    /// The text to show and a note: `text`, or a sample for the script or language when empty.
    pub fn text_for(&self, project: &FontProject, text: &str) -> Result<(String, String), String> {
        if text.trim().is_empty() {
            return crate::samples::pick(project, self);
        }
        if self.script.is_some() {
            return Err("script= picks a sample text: leave the text empty".into());
        }
        let missing = missing(project, text);
        let note = if missing.is_empty() { String::new() } else { format!("not in this font: {}", missing.iter().take(12).map(|c| c.to_string()).collect::<Vec<_>>().join(" ")) };
        Ok((text.to_string(), note))
    }
}

/// The font as other programs would see it: compiled once, then used to shape any text with its
/// own features, kerning and mark positions.
pub struct Shaper {
    font: Vec<u8>,
    names: Vec<String>,
}

/// A glyph and where it goes, in font units.
pub type Placed = (String, f32, f32);

/// A shaped glyph: where it is drawn, the edge between it and the glyph on its left, and the
/// byte of the text it came from.
pub(crate) struct Spot {
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub pen: f32,
    pub width: f32,
    pub cluster: usize,
}

impl Shaper {
    pub fn new(project: &FontProject, master: &str) -> Self {
        Self { font: crate::ttf_compiler::compile_shaping_ttf(project, master), names: crate::ttf_compiler::static_glyph_names(project) }
    }

    /// The glyphs that the font calls marks.
    pub(crate) fn marks(&self) -> std::collections::HashSet<String> {
        let mut m = crate::gsub::LayoutModel::default();
        crate::gsub::start_reading();
        let gdef = crate::shape_steps::table(&self.font, b"GDEF").and_then(|(a, n)| self.font.get(a..a + n)).unwrap_or(&[]);
        crate::gsub::import_gdef(gdef, &self.names, &mut m);
        m.glyph_class.into_iter().filter(|c| c.1 == 3).map(|c| c.0).collect()
    }

    /// Shape one line. `/name` followed by a space (or the end) picks a glyph by its name.
    pub fn line(&self, project: &FontProject, master: &str, text: &str, opt: &ShapeOptions) -> (Vec<Placed>, f32) {
        // Glyphs picked by name keep their place as private characters, so that kerning with
        // coded neighbours is lost but nothing else changes.
        let mut out = Vec::new();
        let mut x = 0.0f32;
        let mut run = String::new();
        let flush = |run: &mut String, x: &mut f32, out: &mut Vec<Placed>| {
            for g in min_engine::text::shape_font_line(&self.font, run, &opt.features, opt.language.as_deref()).unwrap_or_default() {
                let name = self.names.get(g.gid as usize).cloned().unwrap_or_else(|| ".notdef".into());
                out.push((name, *x + g.dx as f32, g.dy as f32));
                *x += g.advance as f32;
            }
            run.clear();
        };
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            if c == '/' {
                let end = rest[1..].find([' ', '/']).map_or(rest.len(), |i| i + 1);
                if let Some(g) = project.glyphs.get(&rest[1..end]) {
                    rest = rest[end..].strip_prefix(' ').unwrap_or(&rest[end..]);
                    match g.unicode.and_then(char::from_u32) {
                        Some(u) => run.push(u),
                        None => {
                            flush(&mut run, &mut x, &mut out);
                            out.push((g.name.clone(), x, 0.0));
                            x += crate::instances::layer_at(project, &g.name, master).map_or(0.0, |l| l.advance_width);
                        }
                    }
                    continue;
                }
            }
            run.push(c);
            rest = &rest[c.len_utf8()..];
        }
        flush(&mut run, &mut x, &mut out);
        (out, x)
    }

    /// Shape one line and keep where each glyph begins and which text it came from.
    pub(crate) fn spots(&self, project: &FontProject, master: &str, text: &str, opt: &ShapeOptions) -> Vec<Spot> {
        let mut pen = 0.0;
        let Ok(text) = crate::shape_steps::typed(project, text) else {
            // Glyphs without a code point have no text of their own.
            return self.line(project, master, text, opt).0.into_iter().enumerate().map(|(i, (name, x, y))| Spot { name, x, y, pen: x, width: 0.0, cluster: i }).collect();
        };
        min_engine::text::shape_font_line(&self.font, &text, &opt.features, opt.language.as_deref())
            .unwrap_or_default()
            .into_iter()
            .map(|g| {
                let name = self.names.get(g.gid as usize).cloned().unwrap_or_else(|| ".notdef".into());
                let spot = Spot { name, x: pen + g.dx as f32, y: g.dy as f32, pen, width: g.advance as f32, cluster: g.cluster };
                pen += g.advance as f32;
                spot
            })
            .collect()
    }

    /// Break `text` into lines no wider than `width` font units.
    pub fn wrap(&self, project: &FontProject, master: &str, text: &str, opt: &ShapeOptions, width: f32) -> Vec<String> {
        let mut out = Vec::new();
        for para in text.split(['\n', '|']) {
            let mut line = String::new();
            for word in para.split(' ') {
                let next = if line.is_empty() { word.to_string() } else { format!("{} {}", line, word) };
                if !line.is_empty() && self.line(project, master, &next, opt).1 > width {
                    out.push(std::mem::replace(&mut line, word.to_string()));
                } else {
                    line = next;
                }
            }
            out.push(line);
        }
        out
    }
}

/// Characters of `text` that no glyph has. `/name` stands for a glyph.
pub fn missing(project: &FontProject, text: &str) -> std::collections::BTreeSet<char> {
    let has: std::collections::BTreeSet<u32> = project.glyphs.values().flat_map(|g| g.all_unicodes()).collect();
    let mut out = std::collections::BTreeSet::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let end = rest[c.len_utf8()..].find([' ', '/']).map_or(rest.len(), |i| i + c.len_utf8());
        if c == '/' && project.glyphs.contains_key(&rest[1..end]) {
            rest = &rest[end..];
            continue;
        }
        if !c.is_whitespace() && c != '|' && !matches!(c, '\u{200B}'..='\u{200F}') && !has.contains(&(c as u32)) {
            out.insert(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Lines of one size.
pub struct Row {
    pub px: f32,
    pub lines: Vec<String>,
}

/// A shaped line: `base` goes down from the top of the text, `x` is where it starts.
pub struct Line {
    pub placed: Vec<Placed>,
    pub advance: f32,
    pub scale: f32,
    pub px: f32,
    pub top: f32,
    pub base: f32,
    pub height: f32,
    pub rtl: bool,
}

/// `true` when the first letter belongs to a script written from right to left.
fn starts_rtl(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF))
}

/// Shape rows of text and set the lines below each other. Also gives the size of the whole.
pub fn set_rows(project: &FontProject, master: &str, shaper: &Shaper, rows: &[Row], opt: &ShapeOptions) -> Result<(Vec<Line>, f32, f32), String> {
    let m = project.masters.iter().find(|m| m.name == master).ok_or_else(|| format!("no master named `{}`", master))?;
    let (asc, desc, gap) = m.metrics.hhea_values();
    let (mut out, mut width, mut top) = (Vec::new(), 0.0f32, 0.0f32);
    for row in rows {
        let scale = row.px / m.metrics.upm.max(1.0);
        let height = ((asc - desc + gap) * scale).max(row.px);
        for line in &row.lines {
            let (placed, advance) = shaper.line(project, master, line, opt);
            width = width.max(advance * scale);
            out.push(Line { placed, advance, scale, px: row.px, top, base: top + asc * scale, height, rtl: starts_rtl(line) });
            top += height;
        }
    }
    Ok((out, width, top))
}

/// The rows of a proof: one size, or each size of a waterfall, broken at `width`.
pub fn rows(project: &FontProject, master: &str, shaper: &Shaper, text: &str, px: f32, opt: &ShapeOptions, width: Option<f32>) -> Result<Vec<Row>, String> {
    let m = project.masters.iter().find(|m| m.name == master).ok_or_else(|| format!("no master named `{}`", master))?;
    if !px.is_finite() || px <= 0.0 {
        return Err("the size must be above 0".into());
    }
    let sizes = if opt.sizes.is_empty() { vec![px] } else { opt.sizes.clone() };
    let lines = |px: f32| match width {
        Some(w) => shaper.wrap(project, master, text, opt, w * m.metrics.upm / px),
        None => text.split(['\n', '|']).map(|l| l.to_string()).collect(),
    };
    Ok(sizes.into_iter().map(|px| px.clamp(4.0, 1000.0)).map(|px| Row { px, lines: lines(px) }).collect())
}

/// Draw `text` (lines separated by `\n` or `|`) at `px` pixels per em, shaped with the font's
/// own features.
pub fn render_text(project: &FontProject, master: &str, text: &str, px: f32, opt: &ShapeOptions) -> Result<Image, String> {
    let shaper = Shaper::new(project, master);
    let rows = rows(project, master, &shaper, text, px, opt, opt.width)?;
    render_rows(project, master, &shaper, &rows, opt)
}

/// A proof picture. An empty text stands for a sample of the script or language. Also gives
/// notes on what is not shown.
pub fn picture(project: &FontProject, master: &str, text: &str, px: f32, opt: &ShapeOptions) -> Result<(Image, String), String> {
    if opt.page.is_some() {
        return Err("page= and landscape are for proof_pdf; use width= for a picture".into());
    }
    let (chosen, note) = opt.text_for(project, text)?;
    // Samples are long: break them unless a width was given.
    let width = opt.width.or(if text.trim().is_empty() { Some(1400.0) } else { None });
    Ok((render_text(project, master, &chosen, px, &ShapeOptions { width, ..opt.clone() })?, note))
}

pub fn render_lines(project: &FontProject, master: &str, shaper: &Shaper, lines: &[String], px: f32, opt: &ShapeOptions) -> Result<Image, String> {
    render_rows(project, master, shaper, &[Row { px: px.clamp(4.0, 1000.0), lines: lines.to_vec() }], opt)
}

pub fn render_rows(project: &FontProject, master: &str, shaper: &Shaper, rows: &[Row], opt: &ShapeOptions) -> Result<Image, String> {
    let (lines, width, height) = set_rows(project, master, shaper, rows, opt)?;
    let margin = (rows.iter().fold(0.0f32, |a, r| a.max(r.px)) * 0.25).ceil();
    let (w, h) = ((width + 2.0 * margin).ceil() as usize, (height + 2.0 * margin).ceil() as usize);
    if w == 0 || h == 0 || w.saturating_mul(h) > 64_000_000 {
        return Err(format!("the image would be {} x {} pixels: use a smaller size or shorter text", w, h));
    }
    let mut inks: Vec<Inked> = Vec::new();
    let mut cache = Outlines::new();
    let upm = project.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm);
    for line in lines {
        let scale = line.scale;
        let left = margin + if line.rtl { width - line.advance * scale } else { 0.0 };
        for (name, x, y) in line.placed {
            let to = [scale, 0.0, 0.0, -scale, left + x * scale, margin + line.base - y * scale];
            match crate::instances::colors_at(project, &name, master) {
                Some(parts) => inks.extend(ink_parts(project, master, &parts, opt.palette, opt.ink, &to, &mut cache)),
                None if ink_picture(project, &name, upm, &to, &mut inks) => {}
                None => {
                    // Neighbours in the text colour are filled together.
                    if inks.last().is_none_or(|i| i.shader.is_some()) {
                        inks.push(Inked { shader: None, group: 0, opacity: 1.0, blend: BlendMode::SrcOver, edges: Vec::new() });
                    }
                    if let Some(i) = inks.last_mut() {
                        add_edges(&mut i.edges, outline(project, master, &name, &mut cache), &to);
                    }
                }
            }
        }
    }
    if inks.iter().any(|i| i.shader.is_some()) {
        let rgba = paint(inks, w, h, opt.ink);
        let pixels = rgba.chunks(4).map(|p| 255 - p[3]).collect();
        return Ok(Image { width: w, height: h, pixels, rgba });
    }
    let mut pixels = vec![255u8; w * h];
    for i in inks {
        fill(i.edges, w, h, |i, cover| pixels[i] = (pixels[i] as f32 * (1.0 - cover as f32 / 16.0)) as u8);
    }
    Ok(Image { width: w, height: h, pixels, rgba: Vec::new() })
}

type Edges = Vec<(f32, f32, f32, f32)>;
type Outlines = BTreeMap<String, Vec<Vec<crate::model::Pt>>>;

/// A shape on the picture: its outline in samples (four per pixel) and what fills it, `None`
/// for plain text.
struct Inked {
    shader: Option<Shader>,
    group: u32,
    opacity: f32,
    blend: BlendMode,
    edges: Edges,
}

fn outline<'a>(project: &FontProject, master: &str, name: &str, cache: &'a mut Outlines) -> &'a [Vec<crate::model::Pt>] {
    cache.entry(name.to_string()).or_insert_with(|| {
        contours(project, master, name).iter().map(|c| flatten_contour(c, 12)).collect()
    })
}

/// The closed outlines of a glyph with its components.
pub(crate) fn contours(project: &FontProject, master: &str, name: &str) -> Vec<crate::model::Contour> {
    let Some(layer) = crate::instances::layer_at(project, name, master) else { return Vec::new() };
    let mut all = crate::ttf_compiler::resolved_layer_contours(project, &layer, master, 0);
    all.retain(|c| c.closed);
    all
}

/// `to` takes font units to pixels.
fn add_edges(edges: &mut Edges, outline: &[Vec<crate::model::Pt>], to: &Affine) {
    for pts in outline {
        for k in 0..pts.len() {
            let t = |p: crate::model::Pt| apply(to, (p.x, p.y));
            let (a, b) = (t(pts[k]), t(pts[(k + 1) % pts.len()]));
            if a.1 != b.1 {
                edges.push((a.0 * 4.0, a.1 * 4.0, b.0 * 4.0, b.1 * 4.0));
            }
        }
    }
}

/// Fill placed glyphs, outlines only: `put` gets a pixel and how much of it is covered.
pub(crate) fn cover(project: &FontProject, master: &str, placed: &[Placed], to: &Affine, w: usize, h: usize, mut put: impl FnMut(usize, u8)) {
    let mut cache = Outlines::new();
    let mut edges = Edges::new();
    for (name, x, y) in placed {
        let to = [to[0], to[1], to[2], to[3], to[4] + x * to[0], to[5] + y * to[3]];
        add_edges(&mut edges, outline(project, master, name, &mut cache), &to);
    }
    fill(edges, w, h, |i, a| put(i, (a as u32 * 255 / 16).min(255) as u8));
}

/// The picture of a glyph, if it has one that can be drawn.
fn ink_picture(project: &FontProject, name: &str, upm: f32, to: &Affine, inks: &mut Vec<Inked>) -> bool {
    let Some(p) = crate::color_fonts::picture(project, name, upm, upm * to[0].abs()) else { return false };
    let b = p.bounds();
    // From pixels, counted from the top, to the points of the drawing.
    let Some(back) = crate::color_paint::invert(&compose(to, &[p.unit, 0.0, 0.0, -p.unit, b[0], b[3]])) else { return false };
    let mut edges = Vec::new();
    add_edges(&mut edges, &[vec![(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].into_iter().map(|(x, y)| crate::model::Pt::new(x, y)).collect()], to);
    let reach = (back[0].abs().ceil() as usize).clamp(1, 64);
    inks.push(Inked { shader: Some(Shader::Picture { back, size: p.size, rgba: p.rgba, reach }), group: 0, opacity: 1.0, blend: BlendMode::SrcOver, edges });
    true
}

fn ink_parts(project: &FontProject, master: &str, parts: &[Part], palette: usize, ink: [u8; 3], to: &Affine, cache: &mut Outlines) -> Vec<Inked> {
    let one = |p: &Part| {
        let mut edges = Vec::new();
        add_edges(&mut edges, outline(project, master, &p.glyph, cache), &compose(to, &p.place));
        Inked { shader: Some(Shader::new(p, &project.color, palette, ink, to)), group: p.group, opacity: p.opacity, blend: p.blend, edges }
    };
    parts.iter().map(one).collect()
}

/// Blend a sheet with what is below it, also where it is empty: some modes clear there.
fn blend(rgba: &mut [u8], sheet: &mut [u8], mode: BlendMode, opacity: f32) {
    for (below, px) in rgba.chunks_exact_mut(4).zip(sheet.chunks_exact_mut(4)) {
        if below[3] > 0 || px[3] > 0 {
            let f = |p: &[u8]| std::array::from_fn(|i| p[i] as f32 / 255.0);
            let c = mode.mix(f(px), px[3] as f32 / 255.0 * opacity, f(below), below[3] as f32 / 255.0);
            below.copy_from_slice(&c.map(|v| (v * 255.0).round() as u8));
        }
        px.fill(0);
    }
}

/// Lay a colour with straight opacity (0 to 1) over a pixel.
fn lay(px: &mut [u8], c: [f32; 4], a: f32) {
    let under = px[3] as f32 / 255.0 * (1.0 - a);
    let sum = a + under;
    for k in 0..3 {
        px[k] = ((c[k] * 255.0 * a + px[k] as f32 * under) / sum.max(1e-6)).round() as u8;
    }
    px[3] = (sum * 255.0).round() as u8;
}

/// The shapes over each other, as straight RGBA without a background.
fn paint(inks: Vec<Inked>, w: usize, h: usize, ink: [u8; 3]) -> Vec<u8> {
    let plain = Shader::Solid([ink[0] as f32 / 255.0, ink[1] as f32 / 255.0, ink[2] as f32 / 255.0, 1.0]);
    let mut rgba = vec![0u8; w * h * 4];
    // Layers of a group are painted on a sheet of their own first.
    let mut sheet: Vec<u8> = Vec::new();
    let mut drawn: Vec<usize> = Vec::new();
    let mut inks = inks.into_iter().peekable();
    while let Some(i) = inks.next() {
        let shader = i.shader.as_ref().unwrap_or(&plain);
        let own = i.blend != BlendMode::SrcOver || i.group != 0 && i.opacity < 1.0;
        if own && sheet.is_empty() {
            sheet = vec![0u8; w * h * 4];
        }
        let target = if own { &mut sheet } else { &mut rgba };
        fill(i.edges, w, h, |at, cover| {
            let c = shader.at((at % w) as f32 + 0.5, (at / w) as f32 + 0.5);
            let a = cover as f32 / 16.0 * c[3];
            if a > 0.0 {
                if own {
                    drawn.push(at);
                }
                lay(&mut target[at * 4..at * 4 + 4], c, a);
            }
        });
        if i.blend != BlendMode::SrcOver {
            if i.group == 0 || inks.peek().is_none_or(|n| n.group != i.group) {
                blend(&mut rgba, &mut sheet, i.blend, if i.group == 0 { 1.0 } else { i.opacity });
                drawn.clear();
            }
        } else if own && inks.peek().is_none_or(|n| n.group != i.group) {
            for at in drawn.drain(..) {
                let px = &mut sheet[at * 4..at * 4 + 4];
                if px[3] > 0 {
                    lay(&mut rgba[at * 4..at * 4 + 4], [px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0, 1.0], px[3] as f32 / 255.0 * i.opacity);
                    px.fill(0);
                }
            }
        }
    }
    rgba
}

/// The space a glyph's colour layers, or its picture, take in font units.
pub fn color_bounds(project: &FontProject, master: &str, glyph: &str) -> Option<(f32, f32, f32, f32)> {
    if let Some(b) = project.masters.iter().find(|m| m.name == master).and_then(|m| crate::color_fonts::picture_bounds(project, glyph, m.metrics.upm)) {
        return Some((b[0], b[1], b[2], b[3]));
    }
    let mut cache = Outlines::new();
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for part in crate::instances::colors_at(project, glyph, master)?.iter() {
        for p in outline(project, master, &part.glyph, &mut cache).iter().flatten() {
            let (x, y) = apply(&part.place, (p.x, p.y));
            b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
        }
    }
    (b.0 <= b.2).then_some(b)
}

/// A glyph's colour layers on a `w` by `h` picture; `to` takes font units to its pixels.
/// `seen` gets a number that is the same for the same picture and says whether it is known.
#[allow(clippy::too_many_arguments)]
pub fn color_picture(project: &FontProject, master: &str, glyph: &str, palette: usize, ink: [u8; 3], to: &Affine, (w, h): (usize, usize), seen: impl FnOnce(u64) -> bool) -> Option<Vec<u8>> {
    use std::hash::Hasher;
    let mut key = std::collections::hash_map::DefaultHasher::new();
    let pictures = crate::color_fonts::strikes(&project.color, glyph);
    if !pictures.is_empty() && crate::instances::colors_at(project, glyph, master).is_none() {
        let upm = project.masters.iter().find(|m| m.name == master)?.metrics.upm;
        [w as f32, h as f32, upm].into_iter().chain(*to).for_each(|v| key.write_u32(v.to_bits()));
        pictures.iter().for_each(|(ppem, x, y, data)| {
            key.write(data);
            [*ppem as i32, *x, *y].into_iter().for_each(|v| key.write_i32(v));
        });
        let known = seen(key.finish());
        let mut inks = Vec::new();
        return (!known && ink_picture(project, glyph, upm, to, &mut inks)).then(|| paint(inks, w, h, ink));
    }
    let parts = crate::instances::colors_at(project, glyph, master)?;
    let inks = ink_parts(project, master, &parts, palette, ink, to, &mut Outlines::new());
    let mut add = |v: f32| key.write_u32(v.to_bits());
    [w as f32, h as f32].into_iter().chain(*to).for_each(&mut add);
    for i in &inks {
        i.edges.iter().for_each(|e| [e.0, e.1, e.2, e.3].into_iter().for_each(&mut add));
    }
    for i in parts.iter().flat_map(|p| p.fill.inks()) {
        let c = project.color.rgba(palette, i.entry).unwrap_or([ink[0], ink[1], ink[2], 254]);
        c.iter().for_each(|v| add(*v as f32));
    }
    parts.iter().for_each(|p| key.write(p.text().as_bytes()));
    (!seen(key.finish())).then(|| paint(inks, w, h, ink))
}

/// Non-zero fill with 4x4 samples per pixel. `edges` are in samples; `put` gets the pixel and
/// how many of its 16 samples are covered.
fn fill(edges: Vec<(f32, f32, f32, f32)>, w: usize, h: usize, mut put: impl FnMut(usize, u8)) {
    let (top, bottom) = edges.iter().fold((f32::MAX, 0.0f32), |b, e| (b.0.min(e.1).min(e.3), b.1.max(e.1).max(e.3)));
    let first = ((top / 4.0).floor().max(0.0) as usize).min(h);
    let end = ((bottom / 4.0).ceil().max(0.0) as usize).clamp(first, h);
    let mut buckets: Vec<Vec<(f32, i32)>> = vec![Vec::new(); (end - first) * 4];
    for (x0, y0, x1, y1) in edges {
        let (dir, xa, ya, xb, yb) = if y0 < y1 { (1, x0, y0, x1, y1) } else { (-1, x1, y1, x0, y0) };
        let from = ((ya - 0.5).ceil().max(0.0) as usize).max(first * 4);
        for r in from..end * 4 {
            let y = r as f32 + 0.5;
            if y >= yb {
                break;
            }
            buckets[r - first * 4].push((xa + (xb - xa) * (y - ya) / (yb - ya), dir));
        }
    }
    let limit = (w * 4) as f32;
    for (row, four) in buckets.chunks_mut(4).enumerate() {
        let mut cover = vec![0u8; w];
        for bucket in four {
            bucket.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for k in 0..bucket.len() {
                wind += bucket[k].1;
                if wind != 0 && k + 1 < bucket.len() {
                    let (a, b) = ((bucket[k].0 - 0.5).ceil().clamp(0.0, limit) as usize, (bucket[k + 1].0 - 0.5).ceil().clamp(0.0, limit) as usize);
                    (a..b).for_each(|x| cover[x / 4] += 1);
                }
            }
        }
        for (x, c) in cover.into_iter().enumerate().filter(|c| c.1 > 0) {
            put((first + row) * w + x, c);
        }
    }
}

fn crc(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1));
        }
    }
    !c
}

/// Encode as an 8-bit PNG on white (stored, not compressed): grey, or RGB when it has colours.
pub fn encode_png(img: &Image) -> Vec<u8> {
    let mut raw = Vec::with_capacity((img.width + 1) * img.height);
    let colour = !img.rgba.is_empty();
    for y in 0..img.height {
        raw.push(0);
        let row = y * img.width..(y + 1) * img.width;
        if colour {
            let on_white = |p: &[u8]| [p[0], p[1], p[2]].map(|v| 255 - ((255 - v) as u32 * p[3] as u32 / 255) as u8);
            raw.extend(img.rgba[row.start * 4..row.end * 4].chunks(4).flat_map(on_white));
        } else {
            raw.extend_from_slice(&img.pixels[row]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(u8::from(chunks.peek().is_none()));
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &v in &raw {
        a = (a + v as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |tag: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let body: Vec<u8> = tag.iter().chain(data).copied().collect();
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend_from_slice(&(img.width as u32).to_be_bytes());
    head.extend_from_slice(&(img.height as u32).to_be_bytes());
    head.extend_from_slice(&[8, if colour { 2 } else { 0 }, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Element, Glyph, GlyphLayer};

    #[test]
    fn a_square_is_filled_and_the_png_is_well_formed() {
        let mut p = FontProject::new("T");
        let mut g = Glyph::new("A", Some(0x41));
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 1000.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, 1000.0, 700.0)])]));
        p.glyphs.insert("A".into(), g);
        p.kerning_pairs.insert(("A".into(), "A".into()), -100);
        let shaper = Shaper::new(&p, "Regular");
        let none = ShapeOptions::default();
        let (placed, width) = shaper.line(&p, "Regular", "A/A A", &none);
        assert_eq!(placed.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["A", "A", "A"]);
        assert_eq!(width, 2800.0, "two kerned pairs");
        let off = ShapeOptions::parse("-kern lang=ta").unwrap();
        assert_eq!(shaper.line(&p, "Regular", "AAA", &off).1, 3000.0);
        assert!(ShapeOptions::parse("nonsense").is_err());
        assert_eq!(shaper.wrap(&p, "Regular", "A A A", &none, 1500.0).len(), 3);
        let img = render_text(&p, "Regular", "A", 100.0, &none).unwrap();
        let ink = img.pixels.iter().filter(|&&v| v < 128).count() as f32;
        let upm = p.masters[0].metrics.upm;
        let want = (1000.0 / upm * 100.0) * (700.0 / upm * 100.0);
        assert!((ink - want).abs() / want < 0.05, "{} {}", ink, want);
        let png = encode_png(&img);
        assert!(img.rgba.is_empty());
        // The same square as a half see-through red layer.
        let red = p.color.add_entry([255, 0, 0, 128]).unwrap();
        crate::color_fonts::add_own_layer(&mut p, "A", red).unwrap();
        let color = render_text(&p, "Regular", "A", 100.0, &none).unwrap();
        assert_eq!(color.rgba.chunks(4).filter(|c| *c == [255, 0, 0, 128]).count() as f32, img.pixels.iter().filter(|v| **v == 0).count() as f32);
        assert_eq!(encode_png(&color)[25], 2, "RGB");
        // The two halves of a gradient, and a group that is faded as one picture.
        let a = ["A".to_string()];
        let at = |img: &Image, x: usize, y: usize| <[u8; 4]>::try_from(&img.rgba[(y * img.width + x) * 4..][..4]).unwrap();
        crate::actions::run(&mut p, "color_gradient", "0 linear #000000 #ffffff from=0,0 to=1000,0", &a).unwrap();
        let img = render_text(&p, "Regular", "A", 100.0, &none).unwrap();
        let (left, right) = (at(&img, 30, img.height / 2)[0], at(&img, 60, img.height / 2)[0]);
        assert!(left < 30 && right > left + 50, "{} {}", left, right);
        crate::actions::run(&mut p, "color_set", "0 #ff0000", &a).unwrap();
        crate::actions::run(&mut p, "color_add", "A.color1 #0000ff", &a).unwrap();
        crate::actions::run(&mut p, "color_group", "0 1 50", &a).unwrap();
        let img = render_text(&p, "Regular", "A", 100.0, &none).unwrap();
        assert_eq!(at(&img, 50, img.height / 2), [0, 0, 255, 128]);
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(crc(b"IEND"), 0xAE42_6082);
        assert!(render_text(&p, "Nope", "A", 10.0, &none).is_err());
    }

    #[test]
    fn a_waterfall_shows_each_size_and_right_to_left_lines_end_at_the_right() {
        let mut p = FontProject::new("T");
        for (n, u) in [("A", 0x41), ("alef-ar", 0x627)] {
            let mut g = Glyph::new(n, Some(u));
            g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 1000.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, 1000.0, 700.0)])]));
            p.glyphs.insert(n.into(), g);
        }
        let opt = ShapeOptions::parse("waterfall=20,40,80 -liga,kern").unwrap();
        assert_eq!((opt.sizes.as_slice(), opt.features.len()), (&[20.0, 40.0, 80.0][..], 2));
        let (img, note) = picture(&p, "Regular", "AAZ", 10.0, &opt).unwrap();
        assert_eq!(note, "not in this font: Z");
        // Rows of ink: one block per size, each twice as high as the one before.
        let inked: Vec<bool> = (0..img.height).map(|y| img.pixels[y * img.width..(y + 1) * img.width].iter().any(|v| *v < 128)).collect();
        let blocks: Vec<usize> = inked.split(|v| !v).map(|b| b.len()).filter(|n| *n > 0).collect();
        assert_eq!(blocks.len(), 3);
        assert!(blocks[1].abs_diff(blocks[0] * 2) <= 2 && blocks[2].abs_diff(blocks[1] * 2) <= 2, "{:?}", blocks);
        let left = |text: &str| {
            let img = render_text(&p, "Regular", text, 40.0, &ShapeOptions::default()).unwrap();
            let last = &img.pixels[img.width * (img.height * 3 / 4)..];
            (0..img.width).find(|x| (0..last.len() / img.width).any(|y| last[y * img.width + x] < 128)).unwrap()
        };
        assert!(left("AAA|\u{627}") > left("AAA|A") + 30);
        // Lines are broken at the width.
        assert_eq!(rows(&p, "Regular", &Shaper::new(&p, "Regular"), "A A A A", 50.0, &opt, Some(100.0)).unwrap()[2].lines.len(), 2);
        for bad in ["waterfall=a", "width=0", "page=b9", "page=0x0"] {
            assert!(ShapeOptions::parse(bad).is_err(), "{}", bad);
        }
        assert_eq!(ShapeOptions::parse("landscape").unwrap().page_size(), (842.0, 595.0));
        assert!(picture(&p, "Regular", "A", 10.0, &ShapeOptions::parse("page=a4").unwrap()).is_err());
        assert!(picture(&p, "Regular", "A", f32::NAN, &ShapeOptions::default()).is_err());
        assert!(picture(&p, "Regular", "A", 10.0, &ShapeOptions::parse("script=latin").unwrap()).is_err());
    }
}
