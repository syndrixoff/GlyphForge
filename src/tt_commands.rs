//! TrueType hinting by commands: align a point to a zone or the grid, link points across stems,
//! keep a point between two others, and move a point at single sizes. A glyph keeps its commands;
//! they become its program at export and replace the automatic one.
//!
//! Points are nodes of the drawing, `contour.node` from 0 with components written out. Each one
//! remembers where it was, so commands find their points again after the outline was edited.

use crate::model::{Contour, FontProject, Glyph, NodeKind, Pt};
use crate::tt_hinter::{detect_edges, edges_of, pair_stems, Edge, Emitter, FontHints, GlyphProgram, HintGlyph, HintPoint, Stem};

/// A node of the outline and where it stood in the default master.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub contour: usize,
    pub node: usize,
    pub at: Pt,
}

/// Where a point is aligned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum To {
    Zone,
    Grid,
    Up,
    Down,
    Half,
    Keep,
    Value(u16),
}

/// The distance a link gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Width {
    /// The standard stem where it is near, else the own width.
    Auto,
    Stem,
    Own,
    Free,
    Level,
    Value(u16),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// The point.
    Align(To),
    /// From the first point to each of the others.
    Link(Width),
    /// Two points that move together, the middle between them kept.
    Double(Width),
    /// The first two points hold the others.
    Between { round: bool },
    /// One point, by eighths of a pixel, at sizes from and to.
    Delta { sizes: Vec<(u16, u16)>, by: i32, last: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    /// Along x instead of y.
    pub across: bool,
    pub points: Vec<Spot>,
    pub act: Act,
}

/// The commands of a glyph and the outline they were made for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Commands {
    pub list: Vec<Command>,
    shape: Vec<Vec<u8>>,
    sum: u64,
}

/// Position of every node, and 0 for on-curve, 1 for quadratic and 2 for cubic handles.
pub type Outline = Vec<Vec<(Pt, u8)>>;

pub fn outline_of(contours: &[Contour]) -> Outline {
    let kind = |k: NodeKind| match k {
        NodeKind::OffCurveQuad => 1,
        NodeKind::OffCurveCubic => 2,
        _ => 0,
    };
    contours.iter().map(|c| c.nodes.iter().map(|n| (n.pt, kind(n.kind))).collect()).collect()
}

/// The drawing of a glyph in a master, components written out.
pub fn outline(project: &FontProject, glyph: &Glyph, master: &str) -> Option<Outline> {
    let l = glyph.layers.get(master)?;
    Some(outline_of(&crate::ttf_compiler::resolved_layer_contours(project, l, master, 0)))
}

fn shape(o: &Outline) -> Vec<Vec<u8>> {
    o.iter().map(|c| c.iter().map(|p| p.1).collect()).collect()
}

/// The same for the same points in any order.
fn sum(o: &Outline) -> u64 {
    use std::hash::{Hash, Hasher};
    let one = |p: &(Pt, u8)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (p.0.x.to_bits(), p.0.y.to_bits(), p.1).hash(&mut h);
        h.finish()
    };
    o.iter().flatten().fold(1, |s: u64, p| s.wrapping_add(one(p)))
}

fn off(a: Pt, b: Pt) -> f32 {
    (a.x - b.x).abs().max((a.y - b.y).abs())
}

// ---- Following the outline -----------------------------------------------------------------

impl Commands {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The commands for the outline `now`, and how many lost their points. `home`: it is the
    /// default master; in others only the numbers of the points can be used.
    pub fn resolve(&self, now: &Outline, home: bool) -> (Commands, usize) {
        let (kinds, total) = (shape(now), sum(now));
        if self.is_empty() || (home && self.shape == kinds && self.sum == total) {
            return (self.clone(), 0);
        }
        let node = |c: usize, n: usize| now.get(c).and_then(|c| c.get(n)).filter(|p| p.1 != 2);
        let stands = |s: &Spot| node(s.contour, s.node).is_some_and(|p| off(p.0, s.at) < 0.1);
        let find = |s: &Spot| -> Option<Spot> {
            let all = now.iter().enumerate().flat_map(|(c, l)| (0..l.len()).map(move |n| (c, n)));
            // Of points on the same place the one with the nearest number is meant.
            let near = |&(c, n): &(usize, usize)| (off(now[c][n].0, s.at), now[c][n].1, c.abs_diff(s.contour), n.abs_diff(s.node));
            let (c, n) = all.filter(|&(c, n)| now[c][n].1 != 2 && off(now[c][n].0, s.at) <= 0.51).min_by(|a, b| near(a).partial_cmp(&near(b)).unwrap_or(std::cmp::Ordering::Equal))?;
            Some(Spot { contour: c, node: n, at: now[c][n].0 })
        };
        // A point that is gone, as where shapes were merged: the next one on the same edge.
        let size = |f: fn(&Pt) -> f32| {
            let v = || now.iter().flatten().map(|p| f(&p.0));
            v().fold(f32::MIN, f32::max) - v().fold(f32::MAX, f32::min)
        };
        let reach = size(|p| p.x).max(size(|p| p.y)) / 4.0;
        let beside = |s: &Spot, across: bool| -> Option<Spot> {
            let all = now.iter().enumerate().flat_map(|(c, l)| l.iter().enumerate().map(move |(n, p)| (Spot { contour: c, node: n, at: p.0 }, p.1)));
            let (level, away) = (|p: Pt| if across { p.x - s.at.x } else { p.y - s.at.y }, |p: Pt| if across { p.y - s.at.y } else { p.x - s.at.x }.abs());
            all.filter(|(q, k)| *k == 0 && level(q.at).abs() <= 0.51 && away(q.at) <= reach).min_by(|a, b| away(a.0.at).total_cmp(&away(b.0.at))).map(|q| q.0)
        };
        let spots = || self.list.iter().flat_map(|c| &c.points);
        let numbered = |s: &Spot| node(s.contour, s.node).map(|p| Spot { at: p.0, ..*s });
        let known = !self.shape.is_empty();
        let by_number = if known && self.shape != kinds {
            if !home {
                return (Commands::default(), self.list.len());
            }
            false
        } else {
            // The same points in another order were turned or reversed, not moved.
            let turned = home && (!known || self.sum == total) && !spots().all(stands) && spots().all(|s| find(s).is_some());
            !turned && spots().all(|s| numbered(s).is_some())
        };
        if !home && !by_number {
            return (Commands::default(), self.list.len());
        }
        let mut lost = 0;
        let mut list = Vec::new();
        for c in &self.list {
            let points: Vec<Option<Spot>> = c.points.iter().map(|s| if by_number { numbered(s) } else { find(s).or_else(|| beside(s, c.across)) }).collect();
            let held = c.act.held();
            let whole = points.iter().take(held).all(|p| p.is_some());
            let mut points: Vec<Spot> = points.into_iter().flatten().collect();
            // Two points that became one need no link.
            let found = points.len();
            let mut seen = Vec::new();
            points.retain(|p| !seen.contains(&(p.contour, p.node)) && { seen.push((p.contour, p.node)); true });
            if whole && points.len() >= c.act.least() {
                list.push(Command { points, ..c.clone() });
            } else if found < c.points.len() {
                lost += 1;
            }
        }
        (Commands { list, shape: kinds, sum: total }, lost)
    }

    /// Lines for a file, each point with its place in the outline `there`.
    pub fn to_text(&self, there: Option<&Outline>) -> String {
        let place = |s: &Spot| {
            let at = there.and_then(|o| o.get(s.contour)?.get(s.node)).map_or(s.at, |p| p.0);
            format!("{}.{}@{},{}", s.contour, s.node, at.x, at.y)
        };
        self.list.iter().map(|c| c.write(&place)).collect::<Vec<_>>().join("\n")
    }

