//! **GlyphForge Pure-Rust TrueType Auto-Hinter** (`cvt `, `fpgm`, `prep`, `gasp`, per-glyph bytecode).
//!
//! A vertical-direction autohinter in the spirit of ttfautohint. Modern rasterizers
//! (ClearType, FreeType interpreter v40) only honour y-direction hints, so x is never touched.
//!
//! * [`FontHints::measure`] measures **blue zones** (flat + overshoot height pairs) and the
//!   **standard horizontal stem width** from the outlines of the font being exported.
//! * [`detect_edges`] finds the horizontal edges of a glyph (flat runs and round extrema) and
//!   which side the fill is on; [`pair_stems`] pairs a bottom edge with the top edge of the
//!   same stroke.
//! * [`hint_glyph`] emits the glyph program: edges in a blue zone go to the zone's rounded
//!   CVT position (`MIAP[rnd]`), the other edge of a stem is linked with the stem-width CVT
//!   (`MIRP`, rounded, minimum distance), free stems are interpolated between their hinted
//!   neighbours and rounded (`IP`, `MDAP[rnd]`), everything else is left to `IUP[y]`.
//! * [`encode_prep`] rounds the zones as a whole (overshoot suppression), rounds the stem
//!   width, sets the control-value cut-in and dropout control and switches glyph programs
//!   off above [`HINT_PPEM_LIMIT`] and for rotated or stretched text.
//!
//! In a variable font one program serves every master: the zones and the standard stem vary
//! through `cvar`, and an edge only counts as what it is in all masters ([`OtherMaster`]).
//!
//! Point numbers are the indices of the points in contour order, exactly as `glyf` stores them.

use crate::model::{FontMetrics, Hint};
use std::collections::BTreeMap;

/// One glyph point as written to `glyf`: `(x, y, on_curve)`.
pub type HintPoint = (i16, i16, bool);

/// Glyph programs are disabled above this pixel size.
pub const HINT_PPEM_LIMIT: u16 = 200;
/// Glyphs with more points than this get no program.
pub const MAX_HINTED_POINTS: usize = 4000;
/// Number of functions defined by [`encode_fpgm`].
pub const FUNCTION_COUNT: u16 = 1;
/// `fpgm` function rounding one blue zone (flat CVT index on the stack).
const FN_ROUND_ZONE: u16 = 0;
/// Control-value cut-in for blue zones in 26.6 pixels (1.25 px): an edge further than this
/// from its zone's rounded position is rounded where it is instead. At text sizes every edge
/// of a zone is well inside; at large sizes only edges that really are at the zone height are.
const BLUE_CUT_IN: u16 = 80;
/// Control-value cut-in for stems (3/4 px): stems closer than this to the standard width
/// take the standard width.
const STEM_CUT_IN: u16 = 48;
/// Overshoots smaller than this many 26.6 pixels are suppressed.
const OVERSHOOT_MIN: u16 = 48;
/// Stack depth needed by `prep` and the `fpgm` function it calls.
const PREP_STACK: u16 = 8;
const MAX_PROGRAM_BYTES: usize = 60_000;

/// An alignment zone: the height of flat features and of round (overshooting) ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlueZone {
    pub flat: i16,
    pub shoot: i16,
    /// `true` for zones that catch top edges (x-height, cap height, ascender), `false` for
    /// zones that catch bottom edges (baseline, descender).
    pub top: bool,
}

/// A glyph as the hinter sees it: its code points and its contours in `glyf` order.
#[derive(Debug, Clone, Default)]
pub struct HintGlyph {
    pub unicodes: Vec<u32>,
    pub contours: Vec<Vec<HintPoint>>,
    /// Hints set by hand; they replace the detected ones.
    pub manual: Vec<Hint>,
}

/// Font-wide hinting data. CVT layout: zone `i` uses entries `2i` (flat) and `2i + 1`
/// (overshoot); the standard stem width follows the zones.
#[derive(Debug, Clone)]
pub struct FontHints {
    pub upm: i16,
    pub zones: Vec<BlueZone>,
    pub std_stem: i16,
    /// Standard vertical stem width set by hand, else 0.
    pub std_v: i16,
    /// Standard vertical stem as a control value after the horizontal one; 0 leaves it out. Only
    /// hint commands along x use it.
    pub upright: i16,
    /// The zones were set by hand: PostScript exports write them as they are.
    pub exact: bool,
}

/// A horizontal edge of a glyph: one or more runs of points at the same height.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub y: i16,
    /// `true` when the fill is below the edge (top of a stroke), `false` when it is above.
    pub top: bool,
    /// Point numbers on the edge; the first one is the point that gets positioned.
    pub points: Vec<u16>,
    /// x extents of the runs that make up the edge.
    pub spans: Vec<(i16, i16)>,
    /// A lone corner (apex): aligned to blue zones but never used as a stem edge.
    pub sharp: bool,
}

/// A bottom edge and the top edge of the same horizontal stroke (indices into the edge list).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stem {
    pub bottom: usize,
    pub top: usize,
    pub width: i16,
}

/// A glyph program and the stack depth it needs.
#[derive(Debug, Clone, Default)]
pub struct GlyphProgram {
    pub code: Vec<u8>,
    pub max_stack: u16,
}

/// The same glyph in another master of a variable font, with the control values there.
#[derive(Debug, Clone)]
pub struct OtherMaster<'a> {
    /// The height of every point.
    pub ys: Vec<i16>,
    pub cvt: &'a [i16],
}

/// `maxp` limits matching the emitted `fpgm`, `prep` and glyph programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HintLimits {
    pub max_zones: u16,
    pub max_twilight_points: u16,
    pub max_storage: u16,
    pub max_function_defs: u16,
    pub max_stack_elements: u16,
    pub max_size_of_instructions: u16,
}

// ----------------------------------------------------------------------------
// Tolerances (font units, derived from the units per em)
// ----------------------------------------------------------------------------

struct Tolerances {
    /// Points of one edge differ in y by at most this much.
    flat: i32,
    /// Minimum x extent of a flat run.
    min_len: i32,
    /// Edges this far outside a zone still belong to it.
    blue: i32,
    stem_min: i32,
    stem_max: i32,
    /// Offset of the inside/outside samples above and below an edge.
    eps: f32,
}

impl Tolerances {
    fn new(upm: i16) -> Self {
        let u = (upm as i32).max(16);
        Self {
            flat: (u / 500).max(1),
            min_len: (u / 64).max(2),
            blue: (u * 7 / 1000).max(2),
            stem_min: (u / 200).max(4),
            stem_max: u / 4,
            eps: 0.5 + u as f32 / 800.0,
        }
    }
}

// ----------------------------------------------------------------------------
// Outline helpers
// ----------------------------------------------------------------------------

