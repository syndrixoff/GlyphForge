//! SVG artwork as editable outlines: every shape element, all path commands, group transforms,
//! `viewBox`, style rules, both fill rules and strokes. What outlines cannot hold is reported.

use crate::boolean::{boolean_contours, build_contour, contour_segments, filled_area, union_contours, BoolOp, Seg};
use crate::contour_ops::correct_direction;
use crate::geometry::signed_area;
use crate::model::{Contour, Element, FontProject, GlyphLayer, Node, NodeKind, Pt};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The drawing is worked on at this size, so that small icons lose nothing to rounding.
const WORK: f64 = 4096.0;
const MOST_BYTES: usize = 32 << 20;
/// Groups inside groups, and `use` inside `use`.
const DEEPEST: usize = 64;
/// Shapes drawn, with those that `use` repeats.
const MOST_SHAPES: usize = 20_000;
/// Elements visited: a few that repeat each other can stand for billions.
const MOST_VISITS: usize = 500_000;

pub(crate) type P = (f64, f64);

// ----------------------------------------------------------------------------
// Matrices, `[a b c d e f]` as SVG writes them
// ----------------------------------------------------------------------------

pub(crate) type M = [f64; 6];
pub(crate) const ONE: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `b` first, then `a`.
pub(crate) fn mul(a: M, b: M) -> M {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub(crate) fn at(m: M, p: P) -> P {
    (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5])
}

fn scaling(x: f64, y: f64) -> M {
    [x, 0.0, 0.0, y, 0.0, 0.0]
}

fn transform(text: &str) -> Option<M> {
    let mut m = ONE;
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (name, tail) = rest.split_once('(')?;
        let (values, tail) = tail.split_once(')')?;
        let v = numbers(values)?;
        let v = |i: usize| v.get(i).copied();
        let t = match name.trim_matches(|c: char| c == ',' || c.is_whitespace()) {
            "matrix" => [v(0)?, v(1)?, v(2)?, v(3)?, v(4)?, v(5)?],
            "translate" => [1.0, 0.0, 0.0, 1.0, v(0)?, v(1).unwrap_or(0.0)],
            "scale" => scaling(v(0)?, v(1).unwrap_or(v(0)?)),
            "rotate" => {
                let (s, c) = v(0)?.to_radians().sin_cos();
                let (x, y) = (v(1).unwrap_or(0.0), v(2).unwrap_or(0.0));
                [c, s, -s, c, x - c * x + s * y, y - s * x - c * y]
            }
            "skewX" => [1.0, 0.0, v(0)?.to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, v(0)?.to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => return None,
        };
        m = mul(m, t);
        rest = tail.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
    }
    Some(m)
}

// ----------------------------------------------------------------------------
// Numbers and path data
// ----------------------------------------------------------------------------

struct Scan<'a> {
    b: &'a [u8],
    i: usize,
}

impl Scan<'_> {
    fn gap(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.i += 1;
        }
    }

    fn digits(&mut self) -> usize {
        let from = self.i;
        while self.b.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
        }
        self.i - from
    }

    fn number(&mut self) -> Option<f64> {
        self.gap();
        let from = self.i;
        self.i += usize::from(matches!(self.b.get(self.i), Some(b'+' | b'-')));
        let mut count = self.digits();
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            count += self.digits();
        }
        if count == 0 {
            self.i = from;
            return None;
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            let back = self.i;
            self.i += 1;
            self.i += usize::from(matches!(self.b.get(self.i), Some(b'+' | b'-')));
            if self.digits() == 0 {
                self.i = back; // `em`, not an exponent
            }
        }
        std::str::from_utf8(&self.b[from..self.i]).ok()?.parse().ok().filter(|v: &f64| v.abs() < 1e9)
    }

    /// The flags of an arc may stand without anything between them.
    fn flag(&mut self) -> Option<bool> {
        self.gap();
        let f = match self.b.get(self.i)? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.i += 1;
        Some(f)
    }
}