    pub fn from_text(text: &str) -> Self {
        let list = text.lines().filter_map(|l| parse(l, None).ok()).collect();
        Commands { list, ..Default::default() }
    }
}

/// The commands of a glyph for its drawing in `master`.
pub fn on_master(project: &FontProject, glyph: &Glyph, master: &str, contours: &[Contour]) -> Commands {
    if glyph.tt_commands.is_empty() {
        return Commands::default();
    }
    glyph.tt_commands.resolve(&outline_of(contours), project.default_master_name() == master).0
}

/// What a source file stores for a master of a glyph; empty without commands.
pub fn file_text(project: &FontProject, glyph: &Glyph, master: &str) -> String {
    if glyph.tt_commands.is_empty() {
        return String::new();
    }
    let home = project.default_master_name();
    let list = outline(project, glyph, &home).map_or_else(|| glyph.tt_commands.clone(), |o| glyph.tt_commands.resolve(&o, true).0);
    let there = outline(project, glyph, master).filter(|o| *master == home || shape(o) == list.shape);
    list.to_text(there.as_ref())
}

/// Bring the commands of every glyph up to date after an edit, and tell what was lost.
pub fn follow(p: &mut FontProject) -> Vec<String> {
    if p.glyphs.values().all(|g| g.tt_commands.is_empty()) {
        return Vec::new();
    }
    let home = p.default_master_name();
    let mut notes = Vec::new();
    let mut changed = Vec::new();
    for (name, g) in p.glyphs.iter().filter(|(_, g)| !g.tt_commands.is_empty()) {
        let Some(now) = outline(p, g, &home) else { continue };
        let (c, lost) = g.tt_commands.resolve(&now, true);
        if lost > 0 {
            notes.push(format!("{}: {} hint command(s) removed, their points are gone", name, lost));
        }
        if c != g.tt_commands {
            changed.push((name.clone(), c));
        }
    }
    for (name, c) in changed {
        if let Some(g) = p.glyphs.get_mut(&name) {
            g.tt_commands = c;
        }
    }
    notes
}

// ---- Text ----------------------------------------------------------------------------------

impl To {
    fn text(self) -> String {
        match self {
            To::Zone => "zone".into(),
            To::Grid => "grid".into(),
            To::Up => "up".into(),
            To::Down => "down".into(),
            To::Half => "half".into(),
            To::Keep => "keep".into(),
            To::Value(n) => format!("cvt={}", n),
        }
    }
}

impl Width {
    fn text(self) -> String {
        match self {
            Width::Auto => "auto".into(),
            Width::Stem => "stem".into(),
            Width::Own => "own".into(),
            Width::Free => "free".into(),
            Width::Level => "level".into(),
            Width::Value(n) => format!("cvt={}", n),
        }
    }
}

impl Act {
    pub fn name(&self) -> &'static str {
        match self {
            Act::Align(_) => "align",
            Act::Link(_) => "link",
            Act::Double(_) => "double",
            Act::Between { .. } => "between",
            Act::Delta { .. } => "delta",
        }
    }

    /// How many points the others depend on.
    fn held(&self) -> usize {
        match self {
            Act::Double(_) | Act::Between { .. } => 2,
            _ => 1,
        }
    }

    pub fn least(&self) -> usize {
        match self {
            Act::Align(_) | Act::Delta { .. } => 1,
            Act::Link(_) | Act::Double(_) => 2,
            Act::Between { .. } => 3,
        }
    }

    /// The next choice of the same kind, for a button.
    pub fn next(&self) -> Act {
        match self {
            Act::Align(t) => Act::Align(match t {
                To::Zone => To::Grid,
                To::Grid => To::Up,
                To::Up => To::Down,
                To::Down => To::Half,
                To::Half => To::Keep,
                _ => To::Zone,
            }),
            Act::Link(w) => Act::Link(match w {
                Width::Auto => Width::Stem,
                Width::Stem => Width::Own,
                Width::Own => Width::Free,
                Width::Free => Width::Level,
                _ => Width::Auto,
            }),
            Act::Double(w) => Act::Double(match w {
                Width::Auto => Width::Stem,
                Width::Stem => Width::Own,
                Width::Own => Width::Free,
                _ => Width::Auto,
            }),
            Act::Between { round } => Act::Between { round: !round },
            Act::Delta { sizes, by, last } => Act::Delta { sizes: sizes.clone(), by: *by, last: !last },
        }
    }

    /// The choice as it stands behind the points.
    pub fn choice(&self) -> String {
        match self {
            Act::Align(t) => t.text(),
            Act::Link(w) | Act::Double(w) => w.text(),
            Act::Between { round } => if *round { "round" } else { "smooth" }.into(),
            Act::Delta { sizes, by, last } => {
                let sizes: Vec<String> = sizes.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{}-{}", a, b) }).collect();
                format!("{} {:+} {}", sizes.join(","), *by as f32 / 8.0, if *last { "final" } else { "middle" })
            }
        }
    }
}

impl Command {
    fn write(&self, spot: &dyn Fn(&Spot) -> String) -> String {
        let points: Vec<String> = self.points.iter().map(spot).collect();
        format!("{} {} {} {}", self.act.name(), if self.across { "x" } else { "y" }, points.join(" "), self.act.choice())
    }

    pub fn text(&self) -> String {
        self.write(&|s| format!("{}.{}", s.contour, s.node))
    }

    /// The points this command puts somewhere.
    pub fn placed(&self) -> &[Spot] {
        match self.act {
            Act::Align(_) | Act::Double(_) | Act::Delta { .. } => &self.points,
            Act::Link(_) => &self.points[1..],
            Act::Between { .. } => &self.points[2..],
        }
    }

    /// The points that have to be in place before it.
    fn needs(&self) -> &[Spot] {
        match self.act {
            Act::Align(_) | Act::Double(_) => &[],
            Act::Link(_) | Act::Delta { .. } => &self.points[..1],
            Act::Between { .. } => &self.points[..2],
        }
    }
}

const FORMS: &str = "write `align y POINT zone|grid|up|down|half|keep`, `link y FROM TO auto|stem|own|free|level`, `double y A B auto|stem|own|free`, `between y A B POINT round|smooth` or `delta y POINT 12-14,17 +0.5 middle|final`; x works too, and `cvt=N` names a control value";

/// `contour.node`, or `x,y` of a point; in files both, joined by `@`.
fn parse_spot(word: &str, now: Option<&Outline>) -> Result<Spot, String> {
    let pos = |w: &str| w.split_once(',').and_then(|(x, y)| Some(Pt::new(x.parse().ok()?, y.parse().ok()?))).filter(|p| p.x.is_finite() && p.y.is_finite());
    let bad = || format!("`{}` is not a point: write contour.node such as 0.3, or its place such as 120,700", word);
    let (number, at) = match word.split_once('@') {
        Some((n, at)) => (Some(n), Some(pos(at).ok_or_else(bad)?)),
        None if word.contains(',') => (None, Some(pos(word).ok_or_else(bad)?)),
        None => (Some(word), None),
    };
    let Some(number) = number else {
        let at = at.ok_or_else(bad)?;
        let o = now.ok_or_else(bad)?;
        let all = o.iter().enumerate().flat_map(|(c, l)| l.iter().enumerate().map(move |(n, p)| (c, n, p)));
        let near = all.filter(|(_, _, p)| p.1 != 2 && off(p.0, at) <= 2.0).min_by(|a, b| off(a.2 .0, at).total_cmp(&off(b.2 .0, at)).then(a.2 .1.cmp(&b.2 .1)));
        return near.map(|(contour, node, p)| Spot { contour, node, at: p.0 }).ok_or_else(|| format!("no point at {}", word));
    };
    let (contour, node) = number.split_once('.').and_then(|(c, n)| Some((c.parse().ok()?, n.parse().ok()?))).ok_or_else(bad)?;
    match (at, now) {
        (Some(at), None) => Ok(Spot { contour, node, at }),
        (_, Some(o)) => match o.get(contour).and_then(|c: &Vec<(Pt, u8)>| c.get(node)) {
            Some(p) if p.1 == 2 => Err(format!("{} is a handle of a cubic curve, which a TrueType font does not have: take an on-curve point", number)),
            Some(p) => Ok(Spot { contour, node, at: p.0 }),
            None => Err(format!("there is no point {}", number)),
        },
        _ => Err(bad()),
    }
}