/// The outline as line segments (quadratic curves split in four), for inside tests.
fn outline_segments(contours: &[Vec<HintPoint>]) -> Vec<[f32; 4]> {
    fn quad(out: &mut Vec<[f32; 4]>, a: (f32, f32), c: (f32, f32), b: (f32, f32)) {
        let mut prev = a;
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            let u = 1.0 - t;
            let p = (
                u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0,
                u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1,
            );
            out.push([prev.0, prev.1, p.0, p.1]);
            prev = p;
        }
    }
    let mut out = Vec::new();
    for c in contours {
        let n = c.len();
        if n < 3 {
            continue;
        }
        let f = |i: usize| (c[i % n].0 as f32, c[i % n].1 as f32);
        let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        let (start, first) = match c.iter().position(|p| p.2) {
            Some(i) => (f(i), i + 1),
            None => (mid(f(n - 1), f(0)), 0),
        };
        let mut cur = start;
        let mut ctrl: Option<(f32, f32)> = None;
        for k in 0..n {
            let i = (first + k) % n;
            let p = f(i);
            if c[i].2 {
                match ctrl.take() {
                    Some(q) => quad(&mut out, cur, q, p),
                    None => out.push([cur.0, cur.1, p.0, p.1]),
                }
                cur = p;
            } else {
                if let Some(q) = ctrl {
                    let m = mid(q, p);
                    quad(&mut out, cur, q, m);
                    cur = m;
                }
                ctrl = Some(p);
            }
        }
        match ctrl {
            Some(q) => quad(&mut out, cur, q, start),
            None if cur != start => out.push([cur.0, cur.1, start.0, start.1]),
            None => {}
        }
    }
    out
}

/// Non-zero winding rule: is `(px, py)` inside the outline?
fn inside(segs: &[[f32; 4]], px: f32, py: f32) -> bool {
    let mut wn = 0i32;
    for s in segs {
        let side = (s[2] - s[0]) * (py - s[1]) - (px - s[0]) * (s[3] - s[1]);
        if s[1] <= py && s[3] > py {
            if side > 0.0 {
                wn += 1;
            }
        } else if s[1] > py && s[3] <= py && side < 0.0 {
            wn -= 1;
        }
    }
    wn != 0
}

/// A run of consecutive contour points at (nearly) the same height.
struct Run {
    points: Vec<u16>,
    span: (i16, i16),
    y_lo: i16,
    y_hi: i16,
    sample_x: f32,
    sharp: bool,
}

/// x at which the outline is known to be at the height of the run.
fn run_sample_x(pts: &[HintPoint]) -> f32 {
    if let Some(k) = (1..pts.len().saturating_sub(1)).find(|&k| pts[k].2) {
        return pts[k].0 as f32;
    }
    let pair = |want: fn(bool, bool) -> bool| {
        pts.windows(2)
            .filter(|w| want(w[0].2, w[1].2))
            .max_by_key(|w| (w[0].0 as i32 - w[1].0 as i32).abs())
            .map(|w| (w[0], w[1]))
    };
    if let Some((a, b)) = pair(|a, b| a == b) {
        return (a.0 as f32 + b.0 as f32) * 0.5;
    }
    match pair(|a, b| a != b) {
        Some((a, b)) => {
            let (on, off) = if a.2 { (a, b) } else { (b, a) };
            on.0 as f32 + 0.15 * (off.0 as f32 - on.0 as f32)
        }
        None => pts[0].0 as f32,
    }
}

fn contour_runs(c: &[HintPoint], base: usize, tol: &Tolerances, out: &mut Vec<Run>) {
    let n = c.len();
    if n < 3 {
        return;
    }
    let y = |i: usize| c[i % n].1 as i32;
    let Some(s) = (0..n).find(|&i| (y(i) - y(i + n - 1)).abs() > tol.flat) else {
        return;
    };
    let mut i = 0;
    while i < n {
        let (mut lo, mut hi) = (y(s + i), y(s + i));
        let mut len = 1;
        while i + len < n {
            let v = y(s + i + len);
            if hi.max(v) - lo.min(v) > tol.flat {
                break;
            }
            lo = lo.min(v);
            hi = hi.max(v);
            len += 1;
        }
        let first = (s + i) % n;
        i += len;
        let pts: Vec<HintPoint> = (0..len).map(|k| c[(first + k) % n]).collect();
        let ids: Vec<u16> = (0..len).map(|k| (base + (first + k) % n) as u16).collect();
        if len == 1 {
            let (p, q, r) = (pts[0], c[(first + n - 1) % n], c[(first + 1) % n]);
            let peak = (q.1 < p.1 && r.1 < p.1) || (q.1 > p.1 && r.1 > p.1);
            if !p.2 || !peak {
                continue;
            }
            let sharp = q.2 && r.2;
            let span = if sharp { (p.0, p.0) } else { (q.0.min(r.0), q.0.max(r.0)) };
            out.push(Run { points: ids, span, y_lo: p.1, y_hi: p.1, sample_x: p.0 as f32, sharp });
            continue;
        }
        let x_lo = pts.iter().map(|p| p.0).min().unwrap_or(0);
        let x_hi = pts.iter().map(|p| p.0).max().unwrap_or(0);
        if (x_hi as i32 - x_lo as i32) < tol.min_len {
            continue;
        }
        out.push(Run {
            points: ids,
            span: (x_lo, x_hi),
            y_lo: lo as i16,
            y_hi: hi as i16,
            sample_x: run_sample_x(&pts),
            sharp: false,
        });
    }
}

/// Horizontal edges of a glyph, sorted bottom to top.
///
/// An edge is a run of points at the same height (within a small tolerance) that spans a
/// horizontal distance, or a single on-curve y-extremum (round top or bottom, or an apex).
/// The fill side comes from an inside test just above and below the edge, so it does not
/// depend on the contour direction. Runs of the same kind at the same height form one edge.
pub fn detect_edges(contours: &[Vec<HintPoint>], upm: i16) -> Vec<Edge> {
    let tol = Tolerances::new(upm);
    let mut runs = Vec::new();
    let mut base = 0usize;
    for c in contours {
        contour_runs(c, base, &tol, &mut runs);
        base += c.len();
    }
    if runs.is_empty() || base > u16::MAX as usize {
        return Vec::new();
    }
    let segs = outline_segments(contours);
    let all: Vec<HintPoint> = contours.iter().flatten().copied().collect();

    let mut raw: Vec<Edge> = Vec::new();
    for r in runs {
        let above = inside(&segs, r.sample_x, r.y_hi as f32 + tol.eps);
        let below = inside(&segs, r.sample_x, r.y_lo as f32 - tol.eps);
        if above == below {
            continue;
        }
        let top = below;
        let y = if top { r.y_hi } else { r.y_lo };
        let mut points = r.points;
        let lead = points
            .iter()
            .position(|&p| all[p as usize].2 && all[p as usize].1 == y)
            .or_else(|| points.iter().position(|&p| all[p as usize].2))
            .unwrap_or(0);
        points.swap(0, lead);
        raw.push(Edge { y, top, points, spans: vec![r.span], sharp: r.sharp });
    }

    // Runs of the same kind at the same height become one edge, led by the widest run.
    raw.sort_by_key(|e| (e.top, e.y, std::cmp::Reverse(e.spans[0].1 as i32 - e.spans[0].0 as i32)));
    let mut edges: Vec<Edge> = Vec::new();
    let mut group_y = 0i32;
    for e in raw {
        match edges.last_mut() {
            Some(last) if last.top == e.top && (e.y as i32 - group_y).abs() <= tol.flat => {
                let wider = !e.sharp
                    && (last.sharp
                        || (e.spans[0].1 as i32 - e.spans[0].0 as i32)
                            > (last.spans[0].1 as i32 - last.spans[0].0 as i32));
                if wider {
                    let mut merged = e;
                    merged.points.append(&mut last.points);
                    merged.spans.append(&mut last.spans);
                    *last = merged;
                } else {
                    last.sharp &= e.sharp;
                    last.points.extend(e.points);
                    last.spans.extend(e.spans);
                }
            }
            _ => {
                group_y = e.y as i32;
                edges.push(e);
            }
        }
    }
    edges.sort_by_key(|e| (e.y, e.top));
    edges
}