/// All numbers of a list, `None` when something else is in it.
fn numbers(text: &str) -> Option<Vec<f64>> {
    let mut s = Scan { b: text.as_bytes(), i: 0 };
    let mut out = Vec::new();
    loop {
        s.gap();
        if s.i >= s.b.len() {
            return Some(out);
        }
        out.push(s.number()?);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Step {
    Line(P),
    Quad(P, P),
    Cubic(P, P, P),
}

/// One stroke of the pen: from its start through the steps.
#[derive(Clone)]
pub(crate) struct Sub {
    pub start: P,
    pub steps: Vec<Step>,
    pub closed: bool,
}

/// An elliptical arc as cubic curves of at most a quarter turn.
fn arc(from: P, mut rx: f64, mut ry: f64, turn: f64, large: bool, sweep: bool, to: P, out: &mut Vec<Step>) {
    if from == to {
        return;
    }
    (rx, ry) = (rx.abs(), ry.abs());
    if rx < 1e-12 || ry < 1e-12 {
        return out.push(Step::Line(to));
    }
    let (s, c) = turn.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x, y) = (c * dx + s * dy, -s * dx + c * dy);
    // Radii too small to reach are enlarged.
    let need = (x / rx).powi(2) + (y / ry).powi(2);
    if need > 1.0 {
        (rx, ry) = (rx * need.sqrt(), ry * need.sqrt());
    }
    let (a, b) = ((rx * y).powi(2) + (ry * x).powi(2), (rx * ry).powi(2));
    let k = ((b - a).max(0.0) / a).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (k * rx * y / ry, -k * ry * x / rx);
    let mid = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    let first = ((y - cy) / ry).atan2((x - cx) / rx);
    let last = ((-y - cy) / ry).atan2((-x - cx) / rx);
    let mut sweep_by = last - first;
    if sweep && sweep_by < 0.0 {
        sweep_by += std::f64::consts::TAU;
    } else if !sweep && sweep_by > 0.0 {
        sweep_by -= std::f64::consts::TAU;
    }
    let n = (sweep_by.abs() / std::f64::consts::FRAC_PI_2 - 1e-6).ceil().max(1.0);
    let part = sweep_by / n;
    let reach = 4.0 / 3.0 * (part / 4.0).tan();
    let m = [c * rx, s * rx, -s * ry, c * ry, c * cx - s * cy + mid.0, s * cx + c * cy + mid.1];
    for i in 0..n as usize {
        let (s0, c0) = (first + part * i as f64).sin_cos();
        let (s1, c1) = (first + part * (i + 1) as f64).sin_cos();
        let end = if i + 1 == n as usize { to } else { at(m, (c1, s1)) };
        out.push(Step::Cubic(at(m, (c0 - reach * s0, s0 + reach * c0)), at(m, (c1 + reach * s1, s1 - reach * c1)), end));
    }
}

/// Path data. The second value is `false` when it breaks off at something unreadable; what comes
/// before that is drawn, as browsers do.
fn path_data(d: &str) -> (Vec<Sub>, bool) {
    let mut s = Scan { b: d.as_bytes(), i: 0 };
    let mut subs: Vec<Sub> = Vec::new();
    let (mut cmd, mut now, mut start) = (0u8, (0.0, 0.0), (0.0, 0.0));
    // The last handle, for the smooth commands, and whether it was a cubic one.
    let mut handle: Option<(P, bool)> = None;
    let mut fresh = true; // the next command starts a new part
    loop {
        s.gap();
        let Some(&c) = s.b.get(s.i) else { return (subs, true) };
        if c.is_ascii_alphabetic() {
            cmd = c;
            s.i += 1;
        } else if cmd == 0 || matches!(cmd, b'Z' | b'z') {
            return (subs, false);
        }
        if subs.is_empty() && fresh && !matches!(cmd, b'M' | b'm') {
            return (subs, false);
        }
        if matches!(cmd, b'Z' | b'z') {
            if let Some(last) = subs.last_mut().filter(|_| !fresh) {
                last.closed = true;
            }
            (now, handle, fresh) = (start, None, true);
            continue;
        }
        let rel = cmd.is_ascii_lowercase();
        let from = now;
        let pair = |s: &mut Scan| -> Option<P> {
            let p = (s.number()?, s.number()?);
            Some(if rel { (p.0 + from.0, p.1 + from.1) } else { p })
        };
        let mirrored = |cubic: bool| handle.filter(|h| h.1 == cubic).map_or(from, |h| (2.0 * from.0 - h.0 .0, 2.0 * from.1 - h.0 .1));
        let mut steps: Vec<Step> = Vec::new();
        let read = (|| -> Option<(P, Option<(P, bool)>)> {
            Some(match cmd.to_ascii_uppercase() {
                b'M' | b'L' => {
                    let p = pair(&mut s)?;
                    steps.push(Step::Line(p));
                    (p, None)
                }
                b'H' | b'V' => {
                    let v = s.number()?;
                    let p = match (cmd, rel) {
                        (b'H' | b'h', true) => (from.0 + v, from.1),
                        (b'H' | b'h', false) => (v, from.1),
                        (_, true) => (from.0, from.1 + v),
                        (_, false) => (from.0, v),
                    };
                    steps.push(Step::Line(p));
                    (p, None)
                }
                b'C' | b'S' => {
                    let a = if cmd.eq_ignore_ascii_case(&b'C') { pair(&mut s)? } else { mirrored(true) };
                    let (b, p) = (pair(&mut s)?, pair(&mut s)?);
                    steps.push(Step::Cubic(a, b, p));
                    (p, Some((b, true)))
                }
                b'Q' | b'T' => {
                    let q = if cmd.eq_ignore_ascii_case(&b'Q') { pair(&mut s)? } else { mirrored(false) };
                    let p = pair(&mut s)?;
                    steps.push(Step::Quad(q, p));
                    (p, Some((q, false)))
                }
                b'A' => {
                    let (rx, ry, turn) = (s.number()?, s.number()?, s.number()?);
                    let (large, sweep) = (s.flag()?, s.flag()?);
                    let p = pair(&mut s)?;
                    arc(from, rx, ry, turn, large, sweep, p, &mut steps);
                    (p, None)
                }
                _ => return None,
            })
        })();
        let Some((end, next)) = read else { return (subs, false) };
        if matches!(cmd, b'M' | b'm') {
            subs.push(Sub { start: end, steps: Vec::new(), closed: false });
            (start, fresh) = (end, false);
            cmd = if rel { b'l' } else { b'L' }; // further pairs are lines
        } else {
            if fresh {
                subs.push(Sub { start: from, steps: Vec::new(), closed: false });
                fresh = false;
            }
            if let Some(last) = subs.last_mut() {
                last.steps.extend(steps);
            }
        }
        (now, handle) = (end, next);
    }
}

// ----------------------------------------------------------------------------
// XML and styles
// ----------------------------------------------------------------------------

#[derive(Default)]
struct Tag {
    name: String,
    attrs: HashMap<String, String>,
    children: Vec<usize>,
    text: String,
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|e| *e < 12);
        let ch = end.and_then(|e| match &rest[1..e] {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => n.strip_prefix("#x").and_then(|h| u32::from_str_radix(h, 16).ok()).or_else(|| n.strip_prefix('#')?.parse().ok()).and_then(char::from_u32),
        });
        match (ch, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// All elements, the outermost one first.
fn read_xml(text: &str) -> Result<Vec<Tag>, String> {
    let mut tags = vec![Tag::default()]; // holds the outermost element
    let mut open = vec![0usize];
    let mut rest = text;
    let cut = |rest: &str, end: &str| rest.find(end).map(|i| i + end.len()).ok_or_else(|| "the SVG file is cut short".to_string());
    while let Some(i) = rest.find('<') {
        let parent = *open.last().unwrap_or(&0);
        tags[parent].text.push_str(&unescape(&rest[..i]));
        rest = &rest[i..];
        if rest.starts_with("<!--") {
            rest = &rest[cut(rest, "-->")?..];
        } else if rest.starts_with("<![CDATA[") {
            let n = cut(rest, "]]>")?;
            tags[parent].text.push_str(&rest[9..n - 3]);
            rest = &rest[n..];
        } else if rest.starts_with("<?") {
            rest = &rest[cut(rest, "?>")?..];
        } else if rest.starts_with("<!") {
            // A document type may hold declarations of its own in brackets.
            let end = cut(rest, ">")?;
            let end = if rest[..end].contains('[') { cut(rest, "]")? } else { 0 };
            rest = &rest[end..];
            rest = &rest[cut(rest, ">")?..];
        } else if let Some(tail) = rest.strip_prefix("</") {
            if open.len() > 1 {
                open.pop();
            }
            rest = &tail[cut(tail, ">")?..];
        } else {
            let b = rest.as_bytes();
            let word = |mut i: usize| {
                while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
                    i += 1;
                }
                i
            };
            let mut i = word(1);
            let mut tag = Tag { name: rest[1..i].trim_start_matches("svg:").to_string(), ..Default::default() };
            let alone = loop {
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                match b.get(i) {
                    None => return Err("the SVG file is cut short".into()),
                    Some(b'>') => break false,
                    Some(b'/') if b.get(i + 1) == Some(&b'>') => {
                        i += 1;
                        break true;
                    }
                    Some(b'/' | b'=') => {
                        i += 1;
                        continue;
                    }
                    _ => {}
                }
                let end = word(i);
                let key = rest[i..end].to_string();
                i = end;
                while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'=') {
                    i += 1;
                }
                if let Some(q @ (b'"' | b'\'')) = b.get(i).copied() {
                    let n = rest[i + 1..].find(q as char).ok_or("the SVG file is cut short")?;
                    tag.attrs.insert(key, unescape(&rest[i + 1..i + 1 + n]));
                    i += n + 2;
                }
            };
            rest = &rest[i + 1..];
            let id = tags.len();
            tags.push(tag);
            tags[parent].children.push(id);
            if !alone {
                open.push(id);
            }
        }
    }
    Ok(tags)
}

/// A style rule for `tag`, `.class`, `#id` or a tag with one of them.
struct Rule {
    tag: String,
    class: String,
    id: String,
    set: Vec<(String, String)>,
}

fn declarations(text: &str) -> Vec<(String, String)> {
    text.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.replace("!important", "").trim().to_string())).collect()
}

fn read_rules(css: &str, notes: &mut Notes) -> Vec<Rule> {
    let mut clean = String::new();
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        clean.push_str(&rest[..i]);
        rest = rest[i..].find("*/").map_or("", |e| &rest[i + e + 2..]);
    }
    clean.push_str(rest);
    let mut rules = Vec::new();
    let mut rest = clean.as_str();
    while let Some((heads, tail)) = rest.split_once('{') {
        if heads.trim_start().starts_with('@') {
            // `@media` and the like hold rules of their own.
            let mut depth = 1;
            let end = tail.char_indices().find(|(_, c)| {
                depth += i32::from(*c == '{') - i32::from(*c == '}');
                depth == 0
            });
            notes.add("style rules it does not know");
            rest = end.map_or("", |(i, _)| &tail[i + 1..]);
            continue;
        }
        let (body, after) = tail.split_once('}').unwrap_or((tail, ""));
        rest = after;
        for head in heads.split(',').map(str::trim).filter(|h| !h.is_empty()) {
            if head.contains(|c: char| c.is_whitespace() || ">+~[:".contains(c)) || head.matches(['.', '#']).count() > 1 {
                notes.add("style rules it does not know");
                continue;
            }
            let (tag, class, id) = match (head.split_once('.'), head.split_once('#')) {
                (Some((t, c)), _) => (t, c, ""),
                (_, Some((t, i))) => (t, "", i),
                _ => (head, "", ""),
            };
            rules.push(Rule { tag: tag.trim_matches('*').into(), class: class.into(), id: id.into(), set: declarations(body) });
        }
    }
    // Weaker rules first; among equals the later one wins.
    rules.sort_by_key(|r| (!r.id.is_empty(), !r.class.is_empty(), !r.tag.is_empty()));
    rules
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone)]
pub(crate) struct Style {
    pub fill: String,
    pub evenodd: bool,
    pub stroke: String,
    pub width: f64,
    pub cap: Cap,
    pub join: Join,
    /// How far a pointed corner may reach, in half widths.
    pub miter: f64,
    pub dashed: bool,
    pub hidden: bool,
    /// Of fill and stroke, with the groups around them.
    pub opacity: [f64; 2],
    /// White fill and stroke of page artwork, which cut into what lies below.
    pub knockout: [bool; 2],
}

impl Style {
    /// Black fill, no stroke.
    pub fn plain() -> Style {
        Style { fill: "black".into(), evenodd: false, stroke: "none".into(), width: 1.0, cap: Cap::Butt, join: Join::Miter, miter: 4.0, dashed: false, hidden: false, opacity: [1.0; 2], knockout: [false; 2] }
    }
}