fn parse_sizes(word: &str) -> Result<Vec<(u16, u16)>, String> {
    let bad = || format!("`{}` are not sizes: write pixels per em such as 12-14,17", word);
    let one = |w: &str| -> Option<(u16, u16)> {
        let (a, b) = w.split_once('-').unwrap_or((w, w));
        let (a, b): (u16, u16) = (a.parse().ok()?, b.parse().ok()?);
        (a >= 1 && a <= b && b <= crate::tt_hinter::HINT_PPEM_LIMIT).then_some((a, b))
    };
    word.split(',').map(|w| one(w).ok_or_else(bad)).collect()
}

/// One command. `now` is the outline its points are looked up in; files need none.
pub fn parse(line: &str, now: Option<&Outline>) -> Result<Command, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let (Some(&kind), Some(&axis)) = (words.first(), words.get(1)) else { return Err(FORMS.into()) };
    let across = match axis {
        "x" => true,
        "y" => false,
        _ => return Err(format!("`{}` is not a direction: {}", axis, FORMS)),
    };
    let rest = &words[2..];
    if kind == "delta" {
        let (Some(p), Some(sizes), Some(by)) = (rest.first(), rest.get(1), rest.get(2)) else { return Err(FORMS.into()) };
        let amount = by.trim_end_matches("px").parse::<f32>().ok().map(|v| v * 8.0).filter(|v| v.fract() == 0.0 && *v != 0.0 && v.abs() <= 64.0);
        let by = amount.ok_or_else(|| format!("`{}` is not a step: up to 8 pixels in eighths, such as +0.5 or -0.125", by))? as i32;
        let last = match rest.get(3..).unwrap_or(&[]) {
            [] | ["middle"] => false,
            ["final"] => true,
            w => return Err(format!("`{}`: a delta is `middle` or `final`", w.join(" "))),
        };
        return Ok(Command { across, points: vec![parse_spot(p, now)?], act: Act::Delta { sizes: parse_sizes(sizes)?, by, last } });
    }
    let is_spot = |w: &&&str| w.starts_with(|c: char| c.is_ascii_digit() || c == '-') && w.contains(['.', ',', '@']);
    let n = rest.iter().take_while(is_spot).count();
    let points: Vec<Spot> = rest[..n].iter().map(|w| parse_spot(w, now)).collect::<Result<_, _>>()?;
    let word = match &rest[n..] {
        [] => "",
        [w] => w,
        w => return Err(format!("`{}` is too much: {}", w.join(" "), FORMS)),
    };
    let value = word.strip_prefix("cvt=").and_then(|v| v.parse::<u16>().ok());
    let width = |level: bool| match (word, value) {
        ("" | "auto", _) => Ok(Width::Auto),
        ("stem", _) => Ok(Width::Stem),
        ("own", _) => Ok(Width::Own),
        ("free", _) => Ok(Width::Free),
        ("level", _) if level => Ok(Width::Level),
        (_, Some(v)) => Ok(Width::Value(v)),
        _ => Err(format!("`{}` is not a width: {}", word, FORMS)),
    };
    let act = match kind {
        "align" => Act::Align(match (word, value) {
            ("" | "zone", _) => To::Zone,
            ("grid", _) => To::Grid,
            ("up", _) => To::Up,
            ("down", _) => To::Down,
            ("half", _) => To::Half,
            ("keep", _) => To::Keep,
            (_, Some(v)) => To::Value(v),
            _ => return Err(format!("`{}` is no place to align to: {}", word, FORMS)),
        }),
        "link" => Act::Link(width(true)?),
        "double" => Act::Double(width(false)?),
        "between" => Act::Between {
            round: match word {
                "round" => true,
                "" | "smooth" => false,
                _ => return Err(format!("`{}`: a point between two others is `round` or `smooth`", word)),
            },
        },
        _ => return Err(format!("there is no command `{}`: {}", kind, FORMS)),
    };
    let most = match act {
        Act::Align(_) => 1,
        Act::Double(_) => 2,
        _ => 200,
    };
    if points.len() < act.least() || points.len() > most {
        return Err(format!("`{}` takes {}{} point(s), here are {}", kind, act.least(), if most == 200 { " or more" } else { "" }, points.len()));
    }
    if (1..points.len()).any(|i| points[..i].iter().any(|p| (p.contour, p.node) == (points[i].contour, points[i].node))) {
        return Err("the points must differ".into());
    }
    Ok(Command { across, points, act })
}

// ---- Program -------------------------------------------------------------------------------

/// Control values the commands may take, by number.
pub struct Values {
    pub upm: i32,
    /// Flat height and overshoot of every zone.
    pub zones: Vec<(u16, u16)>,
    /// Stems for y and for x.
    pub stems: [Vec<u16>; 2],
    /// `prep` is ours: rounding and cut-in are known.
    pub ours: bool,
}

impl Values {
    /// Those of an automatically hinted font.
    pub fn automatic(h: &FontHints) -> Self {
        let std = h.stem_cvt();
        let zones = (0..h.zones.len() as u16).map(|i| (2 * i, 2 * i + 1)).collect();
        Values { upm: h.upm as i32, zones, stems: [vec![std], if h.upright > 0 { vec![std + 1] } else { Vec::new() }], ours: true }
    }

    /// Those of a font with instructions of its own: every height or width that is near counts.
    pub fn listed(cvt: &[i16], upm: i32) -> Self {
        let stems: Vec<u16> = (0..cvt.len().min(60_000)).filter(|&i| cvt[i] != 0 && (cvt[i] as i32).abs() * 4 <= upm).map(|i| i as u16).collect();
        Values { upm, zones: (0..cvt.len().min(60_000) as u16).map(|i| (i, i)).collect(), stems: [stems.clone(), stems], ours: false }
    }
}

/// A master as a program sees it: every point, and the control values.
pub type Place<'a> = (Vec<(i16, i16)>, &'a [i16]);

mod op {
    pub const SVTCA: [u8; 2] = [0x00, 0x01];
    pub const SRP0: u8 = 0x10;
    pub const SRP1: u8 = 0x11;
    pub const SRP2: u8 = 0x12;
    pub const SLOOP: u8 = 0x17;
    pub const RTG: u8 = 0x18;
    pub const RTHG: u8 = 0x19;
    pub const SMD: u8 = 0x1A;
    pub const SCVTCI: u8 = 0x1D;
    pub const SWAP: u8 = 0x23;
    pub const MDAP: u8 = 0x2E;
    pub const MDAP_RND: u8 = 0x2F;
    pub const IUP: [u8; 2] = [0x30, 0x31];
    pub const IP: u8 = 0x39;
    pub const ALIGNRP: u8 = 0x3C;
    pub const MIAP_RND: u8 = 0x3F;
    pub const GC: u8 = 0x46;
    pub const SCFS: u8 = 0x48;
    pub const DELTAP1: u8 = 0x5D;
    pub const SDB: u8 = 0x5E;
    pub const SDS: u8 = 0x5F;
    pub const ADD: u8 = 0x60;
    pub const SUB: u8 = 0x61;
    pub const DIV: u8 = 0x62;
    pub const ROUND: u8 = 0x68;
    pub const RUTG: u8 = 0x7C;
    pub const RDTG: u8 = 0x7D;
    /// Keep the reference point.
    pub const MDRP_MIN_RND: u8 = 0xCC;
    pub const MDRP: u8 = 0xC0;
    pub const MIRP_MIN_RND: u8 = 0xEC;
}