/// Widest stretch of x shared by two edges: `(shared length, centre x of the widest part)`.
fn span_overlap(a: &Edge, b: &Edge) -> (i32, f32) {
    let mut total = 0i32;
    let mut best = (0i32, 0f32);
    for sa in &a.spans {
        for sb in &b.spans {
            let lo = sa.0.max(sb.0) as i32;
            let hi = sa.1.min(sb.1) as i32;
            if hi > lo {
                total += hi - lo;
                if hi - lo > best.0 {
                    best = (hi - lo, (lo + hi) as f32 * 0.5);
                }
            }
        }
    }
    (total, best.1)
}

fn edge_len(e: &Edge) -> i32 {
    e.spans.iter().map(|s| s.1 as i32 - s.0 as i32).sum()
}

/// Pair each bottom edge with the top edge of the same horizontal stroke: the nearest top
/// edge above it that shares x extent, with fill in between, at a plausible stem distance.
/// Only mutual nearest pairs are kept, so an edge belongs to at most one stem.
pub fn pair_stems(contours: &[Vec<HintPoint>], edges: &[Edge], upm: i16) -> Vec<Stem> {
    let tol = Tolerances::new(upm);
    let segs = outline_segments(contours);
    let linked = |b: &Edge, t: &Edge| -> bool {
        if b.top || !t.top || b.sharp || t.sharp {
            return false;
        }
        let w = t.y as i32 - b.y as i32;
        if w < tol.stem_min || w > tol.stem_max {
            return false;
        }
        let (shared, cx) = span_overlap(b, t);
        shared > 0
            && shared * 4 >= edge_len(b).min(edge_len(t))
            && inside(&segs, cx, (b.y as f32 + t.y as f32) * 0.5)
    };
    let nearest_top = |bi: usize| {
        (0..edges.len())
            .filter(|&ti| linked(&edges[bi], &edges[ti]))
            .min_by_key(|&ti| edges[ti].y)
    };
    let nearest_bottom = |ti: usize| {
        (0..edges.len())
            .filter(|&bi| linked(&edges[bi], &edges[ti]))
            .max_by_key(|&bi| edges[bi].y)
    };
    let mut stems = Vec::new();
    for bi in 0..edges.len() {
        if let Some(ti) = nearest_top(bi) {
            if nearest_bottom(ti) == Some(bi) {
                stems.push(Stem { bottom: bi, top: ti, width: edges[ti].y - edges[bi].y });
            }
        }
    }
    stems
}

// ----------------------------------------------------------------------------
// Font-wide measurement
// ----------------------------------------------------------------------------

fn median(v: &mut [i16]) -> Option<i16> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    Some(v[v.len() / 2])
}

/// Highest top edge (`top`) or lowest bottom edge of a glyph.
fn extreme_edge(edges: &[Edge], top: bool) -> Option<i16> {
    let it = edges.iter().filter(|e| e.top == top).map(|e| e.y);
    if top { it.max() } else { it.min() }
}

/// The most common of some stem widths.
fn usual_width(mut widths: Vec<i32>, upm: i16) -> i16 {
    widths.sort_unstable();
    let window = (upm as i32 / 200).max(1);
    let mut best = (0usize, upm as i32 / 14);
    let mut hi = 0usize;
    for lo in 0..widths.len() {
        while hi < widths.len() && widths[hi] - widths[lo] <= 2 * window {
            hi += 1;
        }
        if hi - lo > best.0 {
            best = (hi - lo, widths[lo + (hi - lo) / 2]);
        }
    }
    best.1.clamp(1, 16000) as i16
}

fn zones_collide(a: &BlueZone, b: &BlueZone, tol: i32) -> bool {
    let range = |z: &BlueZone| (z.flat.min(z.shoot) as i32 - tol, z.flat.max(z.shoot) as i32 + tol);
    let (a0, a1) = range(a);
    let (b0, b1) = range(b);
    a.top == b.top && a0 <= b1 && b0 <= a1
}

impl FontHints {
    /// Measure blue zones and the standard horizontal stem width from the glyphs.
    ///
    /// Zones come from Latin reference glyphs when the font has them (flat and round glyphs
    /// give the flat and the overshoot height), then from the most common glyph top and
    /// bottom heights of the font. `FontMetrics` fills in what is still missing.
    pub fn measure(glyphs: &[HintGlyph], metrics: &FontMetrics) -> Self {
        let upm = metrics.upm.round().clamp(16.0, 16384.0) as i16;
        let tol = Tolerances::new(upm);
        let edges: Vec<Vec<Edge>> = glyphs
            .iter()
            .map(|g| {
                let n: usize = g.contours.iter().map(|c| c.len()).sum();
                if n > MAX_HINTED_POINTS { Vec::new() } else { detect_edges(&g.contours, upm) }
            })
            .collect();

        let mut by_char: BTreeMap<u32, usize> = BTreeMap::new();
        for (i, g) in glyphs.iter().enumerate() {
            for &u in &g.unicodes {
                by_char.entry(u).or_insert(i);
            }
        }
        let heights = |chars: &str, top: bool| -> Vec<i16> {
            chars
                .chars()
                .filter_map(|ch| by_char.get(&(ch as u32)))
                .filter_map(|&i| extreme_edge(&edges[i], top))
                .collect()
        };
        let max_shoot = upm as i32 / 25;
        let reference = |flat: &str, round: &str, top: bool| -> Option<BlueZone> {
            let f = median(&mut heights(flat, top));
            let r = median(&mut heights(round, top));
            let flat = f.or(r)?;
            let mut shoot = r.unwrap_or(flat);
            let d = shoot as i32 - flat as i32;
            if (top && d < 0) || (!top && d > 0) || d.abs() > max_shoot {
                shoot = flat;
            }
            Some(BlueZone { flat, shoot, top })
        };

        let mut zones: Vec<BlueZone> = Vec::new();
        let add = |zones: &mut Vec<BlueZone>, z: Option<BlueZone>| {
            if let Some(z) = z {
                if zones.len() < 12 && !zones.iter().any(|o| zones_collide(o, &z, tol.blue)) {
                    zones.push(z);
                }
            }
        };
        add(&mut zones, reference("Hxn", "Oo", false)); // baseline
        add(&mut zones, reference("xvz", "oe", true)); // x-height
        add(&mut zones, reference("HEI", "OC", true)); // cap height
        add(&mut zones, reference("lbdhk", "", true)); // ascender
        add(&mut zones, reference("pq", "gy", false)); // descender
        add(&mut zones, reference("17", "0", true)); // figures
        // Heights shared by many glyphs: the only measured zones of a font without Latin
        // reference glyphs, and extra ones (small caps, other scripts) in a font with them.
        for top in [false, true] {
            for z in common_heights(&edges, top, upm) {
                add(&mut zones, Some(z));
            }
        }
        let metric = |v: f32, top: bool| {
            let y = v.round().clamp(-16000.0, 16000.0) as i16;
            Some(BlueZone { flat: y, shoot: y, top })
        };
        add(&mut zones, metric(0.0, false));
        add(&mut zones, metric(metrics.x_height, true));
        add(&mut zones, metric(metrics.cap_height, true));
        add(&mut zones, metric(metrics.ascender, true));
        add(&mut zones, metric(metrics.descender, false));

        // Standard stem: the most common horizontal stem width of the font.
        let mut widths: Vec<i32> = Vec::new();
        for (g, e) in glyphs.iter().zip(&edges) {
            widths.extend(pair_stems(&g.contours, e, upm).iter().map(|s| s.width as i32));
        }
        Self { upm, zones, std_stem: usual_width(widths, upm), std_v: 0, upright: 0, exact: false }
    }