/// Drawing programs put areas nobody sees behind a picture, to catch the pointer.
const FAINT: f64 = 0.05;

/// What was left out or changed, each named once.
#[derive(Default)]
pub(crate) struct Notes(BTreeMap<&'static str, usize>);

impl Notes {
    pub fn add(&mut self, what: &'static str) {
        *self.0.entry(what).or_default() += 1;
    }
}

pub(crate) struct Shape {
    pub subs: Vec<Sub>,
    pub m: M,
    pub style: Style,
}

struct Reader<'a> {
    tags: &'a [Tag],
    ids: HashMap<&'a str, usize>,
    rules: Vec<Rule>,
    notes: Notes,
    shapes: Vec<Shape>,
    visits: usize,
    colours: BTreeSet<String>,
}

/// A length in SVG units; a share of `whole` when it is a percentage.
fn length(text: &str, whole: f64) -> Option<f64> {
    let mut s = Scan { b: text.as_bytes(), i: 0 };
    let v = s.number()?;
    Some(v * match text[s.i..].trim() {
        "%" => whole / 100.0,
        "pt" => 4.0 / 3.0,
        "pc" | "em" | "rem" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        "ex" => 8.0,
        _ => 1.0,
    })
}

fn view_box(tag: &Tag) -> Option<[f64; 4]> {
    let v = numbers(tag.attrs.get("viewBox")?)?;
    <[f64; 4]>::try_from(v).ok().filter(|v| v[2] > 0.0 && v[3] > 0.0)
}

/// How a `viewBox` sits in the place it is shown in.
fn fitted(tag: &Tag, x: f64, y: f64, w: f64, h: f64) -> M {
    let Some(v) = view_box(tag) else { return [1.0, 0.0, 0.0, 1.0, x, y] };
    let (kx, ky) = (w / v[2], h / v[3]);
    let how = tag.attrs.get("preserveAspectRatio").map_or("", |s| s.as_str());
    if how.contains("none") {
        return [kx, 0.0, 0.0, ky, x - v[0] * kx, y - v[1] * ky];
    }
    let k = if how.contains("slice") { kx.max(ky) } else { kx.min(ky) };
    let share = |axis: &str| if how.contains(&format!("{axis}Min")) { 0.0 } else if how.contains(&format!("{axis}Max")) { 1.0 } else { 0.5 };
    [k, 0.0, 0.0, k, x + (w - v[2] * k) * share("x") - v[0] * k, y + (h - v[3] * k) * share("Y") - v[1] * k]
}

/// A quarter of an ellipse needs handles this long.
const ROUND: f64 = 0.552_284_75;

fn ellipse(cx: f64, cy: f64, rx: f64, ry: f64) -> Vec<Sub> {
    let (hx, hy) = (rx * ROUND, ry * ROUND);
    let steps = vec![
        Step::Cubic((cx + rx, cy + hy), (cx + hx, cy + ry), (cx, cy + ry)),
        Step::Cubic((cx - hx, cy + ry), (cx - rx, cy + hy), (cx - rx, cy)),
        Step::Cubic((cx - rx, cy - hy), (cx - hx, cy - ry), (cx, cy - ry)),
        Step::Cubic((cx + hx, cy - ry), (cx + rx, cy - hy), (cx + rx, cy)),
    ];
    vec![Sub { start: (cx + rx, cy), steps, closed: true }]
}

fn rectangle(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Vec<Sub> {
    let (r, b) = (x + w, y + h);
    if rx <= 0.0 || ry <= 0.0 {
        return vec![Sub { start: (x, y), steps: [(r, y), (r, b), (x, b)].map(Step::Line).to_vec(), closed: true }];
    }
    let (kx, ky) = (rx * (1.0 - ROUND), ry * (1.0 - ROUND));
    let mut steps = Vec::new();
    let mut now = (x + rx, y);
    for (to, h1, h2, end) in [
        ((r - rx, y), (r - kx, y), (r, y + ky), (r, y + ry)),
        ((r, b - ry), (r, b - ky), (r - kx, b), (r - rx, b)),
        ((x + rx, b), (x + kx, b), (x, b - ky), (x, b - ry)),
        ((x, y + ry), (x, y + ky), (x + kx, y), (x + rx, y)),
    ] {
        if (to.0 - now.0).abs() + (to.1 - now.1).abs() > 1e-9 {
            steps.push(Step::Line(to));
        }
        steps.push(Step::Cubic(h1, h2, end));
        now = end;
    }
    vec![Sub { start: (x + rx, y), steps, closed: true }]
}

impl Reader<'_> {
    fn style_of(&mut self, tag: &Tag, above: &Style) -> Style {
        let class: Vec<&str> = tag.attrs.get("class").map_or(Vec::new(), |c| c.split_whitespace().collect());
        let id = tag.attrs.get("id").map_or("", |s| s.as_str());
        let mut set: Vec<(String, String)> = tag.attrs.iter().map(|(k, v)| (k.clone(), v.trim().to_string())).collect();
        for r in &self.rules {
            if (r.tag.is_empty() || r.tag == tag.name) && (r.class.is_empty() || class.contains(&r.class.as_str())) && (r.id.is_empty() || r.id == id) {
                set.extend(r.set.iter().cloned());
            }
        }
        set.extend(tag.attrs.get("style").map_or(Vec::new(), |s| declarations(s)));
        let mut s = above.clone();
        let (mut whole, mut own) = (1.0, [1.0, 1.0]);
        for (k, v) in &set {
            if v == "inherit" {
                continue;
            }
            let share = length(v, 1.0).unwrap_or(1.0).clamp(0.0, 1.0);
            match k.as_str() {
                "fill" => s.fill = v.clone(),
                "fill-rule" => s.evenodd = v == "evenodd",
                "stroke" => s.stroke = v.clone(),
                "stroke-width" => s.width = length(v, 100.0).unwrap_or(s.width),
                "stroke-linecap" => s.cap = if v == "round" { Cap::Round } else if v == "square" { Cap::Square } else { Cap::Butt },
                "stroke-linejoin" => s.join = if v == "round" { Join::Round } else if v == "bevel" { Join::Bevel } else { Join::Miter },
                "stroke-miterlimit" => s.miter = length(v, 1.0).unwrap_or(4.0).max(1.0),
                "stroke-dasharray" => s.dashed = v != "none" && numbers(v).is_none_or(|n| n.iter().any(|x| *x > 0.0)),
                "visibility" => s.hidden = v != "visible",
                "fill-opacity" => own[0] = share,
                "stroke-opacity" => own[1] = share,
                "opacity" => whole = share,
                _ => {}
            }
        }
        let last = |key: &str| set.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        if last("display") == Some("none") {
            whole = 0.0;
        }
        s.opacity = [0, 1].map(|i| above.opacity[i] * whole * own[i]);
        for (key, note) in [("clip-path", "clipping, so the whole shape came in"), ("mask", "masks, so the whole shape came in"), ("filter", "filter effects")] {
            if last(key).is_some_and(|v| v != "none") {
                self.notes.add(note);
            }
        }
        for key in ["marker", "marker-start", "marker-mid", "marker-end"] {
            if last(key).is_some_and(|v| v != "none") {
                self.notes.add("line markers");
                break;
            }
        }
        s
    }

    fn walk(&mut self, id: usize, m: M, above: &Style, view: (f64, f64), depth: usize) {
        if depth > DEEPEST {
            return self.notes.add("groups nested too deeply");
        }
        self.visits += 1;
        if self.visits > MOST_VISITS {
            self.notes.0.insert("parts repeated too often", 1);
            return;
        }
        let tags = self.tags;
        let tag = &tags[id];
        let hidden = |s: &Style| s.opacity.iter().all(|o| *o < FAINT);
        match tag.name.as_str() {
            "text" => return self.notes.add("text (turn it into paths first)"),
            "image" => return self.notes.add("pictures (use trace for them)"),
            "foreignObject" => return self.notes.add("embedded pages"),
            "svg" | "g" | "a" | "switch" | "use" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => {}
            _ => return, // definitions, descriptions and data of drawing programs
        }
        let style = self.style_of(tag, above);
        if hidden(&style) {
            return self.notes.add("hidden parts");
        }
        let mut m = m;
        if let Some(t) = tag.attrs.get("transform") {
            match transform(t) {
                Some(t) => m = mul(m, t),
                None => self.notes.add("transforms it cannot read"),
            }
        }
        let (w, h) = view;
        let size = ((w * w + h * h) / 2.0).sqrt();
        let get = |key: &str, whole: f64| tag.attrs.get(key).and_then(|v| length(v, whole));
        let or0 = |key: &str, whole: f64| get(key, whole).unwrap_or(0.0);
        let subs = match tag.name.as_str() {
            "g" | "a" | "switch" | "svg" => {
                let mut view = view;
                if tag.name == "svg" && depth > 0 {
                    let (bw, bh) = (get("width", w).unwrap_or(w), get("height", h).unwrap_or(h));
                    m = mul(m, fitted(tag, or0("x", w), or0("y", h), bw, bh));
                    view = view_box(tag).map_or((bw, bh), |v| (v[2], v[3]));
                }
                for &c in &tag.children {
                    self.walk(c, m, &style, view, depth + 1);
                }
                return;
            }
            "use" => {
                let link = tag.attrs.get("href").or_else(|| tag.attrs.get("xlink:href")).map_or("", |s| s.as_str());
                let Some(&target) = link.strip_prefix('#').and_then(|l| self.ids.get(l)) else {
                    return self.notes.add("links to parts that are not in the file");
                };
                m = mul(m, [1.0, 0.0, 0.0, 1.0, or0("x", w), or0("y", h)]);
                let found = &tags[target];
                if found.name != "symbol" {
                    return self.walk(target, m, &style, view, depth + 1);
                }
                let (bw, bh) = (get("width", w).unwrap_or(w), get("height", h).unwrap_or(h));
                m = mul(m, fitted(found, 0.0, 0.0, bw, bh));
                let style = self.style_of(found, &style);
                let view = view_box(found).map_or(view, |v| (v[2], v[3]));
                for &c in &found.children {
                    self.walk(c, m, &style, view, depth + 1);
                }
                return;
            }
            "path" => {
                let (subs, whole) = path_data(tag.attrs.get("d").map_or("", |s| s.as_str()));
                if !whole {
                    self.notes.add("the rest of paths with mistakes in them");
                }
                subs
            }
            "rect" => {
                let (rw, rh) = (or0("width", w), or0("height", h));
                if rw <= 0.0 || rh <= 0.0 {
                    return;
                }
                let (rx, ry) = (get("rx", w), get("ry", h));
                let (rx, ry) = (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0));
                rectangle(or0("x", w), or0("y", h), rw, rh, rx.min(rw / 2.0), ry.min(rh / 2.0))
            }
            "circle" | "ellipse" => {
                let (rx, ry) = if tag.name == "circle" { (or0("r", size), or0("r", size)) } else { (get("rx", w).or(get("ry", h)).unwrap_or(0.0), get("ry", h).or(get("rx", w)).unwrap_or(0.0)) };
                if rx <= 0.0 || ry <= 0.0 {
                    return;
                }
                ellipse(or0("cx", w), or0("cy", h), rx, ry)
            }
            "line" => vec![Sub { start: (or0("x1", w), or0("y1", h)), steps: vec![Step::Line((or0("x2", w), or0("y2", h)))], closed: false }],
            _ => {
                let v = tag.attrs.get("points").and_then(|p| numbers(p)).unwrap_or_default();
                let pts: Vec<P> = v.chunks_exact(2).map(|p| (p[0], p[1])).collect();
                let Some((&start, more)) = pts.split_first() else { return };
                vec![Sub { start, steps: more.iter().copied().map(Step::Line).collect(), closed: tag.name == "polygon" }]
            }
        };
        if style.hidden {
            return self.notes.add("hidden parts");
        }
        if self.shapes.len() >= MOST_SHAPES {
            return self.notes.add("shapes past the first 20000");
        }
        self.shapes.push(Shape { subs, m, style });
    }
}