/// How far a control value may be off, in 1/64 pixel: for zones and for stems, as in the
/// automatic programs.
const ZONE_CUT: u16 = 80;
const STEM_CUT: u16 = 48;

struct Writer<'a> {
    e: Emitter,
    v: &'a Values,
    places: &'a [Place<'a>],
    axis: usize,
    cut: Option<u16>,
    /// Points that were put in place, along the present axis.
    done: Vec<u16>,
}

impl Writer<'_> {
    fn at(&self, place: usize, p: u16) -> i32 {
        let q = self.places[place].0[p as usize];
        if self.axis == 1 { q.0 as i32 } else { q.1 as i32 }
    }

    fn cvt(&self, place: usize, i: u16) -> i32 {
        self.places[place].1.get(i as usize).copied().unwrap_or(0) as i32
    }

    fn cut_in(&mut self, v: u16) {
        if self.cut != Some(v) {
            self.e.emit(&[v], &[op::SCVTCI]);
            self.cut = Some(v);
        }
    }

    fn mark(&mut self, p: u16) {
        if !self.done.contains(&p) {
            self.done.push(p);
        }
    }

    /// The control value of the zone a point is in, in every master.
    fn zone(&self, p: u16) -> Option<u16> {
        let reach = (self.v.upm * 7 / 1000).max(2);
        let y = self.at(0, p);
        let one = |&(f, s): &(u16, u16)| {
            let (flat, shoot) = (self.cvt(0, f), self.cvt(0, s));
            let inside = (flat.min(shoot) - reach..=flat.max(shoot) + reach).contains(&y);
            let (a, b) = ((y - flat).abs(), (y - shoot).abs());
            inside.then_some(if b < a { (b, s) } else { (a, f) })
        };
        let (_, c) = if self.axis == 1 && self.v.ours { None } else { self.v.zones.iter().filter_map(one).min_by_key(|z| z.0) }?;
        (1..self.places.len()).all(|m| (self.at(m, p) - self.cvt(m, c)).abs() <= reach * 3).then_some(c)
    }

    fn stem(&self, a: u16, b: u16, only_near: bool) -> Option<u16> {
        let width = |m: usize| (self.at(m, a) - self.at(m, b)).abs();
        let std = |m: usize, c: u16| self.cvt(m, c).abs();
        let c = *self.v.stems[self.axis].iter().min_by_key(|&&c| (width(0) - std(0, c)).abs())?;
        (!only_near || (0..self.places.len()).all(|m| (width(m) - std(m, c)).abs() * 4 <= std(m, c))).then_some(c)
    }

    /// Put `b` at a distance from `a`, which is reference point 0.
    fn link(&mut self, a: u16, b: u16, w: Width) {
        let value = match w {
            Width::Auto => self.stem(a, b, true),
            Width::Stem => self.stem(a, b, false),
            Width::Value(c) => Some(c),
            _ => None,
        };
        match (value, w) {
            (Some(c), _) => {
                self.cut_in(STEM_CUT);
                self.e.emit(&[b, c], &[op::MIRP_MIN_RND]);
            }
            (_, Width::Free) => self.e.emit(&[b], &[op::MDRP]),
            (_, Width::Level) => self.e.emit(&[b], &[op::ALIGNRP]),
            _ => self.e.emit(&[b], &[op::MDRP_MIN_RND]),
        }
    }

    fn delta(&mut self, p: u16, sizes: &[(u16, u16)], by: i32) {
        // A point has to be touched: today's rasterizers skip deltas of others.
        self.e.emit(&[p], &[op::MDAP]);
        let mut all: Vec<u16> = sizes.iter().flat_map(|&(a, b)| a..=b).collect();
        all.sort_unstable();
        all.dedup();
        for (step, shift) in [(by / 8, 0), (by % 8, 3)] {
            let code = if step > 0 { step + 7 } else { step + 8 } as u16;
            let mut left = if step == 0 { &[][..] } else { &all[..] };
            while let Some(&base) = left.first() {
                let n = left.iter().take_while(|s| **s < base + 16).count();
                let mut args: Vec<u16> = left[..n].iter().flat_map(|s| [(s - base) << 4 | code, p]).collect();
                args.push(n as u16);
                self.e.emit(&[shift, base], &[op::SDB, op::SDS]);
                self.e.emit(&args, &[op::DELTAP1]);
                left = &left[n..];
            }
        }
    }

    fn run(&mut self, c: &Command, p: &[u16], say: &mut dyn FnMut(&str)) {
        match &c.act {
            Act::Align(to) => {
                let p = p[0];
                let value = match to {
                    To::Zone => self.zone(p),
                    To::Value(v) => Some(*v),
                    _ => None,
                };
                if let Some(v) = value {
                    self.cut_in(ZONE_CUT);
                    self.e.emit(&[p, v], &[op::MIAP_RND]);
                } else {
                    match to {
                        To::Up => self.e.emit(&[p], &[op::RUTG, op::MDAP_RND, op::RTG]),
                        To::Down => self.e.emit(&[p], &[op::RDTG, op::MDAP_RND, op::RTG]),
                        To::Half => self.e.emit(&[p], &[op::RTHG, op::MDAP_RND, op::RTG]),
                        To::Keep => self.e.emit(&[p], &[op::MDAP]),
                        _ => self.e.emit(&[p], &[op::MDAP_RND]),
                    }
                    if *to == To::Zone {
                        say(if self.axis == 1 { "there are no zones along x: it goes to the grid" } else { "no zone is near it in every master: it goes to the grid" });
                    }
                }
            }
            Act::Link(w) => {
                if self.done.contains(&p[0]) {
                    self.e.emit(&[p[0]], &[op::SRP0]);
                } else {
                    say("no command places its first point: that one is rounded to the grid");
                    self.e.emit(&[p[0]], &[op::MDAP_RND]);
                    self.mark(p[0]);
                }
                for &b in &p[1..] {
                    self.link(p[0], b, *w);
                }
            }
            Act::Double(w) => match (self.done.contains(&p[0]), self.done.contains(&p[1])) {
                (true, true) => say("both points are placed already: it does nothing"),
                (false, false) => {
                    let (a, b) = (p[0], p[1]);
                    // The distance first, then both so that the middle stays.
                    self.e.emit(&[a, b, a], &[op::GC, op::SWAP, op::GC, op::ADD]);
                    self.e.emit(&[a], &[op::SRP0]);
                    self.link(a, b, *w);
                    self.e.emit(&[a, b], &[op::GC, op::SWAP, op::GC, op::SUB, op::SUB]);
                    self.e.emit(&[128], &[op::DIV, op::ROUND, op::SCFS]);
                    self.e.emit(&[a], &[op::SRP0]);
                    self.link(a, b, *w);
                    self.e.max_stack = self.e.max_stack.max(8);
                }
                (first, _) => {
                    let (a, b) = if first { (p[0], p[1]) } else { (p[1], p[0]) };
                    self.e.emit(&[a], &[op::SRP0]);
                    self.link(a, b, *w);
                }
            },
            Act::Between { round } => {
                if p[..2].iter().any(|q| !self.done.contains(q)) {
                    say("no command places one of the points it stays between");
                }
                self.e.emit(&[p[1], p[0]], &[op::SRP1, op::SRP2]);
                for part in p[2..].chunks(100) {
                    let mut args = part.to_vec();
                    args.push(part.len() as u16);
                    self.e.emit(&args, &[op::SLOOP, op::IP]);
                }
                if *round {
                    p[2..].iter().for_each(|&q| self.e.emit(&[q], &[op::MDAP_RND]));
                }
            }
            Act::Delta { sizes, by, .. } => self.delta(p[0], sizes, *by),
        }
        let placed = p.len() - c.placed().len();
        p[placed..].iter().for_each(|&q| self.mark(q));
    }
}