    /// The usual vertical stem of the glyphs, measured like the horizontal one.
    pub fn measure_upright(glyphs: &[HintGlyph], upm: i16) -> i16 {
        let turned = |g: &HintGlyph| -> Vec<Vec<HintPoint>> { g.contours.iter().map(|c| c.iter().map(|&(x, y, on)| (y, x, on)).collect()).collect() };
        let of = |g: &HintGlyph| {
            let c = turned(g);
            if c.iter().map(|c| c.len()).sum::<usize>() > MAX_HINTED_POINTS { Vec::new() } else { pair_stems(&c, &detect_edges(&c, upm), upm) }
        };
        usual_width(glyphs.iter().flat_map(of).map(|s| s.width as i32).collect(), upm)
    }

    /// The zones as PostScript `(BlueValues, OtherBlues)`: ascending pairs, the baseline first.
    pub fn postscript_blues(&self) -> (Vec<i16>, Vec<i16>) {
        if self.exact {
            return self.exact_blues();
        }
        let pick = |other: bool| -> Vec<i16> {
            let mut z: Vec<(i16, i16)> = self
                .zones
                .iter()
                .filter(|z| (!z.top && z.flat.max(z.shoot) < -(self.upm / 40)) == other && (z.top || other || z.flat.abs() <= self.upm / 40))
                .map(|z| (z.flat.min(z.shoot), z.flat.max(z.shoot)))
                .collect();
            z.sort_unstable();
            let mut out: Vec<(i16, i16)> = Vec::new();
            for p in z {
                match out.last_mut() {
                    // A flat height and its overshoot measured apart are one zone.
                    Some(l) if p.1 - l.0 <= self.upm / 50 => l.1 = l.1.max(p.1),
                    // Zones must stay apart; a later one that is too close is left out.
                    Some(l) if p.0 - l.1 <= 3 => {}
                    _ => out.push(p),
                }
            }
            out.truncate(if other { 5 } else { 7 });
            out.into_iter().flat_map(|(a, b)| [a, b]).collect()
        };
        (pick(false), pick(true))
    }

    /// Zones set by hand: the bottom zone nearest to 0 is the baseline, those below it go to
    /// `OtherBlues`. The format has no place for bottom zones above or top zones below it.
    fn exact_blues(&self) -> (Vec<i16>, Vec<i16>) {
        let pair = |z: &BlueZone| (z.flat.min(z.shoot), z.flat.max(z.shoot));
        let base = self.zones.iter().filter(|z| !z.top).min_by_key(|z| (z.flat as i32).abs()).map_or((0, 0), pair);
        let mut blues: Vec<(i16, i16)> = self.zones.iter().filter(|z| z.top).map(pair).filter(|z| z.0 > base.1).collect();
        let mut other: Vec<(i16, i16)> = self.zones.iter().filter(|z| !z.top).map(pair).filter(|z| z.1 < base.0).collect();
        blues.push(base);
        blues.sort_unstable();
        other.sort_unstable();
        blues.truncate(7);
        other.truncate(5);
        let flat = |v: Vec<(i16, i16)>| v.into_iter().flat_map(|(a, b)| [a, b]).collect();
        (flat(blues), flat(other))
    }

    /// CVT index of the standard stem width.
    pub fn stem_cvt(&self) -> u16 {
        (self.zones.len() * 2) as u16
    }

    /// The blue zone CVT entry an edge aligns to, if it lies in a zone of its kind.
    pub fn blue_cvt(&self, edge: &Edge) -> Option<u16> {
        let tol = Tolerances::new(self.upm).blue;
        let y = edge.y as i32;
        let mut best: Option<(i32, u16)> = None;
        for (i, z) in self.zones.iter().enumerate() {
            let (flat, shoot) = (z.flat as i32, z.shoot as i32);
            if z.top != edge.top || y < flat.min(shoot) - tol || y > flat.max(shoot) + tol {
                continue;
            }
            let (df, ds) = ((y - flat).abs(), (y - shoot).abs());
            let cand = if ds < df { (ds, (2 * i + 1) as u16) } else { (df, (2 * i) as u16) };
            if best.is_none_or(|b| cand.0 < b.0) {
                best = Some(cand);
            }
        }
        best.map(|b| b.1)
    }

    /// `maxp` limits for the given glyph programs together with `fpgm` and `prep`.
    pub fn limits(&self, programs: &[GlyphProgram]) -> HintLimits {
        let longest = programs
            .iter()
            .map(|p| p.code.len())
            .chain([encode_fpgm().len(), encode_prep(self).len()])
            .max()
            .unwrap_or(0);
        HintLimits {
            // Usual headroom above what the programs use, as some interpreters expect it.
            max_zones: 2,
            max_twilight_points: 16,
            max_storage: 64,
            max_function_defs: FUNCTION_COUNT.max(64),
            max_stack_elements: programs.iter().map(|p| p.max_stack).max().unwrap_or(0).max(PREP_STACK).max(256),
            max_size_of_instructions: longest.min(u16::MAX as usize) as u16,
        }
    }
}

