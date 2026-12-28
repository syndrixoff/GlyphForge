//! Page artwork as outlines: PDF, Adobe Illustrator and EPS files. The shapes go the way SVG
//! shapes go; this file holds what the two readers share.

mod eps;
mod pdf_read;

use crate::svg_import::{assemble, mul, Artwork, Cap, Join, Notes, Shape, Step, Style, Sub, M, P};
use std::collections::BTreeSet;

const MOST_BYTES: usize = 32 << 20;
/// Lines and curves of one drawing.
const MOST_SEGMENTS: usize = 20_000;
/// Segments of stroked lines, which cost many times more.
const MOST_STROKED: usize = 4_000;
const MOST_SHAPES: usize = 5_000;
/// Pairs of segments that are near each other; merging shapes looks at each.
const MOST_PAIRS: usize = 300_000;
const MOST_CROSSINGS: usize = 6_000;
const MOST_STROKE_PAIRS: usize = 40_000;
const FAR: f64 = 1e7;

/// The path being built, in page units.
#[derive(Clone, Default)]
struct Pen {
    subs: Vec<Sub>,
    cur: Option<P>,
    steps: usize,
}

impl Pen {
    fn spend(&mut self) -> Result<(), String> {
        self.steps += 1;
        if self.steps > MOST_SEGMENTS {
            return Err(too_much());
        }
        Ok(())
    }

    fn move_to(&mut self, p: P) -> Result<(), String> {
        self.spend()?;
        // A move after a move replaces it.
        if self.subs.last().is_some_and(|s| s.steps.is_empty() && !s.closed) {
            self.subs.pop();
        }
        self.subs.push(Sub { start: p, steps: Vec::new(), closed: false });
        self.cur = Some(p);
        Ok(())
    }

    fn step(&mut self, step: Step) -> Result<(), String> {
        self.spend()?;
        let from = self.cur.ok_or("the file draws a line without a starting point")?;
        // After closing, drawing goes on from the start of the closed part.
        if self.subs.last().is_none_or(|s| s.closed) {
            self.subs.push(Sub { start: from, steps: Vec::new(), closed: false });
        }
        self.cur = Some(match step {
            Step::Line(p) | Step::Quad(_, p) | Step::Cubic(_, _, p) => p,
        });
        if let Some(s) = self.subs.last_mut() {
            s.steps.push(step);
        }
        Ok(())
    }

    fn close(&mut self) {
        if let Some(s) = self.subs.last_mut() {
            s.closed = true;
            self.cur = Some(s.start);
        }
    }

    fn clear(&mut self) {
        *self = Pen { steps: self.steps, ..Pen::default() };
    }

    fn bounds(&self) -> Option<[f64; 4]> {
        let ends = self.subs.iter().flat_map(|s| std::iter::once(s.start).chain(s.steps.iter().map(|s| match *s {
            Step::Line(p) | Step::Quad(_, p) | Step::Cubic(_, _, p) => p,
        })));
        ends.fold(None, |b: Option<[f64; 4]>, p| Some(b.map_or([p.0, p.1, p.0, p.1], |b| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])))
    }
}

/// A colour as the painting cares about it: its name, and whether it is white.
#[derive(Clone, PartialEq)]
struct Paint {
    name: String,
    white: bool,
}

impl Paint {
    fn black() -> Paint {
        Paint::gray(0.0)
    }

    fn gray(g: f64) -> Paint {
        Paint::rgb(g, g, g)
    }

    fn rgb(r: f64, g: f64, b: f64) -> Paint {
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Paint { name: format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)), white: r.min(g).min(b) > 0.99 }
    }

    fn cmyk(c: f64, m: f64, y: f64, k: f64) -> Paint {
        Paint { name: format!("cmyk {:.2} {:.2} {:.2} {:.2}", c, m, y, k), white: c.max(m).max(y).max(k) < 0.01 }
    }

    /// One ink, from none (0) to full (1).
    fn tint(t: f64) -> Paint {
        Paint { name: "a spot colour".into(), white: t < 0.01 }
    }
}