// ----------------------------------------------------------------------------
// Shapes to contours
// ----------------------------------------------------------------------------

/// The part as a contour under `m`. A contour with a cubic curve is cubic throughout.
fn contour(sub: &Sub, m: M, closed: bool) -> Contour {
    let cubic = sub.steps.iter().any(|s| matches!(s, Step::Cubic(..)));
    let put = |p: P| at(m, p);
    let on = |p: P| Node::on(p.0 as f32, p.1 as f32, NodeKind::Corner);
    let mut nodes = vec![on(put(sub.start))];
    let mut now = put(sub.start);
    for s in &sub.steps {
        let end = match *s {
            Step::Line(p) => {
                if p == sub.start && std::ptr::eq(s, &sub.steps[sub.steps.len() - 1]) && closed {
                    break;
                }
                put(p)
            }
            Step::Quad(q, p) => {
                let (q, p) = (put(q), put(p));
                if cubic {
                    let third = |a: P| (a.0 + (q.0 - a.0) * 2.0 / 3.0, a.1 + (q.1 - a.1) * 2.0 / 3.0);
                    let (a, b) = (third(now), third(p));
                    nodes.extend([Node::off_cubic(a.0 as f32, a.1 as f32), Node::off_cubic(b.0 as f32, b.1 as f32)]);
                } else {
                    nodes.push(Node::off_quad(q.0 as f32, q.1 as f32));
                }
                p
            }
            Step::Cubic(a, b, p) => {
                let (a, b) = (put(a), put(b));
                nodes.extend([Node::off_cubic(a.0 as f32, a.1 as f32), Node::off_cubic(b.0 as f32, b.1 as f32)]);
                put(p)
            }
        };
        nodes.push(on(end));
        now = end;
    }
    // A closed contour does not repeat its first point.
    if closed && nodes.len() > 1 && nodes[nodes.len() - 1].pt.dist(nodes[0].pt) < 0.01 {
        nodes.pop();
    }
    Contour::new(nodes, closed)
}

/// The filled area of a shape: outer contours run clockwise (y up), holes the other way.
fn filled(shape: &Shape, m: M) -> Vec<Contour> {
    let mut all: Vec<Contour> = shape.subs.iter().map(|s| contour(s, m, true)).filter(|c| c.nodes.len() > 2 || c.nodes.iter().any(|n| !n.is_on_curve())).collect();
    all.retain(|c| c.nodes.len() > 1 && c.bounds().is_some_and(|b| (b.2 - b.0).min(b.3 - b.1) > 1e-3));
    if all.is_empty() {
        return all;
    }
    if shape.style.evenodd {
        all = boolean_contours(&all, &[], BoolOp::EvenOdd);
    } else {
        let one_way = all.iter().all(|c| signed_area(c) > 0.0) || all.iter().all(|c| signed_area(c) < 0.0);
        if one_way {
            // Everything inside is filled, however the parts lie.
            if signed_area(&all[0]) > 0.0 {
                all.iter_mut().for_each(crate::contour_ops::reverse);
            }
            return smooth(all);
        }
        all = union_contours(&all).unwrap_or(all);
    }
    correct_direction(&mut all, true);
    smooth(all)
}

/// Direction of a segment at its start (0) or end (1).
fn heading(s: &Seg, t: f64) -> P {
    let d = s.tangent(t);
    let l = d.0.hypot(d.1).max(1e-12);
    (d.0 / l, d.1 / l)
}

/// `p`, moved to the left of direction `d`.
fn beside(p: P, d: P, by: f64) -> P {
    (p.0 - d.1 * by, p.1 + d.0 * by)
}

/// The curve `half` to the left of a segment, near enough for short ones.
fn shifted(s: &Seg, half: f64) -> Seg {
    let (a, b) = (beside(s.start(), heading(s, 0.0), half), beside(s.end(), heading(s, 1.0), half));
    let (p, h, k, q) = match *s {
        Seg::Line(..) => return Seg::Line(a, b),
        Seg::Quad(p, c, q) => {
            let third = |a: P| (a.0 + (c.0 - a.0) * 2.0 / 3.0, a.1 + (c.1 - a.1) * 2.0 / 3.0);
            (p, third(p), third(q), q)
        }
        Seg::Cubic(p, h, k, q) => (p, h, k, q),
    };
    let (was, now) = ((q.0 - p.0, q.1 - p.1), (b.0 - a.0, b.1 - a.1));
    // Inside a bend tighter than the stroke the curve runs backwards.
    let grow = (was.0 * now.0 + was.1 * now.1) / (was.0 * was.0 + was.1 * was.1).max(1e-9);
    Seg::Cubic(a, (a.0 + (h.0 - p.0) * grow, a.1 + (h.1 - p.1) * grow), (b.0 + (k.0 - q.0) * grow, b.1 + (k.1 - q.1) * grow), b)
}