/// PostScript stem hints of a glyph, `(position, width)`, ascending and never overlapping:
/// horizontal stems first, vertical stems second. A lone edge in an alignment zone, such as
/// the foot of an H, gets an edge hint: width -21 for a bottom edge, -20 for a top edge.
pub fn postscript_stems(contours: &[Vec<HintPoint>], hints: &FontHints) -> (Vec<(i16, i16)>, Vec<(i16, i16)>) {
    let upm = hints.upm;
    let n: usize = contours.iter().map(|c| c.len()).sum();
    if n > MAX_HINTED_POINTS {
        return Default::default();
    }
    let pick = |contours: &[Vec<HintPoint>], zones: bool| -> Vec<(i16, i16)> {
        let edges = detect_edges(contours, upm);
        let mut stems = pair_stems(contours, &edges, upm);
        // The longest strokes win where hints would overlap.
        stems.sort_by_key(|s| std::cmp::Reverse(edge_len(&edges[s.bottom]).min(edge_len(&edges[s.top]))));
        let mut out: Vec<(i16, i16)> = Vec::new();
        for s in stems {
            let (a, w) = (edges[s.bottom].y, s.width);
            if out.len() < 11 && out.iter().all(|&(b, v)| a > b + v || b > a + w) {
                out.push((a, w));
            }
        }
        if zones {
            let mut taken: Vec<(i16, i16)> = out.iter().map(|&(a, w)| (a, a + w)).collect();
            for e in edges.iter().filter(|e| hints.blue_cvt(e).is_some()) {
                if out.len() < 16 && taken.iter().all(|&(a, b)| e.y < a - 25 || e.y > b + 25) {
                    taken.push((e.y, e.y));
                    out.push(if e.top { (e.y, -20) } else { (e.y + 21, -21) });
                }
            }
        }
        out.sort_unstable();
        out
    };
    let turned: Vec<Vec<HintPoint>> = contours.iter().map(|c| c.iter().map(|&(x, y, on)| (y, x, on)).collect()).collect();
    (pick(contours, true), pick(&turned, false))
}

/// Zones from the heights at which many glyphs (at least one in twenty) have their highest
/// top edge (`top`) or lowest bottom edge; nearby heights form one zone.
fn common_heights(edges: &[Vec<Edge>], top: bool, upm: i16) -> Vec<BlueZone> {
    let mut votes: BTreeMap<i16, u32> = BTreeMap::new();
    let mut total = 0u32;
    for e in edges {
        if let Some(y) = extreme_edge(e, top) {
            *votes.entry(y).or_insert(0) += 1;
            total += 1;
        }
    }
    let window = (upm / 40).max(2);
    let mut zones = Vec::new();
    for _ in 0..3 {
        let Some((&peak, &count)) = votes.iter().max_by_key(|(y, n)| (**n, std::cmp::Reverse(**y))) else {
            break;
        };
        if count < (total / 20).max(3) {
            break;
        }
        let near: Vec<(i16, u32)> = votes
            .range(peak.saturating_sub(window)..=peak.saturating_add(window))
            .map(|(y, n)| (*y, *n))
            .collect();
        let strong = near.iter().filter(|(_, n)| *n * 4 >= count).map(|(y, _)| *y);
        let (lo, hi) = strong.fold((peak, peak), |(lo, hi), y| (lo.min(y), hi.max(y)));
        for (y, _) in near {
            votes.remove(&y);
        }
        zones.push(if top {
            BlueZone { flat: lo, shoot: hi, top }
        } else {
            BlueZone { flat: hi, shoot: lo, top }
        });
    }
    zones
}

// ----------------------------------------------------------------------------
// Bytecode
// ----------------------------------------------------------------------------

mod op {
    pub const SVTCA_Y: u8 = 0x00;
    pub const SRP0: u8 = 0x10;
    pub const SRP1: u8 = 0x11;
    pub const SRP2: u8 = 0x12;
    pub const SLOOP: u8 = 0x17;
    pub const RTG: u8 = 0x18;
    pub const ELSE: u8 = 0x1B;
    pub const SCVTCI: u8 = 0x1D;
    pub const DUP: u8 = 0x20;
    pub const POP: u8 = 0x21;
    pub const SWAP: u8 = 0x23;
    pub const CINDEX: u8 = 0x25;
    pub const MINDEX: u8 = 0x26;
    pub const CALL: u8 = 0x2B;
    pub const FDEF: u8 = 0x2C;
    pub const ENDF: u8 = 0x2D;
    pub const MDAP_RND: u8 = 0x2F;
    pub const IUP_Y: u8 = 0x30;
    pub const IP: u8 = 0x39;
    pub const ALIGNRP: u8 = 0x3C;
    /// `MIAP[round]`: with the control-value cut-in test.
    pub const MIAP: u8 = 0x3F;
    pub const NPUSHB: u8 = 0x40;
    pub const NPUSHW: u8 = 0x41;
    pub const WCVTP: u8 = 0x44;
    pub const RCVT: u8 = 0x45;
    pub const MPPEM: u8 = 0x4B;
    pub const LT: u8 = 0x50;
    pub const GT: u8 = 0x52;
    pub const IF: u8 = 0x58;
    pub const EIF: u8 = 0x59;
    pub const OR: u8 = 0x5B;
    pub const ADD: u8 = 0x60;
    pub const SUB: u8 = 0x61;
    pub const ABS: u8 = 0x64;
    pub const ROUND: u8 = 0x68;
    pub const SCANCTRL: u8 = 0x85;
    pub const GETINFO: u8 = 0x88;
    pub const ROLL: u8 = 0x8A;
    pub const MAX: u8 = 0x8B;
    pub const SCANTYPE: u8 = 0x8D;
    pub const INSTCTRL: u8 = 0x8E;
    pub const PUSHB: u8 = 0xB0;
    pub const PUSHW: u8 = 0xB8;
    /// `MIRP[rp0, min distance, round, grey]`.
    pub const MIRP_LINK: u8 = 0xFC;
    /// `MDRP[rp0, min distance, round, grey]`: keeps the outline's own width.
    pub const MDRP_LINK: u8 = 0xDC;
}

/// Writes pushes followed by instructions and tracks the deepest stack.
#[derive(Default)]
pub(crate) struct Emitter {
    pub code: Vec<u8>,
    pub max_stack: u16,
}

impl Emitter {
    /// Push `args` (the last one ends on top of the stack), then append `ops`.
    pub fn emit(&mut self, args: &[u16], ops: &[u8]) {
        debug_assert!(args.len() <= 255);
        if !args.is_empty() {
            self.max_stack = self.max_stack.max(args.len() as u16);
            let bytes = args.iter().all(|&v| v <= 255);
            match (bytes, args.len() <= 8) {
                (true, true) => self.code.push(op::PUSHB + args.len() as u8 - 1),
                (true, false) => self.code.extend([op::NPUSHB, args.len() as u8]),
                (false, true) => self.code.push(op::PUSHW + args.len() as u8 - 1),
                (false, false) => self.code.extend([op::NPUSHW, args.len() as u8]),
            }
            for &v in args {
                if bytes {
                    self.code.push(v as u8);
                } else {
                    self.code.extend(v.to_be_bytes());
                }
            }
        }
        self.code.extend_from_slice(ops);
    }