/// How the next path is painted.
#[derive(Clone)]
struct Gs {
    /// From the units of the file to page units, y up.
    m: M,
    fill: Paint,
    stroke: Paint,
    width: f64,
    cap: Cap,
    join: Join,
    miter: f64,
    dashed: bool,
    alpha: [f64; 2],
    /// The one number of a colour is an amount of ink, not of light.
    ink: bool,
}

impl Gs {
    fn new(m: M) -> Gs {
        Gs { m, fill: Paint::black(), stroke: Paint::black(), width: 1.0, cap: Cap::Butt, join: Join::Miter, miter: 10.0, dashed: false, alpha: [1.0; 2], ink: false }
    }

    fn set_cap(&mut self, v: f64) {
        self.cap = [Cap::Butt, Cap::Round, Cap::Square][(v.max(0.0) as usize).min(2)];
    }

    fn set_join(&mut self, v: f64) {
        self.join = [Join::Miter, Join::Round, Join::Bevel][(v.max(0.0) as usize).min(2)];
    }
}

/// What has been painted so far.
#[derive(Default)]
struct Page {
    shapes: Vec<Shape>,
    notes: Notes,
    stroked: usize,
    /// Segments of all paintings: one path can be painted again and again.
    painted: usize,
    /// The drawing area, y up: left, bottom, right, top.
    area: Option<[f64; 4]>,
}

impl Page {
    fn paint(&mut self, pen: &Pen, gs: &Gs, fill: Option<bool>, stroke: bool) -> Result<(), String> {
        let subs: Vec<Sub> = pen.subs.iter().filter(|s| !s.steps.is_empty()).cloned().collect();
        if subs.is_empty() || (fill.is_none() && !stroke) {
            return Ok(());
        }
        self.painted += subs.iter().map(|s| s.steps.len()).sum::<usize>();
        if self.painted > MOST_SEGMENTS * 2 {
            return Err("the artwork paints more than 40000 path segments".into());
        }
        let grown = (gs.m[0] * gs.m[3] - gs.m[1] * gs.m[2]).abs().sqrt();
        let width = gs.width * grown;
        let mut stroke = stroke;
        if stroke && width <= 1e-6 {
            self.notes.add("hairlines, which have no width");
            stroke = false;
        }
        if stroke {
            self.stroked += subs.iter().map(|s| s.steps.len()).sum::<usize>();
            if self.stroked > MOST_STROKED {
                return Err("the artwork has more than 4000 stroked segments: turn the strokes into outlines in the drawing program".into());
            }
            if gs.m[0].hypot(gs.m[1]) > gs.m[2].hypot(gs.m[3]) * 1.01 || gs.m[2].hypot(gs.m[3]) > gs.m[0].hypot(gs.m[1]) * 1.01 {
                self.notes.add("unevenly scaled strokes, drawn with an even width");
            }
        }
        if self.shapes.len() >= MOST_SHAPES {
            return Err("the artwork has more than 5000 shapes".into());
        }
        let name = |on: bool, p: &Paint| if on { p.name.clone() } else { "none".into() };
        let style = Style {
            fill: name(fill.is_some(), &gs.fill),
            evenodd: fill == Some(true),
            stroke: name(stroke, &gs.stroke),
            width,
            cap: gs.cap,
            join: gs.join,
            miter: gs.miter,
            dashed: gs.dashed,
            opacity: gs.alpha,
            knockout: [gs.fill.white, gs.stroke.white],
            ..Style::plain()
        };
        // Artwork is assembled with y down.
        self.shapes.push(Shape { subs, m: [1.0, 0.0, 0.0, -1.0, 0.0, 0.0], style });
        Ok(())
    }