/// Cut a segment until both its sides are where they should be.
fn pieces(s: Seg, half: f64, left: usize, out: &mut Vec<Seg>) {
    let off = |p: P, a: P, b: P| {
        let d = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-12)).clamp(0.0, 1.0);
        (p.0 - a.0 - d.0 * t).hypot(p.1 - a.1 - d.1 * t)
    };
    let good = matches!(s, Seg::Line(..)) || left == 0 || [half, -half].iter().all(|h| {
        let true_side: Vec<P> = (0..=16).map(|i| i as f64 / 16.0).map(|t| beside(s.eval(t), heading(&s, t), *h)).collect();
        let near = shifted(&s, *h);
        [0.2, 0.35, 0.5, 0.65, 0.8].iter().all(|t| true_side.windows(2).map(|w| off(near.eval(*t), w[0], w[1])).fold(f64::MAX, f64::min) < (half * 0.01).max(0.5))
    });
    if good {
        return out.push(s);
    }
    pieces(s.range(0.0, 0.5), half, left - 1, out);
    pieces(s.range(0.5, 1.0), half, left - 1, out);
}

/// Part of a circle from `a` to `b` around `c`, turning clockwise.
fn round(c: P, a: P, b: P, out: &mut Vec<Seg>) {
    let r = (a.0 - c.0).hypot(a.1 - c.1);
    let from = (a.1 - c.1).atan2(a.0 - c.0);
    let mut by = (b.1 - c.1).atan2(b.0 - c.0) - from;
    if by > 1e-6 {
        by -= std::f64::consts::TAU;
    }
    let n = (by.abs() / std::f64::consts::FRAC_PI_2 - 1e-3).ceil().max(1.0);
    let step = by / n;
    let reach = r * 4.0 / 3.0 * (step / 4.0).tan();
    let mut now = a;
    for i in 1..=n as usize {
        let ((s0, c0), (s1, c1)) = ((from + step * (i as f64 - 1.0)).sin_cos(), (from + step * i as f64).sin_cos());
        let to = if i == n as usize { b } else { (c.0 + r * c1, c.1 + r * s1) };
        out.push(Seg::Cubic(now, (now.0 - reach * s0, now.1 + reach * c0), (to.0 + reach * s1, to.1 - reach * c1), to));
        now = to;
    }
}

/// The left side of a line with its corners. The inside of a corner runs through the corner
/// itself, which keeps the area whole; what is crossed twice is merged afterwards.
fn left_side(line: &[Seg], half: f64, closed: bool, style: &Style) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    for (i, s) in line.iter().enumerate() {
        out.push(shifted(s, half));
        let next = match line.get(i + 1) {
            Some(n) => n,
            None if closed => &line[0],
            None => break,
        };
        let (a, b, p) = (heading(s, 1.0), heading(next, 0.0), s.end());
        let (from, to) = (beside(p, a, half), beside(p, b, half));
        let (turn, along) = (a.0 * b.1 - a.1 * b.0, a.0 * b.0 + a.1 * b.1);
        let mut go = |via: Option<P>| {
            let mid = via.map_or(to, |v| v);
            out.push(Seg::Line(from, mid));
            if via.is_some() {
                out.push(Seg::Line(mid, to));
            }
        };
        if along > 0.9999 {
            go(None);
        } else if turn > 0.0 {
            go(Some(p));
        } else if style.join == Join::Round {
            round(p, from, to, &mut out);
        } else if style.join == Join::Miter && 2.0 / (1.0 + along).max(1e-9) <= style.miter * style.miter {
            // The sides meet where both are half a width away.
            let k = half / (1.0 + along);
            go(Some((p.0 - (a.1 + b.1) * k, p.1 + (a.0 + b.0) * k)));
        } else {
            go(None);
        }
    }
    out
}

fn reversed(line: &[Seg]) -> Vec<Seg> {
    line.iter()
        .rev()
        .map(|s| match *s {
            Seg::Line(a, b) => Seg::Line(b, a),
            Seg::Quad(a, q, b) => Seg::Quad(b, q, a),
            Seg::Cubic(a, b, c, d) => Seg::Cubic(d, c, b, a),
        })
        .collect()
}

/// The area a stroke covers, drawn at `m` times `1 / up`.
fn stroked(shape: &Shape, m: M, up: f64) -> Vec<Contour> {
    let s = &shape.style;
    let half = s.width * up / 2.0;
    let mut out: Vec<Contour> = Vec::new();
    for sub in &shape.subs {
        let mut line = Vec::new();
        for seg in crate::sketch::segments(&contour(sub, scaling(up, up), sub.closed)) {
            // Points on the same spot have no direction.
            if [0.25, 0.5, 1.0].iter().any(|t| (seg.eval(*t).0 - seg.start().0).hypot(seg.eval(*t).1 - seg.start().1) > 1e-3) {
                pieces(seg, half, 5, &mut line);
            }
        }
        if line.is_empty() {
            let c = (sub.start.0 * up, sub.start.1 * up);
            let dot = match s.cap {
                Cap::Butt => continue,
                Cap::Round => ellipse(c.0, c.1, half, half),
                Cap::Square => rectangle(c.0 - half, c.1 - half, half * 2.0, half * 2.0, 0.0, 0.0),
            };
            out.extend(dot.iter().map(|e| contour(e, ONE, true)));
            continue;
        }
        let back = reversed(&line);
        let mut sides = [left_side(&line, half, sub.closed, s), left_side(&back, half, sub.closed, s)];
        if !sub.closed {
            let [mut one, two] = sides;
            for (end, next) in [(&line, &back), (&back, &line)] {
                let last = &end[end.len() - 1];
                let (p, d) = (last.end(), heading(last, 1.0));
                let (from, to) = (beside(p, d, half), beside(p, heading(&next[0], 0.0), half));
                match s.cap {
                    Cap::Butt => one.push(Seg::Line(from, to)),
                    Cap::Round => round(p, from, to, &mut one),
                    Cap::Square => {
                        let out = |p: P| (p.0 + d.0 * half, p.1 + d.1 * half);
                        one.extend([Seg::Line(from, out(from)), Seg::Line(out(from), out(to)), Seg::Line(out(to), to)]);
                    }
                }
                if std::ptr::eq(end, &line) {
                    one.extend(two.iter().copied());
                }
            }
            sides = [one, Vec::new()];
        }
        let raw: Vec<Contour> = sides
            .iter()
            .map(|side| side.iter().filter(|s| (0..=4).any(|i| (s.eval(i as f64 / 4.0).0 - s.start().0).hypot(s.eval(i as f64 / 4.0).1 - s.start().1) > 0.02)).copied().collect::<Vec<Seg>>())
            .filter(|side| side.len() > 1)
            .map(|side| build_contour(&side))
            .collect();
        // Merge the crossings. Should that go wrong, the raw sides cover the right area too.
        let clean = union_contours(&raw).filter(|c| {
            let step = (half / 4.0).clamp(1.0, 16.0);
            let (a, b) = (filled_area(&raw, step).abs(), filled_area(c, step).abs());
            (a - b).abs() <= a * 0.01
        });
        let clean = clean.unwrap_or(raw);
        out.extend(clean.into_iter().map(|c| crate::contour_ops::simplify(&c, 1.0).unwrap_or(c)));
    }
    let down = mul(m, scaling(1.0 / up, 1.0 / up));
    for c in &mut out {
        c.nodes.iter_mut().for_each(|n| {
            let p = at(down, (n.pt.x as f64, n.pt.y as f64));
            n.pt = Pt::new(p.0 as f32, p.1 as f32);
        });
    }
    if out.iter().map(signed_area).sum::<f32>() > 0.0 {
        out.iter_mut().for_each(crate::contour_ops::reverse);
    }
    smooth(out)
}

/// Smooth joins are recognised from the shape.
fn smooth(all: Vec<Contour>) -> Vec<Contour> {
    all.into_iter().filter(|c| c.nodes.len() > 1).map(|c| contour_segments(&c)).filter(|s| s.len() > 1).map(|s| build_contour(&s)).collect()
}

/// Artwork read from an SVG file, y up. Outer contours run clockwise.
pub struct Artwork {
    pub contours: Vec<Contour>,
    /// Left, bottom, width and height of the drawing area, where the file names one.
    pub frame: Option<[f32; 4]>,
    /// Contour units to one SVG unit.
    pub scale: f32,
    pub shapes: usize,
    /// What did not come in as drawn, each with how often.
    pub notes: Vec<String>,
}