    /// Move `points` to the height of reference point 0.
    fn align(&mut self, points: &[u16]) {
        for chunk in points.chunks(200) {
            if chunk.len() == 1 {
                self.emit(chunk, &[op::ALIGNRP]);
            } else {
                let mut args = chunk.to_vec();
                args.push(chunk.len() as u16);
                self.emit(&args, &[op::SLOOP, op::ALIGNRP]);
            }
        }
    }
}

impl Emitter {
    /// Link `point` to reference point 0 across a stem. Widths within a quarter of the
    /// standard stem (in every master) snap to it; dots, marks and hairlines keep their own.
    fn link(&mut self, from: u16, point: u16, width: i16, hints: &FontHints, others: &[OtherMaster]) {
        let near = |width: i32, std: i32| (width - std).abs() * 4 <= std;
        let there = |o: &OtherMaster| near((o.ys[point as usize] as i32 - o.ys[from as usize] as i32).abs(), o.cvt[hints.stem_cvt() as usize] as i32);
        if near(width as i32, hints.std_stem as i32) && others.iter().all(there) {
            self.emit(&[point, hints.stem_cvt()], &[op::MIRP_LINK]);
        } else {
            self.emit(&[point], &[op::MDRP_LINK]);
        }
    }
}

/// `cvt `: for each zone the flat and the overshoot height, then the standard stem width.
pub fn encode_cvt(h: &FontHints) -> Vec<u8> {
    cvt_values(h).into_iter().flat_map(i16::to_be_bytes).collect()
}

fn cvt_values(h: &FontHints) -> Vec<i16> {
    h.zones.iter().flat_map(|z| [z.flat, z.shoot]).chain([h.std_stem]).chain((h.upright > 0).then_some(h.upright)).collect()
}

/// The control values of another master: how far the edges in each zone moved on average, and
/// the stems of standard width. `heights` has, per glyph, the heights of its points there.
pub fn cvt_elsewhere(glyphs: &[HintGlyph], hints: &FontHints, heights: &[Option<Vec<i16>>]) -> Vec<i16> {
    let base = cvt_values(hints);
    let mut moved: Vec<Vec<i16>> = vec![Vec::new(); base.len()];
    for (g, ys) in glyphs.iter().zip(heights) {
        let Some(ys) = ys.as_ref().filter(|_| g.contours.iter().map(|c| c.len()).sum::<usize>() <= MAX_HINTED_POINTS) else { continue };
        let edges = detect_edges(&g.contours, hints.upm);
        let there = |e: &Edge| ys[e.points[0] as usize];
        for e in &edges {
            if let Some(i) = hints.blue_cvt(e) {
                moved[i as usize].push(there(e).saturating_sub(e.y));
            }
        }
        for s in pair_stems(&g.contours, &edges, hints.upm) {
            if (s.width - hints.std_stem).abs() as i32 * 4 <= hints.std_stem as i32 {
                moved[hints.stem_cvt() as usize].push(there(&edges[s.top]).saturating_sub(there(&edges[s.bottom])).saturating_sub(s.width));
            }
        }
    }
    let shift: Vec<Option<i16>> = moved.iter_mut().map(|v| median(v)).collect();
    // A height no glyph is at follows the other height of its zone.
    let of = |i: usize| shift[i].or_else(|| shift.get(i ^ 1).copied().flatten().filter(|_| i < hints.zones.len() * 2)).unwrap_or(0);
    let mut out: Vec<i16> = base.iter().enumerate().map(|(i, v)| v.saturating_add(of(i))).collect();
    if let Some(std) = out.get_mut(hints.stem_cvt() as usize) {
        *std = (*std).max(1);
    }
    out
}

/// `fpgm`: function 0 rounds a blue zone as a whole.
///
/// It takes the CVT index of the zone's flat height. The flat height is rounded to the grid;
/// the overshoot height becomes the rounded flat height plus the rounded overshoot, and an
/// overshoot below 3/4 pixel is dropped so flat and round glyphs share one pixel row.
pub fn encode_fpgm() -> Vec<u8> {
    let mut e = Emitter::default();
    e.emit(&[FN_ROUND_ZONE], &[op::FDEF]);
    e.emit(&[], &[op::DUP, op::RCVT, op::SWAP, op::DUP]); // flat i i
    e.emit(&[1], &[op::ADD, op::DUP, op::RCVT]); // flat i j shoot
    e.emit(&[4], &[op::CINDEX, op::SUB, op::DUP, op::ABS]); // flat i j d |d|
    e.emit(&[OVERSHOOT_MIN], &[op::LT, op::IF, op::POP]);
    e.emit(&[0], &[op::ELSE, op::ROUND, op::EIF]); // flat i j d'
    e.emit(&[4], &[op::MINDEX, op::ROUND, op::DUP, op::ROLL, op::ADD]); // i j flat' shoot'
    e.emit(&[], &[op::ROLL, op::SWAP, op::WCVTP, op::WCVTP, op::ENDF]);
    e.code
}

/// `prep`: dropout control, control-value cut-in, glyph programs off above
/// [`HINT_PPEM_LIMIT`] or for rotated/stretched text, then the zones and the stem width are
/// rounded for the current size (stem width at least one pixel).
pub fn encode_prep(h: &FontHints) -> Vec<u8> {
    let mut e = Emitter::default();
    e.emit(&[0x01FF], &[op::SCANCTRL]); // dropout control at every size
    e.emit(&[4], &[op::SCANTYPE]); // smart dropout control
    e.emit(&[BLUE_CUT_IN], &[op::SCVTCI, op::RTG]);
    e.emit(&[], &[op::MPPEM]);
    e.emit(&[HINT_PPEM_LIMIT], &[op::GT]);
    e.emit(&[6], &[op::GETINFO, op::OR, op::IF]); // 6 = rotated | stretched
    e.emit(&[1, 1], &[op::INSTCTRL, op::EIF]);
    for i in 0..h.zones.len() as u16 {
        e.emit(&[2 * i, FN_ROUND_ZONE], &[op::CALL]);
    }
    for i in 0..1 + (h.upright > 0) as u16 {
        e.emit(&[h.stem_cvt() + i], &[op::DUP, op::RCVT, op::ROUND]);
        e.emit(&[64], &[op::MAX, op::WCVTP]);
    }
    e.code
}

/// `gasp` version 1: symmetric smoothing everywhere, grid-fitting from 8 ppem up.
pub fn encode_gasp() -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    out.extend(1u16.to_be_bytes()); // version
    out.extend(2u16.to_be_bytes()); // numRanges
    out.extend(7u16.to_be_bytes());
    out.extend(0x000Au16.to_be_bytes()); // DOGRAY | SYMMETRIC_SMOOTHING
    out.extend(0xFFFFu16.to_be_bytes());
    out.extend(0x000Fu16.to_be_bytes()); // + GRIDFIT | SYMMETRIC_GRIDFIT
    out
}