/// The order in which commands can run: the one of the list, but no command before those that
/// place the points it starts from.
fn order(list: &[&Command]) -> Vec<usize> {
    let same = |a: &Spot, b: &Spot| (a.contour, a.node) == (b.contour, b.node);
    let delta = |i: usize| matches!(list[i].act, Act::Delta { .. });
    let waits = |i: usize, j: usize| {
        let on = |s: &Spot| list[j].placed().iter().any(|t| same(s, t));
        // Deltas of one point keep the order of the list.
        i != j && list[i].needs().iter().any(on) && !(delta(i) && delta(j) && i < j)
    };
    let mut left: Vec<usize> = (0..list.len()).collect();
    let mut out = Vec::new();
    while !left.is_empty() {
        // In a circle the first one starts.
        let k = left.iter().position(|&i| !left.iter().any(|&j| waits(i, j))).unwrap_or(0);
        out.push(left.remove(k));
    }
    out
}

/// The program for the commands. `index` gives the point number of a node; `places` has the
/// default master first, then the others it has to be right in. Remarks name their command.
pub fn compile(list: &[Command], index: &dyn Fn(&Spot) -> Option<u16>, places: &[Place], v: &Values) -> (GlyphProgram, Vec<(usize, String)>) {
    let mut notes: Vec<(usize, String)> = Vec::new();
    let mut w = Writer { e: Emitter::default(), v, places, axis: 0, cut: v.ours.then_some(ZONE_CUT), done: Vec::new() };
    let mut any = false;
    for axis in [0, 1] {
        let mut mine: Vec<(usize, Vec<u16>)> = Vec::new();
        for (i, c) in list.iter().enumerate().filter(|(_, c)| c.across as usize == axis) {
            match c.points.iter().map(index).collect::<Option<Vec<u16>>>() {
                Some(p) if p.iter().all(|p| places.iter().all(|m| (*p as usize) < m.0.len())) => mine.push((i, p)),
                _ => notes.push((i, "a point is not in the TrueType outline: it is left out".into())),
            }
        }
        if mine.is_empty() {
            continue;
        }
        (w.axis, w.done) = (axis, Vec::new());
        w.e.emit(&[], &[op::SVTCA[axis]]);
        if !any && !v.ours {
            w.e.emit(&[64], &[op::SMD, op::RTG]);
        }
        any = true;
        let (last, first): (Vec<_>, Vec<_>) = mine.into_iter().partition(|(i, _)| matches!(list[*i].act, Act::Delta { last: true, .. }));
        for k in order(&first.iter().map(|(i, _)| &list[*i]).collect::<Vec<_>>()) {
            let (i, p) = &first[k];
            let c = &list[*i];
            let twice = !matches!(c.act, Act::Delta { .. } | Act::Double(_)) && p[p.len() - c.placed().len()..].iter().any(|q| w.done.contains(q));
            if twice {
                notes.push((*i, "another command places the same point".into()));
            }
            w.run(c, p, &mut |s| notes.push((*i, s.into())));
        }
        w.e.emit(&[], &[op::IUP[axis]]);
        // Final deltas for y come before IUP[x]: after both, today's rasterizers move nothing.
        for (i, p) in &last {
            w.run(&list[*i], p, &mut |s| notes.push((*i, s.into())));
        }
    }
    if w.e.code.len() > 60_000 {
        return Default::default();
    }
    notes.sort();
    (GlyphProgram { code: w.e.code, max_stack: w.e.max_stack }, notes)
}

// ---- From the automatic hints --------------------------------------------------------------

/// The automatic hints of a glyph as commands, and how many edges have no point to hold on to.
/// `others` has the points of the other masters; `both`: vertical stems too.
pub fn from_automatic(g: &HintGlyph, hints: &FontHints, others: &[Vec<(i16, i16)>], spot: &dyn Fn(u16) -> Option<Spot>, both: bool) -> (Vec<Command>, usize) {
    let (mut out, mut skipped) = (Vec::new(), 0);
    let ends: Vec<usize> = g.contours.iter().scan(0, |n, c| Some(std::mem::replace(n, *n + c.len()))).collect();
    let slack = (hints.upm as i32 / 500).max(1) * 2;
    for across in [false, true].into_iter().take(1 + both as usize) {
        let turned: Vec<Vec<HintPoint>> = if across { g.contours.iter().map(|c| c.iter().map(|&(x, y, on)| (y, x, on)).collect()).collect() } else { g.contours.clone() };
        let all: Vec<HintPoint> = turned.iter().flatten().copied().collect();
        let there: Vec<Vec<i32>> = others.iter().filter(|o| o.len() == all.len()).map(|o| o.iter().map(|p| if across { p.0 } else { p.1 } as i32).collect()).collect();
        let (edges, stems): (Vec<Edge>, Vec<Stem>) = if across {
            let e = detect_edges(&turned, hints.upm);
            let s = pair_stems(&turned, &e, hints.upm);
            (e, s)
        } else {
            edges_of(g, hints.upm)
        };
        // Points next to each other at one height move together without a command of their own.
        let joined = |p: u16, taken: &[u16]| {
            let k = ends.iter().rposition(|e| *e <= p as usize).unwrap_or(0);
            let (from, n) = (ends[k], turned[k].len());
            let walk = |step: usize| {
                let mut i = p as usize - from;
                (0..n).any(|_| {
                    i = (i + step) % n;
                    let q = from + i;
                    all[q].1 != all[p as usize].1 || taken.contains(&(q as u16))
                }) && all[from + i].1 == all[p as usize].1
            };
            walk(1) || walk(n - 1)
        };
        // For each edge the point that is placed, and those brought level with it.
        let points: Vec<Option<Vec<Spot>>> = edges
            .iter()
            .map(|e| {
                let mut ids: Vec<u16> = e.points.clone();
                ids[1..].sort_by_key(|&p| (!all[p as usize].2, all[p as usize].1 != all[e.points[0] as usize].1));
                let lead = *ids.iter().find(|&&p| all[p as usize].2 && (all[p as usize].1 - e.y).abs() as i32 <= slack / 2 && spot(p).is_some())?;
                let mut taken = vec![lead];
                for &p in &ids {
                    let level = there.iter().all(|t| (t[p as usize] - t[lead as usize]).abs() <= slack);
                    if p != lead && level && spot(p).is_some() && !joined(p, &taken) {
                        taken.push(p);
                    }
                }
                taken.into_iter().map(spot).collect()
            })
            .collect();
        skipped += points.iter().filter(|p| p.is_none()).count();
        let rises = |s: &Stem| there.iter().all(|t| t[edges[s.top].points[0] as usize] > t[edges[s.bottom].points[0] as usize]);
        let place = |out: &mut Vec<Command>, act: Act, from: &[Spot], edge: &[Spot]| {
            out.push(Command { across, points: from.iter().chain(&edge[..1]).copied().collect(), act });
            if edge.len() > 1 {
                out.push(Command { across, points: edge.to_vec(), act: Act::Link(Width::Level) });
            }
        };
        let mut placed: Vec<bool> = edges.iter().map(|e| !across && hints.blue_cvt(e).is_some()).collect();
        let zone = placed.clone();
        for p in points.iter().zip(&zone).filter(|(_, z)| **z).filter_map(|(p, _)| p.as_ref()) {
            place(&mut out, Act::Align(To::Zone), &[], p);
        }
        let stems: Vec<(&Stem, &Vec<Spot>, &Vec<Spot>)> = stems.iter().filter(|s| rises(s)).filter_map(|s| Some((s, points[s.bottom].as_ref()?, points[s.top].as_ref()?))).collect();
        for (s, b, t) in &stems {
            match (zone[s.bottom], zone[s.top]) {
                (true, false) => place(&mut out, Act::Link(Width::Auto), &b[..1], t),
                (false, true) => place(&mut out, Act::Link(Width::Auto), &t[..1], b),
                _ => continue,
            }
            placed[s.bottom] = true;
            placed[s.top] = true;
        }
        for (s, b, t) in stems.iter().filter(|(s, ..)| !zone[s.bottom] && !zone[s.top]) {
            if across {
                // The two points that face each other, so that the arrow is short.
                let (mut b, mut t) = ((*b).clone(), (*t).clone());
                let pairs = (0..b.len()).flat_map(|i| (0..t.len()).map(move |j| (i, j)));
                let (i, j) = pairs.min_by(|x, y| (b[x.0].at.y - t[x.1].at.y).abs().total_cmp(&(b[y.0].at.y - t[y.1].at.y).abs())).unwrap_or((0, 0));
                b.swap(0, i);
                t.swap(0, j);
                out.push(Command { across, points: vec![b[0], t[0]], act: Act::Double(Width::Auto) });
                for edge in [b, t].into_iter().filter(|e| e.len() > 1) {
                    out.push(Command { across, points: edge, act: Act::Link(Width::Level) });
                }
                continue;
            }
            let anchor = |i: &usize| placed[*i] && points[*i].is_some();
            let below = (0..edges.len()).filter(anchor).filter(|&i| edges[i].y < edges[s.bottom].y).max_by_key(|&i| edges[i].y);
            let above = (0..edges.len()).filter(anchor).filter(|&i| edges[i].y > edges[s.top].y).min_by_key(|&i| edges[i].y);
            match (below.and_then(|i| points[i].as_ref()), above.and_then(|i| points[i].as_ref())) {
                (Some(lo), Some(hi)) => place(&mut out, Act::Between { round: true }, &[lo[0], hi[0]], b),
                _ => place(&mut out, Act::Align(To::Grid), &[], b),
            }
            place(&mut out, Act::Link(Width::Auto), &b[..1], t);
        }
    }
    (out, skipped)
}