pub fn read(svg: &[u8]) -> Result<Artwork, String> {
    if svg.starts_with(&[0x1F, 0x8B]) {
        return Err("this is a packed SVG (.svgz): unpack it first".into());
    }
    if svg.len() > MOST_BYTES {
        return Err("the SVG file is larger than 32 MB".into());
    }
    let text = std::str::from_utf8(svg).map_err(|_| "the SVG file is not UTF-8 text".to_string())?;
    let tags = read_xml(text.trim_start_matches('\u{feff}'))?;
    let root = tags[0].children.iter().copied().find(|c| tags[*c].name == "svg").ok_or("this is not an SVG file")?;
    let mut notes = Notes::default();
    let css: String = tags.iter().filter(|t| t.name == "style").map(|t| t.text.as_str()).collect::<Vec<_>>().join("\n");
    let rules = read_rules(&css, &mut notes);
    let mut ids: HashMap<&str, usize> = HashMap::new();
    for (i, t) in tags.iter().enumerate() {
        if let Some(id) = t.attrs.get("id") {
            ids.entry(id).or_insert(i);
        }
    }
    let frame = view_box(&tags[root]).or_else(|| {
        let v = |k: &str| tags[root].attrs.get(k).filter(|v| !v.contains('%')).and_then(|v| length(v, 0.0)).filter(|v| *v > 0.0);
        Some([0.0, 0.0, v("width")?, v("height")?])
    });
    let plain = Style::plain();
    let mut r = Reader { tags: &tags, ids, rules, notes, shapes: Vec::new(), visits: 0, colours: BTreeSet::new() };
    r.walk(root, ONE, &plain, frame.map_or((100.0, 100.0), |f| (f[2], f[3])), 0);
    let Reader { shapes, notes, colours, .. } = r;
    assemble(shapes, notes, colours, frame)
}

/// Shapes in a y-down space to contours, y up. `frame` is the drawing area there.
pub(crate) fn assemble(shapes: Vec<Shape>, mut notes: Notes, mut colours: BTreeSet<String>, frame: Option<[f64; 4]>) -> Result<Artwork, String> {

    // The size of the drawing decides how far it is enlarged for the work.
    let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for s in &shapes {
        let half = if s.style.stroke == "none" { 0.0 } else { s.style.width / 2.0 * (s.m[0] * s.m[3] - s.m[1] * s.m[2]).abs().sqrt() };
        for sub in &s.subs {
            let ends = sub.steps.iter().map(|s| match *s {
                Step::Line(p) | Step::Quad(_, p) | Step::Cubic(_, _, p) => p,
            });
            for p in std::iter::once(sub.start).chain(ends).map(|p| at(s.m, p)) {
                b = (b.0.min(p.0 - half), b.1.min(p.1 - half), b.2.max(p.0 + half), b.3.max(p.1 + half));
            }
        }
    }
    let size = (b.2 - b.0).max(b.3 - b.1);
    let up = if size.is_finite() && size > 1e-9 { WORK / size } else { 1.0 };
    // SVG counts downwards. The corner goes to the origin, as numbers far from it are coarse.
    let (left, low) = if size.is_finite() { (b.0, b.3) } else { (0.0, 0.0) };
    let place = [up, 0.0, 0.0, -up, -left * up, low * up];
    let mut contours = Vec::new();
    let mut cuts = Cuts::default();
    let mut count = 0;
    for s in &shapes {
        let painted = |p: &str, opacity: f64| opacity >= FAINT && p != "none" && p != "transparent" && !p.is_empty();
        let m = mul(place, s.m);
        let before = contours.len();
        for (paint, opacity, stroke) in [(&s.style.fill, s.style.opacity[0], false), (&s.style.stroke, s.style.opacity[1], true)] {
            if !painted(paint, opacity) || (stroke && s.style.width <= 0.0) {
                continue;
            }
            let made = if stroke {
                if s.style.dashed {
                    notes.add("dashes, so the lines are whole");
                }
                let grown = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
                stroked(s, m, grown.max(1e-9))
            } else {
                filled(s, m)
            };
            if s.style.knockout[usize::from(stroke)] {
                if !made.is_empty() && !contours.is_empty() {
                    cuts.holes.extend(made);
                }
                continue;
            }
            if !made.is_empty() {
                if opacity < 0.95 {
                    notes.add("see-through parts, which became solid");
                }
                colours.insert(paint.to_ascii_lowercase());
                // What was cut before does not reach what is painted now.
                cuts.apply(&mut contours)?;
                cuts.ink.push((contours.len(), box_of(&made)));
            }
            contours.extend(made);
        }
        count += usize::from(contours.len() > before);
    }
    cuts.apply(&mut contours)?;
    let mut notes: Vec<String> = notes.0.iter().map(|(k, n)| if *n > 1 { format!("{} ({} times)", k, n) } else { k.to_string() }).collect();
    if colours.len() > 1 {
        notes.push(format!("{} different paints, which all became ink", colours.len()));
    }
    let frame = frame.map(|f| [((f[0] - left) * up) as f32, ((low - f[1] - f[3]) * up) as f32, (f[2] * up) as f32, (f[3] * up) as f32]);
    Ok(Artwork { contours, frame, scale: up as f32, shapes: count, notes })
}

/// Nodes that all cutting together may look at.
const MOST_CUT: usize = 200_000;

/// White shapes waiting to be cut out of the ink below them.
#[derive(Default)]
struct Cuts {
    holes: Vec<Contour>,
    /// Where each piece of ink starts in the list of contours, and its box.
    ink: Vec<(usize, [f32; 4])>,
    work: usize,
}

/// The box around contours and their handles: left, bottom, right, top.
fn box_of(contours: &[Contour]) -> [f32; 4] {
    contours.iter().flat_map(|c| &c.nodes).fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, n| [b[0].min(n.pt.x), b[1].min(n.pt.y), b[2].max(n.pt.x), b[3].max(n.pt.y)])
}

impl Cuts {
    /// Only the pieces of ink that a hole can reach are worked on, so that many small white
    /// shapes over many black ones stay quick.
    fn apply(&mut self, contours: &mut Vec<Contour>) -> Result<(), String> {
        if self.holes.is_empty() {
            return Ok(());
        }
        let holes: Vec<[f32; 4]> = self.holes.iter().map(|h| box_of(std::slice::from_ref(h))).collect();
        let meets = |a: &[f32; 4]| holes.iter().any(|b| a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]);
        let ends: Vec<usize> = self.ink.iter().skip(1).map(|i| i.0).chain([contours.len()]).collect();
        let mut old = std::mem::take(contours).into_iter();
        let (mut kept, mut hit, mut ink) = (Vec::new(), Vec::new(), Vec::new());
        for ((from, area), end) in self.ink.iter().zip(ends) {
            let piece = old.by_ref().take(end - from);
            if meets(area) {
                hit.extend(piece);
            } else {
                ink.push((kept.len(), *area));
                kept.extend(piece);
            }
        }
        if !hit.is_empty() {
            self.work += hit.iter().chain(&self.holes).map(|c: &Contour| c.nodes.len()).sum::<usize>();
            if self.work > MOST_CUT {
                return Err("too many white shapes lie over the ink: cut them out in the drawing program".into());
            }
            let mut cut = boolean_contours(&hit, &self.holes, BoolOp::Subtract);
            correct_direction(&mut cut, true);
            ink.push((kept.len(), box_of(&cut)));
            kept.extend(cut);
        }
        self.holes.clear();
        self.ink = ink;
        *contours = kept;
        Ok(())
    }
}

/// How large artwork comes in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    /// One SVG unit is one font unit.
    Own,
    /// The ink is this high.
    Ink(f32),
    /// The drawing area is this high, so that the icons of a set keep their sizes.
    Frame(f32),
}

impl Fit {
    /// `own`, `700` or `frame=1000`.
    pub fn parse(text: &str) -> Result<Fit, String> {
        if text == "own" {
            return Ok(Fit::Own);
        }
        let (frame, n) = text.strip_prefix("frame=").map_or((false, text), |n| (true, n));
        let v = n.parse::<f32>().ok().filter(|v| (1.0..=100_000.0).contains(v)).ok_or_else(|| format!("`{}` is not a height: use units such as 700, `frame=1000` or `own`", text))?;
        Ok(if frame { Fit::Frame(v) } else { Fit::Ink(v) })
    }
}