    /// Clipping is left out; a clip around the whole page changes nothing.
    fn clip(&mut self, pen: &Pen) {
        let whole = match (pen.bounds(), self.area) {
            (Some(b), Some(a)) => pen.subs.len() == 1 && pen.subs[0].steps.iter().all(|s| matches!(s, Step::Line(_))) && b[0] <= a[0] + 1.0 && b[1] <= a[1] + 1.0 && b[2] >= a[2] - 1.0 && b[3] >= a[3] - 1.0,
            _ => false,
        };
        if !whole {
            self.notes.add("clipping paths, which were not applied");
        }
    }

    fn artwork(mut self) -> Result<Artwork, String> {
        if crowded(&self.shapes) {
            return Err("too many lines of the artwork cross or crowd each other to be merged".into());
        }
        // White on nothing would vanish: artwork that is all white is taken as ink.
        let painted = |s: &Shape| [(&s.style.fill, s.style.knockout[0]), (&s.style.stroke, s.style.knockout[1])].iter().filter(|p| p.0 != "none").any(|p| !p.1);
        if !self.shapes.is_empty() && !self.shapes.iter().any(painted) {
            self.shapes.iter_mut().for_each(|s| s.style.knockout = [false; 2]);
            self.notes.add("white as the only paint, which became ink");
        } else if self.shapes.iter().any(|s| (s.style.fill != "none" && s.style.knockout[0]) || (s.style.stroke != "none" && s.style.knockout[1])) {
            self.notes.add("white shapes, which cut into what lies below them");
        }
        let frame = self.area.map(|a| [a[0], -a[3], a[2] - a[0], a[3] - a[1]]);
        assemble(self.shapes, self.notes, BTreeSet::new(), frame)
    }
}

fn too_much() -> String {
    "the artwork has more than 20000 path segments: keep only the drawing of this glyph in the file".into()
}

/// One segment as far as the cost of merging goes.
struct Piece {
    area: [f64; 4],
    ends: (P, P),
    stroked: bool,
}

/// Whether two straight lines cross between their ends.
fn cross(a: (P, P), b: (P, P)) -> bool {
    let side = |l: (P, P), p: P| (l.1 .0 - l.0 .0) * (p.1 - l.0 .1) - (l.1 .1 - l.0 .1) * (p.0 - l.0 .0);
    side(a, b.0) * side(a, b.1) < 0.0 && side(b, a.0) * side(b, a.1) < 0.0
}

/// Whether merging the shapes would take too long. The time goes up steeply with the places
/// where lines cross, and with wide strokes that lie over each other.
fn crowded(shapes: &[Shape]) -> bool {
    let mut pieces: Vec<Piece> = Vec::new();
    for s in shapes {
        let stroked = s.style.stroke != "none";
        let half = if stroked { s.style.width / 2.0 } else { 0.0 };
        let mut add = |all: [P; 4]| {
            let b = all.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
            pieces.push(Piece { area: [b[0] - half, b[1] - half, b[2] + half, b[3] + half], ends: (all[0], all[3]), stroked });
        };
        for sub in &s.subs {
            let mut now = sub.start;
            for step in &sub.steps {
                let (handles, end) = match *step {
                    Step::Line(p) => ([now, p], p),
                    Step::Quad(q, p) => ([q, q], p),
                    Step::Cubic(a, b, p) => ([a, b], p),
                };
                add([now, handles[0], handles[1], end]);
                now = end;
            }
            // Filling closes the path.
            if now != sub.start {
                add([now, now, sub.start, sub.start]);
            }
        }
    }
    pieces.sort_by(|a, b| a.area[0].total_cmp(&b.area[0]));
    let (mut pairs, mut crossings, mut strokes) = (0, 0, 0);
    for (i, a) in pieces.iter().enumerate() {
        for b in pieces[i + 1..].iter().take_while(|b| b.area[0] <= a.area[2]) {
            if a.area[1] <= b.area[3] && b.area[1] <= a.area[3] {
                pairs += 1;
                let stroked = a.stroked || b.stroked;
                // A stroke has two sides, so it crosses four times as often.
                strokes += usize::from(stroked);
                crossings += usize::from(cross(a.ends, b.ends)) * if stroked { 4 } else { 1 };
            }
        }
        if pairs > MOST_PAIRS || crossings > MOST_CROSSINGS || strokes > MOST_STROKE_PAIRS {
            return true;
        }
    }
    false
}