// ---- Actions -------------------------------------------------------------------------------

/// The commands of a glyph as lines with remarks, then its points.
pub fn list_text(p: &FontProject, name: &str) -> Result<String, String> {
    let g = p.glyphs.get(name).ok_or_else(|| format!("no glyph named `{}`", name))?;
    let now = outline(p, g, &p.default_master_name()).ok_or_else(|| format!("{} is not drawn in the default master", name))?;
    let list = g.tt_commands.resolve(&now, true).0.list;
    let mut out = if list.is_empty() { format!("{} has no hint commands; `tt_hints_auto` starts from the automatic hints", name) } else { format!("{}: {} hint command(s)", name, list.len()) };
    let notes = crate::ttf_compiler::command_notes(p, name);
    for (i, c) in list.iter().enumerate() {
        let said: Vec<&str> = notes.iter().filter(|n| n.0 == i).map(|n| n.1.as_str()).collect();
        out += &format!("\n  {}: {}{}", i, c.text(), if said.is_empty() { String::new() } else { format!("  ({})", said.join("; ")) });
    }
    out += "\npoints:";
    for (c, nodes) in now.iter().enumerate() {
        let all: Vec<String> = nodes.iter().enumerate().filter(|(_, p)| p.1 != 2).map(|(n, p)| format!("{}.{} {},{}{}", c, n, p.0.x, p.0.y, if p.1 == 0 { "" } else { "*" })).collect();
        out += &format!("\n  {}", all.join("  "));
    }
    Ok(out)
}

/// The commands of a glyph as they are now, and its outline.
pub fn current(p: &FontProject, name: &str) -> Result<(Commands, Outline), String> {
    let g = p.glyphs.get(name).ok_or_else(|| format!("no glyph named `{}`", name))?;
    let now = outline(p, g, &p.default_master_name()).ok_or_else(|| format!("{} is not drawn in the default master", name))?;
    let mut c = g.tt_commands.resolve(&now, true).0;
    (c.shape, c.sum) = (shape(&now), sum(&now));
    Ok((c, now))
}