/// Add the artwork to a glyph, in one master or in all, standing on `bottom`. The width is set
/// only when the glyph was empty.
pub fn import_into(p: &mut FontProject, glyph: &str, master: Option<&str>, svg: &[u8], fit: Fit, bottom: f32) -> Result<String, String> {
    let (art, kind) = crate::vector_import::read(svg, None)?;
    place(p, glyph, master, art, kind, fit, bottom)
}

/// Put artwork that was read into a glyph.
pub fn place(p: &mut FontProject, glyph: &str, master: Option<&str>, art: Artwork, kind: &str, fit: Fit, bottom: f32) -> Result<String, String> {
    let missing = if art.notes.is_empty() { String::new() } else { format!("\nnot kept: {}", art.notes.join("; ")) };
    let around = art.contours.iter().filter_map(ink).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let Some(b) = around else { return Err(format!("the {} file has no shapes to draw{}", kind, missing)) };
    let frame = || art.frame.ok_or_else(|| format!("the {} file does not say how large its drawing area is; give a height for the ink", kind));
    // Scale, then where the left and lower edge of the artwork's own area go.
    let (k, area) = match fit {
        Fit::Own => (1.0 / art.scale, art.frame),
        Fit::Ink(h) => (h / (b.3 - b.1).max(1e-3), None),
        Fit::Frame(h) => (h / frame()?[3], Some(frame()?)),
    };
    let side = if area.is_some() { 0.0 } else { ((b.3 - b.1) * k * 0.05).round() };
    let (x0, y0, wide) = area.map_or((b.0, b.1, b.2 - b.0), |f| (f[0], f[1], f[2]));
    let mut contours = art.contours;
    for n in contours.iter_mut().flat_map(|c| &mut c.nodes) {
        let r = |v: f32| (v * 100.0).round() / 100.0;
        n.pt = Pt::new(r((n.pt.x - x0) * k + side), r((n.pt.y - y0) * k + bottom));
    }
    let width = (wide * k + side * 2.0).round();

    // Run the way the font runs: this glyph first, else any other one.
    let way = |g: &crate::model::Glyph| {
        let a: f32 = g.layers.values().flat_map(|l| l.all_contours()).map(signed_area).sum();
        (a.abs() > 1.0).then_some(a > 0.0)
    };
    let left = p.glyphs.get(glyph).and_then(way).or_else(|| p.glyphs.values().find_map(way)).unwrap_or(false);
    if left {
        contours.iter_mut().for_each(crate::contour_ops::reverse);
    }
    let masters: Vec<String> = p.masters.iter().map(|m| m.name.clone()).collect();
    if let Some(m) = master.filter(|m| !masters.iter().any(|x| x == m)) {
        return Err(format!("no master named `{}`", m));
    }
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    if let Some(m) = master {
        g.layers.entry(m.to_string()).or_insert_with(|| GlyphLayer::new(m, 0.0, Vec::new()));
    }
    let nodes: usize = contours.iter().map(|c| c.nodes.len()).sum();
    let mut added = false;
    for (_, l) in g.layers.iter_mut().filter(|(m, _)| master.is_none_or(|x| x == *m)) {
        if l.elements.iter().all(|e| e.contours.is_empty() && e.component_ref.is_none()) {
            l.advance_width = width;
        } else {
            added = true;
        }
        l.elements.push(Element::outline(kind, contours.clone()));
    }
    Ok(format!(
        "{} into {}: {} shapes, {} contours, {} nodes{}{}",
        kind,
        glyph,
        art.shapes,
        contours.len(),
        nodes,
        if added { "; added to its outline, the width stays" } else { "" },
        missing
    ))
}