/// A number that can be a coordinate.
fn near(v: f64) -> Result<f64, String> {
    if v.is_finite() && v.abs() < FAR {
        Ok(v)
    } else {
        Err("the file has coordinates that are far too large".into())
    }
}

fn point(m: M, x: f64, y: f64) -> Result<P, String> {
    let p = crate::svg_import::at(m, (x, y));
    Ok((near(p.0)?, near(p.1)?))
}

fn concat(m: M, by: M) -> Result<M, String> {
    let out = mul(m, by);
    out.iter().try_for_each(|v| near(*v).map(|_| ()))?;
    Ok(out)
}

/// The bytes of an SVG, PDF, AI or EPS drawing as outlines, and which of them it was.
/// `page` counts the pages of a PDF from 1.
pub fn read(data: &[u8], page: Option<usize>) -> Result<(Artwork, &'static str), String> {
    if data.len() > MOST_BYTES {
        return Err("the artwork file is larger than 32 MB".into());
    }
    let head = &data[..data.len().min(1024)];
    let postscript = data.starts_with(b"%!") || data.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]);
    // An SVG may mention `%PDF-` in a comment.
    let text = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    let markup = text.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'<');
    let pdf = !postscript && !markup && head.windows(5).any(|w| w == b"%PDF-");
    if !pdf && page.is_some() {
        return Err("only PDF and AI files have pages".into());
    }
    if pdf {
        let ai = data.windows(14).any(|w| w == b"/AIPrivateData");
        return Ok((pdf_read::read(data, page.unwrap_or(1))?.artwork()?, if ai { "AI" } else { "PDF" }));
    }
    if postscript {
        return Ok((eps::read(data)?.artwork()?, "EPS"));
    }
    if !data.starts_with(&[0x1F, 0x8B]) && !markup {
        return Err("this is not an SVG, PDF, AI or EPS file".into());
    }
    Ok((crate::svg_import::read(data)?, "SVG"))
}

/// Read a drawing from a file. `file.pdf#2` is the second page.
pub fn load(path: &str) -> Result<(Artwork, &'static str), String> {
    use std::io::Read;
    let (file, page) = match path.rsplit_once('#') {
        Some((f, n)) if [".pdf", ".ai"].iter().any(|e| f.to_ascii_lowercase().ends_with(e)) => (f, Some(n.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| format!("`{}` is not a page number", n))?)),
        _ => (path, None),
    };
    let fail = |e: std::io::Error| format!("{}: {}", file, e);
    if !std::fs::metadata(file).map_err(fail)?.is_file() {
        return Err(format!("{} is not a file", file));
    }
    let mut data = Vec::new();
    std::fs::File::open(file).map_err(fail)?.take(MOST_BYTES as u64 + 1).read_to_end(&mut data).map_err(fail)?;
    read(&data, page)
}

/// Put the drawing of a file into a glyph.
pub fn import(p: &mut crate::model::FontProject, glyph: &str, master: Option<&str>, path: &str, fit: crate::svg_import::Fit, bottom: f32) -> Result<String, String> {
    let (art, kind) = load(path)?;
    crate::svg_import::place(p, glyph, master, art, kind, fit, bottom)
}

/// Whether a file name is one of page artwork or SVG.
pub fn is_artwork(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    let low = low.rsplit_once('#').filter(|p| p.1.parse::<u32>().is_ok()).map_or(low.as_str(), |p| p.0);
    [".svg", ".pdf", ".ai", ".eps"].iter().any(|e| low.ends_with(e))
}

#[cfg(test)]
mod tests;