/// Run one of the actions for hint commands.
pub fn run_action(p: &mut FontProject, id: &str, input: &str, glyphs: &[String]) -> Result<String, String> {
    if glyphs.is_empty() {
        return Err("choose a glyph".into());
    }
    let mut said = Vec::new();
    let mut done: Vec<(String, Commands)> = Vec::new();
    let (mut parts_only, mut edges_lost) = (0, 0);
    let automatic = (id == "tt_hints_auto").then(|| crate::ttf_compiler::automatic_commands(p, input.trim() == "both"));
    for name in glyphs {
        let (mut all, now) = match current(p, name) {
            Ok(c) => c,
            // On many glyphs the ones not drawn yet do not matter.
            Err(_) if glyphs.len() > 1 => continue,
            Err(e) => return Err(e),
        };
        let number = |w: Option<&str>| -> Result<usize, String> {
            let w = w.ok_or("give the number of a command")?;
            w.trim_end_matches(':').parse::<usize>().ok().filter(|n| *n < all.list.len()).ok_or_else(|| format!("{} has no command `{}`; there are {}, counted from 0", name, w, all.list.len()))
        };
        match id {
            "tt_hint" => {
                let lines: Vec<&str> = input.split([';', '\n']).map(str::trim).filter(|l| !l.is_empty()).collect();
                if lines.is_empty() {
                    return Err(FORMS.into());
                }
                let first = all.list.len();
                for l in &lines {
                    all.list.push(parse(l, Some(&now))?);
                }
                said.extend(all.list[first..].iter().enumerate().map(|(i, c)| (name.clone(), first + i, c.text())));
            }
            "tt_set_hint" => {
                let (n, rest) = input.trim().split_once(char::is_whitespace).ok_or("give a number and a command, such as: 0 align y 0.0 zone")?;
                let n = number(Some(n))?;
                all.list[n] = parse(rest, Some(&now))?;
                said.push((name.clone(), n, all.list[n].text()));
            }
            "tt_move_hint" => {
                let mut words = input.split_whitespace();
                let (from, to) = (number(words.next())?, number(words.next())?);
                let c = all.list.remove(from);
                all.list.insert(to, c);
                said.push((name.clone(), to, all.list[to].text()));
            }
            "tt_unhint" => {
                if input.trim() == "all" {
                    all.list.clear();
                } else {
                    let mut gone: Vec<usize> = input.split_whitespace().map(|w| number(Some(w))).collect::<Result<_, _>>()?;
                    if gone.is_empty() {
                        return Err("give the numbers of the commands to remove, or `all`".into());
                    }
                    gone.sort_unstable();
                    gone.dedup();
                    gone.iter().rev().for_each(|&i| drop(all.list.remove(i)));
                }
            }
            _ => {
                if !matches!(input.trim(), "" | "both") {
                    return Err(format!("`{}`: leave it empty for hints along y, or write `both`", input.trim()));
                }
                let drawn = p.glyphs[name].layers.values().flat_map(|l| &l.elements).any(|e| e.visible && !e.contours.is_empty());
                if !drawn && glyphs.len() > 1 {
                    parts_only += 1;
                    continue;
                }
                let (list, lost) = automatic.as_ref().and_then(|f| f(name)).ok_or_else(|| format!("{} has no outline", name))?;
                edges_lost += lost;
                all.list = list;
            }
        }
        done.push((name.clone(), all));
    }
    drop(automatic);
    let (many, total) = (done.len(), done.iter().map(|d| d.1.list.len()).sum::<usize>());
    let had: usize = done.iter().map(|(n, _)| p.glyphs[n].tt_commands.list.len()).sum();
    for (name, c) in done {
        if let Some(g) = p.glyphs.get_mut(&name) {
            g.tt_commands = if c.is_empty() { Commands::default() } else { c };
        }
    }
    if id == "tt_unhint" {
        return Ok(format!("Removed {} hint command(s), {} left", had - total, total));
    }
    if id == "tt_hints_auto" {
        let mut out = format!("{} hint command(s) in {} glyph(s)", total, many);
        for (n, text) in [(had, "earlier ones replaced"), (parts_only, "glyph(s) made of parts follow their parts"), (edges_lost, "edge(s) left out, no point stands on them")] {
            if n > 0 {
                out += &format!("; {} {}", n, text);
            }
        }
        return Ok(out);
    }
    let mut out = Vec::new();
    for (name, i, text) in said.iter().take(20) {
        let notes = if many == 1 { crate::ttf_compiler::command_notes(p, name) } else { Vec::new() };
        let notes: Vec<String> = notes.into_iter().filter(|n| n.0 == *i).map(|n| n.1).collect();
        out.push(format!("{} {}: {}{}", name, i, text, if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) }));
    }
    Ok(out.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Element, GlyphLayer, Node};
    use crate::tt_interp::{Hinted, Mode};

    fn hinted(p: &FontProject, name: &str, master: &str, ppem: i32) -> Hinted {
        crate::tt_code::Preview::new(p, master, ppem, Mode::Full).glyph(p, name, None).expect("glyph").0
    }

    fn act(p: &mut FontProject, id: &str, text: &str, glyph: &str) -> String {
        crate::actions::run(p, id, text, &[glyph.to_string()]).unwrap_or_else(|e| panic!("{} {}: {}", id, text, e))
    }

    /// An E of overlapping bars, in one master.
    fn bars() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        p.masters.retain(|m| m.name == "Regular");
        p.axes.clear();
        p.glyphs.retain(|n, _| n == "A" || n == "O");
        p.glyphs.values_mut().for_each(|g| g.layers.retain(|m, _| m == "Regular"));
        let shapes = [(100.0, 0.0, 270.0, 1475.0), (100.0, 0.0, 900.0, 150.0), (100.0, 700.0, 800.0, 853.0), (100.0, 1325.0, 900.0, 1475.0)];
        let mut g = Glyph::new("E", Some('E' as u32));
        let bars = shapes.iter().map(|s| Contour::rect(s.0, s.1, s.2, s.3)).collect();
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 1000.0, vec![Element::outline("E", bars)]));
        p.glyphs.insert("E".into(), g);
        p
    }

    fn layer<'a>(p: &'a mut FontProject, name: &str) -> &'a mut GlyphLayer {
        p.glyphs.get_mut(name).unwrap().layers.get_mut("Regular").unwrap()
    }

    fn lines(p: &FontProject, name: &str) -> Vec<String> {
        current(p, name).unwrap().0.list.iter().map(|c| c.text()).collect()
    }

    #[test]
    fn automatic_hints_as_commands_give_the_same_pixels() {
        let p = crate::opentype::seed_demo_project();
        let mut q = p.clone();
        for n in ["A", "O"] {
            act(&mut q, "tt_hints_auto", "", n);
            assert!(!q.glyphs[n].tt_commands.is_empty());
            for ppem in [9, 11, 12, 15, 17, 24, 40] {
                for (a, b) in hinted(&p, n, "Regular", ppem).contours.iter().flatten().zip(hinted(&q, n, "Regular", ppem).contours.iter().flatten()) {
                    // The automatic program also moves points made on the way, which may be a unit off.
                    assert!((a.y - b.y).abs() <= if a.on && a.touched.1 { 0 } else { 2 }, "{} at {}: {:?} {:?}", n, ppem, a, b);
                }
            }
        }
    }

    #[test]
    fn every_command_does_what_it_says() {
        let mut p = bars();
        let y = |p: &FontProject, c: usize, n: usize, ppem: i32| hinted(p, "E", "Regular", ppem).contours[c][n].y;
        let x = |p: &FontProject, c: usize, n: usize, ppem: i32| hinted(p, "E", "Regular", ppem).contours[c][n].x;
        // Node 0 of a rectangle is at its lower left; the others follow.
        let o = current(&p, "E").unwrap().1;
        let node = |c: usize, x: f32, y: f32| o[c].iter().position(|q| q.0 == Pt::new(x, y)).unwrap();
        let (lo, hi) = (node(2, 100.0, 700.0), node(2, 100.0, 853.0));
        for ppem in [10, 13, 20] {
            for (to, rest) in [("grid", 0), ("up", 0), ("down", 0), ("half", 32)] {
                act(&mut p, "tt_unhint", "all", "E");
                act(&mut p, "tt_hint", &format!("align y 2.{} {}", lo, to), "E");
                assert_eq!(y(&p, 2, lo, ppem).rem_euclid(64), rest, "{}", to);
            }
            act(&mut p, "tt_unhint", "all", "E");
            let plain = (y(&p, 2, lo, ppem), y(&p, 2, hi, ppem));
            act(&mut p, "tt_hint", &format!("double y 2.{} 2.{} own", lo, hi), "E");
            let now = (y(&p, 2, lo, ppem), y(&p, 2, hi, ppem));
            assert_eq!((now.0 % 64, now.1 % 64), (0, 0));
            assert!(now.1 > now.0 && ((now.0 + now.1) - (plain.0 + plain.1)).abs() <= 64, "{:?} {:?}", plain, now);
            act(&mut p, "tt_set_hint", &format!("0 link x 0.{} 0.{} stem", node(0, 100.0, 0.0), node(0, 270.0, 0.0)), "E");
            assert_eq!((x(&p, 0, node(0, 270.0, 0.0), ppem) - x(&p, 0, node(0, 100.0, 0.0), ppem)) % 64, 0);
        }
        // Between two aligned points; given before them, it still runs after them.
        act(&mut p, "tt_unhint", "all", "E");
        act(&mut p, "tt_hint", "between y 100,0 100,1475 100,700 round; align y 1.0 zone; align y 100,1475 zone", "E");
        assert_eq!(y(&p, 2, lo, 14) % 64, 0);
        let code = crate::tt_code::program_text(&p, "E", "Regular").unwrap();
        assert!(code.find("MIAP") < code.find("IP\n"), "{}", code);
        // Deltas count at their sizes only, also when the point is on its own.
        for when in ["middle", "final"] {
            let mut q = p.clone();
            act(&mut q, "tt_hint", &format!("delta y 2.{} 12-13,40 -1.125 {}", lo, when), "E");
            for (ppem, by) in [(11, 0), (12, -72), (13, -72), (14, 0), (40, -72), (41, 0)] {
                assert_eq!(y(&q, 2, lo, ppem) - y(&p, 2, lo, ppem), by, "{} at {}", when, ppem);
            }
        }
        for wrong in ["align z 0.0", "align y 9.9", "link y 0.0", "link y 0.0 0.0", "delta y 0.0 12 0.3", "delta y 0.0 0-3 1", "double y 0.0 0.1 level", "hop y 0.0"] {
            assert!(crate::actions::run(&mut p, "tt_hint", wrong, &["E".into()]).is_err(), "{}", wrong);
        }
    }

    #[test]
    fn commands_follow_their_points() {
        let mut p = bars();
        act(&mut p, "tt_hints_auto", "", "E");
        let at = |p: &FontProject| -> Vec<Vec<Pt>> { current(p, "E").unwrap().0.list.iter().map(|c| c.points.iter().map(|s| s.at).collect()).collect() };
        let before = at(&p);
        assert!(before.len() >= 4);
        // Merged overlaps, reversed and reordered contours, a point more: the same places.
        act(&mut p, "union", "", "E");
        assert_eq!(layer(&mut p, "E").all_contours().len(), 1);
        let kept = at(&p);
        // The inner ends of the bars are gone: their next points at the same height stand in.
        let ys = |all: &[Vec<Pt>]| all.iter().map(|c| c.iter().map(|p| p.y).collect::<Vec<_>>()).filter(|c| c[0] != c[c.len() - 1] || c.len() == 1).collect::<Vec<_>>();
        assert_eq!(ys(&kept), ys(&before), "{:?} {:?}", before, kept);
        let c = &mut layer(&mut p, "E").elements[0].contours[0];
        c.nodes.reverse();
        c.nodes.rotate_left(3);
        let i = c.nodes.len();
        let mid = c.nodes[0].pt.lerp(c.nodes[i - 1].pt, 0.5);
        c.nodes.insert(0, Node::on(mid.x, mid.y, NodeKind::Corner));
        assert!(follow(&mut p).is_empty());
        assert_eq!(at(&p), kept);
        // Moved points keep their numbers.
        let numbers = lines(&p, "E");
        layer(&mut p, "E").elements[0].contours[0].nodes.iter_mut().for_each(|n| n.pt.y += 40.0);
        follow(&mut p);
        assert_eq!(lines(&p, "E"), numbers);
        // An edge that is deleted takes its commands with it, and that is told.
        let gone = p.glyphs["E"].tt_commands.list[0].points[0].at.y;
        layer(&mut p, "E").elements[0].contours[0].nodes.retain(|n| n.pt.y != gone);
        assert!(follow(&mut p).join("").contains("removed"));
        assert!(lines(&p, "E").len() < numbers.len());
        // Written instructions take the place of commands.
        assert!(act(&mut p, "tt_glyph", "SVTCA[y]", "E").contains("in place of"));
        assert!(p.glyphs["E"].tt_commands.is_empty());
    }

    #[test]
    fn a_variable_font_keeps_the_points_of_commands() {
        let mut p = crate::opentype::seed_demo_project();
        // A ring whose top is halfway between two handles, so exports usually leave it out.
        let ring = |r: f32| {
            let k = [(0.0, -1.0, true), (-1.0, -1.0, false), (-1.0, 0.0, true), (-1.0, 1.0, false), (0.0, 1.0, true), (1.0, 1.0, false), (1.0, 0.0, true), (1.0, -1.0, false)];
            let nodes = k.iter().map(|&(x, y, on)| if on { Node::on(500.0 + x * r, 700.0 + y * r, NodeKind::Smooth) } else { Node::off_quad(500.0 + x * r, 700.0 + y * r) }).collect();
            Contour::new(nodes, true)
        };
        let mut part = Glyph::new("ring", Some(0x6F));
        let mut whole = Glyph::new("ringtwo", Some(0xF8));
        for (m, r) in [("Thin", 300.0), ("Regular", 333.0), ("Black", 370.0)] {
            part.layers.insert(m.into(), GlyphLayer::new(m, 1000.0, vec![Element::outline("o", vec![ring(r)])]));
            let mut e = Element::outline("ring", Vec::new());
            (e.kind, e.component_ref) = (crate::model::ElementKind::Component, Some("ring".into()));
            whole.layers.insert(m.into(), GlyphLayer::new(m, 1000.0, vec![e]));
        }
        p.glyphs.insert("ring".into(), part);
        p.glyphs.insert("ringtwo".into(), whole);
        act(&mut p, "tt_hint", "align y 0.4 up; align y 0.0 down", "ring");
        let font = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        let back = crate::importers::import_ttf_bytes(&font).unwrap();
        assert!(back.glyphs["ringtwo"].layers.values().all(|l| l.elements.iter().any(|e| e.component_ref.is_some())));
        for master in ["Regular", "Thin", "Black"] {
            for ppem in [11, 16, 23] {
                for name in ["ring", "ringtwo"] {
                    let h = hinted(&back, name, master, ppem);
                    assert!(h.error.is_none());
                    let ys: Vec<i32> = h.contours[0].iter().map(|q| q.y).collect();
                    assert_eq!((ys.iter().max().unwrap() % 64, ys.iter().min().unwrap() % 64), (0, 0), "{} {} {}", name, master, ppem);
                }
            }
        }
        // A master whose lowest corner is another point is still the glyph the program is for.
        let mut turned = back.clone();
        let l = turned.glyphs.get_mut("ring").unwrap().layers.get_mut("Black").unwrap();
        l.elements[0].contours[0].nodes.iter_mut().for_each(|n| n.pt.y = 1400.0 - n.pt.y);
        assert!(hinted(&turned, "ring", "Black", 16).contours[0].iter().any(|q| q.touched.1));
        // On the glyph made of the part they work too.
        act(&mut p, "tt_hint", "align y 0.4 half", "ringtwo");
        let back = crate::importers::import_ttf_bytes(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()).unwrap();
        assert_eq!(hinted(&back, "ringtwo", "Regular", 16).contours[0].iter().map(|q| q.y).max().unwrap() % 64, 32);
        // The hints stay when the font takes over its instructions.
        act(&mut p, "tt_auto", "", "ring");
        let top = |p: &FontProject| hinted(p, "ring", "Regular", 16).contours[0].iter().map(|q| q.y).max();
        assert_eq!(top(&p), top(&back));
    }

    #[test]
    fn commands_are_saved_in_every_source_format() {
        let mut p = crate::opentype::seed_demo_project();
        act(&mut p, "tt_hints_auto", "both", "A");
        act(&mut p, "tt_hint", "delta y 0.1 12-14,17 +0.5 final; align y 0.2 cvt=3", "A");
        let want = lines(&p, "A");
        let dir = std::env::temp_dir().join(format!("gf-tt-commands-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["a.gforge", "a.ufo", "a.designspace", "a.glyphs", "a.glyphspackage", "a.fontra"] {
            let path = dir.join(file);
            if file.ends_with("gforge") {
                crate::project_io::save_project(&p, &path).unwrap();
            } else {
                crate::formats_io::save_source(&p, "Regular", &path).unwrap();
                assert!(crate::formats_io::not_kept(&p, &path).iter().all(|l| !l.contains("hint")));
            }
            let q = crate::formats_io::open_any(&path).unwrap();
            let at = |p: &FontProject| current(p, "A").unwrap().0.list.iter().flat_map(|c| c.points.iter().map(|s| (s.at.x.round(), s.at.y.round())).collect::<Vec<_>>()).collect::<Vec<_>>();
            assert_eq!(at(&q), at(&p), "{}", file);
            assert_eq!(lines(&q, "A").len(), want.len(), "{}", file);
            if file.ends_with("gforge") {
                assert_eq!(lines(&q, "A"), want);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