/// Auto-hint one glyph. `contours` must be the contours in the order `glyf` stores them;
/// point numbers count through them. An empty program means the glyph is left unhinted.
pub fn hint_glyph(contours: &[Vec<HintPoint>], hints: &FontHints, others: &[OtherMaster]) -> GlyphProgram {
    let n: usize = contours.iter().map(|c| c.len()).sum();
    if !(3..=MAX_HINTED_POINTS).contains(&n) {
        return GlyphProgram::default();
    }
    let edges = detect_edges(contours, hints.upm);
    let stems = pair_stems(contours, &edges, hints.upm);
    glyph_program(edges, stems, hints, others)
}

/// The glyph program for hints set by hand. Only horizontal ones count in TrueType.
pub fn hint_glyph_by_hand(contours: &[Vec<HintPoint>], hints: &FontHints, manual: &[Hint], others: &[OtherMaster]) -> GlyphProgram {
    if !(3..=MAX_HINTED_POINTS).contains(&contours.iter().map(|c| c.len()).sum()) {
        return GlyphProgram::default();
    }
    let (edges, stems) = edges_by_hand(contours, hints.upm, manual);
    glyph_program(edges, stems, hints, others)
}

/// The edges and stems that count for a glyph: from the hints set by hand, else detected.
pub(crate) fn edges_of(g: &HintGlyph, upm: i16) -> (Vec<Edge>, Vec<Stem>) {
    if !(3..=MAX_HINTED_POINTS).contains(&g.contours.iter().map(|c| c.len()).sum()) {
        return Default::default();
    }
    if !g.manual.is_empty() {
        return edges_by_hand(&g.contours, upm, &g.manual);
    }
    let edges = detect_edges(&g.contours, upm);
    let stems = pair_stems(&g.contours, &edges, upm);
    (edges, stems)
}

fn edges_by_hand(contours: &[Vec<HintPoint>], upm: i16, manual: &[Hint]) -> (Vec<Edge>, Vec<Stem>) {
    let points: Vec<HintPoint> = contours.iter().flatten().copied().collect();
    let tol = Tolerances::new(upm).flat;
    let mut taken = vec![false; points.len()];
    let mut edges: Vec<Edge> = Vec::new();
    let mut stems: Vec<Stem> = Vec::new();
    let mut edge = |at: f32, top: bool, edges: &mut Vec<Edge>| -> Option<usize> {
        // The hint may be a little off: the edge is where the nearest point is.
        let y = points.iter().filter(|p| p.2).min_by(|a, b| (a.1 as f32 - at).abs().total_cmp(&(b.1 as f32 - at).abs()))?.1;
        if let Some(i) = edges.iter().position(|e| e.top == top && e.y == y) {
            return Some(i);
        }
        let mut ids: Vec<usize> = (0..points.len()).filter(|&i| !taken[i] && (points[i].1 as i32 - y as i32).abs() <= tol).collect();
        let lead = ids.iter().position(|&i| points[i].2 && points[i].1 == y)?;
        ids.swap(0, lead);
        ids.iter().for_each(|&i| taken[i] = true);
        edges.push(Edge { y, top, points: ids.iter().map(|&i| i as u16).collect(), spans: Vec::new(), sharp: false });
        Some(edges.len() - 1)
    };
    for h in manual.iter().filter(|h| !h.is_vertical) {
        let (lo, hi) = h.edges();
        let bottom = lo.and_then(|y| edge(y, false, &mut edges));
        let top = hi.and_then(|y| edge(y, true, &mut edges));
        if let (Some(bottom), Some(top)) = (bottom, top) {
            let width = edges[top].y - edges[bottom].y;
            if width > 0 && !stems.iter().any(|s| s.bottom == bottom && s.top == top) {
                stems.push(Stem { bottom, top, width });
            }
        }
    }
    (edges, stems)
}