/// The box around the curve itself, not its handles.
fn ink(c: &Contour) -> Option<(f32, f32, f32, f32)> {
    crate::contour_ops::add_extremes(c).as_ref().unwrap_or(c).nodes.iter().filter(|n| n.is_on_curve()).map(|n| (n.pt.x, n.pt.y, n.pt.x, n.pt.y)).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::filled_area;

    fn svg(body: &str) -> Artwork {
        read(format!("<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY a 'b>'>]><!-- <path> --><svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>{body}</svg>").as_bytes()).unwrap()
    }

    /// Filled area in SVG units.
    fn area(a: &Artwork) -> f64 {
        filled_area(&a.contours, 1.0).abs() / (a.scale as f64).powi(2)
    }

    fn near(body: &str, want: f64) {
        let got = area(&svg(body));
        assert!((got - want).abs() < want * 0.004 + 0.02, "{body}: {got}, not {want}");
    }

    #[test]
    fn every_path_command_draws_its_shape() {
        use std::f64::consts::PI;
        near("<path d='M10 10H60V60H10z'/>", 2500.0);
        near("<path d='m10,10h50v50h-50z'/>", 2500.0);
        // Repeated pairs after M and m are lines; numbers run into each other.
        near("<path d='M10 10 60 10 60 60 10 60Z'/>", 2500.0);
        near("<path d='m10 10 50 0 0 50-50 0z m60 0 .5.0 0 .5-.5 0z'/>", 2500.25);
        // After Z the pen is back at the start.
        near("<path d='M10 10h10v10h-10z h-5v-5h5z'/>", 125.0);
        // Arcs with flags that run together, repeats, both sweeps and too small radii.
        near("<path d='M10 50a40 40 0 0180 0 40 40 0 01-80 0z'/>", PI * 1600.0);
        near("<path d='M10 50A1 1 0 0 0 90 50z'/>", PI * 800.0);
        near("<path d='M50 50V10A40 40 0 1 0 90 50z'/>", PI * 1200.0);
        near("<path d='M50 50V10A40 40 0 0 1 90 50z'/>", PI * 400.0);
        near("<path d='M20 50A30 15 90 0 1 50 50A30 15 90 0 1 20 50'/>", PI * 450.0);
        // Two parabola arches of 2/3 of their box, the second handle mirrored.
        near("<path d='M0 50Q25 0 50 50T100 50z'/>", 2.0 * 2.0 / 3.0 * 25.0 * 50.0);
        near("<path d='M0 50q25-50 50 0t50 0z'/>", 2.0 * 2.0 / 3.0 * 25.0 * 50.0);
        // S mirrors only after a cubic curve.
        let s = svg("<path d='M0 0C0 20 20 20 20 40S40 60 40 80L0 80z'/>");
        let c = svg("<path d='M0 0C0 20 20 20 20 40C20 60 40 60 40 80L0 80z'/>");
        assert_eq!(s.contours, c.contours);
        let t = svg("<path d='M0 0L20 40s20 20 20 40L0 80z'/>");
        assert_eq!(t.contours, svg("<path d='M0 0L20 40C20 40 40 60 40 80L0 80z'/>").contours);
        // A mistake keeps what comes before it, and is told.
        let a = svg("<path d='M10 10H60V60H10zM5 5 L x'/>");
        assert!((area(&a) - 2500.0).abs() < 5.0 && a.notes[0].contains("mistakes"), "{:?}", a.notes);
    }

    #[test]
    fn shapes_transforms_and_styles() {
        use std::f64::consts::PI;
        near("<rect x='10' y='10' width='40' height='20'/>", 800.0);
        near("<rect x='10' y='10' width='40' height='20' rx='5'/>", 800.0 - (4.0 - PI) * 25.0);
        near("<rect x='10%' y='10' width='50%' height='1in' style='fill:#123'/>", 4800.0);
        near("<circle cx='50' cy='50' r='20'/><ellipse cx='20' cy='10' rx='10' ry='5'/>", PI * 450.0);
        near("<polygon points='0,0 40,0 40,40'/><polyline points='60 0 100 0 100 40'/>", 1600.0);
        near("<g transform='translate(50 50) rotate(30) scale(2,1)'><g transform='skewX(20)'><rect width='10' height='10'/></g></g>", 200.0);
        near("<g transform='matrix(1 0 0 -1 0 50)'><rect width='10' height='10'/></g>", 100.0);
        // Only what is painted counts, wherever the paint is said.
        near("<style>/* a */ .n{fill:none} #k, .z { fill : none } rect{fill:red}</style><rect class='n' width='90' height='90'/><rect id='k' width='90' height='90'/><rect width='10' height='10'/>", 100.0);
        near("<g fill='none'><rect width='90' height='90'/><rect width='10' height='10' fill='red'/></g><defs><rect width='80' height='80'/></defs>", 100.0);
        near("<defs><rect id='r' width='10' height='10'/><symbol id='s' viewBox='0 0 2 2'><rect width='1' height='1'/></symbol></defs><use href='#r' x='20'/><use xlink:href='#s' x='50' y='50' width='20' height='20'/>", 200.0);
        near("<svg x='50' y='50' width='50' height='50' viewBox='0 0 10 10'><rect width='2' height='2'/></svg>", 100.0);
        // Two squares apart from each other, one drawn backwards, are both filled.
        near("<path d='M0 0h20v20h-20zM40 0v20h20v-20z'/><path d='M10 0v20h20v-20z'/>", 1000.0);
        let up = svg("<path d='M0 0h20v20h-20z'/><path d='M40 0v20h20v-20z'/>");
        assert!(up.contours.iter().all(|c| signed_area(c) < 0.0));
    }

    #[test]
    fn fill_rules_and_strokes() {
        use std::f64::consts::PI;
        let twice = "d='M0 0h60v60h-60zM20 20h20v20h-20z'";
        near(&format!("<path {twice}/>"), 3600.0);
        near(&format!("<path fill-rule='evenodd' {twice}/>"), 3200.0);
        // The middle of a five-pointed star is empty under one rule only.
        let star = "d='M50 0L79.39 90.45L2.45 34.55L97.55 34.55L20.61 90.45Z'";
        let (full, open) = (area(&svg(&format!("<path {star}/>"))), area(&svg(&format!("<path style='fill-rule:evenodd' {star}/>"))));
        assert!(full - open > 500.0, "{full} {open}");
        near("<line x1='10' y1='10' x2='60' y2='10' stroke='black' stroke-width='4'/>", 200.0);
        near("<line x1='10' y1='10' x2='60' y2='10' stroke='black' stroke-width='4' stroke-linecap='square'/>", 216.0);
        near("<line x1='10' y1='10' x2='60' y2='10' stroke='black' stroke-width='4' stroke-linecap='round'/>", 200.0 + PI * 4.0);
        near("<path d='M50 50h0' stroke='black' stroke-width='10' stroke-linecap='round' fill='none'/>", PI * 25.0);
        near("<circle cx='50' cy='50' r='20' fill='none' stroke='#000' stroke-width='4'/>", PI * (22.0f64.powi(2) - 18.0f64.powi(2)));
        // A line that ends with a step of no length stays open.
        near("<path d='M0 0v50h50 0,0' fill='none' stroke='#000' stroke-width='10' stroke-linejoin='bevel'/>", 987.5);
        // Corners: pointed, cut and round, and a point too sharp to be pointed.
        let corner = |join: &str, path: &str| area(&svg(&format!("<path d='{path}' fill='none' stroke='#000' stroke-width='10' stroke-linejoin='{join}'/>")));
        let (miter, bevel, arc) = (corner("miter", "M10 60H60V10"), corner("bevel", "M10 60H60V10"), corner("round", "M10 60H60V10"));
        for (got, want) in [(miter, 1000.0), (bevel, 987.5), (arc, 975.0 + PI * 6.25)] {
            assert!((got - want).abs() < 3.0, "{got}, not {want}");
        }
        assert!((corner("miter", "M10 10L90 15L10 20") - corner("bevel", "M10 10L90 15L10 20")).abs() < 0.5);
        // The inside of a bend tighter than the stroke stays filled.
        near("<path d='M20 60V40a2 2 0 0 1 4 0V60' fill='none' stroke='#000' stroke-width='10'/>", 14.0 * 20.0 + PI * 49.0 / 2.0);
        // Hardly visible areas are left out, half-visible ones are told.
        near("<rect width='100' height='100' fill-opacity='.01'/><g opacity='.5'><rect width='10' height='10' opacity='.5'/></g>", 100.0);
        assert!(svg("<g opacity='.5'><rect width='10' height='10'/></g>").notes[0].contains("see-through"));
        // A stroke grows with its group, by each axis on its own.
        near("<g transform='scale(1 3)'><path d='M10 10h50' stroke='red' stroke-width='2'/></g>", 300.0);
        near("<rect x='20' y='20' width='20' height='20' stroke='red' stroke-width='4'/>", 24.0 * 24.0);
    }

    #[test]
    fn what_is_left_out_is_told_and_nothing_breaks() {
        let a = svg("<rect width='5' height='5'/><text>Hi &amp; there</text><image href='x.png'/><image href='y.png'/><use href='#none'/><rect width='5' height='5' fill='red' clip-path='url(#c)'/>");
        let all = a.notes.join("; ");
        for word in ["text", "pictures (use trace for them) (2 times)", "links", "clipping", "different paints"] {
            assert!(all.contains(word), "{word}: {all}");
        }
        // Forty groups that each repeat the next one twice.
        let deep: String = (0..40).map(|i| format!("<g id='g{i}'><use href='#g{0}'/><use href='#g{0}'/></g>", i + 1)).collect();
        assert!(svg(&format!("<rect width='5' height='5'/><defs>{deep}</defs><use href='#g0'/>")).notes.join(";").contains("repeated"));
        for bad in ["", "<svg", "<svg><path d='M0 0", "plain", "<svg><g id='a'><use href='#a'/></g></svg>", "<html></html>"] {
            let mut p = FontProject::new("T");
            crate::actions::add_glyph(&mut p, crate::model::Glyph::new("a", None));
            assert!(import_into(&mut p, "a", None, bad.as_bytes(), Fit::Own, 0.0).is_err(), "{bad}");
        }
    }

    #[test]
    fn artwork_is_placed_by_ink_frame_or_its_own_size() {
        let mut p = crate::model::new_blank_font("T", &["a".into(), "b".into(), "c".into()]);
        let file = b"<svg viewBox='0 0 24 24'><path d='M4 4H12V20H4z'/></svg>";
        let master = p.masters[0].name.clone();
        let look = |p: &FontProject, g: &str| (p.glyphs[g].layers[&master].bounds().unwrap(), p.glyphs[g].layers[&master].advance_width);
        let said = import_into(&mut p, "a", None, file, Fit::Ink(700.0), -10.0).unwrap();
        assert!(said.contains("1 contours"), "{said}");
        assert_eq!(look(&p, "a"), ((35.0, -10.0, 385.0, 690.0), 420.0));
        import_into(&mut p, "b", None, file, Fit::parse("frame=1200").unwrap(), 0.0).unwrap();
        assert_eq!(look(&p, "b"), ((200.0, 200.0, 600.0, 1000.0), 1200.0));
        import_into(&mut p, "c", None, file, Fit::parse("own").unwrap(), 0.0).unwrap();
        assert_eq!(look(&p, "c"), ((4.0, 4.0, 12.0, 20.0), 24.0));
        // A glyph with an outline keeps it and its width.
        let said = import_into(&mut p, "a", None, file, Fit::Ink(100.0), 0.0).unwrap();
        assert!(said.contains("added") && p.glyphs["a"].layers[&master].all_contours().len() == 2);
        assert_eq!(look(&p, "a").1, 420.0);
        assert!(import_into(&mut p, "a", Some("None"), file, Fit::Own, 0.0).is_err() && Fit::parse("tall").is_err());
    }

    #[test]
    fn scripts_and_the_action_import_a_file() {
        let path = std::env::temp_dir().join(format!("glyphforge svg {}.svg", std::process::id()));
        std::fs::write(&path, "<svg viewBox='0 0 24 24'><path d='M4 4H12V20H4z'/></svg>").unwrap();
        let f = path.to_string_lossy().replace('\\', "/");
        let mut p = FontProject::new("T");
        let r = crate::codemode::execute_script(&mut p, &format!("new_font(\"T\", \"a b\")\nimport_svg(a, \"{f}\", \"frame=1200\", -100)\nselect(b)\naction(\"import_svg\", \"800 0 {f} in=Regular\")"));
        let _ = std::fs::remove_file(&path);
        assert!(r.ok, "{:?}", r.error);
        assert_eq!(p.glyphs["a"].layers["Regular"].bounds().unwrap(), (200.0, 100.0, 600.0, 900.0));
        assert_eq!(p.glyphs["b"].layers["Regular"].bounds().unwrap().3, 800.0);
        assert!(!crate::codemode::execute_script(&mut p, "import_svg(a, \"/none.svg\")").ok);
    }
}