fn glyph_program(mut edges: Vec<Edge>, mut stems: Vec<Stem>, hints: &FontHints, others: &[OtherMaster]) -> GlyphProgram {
    let tol = Tolerances::new(hints.upm);
    let near = |a: i16, b: i16, by: i32| (a as i32 - b as i32).abs() <= by;
    // Only what holds in every master: points that stay level, stems that keep their sides up,
    // edges that stay in their zone.
    for e in &mut edges {
        let lead = e.points[0] as usize;
        e.points.retain(|&p| others.iter().all(|o| near(o.ys[p as usize], o.ys[lead], tol.flat * 2)));
    }
    stems.retain(|s| others.iter().all(|o| o.ys[edges[s.top].points[0] as usize] > o.ys[edges[s.bottom].points[0] as usize]));
    let blue: Vec<Option<u16>> = edges
        .iter()
        .map(|e| hints.blue_cvt(e).filter(|&c| others.iter().all(|o| near(o.ys[e.points[0] as usize], o.cvt[c as usize], tol.blue * 3))))
        .collect();

    let mut e = Emitter::default();
    e.emit(&[], &[op::SVTCA_Y]);
    let start = e.code.len();

    // 1. Edges in a blue zone go to the zone's position (already rounded by `prep`).
    let mut placed: Vec<bool> = blue.iter().map(|b| b.is_some()).collect();
    for (edge, cvt) in edges.iter().zip(&blue) {
        if let Some(cvt) = *cvt {
            e.emit(&[edge.points[0], cvt], &[op::MIAP]);
            e.align(&edge.points[1..]);
        }
    }

    // 2. Stems with one edge in a zone: the other edge keeps the stem width from it.
    if stems.iter().any(|s| blue[s.bottom].is_none() || blue[s.top].is_none()) {
        e.emit(&[STEM_CUT_IN], &[op::SCVTCI]);
    }
    let mut free: Vec<Stem> = Vec::new();
    for s in &stems {
        let (from, to) = match (blue[s.bottom], blue[s.top]) {
            (Some(_), Some(_)) => continue,
            (Some(_), None) => (s.bottom, s.top),
            (None, Some(_)) => (s.top, s.bottom),
            (None, None) => {
                free.push(*s);
                continue;
            }
        };
        e.emit(&[edges[from].points[0]], &[op::SRP0]);
        e.link(edges[from].points[0], edges[to].points[0], s.width, hints, others);
        e.align(&edges[to].points[1..]);
        placed[to] = true;
    }

    // 3. Free stems: the bottom edge keeps its place between the nearest positioned edges
    //    below and above, is rounded to the grid, and the top edge follows at stem width.
    let anchors = placed.clone();
    for s in &free {
        let (b, t) = (&edges[s.bottom], &edges[s.top]);
        let below = (0..edges.len()).filter(|&i| anchors[i] && edges[i].y < b.y).max_by_key(|&i| edges[i].y);
        let above = (0..edges.len()).filter(|&i| anchors[i] && edges[i].y > t.y).min_by_key(|&i| edges[i].y);
        match (below, above) {
            (Some(lo), Some(hi)) => e.emit(
                &[b.points[0], b.points[0], edges[hi].points[0], edges[lo].points[0]],
                &[op::SRP1, op::SRP2, op::IP, op::MDAP_RND],
            ),
            _ => e.emit(&[b.points[0]], &[op::MDAP_RND]),
        }
        e.align(&b.points[1..]);
        e.link(b.points[0], t.points[0], s.width, hints, others);
        e.align(&t.points[1..]);
    }

    if e.code.len() == start || e.code.len() >= MAX_PROGRAM_BYTES {
        return GlyphProgram::default();
    }
    e.emit(&[], &[op::IUP_Y]);
    GlyphProgram { code: e.code, max_stack: e.max_stack }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<HintPoint> {
        vec![(x0, y0, true), (x0, y1, true), (x1, y1, true), (x1, y0, true)]
    }

    fn hints() -> FontHints {
        FontHints {
            upm: 1000,
            zones: vec![BlueZone { flat: 0, shoot: -10, top: false }, BlueZone { flat: 700, shoot: 712, top: true }],
            std_stem: 80,
            std_v: 0,
            upright: 0,
            exact: false,
        }
    }

    #[test]
    fn a_bar_has_a_bottom_and_a_top_edge_that_pair_into_a_stem() {
        let bar = vec![rect(100, 300, 600, 380)];
        let edges = detect_edges(&bar, 1000);
        let mut found: Vec<(i16, bool)> = edges.iter().map(|e| (e.y, e.top)).collect();
        found.sort();
        assert_eq!(found, [(300, false), (380, true)]);
        let stems = pair_stems(&bar, &edges, 1000);
        assert_eq!(stems.len(), 1);
        assert_eq!(stems[0].width, 80);
    }

    #[test]
    fn a_round_shape_has_edges_at_its_extrema() {
        let round = vec![vec![
            (300, -10, true), (100, -10, false), (100, 200, true), (100, 412, false),
            (300, 412, true), (500, 412, false), (500, 200, true), (500, -10, false),
        ]];
        let edges = detect_edges(&round, 1000);
        assert!(edges.iter().any(|e| e.y == -10 && !e.top));
        assert!(edges.iter().any(|e| e.y == 412 && e.top));
    }

    #[test]
    fn zones_catch_edges_of_their_own_kind() {
        let h = hints();
        let edges = detect_edges(&[rect(100, 0, 180, 712)], 1000);
        let mut cvts: Vec<Option<u16>> = edges.iter().map(|e| h.blue_cvt(e)).collect();
        cvts.sort();
        // Flat baseline is entry 0; the top edge sits on the overshoot entry 3.
        assert_eq!(cvts, [Some(0), Some(3)]);
        assert_eq!(h.stem_cvt(), 4);
        assert_eq!(encode_cvt(&h).len(), 10);
    }

    #[test]
    fn zones_are_measured_from_reference_glyphs() {
        let glyph = |c: char, y1: i16| HintGlyph { unicodes: vec![c as u32], contours: vec![rect(100, 0, 500, y1)], manual: Vec::new() };
        let glyphs = [glyph('x', 510), glyph('z', 510), glyph('H', 705), glyph('I', 705)];
        let h = FontHints::measure(&glyphs, &FontMetrics::default());
        assert!(h.zones.iter().any(|z| z.top && z.flat == 510));
        assert!(h.zones.iter().any(|z| z.top && z.flat == 705));
    }

    #[test]
    fn postscript_hints_are_sorted_and_apart() {
        // An H: two uprights joined by a bar.
        let h = vec![vec![
            (50, 0, true), (50, 700, true), (130, 700, true), (130, 390, true), (400, 390, true), (400, 700, true),
            (480, 700, true), (480, 0, true), (400, 0, true), (400, 310, true), (130, 310, true), (130, 0, true),
        ]];
        let (hs, vs) = postscript_stems(&h, &hints());
        assert_eq!(hs, [(21, -21), (310, 80), (700, -20)]);
        assert_eq!(vs, [(50, 80), (400, 80)]);
        assert_eq!(hints().postscript_blues(), (vec![-10, 0, 700, 712], vec![]));
    }

    #[test]
    fn stems_snap_to_the_standard_width_only_when_close() {
        let h = hints();
        let free = |w: i16| hint_glyph(&[rect(100, 300, 600, 300 + w)], &h, &[]).code;
        assert!(free(90).contains(&op::MIRP_LINK) && !free(90).contains(&op::MDRP_LINK));
        assert!(free(150).contains(&op::MDRP_LINK) && !free(150).contains(&op::MIRP_LINK));
    }

    #[test]
    fn a_program_for_several_masters_keeps_only_what_they_share() {
        let h = hints();
        let bar = [rect(100, 300, 600, 390)];
        let cvt = cvt_values(&h);
        let there = |y0: i16, y1: i16, std: i16| {
            let mut cvt = cvt.clone();
            *cvt.last_mut().unwrap() = std;
            (rect(100, y0, 600, y1).iter().map(|p| p.1).collect::<Vec<_>>(), cvt)
        };
        let code = |(ys, cvt): &(Vec<i16>, Vec<i16>)| hint_glyph(&bar, &h, &[OtherMaster { ys: ys.clone(), cvt }]).code;
        // Bolder with the standard stem: the same program. Without it: its own width.
        assert_eq!(code(&there(280, 440, 160)), hint_glyph(&bar, &h, &[]).code);
        assert!(code(&there(280, 440, 90)).contains(&op::MDRP_LINK));
        // Upside down there: no stem at all.
        assert!(code(&there(400, 300, 90)).is_empty());
        // The control values follow the edges.
        let g = HintGlyph { contours: vec![rect(100, 0, 600, 90)], ..Default::default() };
        let ys: Vec<i16> = rect(100, -20, 600, 130).iter().map(|p| p.1).collect();
        let moved = cvt_elsewhere(&[g], &h, &[Some(ys)]);
        assert_eq!(*moved.last().unwrap(), h.std_stem + 60);
        let zone = h.zones.iter().position(|z| !z.top && z.flat == 0).unwrap();
        assert_eq!(moved[zone * 2], -20);
    }

    #[test]
    fn limits_cover_the_emitted_programs() {
        let h = hints();
        let p = hint_glyph(&[rect(100, 0, 180, 700), rect(200, 300, 600, 380)], &h, &[]);
        assert!(!p.code.is_empty());
        let limits = h.limits(std::slice::from_ref(&p));
        assert!(limits.max_stack_elements >= p.max_stack.max(PREP_STACK));
        assert!(limits.max_size_of_instructions as usize >= p.code.len().max(encode_prep(&h).len()));
        assert!(limits.max_function_defs >= FUNCTION_COUNT && limits.max_zones == 2);
        assert!(hint_glyph(&[vec![(0, 0, true), (1, 1, true)]], &h, &[]).code.is_empty());
    }
}
