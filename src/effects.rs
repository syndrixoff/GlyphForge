//! Live filters: a list on a glyph layer, or on one of its elements, that changes the outline
//! for display, proofs and export while the drawn nodes stay as they are.
//!
//! Element filters run first, on the element (with its components); the filters of the layer
//! then run on the whole glyph. Each filter has a one-line text form, used in files and listings.

use crate::boolean::{boolean_contours, build_contour, contour_segments, union_contours, BoolOp, Seg, P};
use crate::model::{Contour, FontProject, Glyph, GlyphLayer, LiveFilter, Node, Pt};
use std::borrow::Cow;

pub(crate) mod shaping;

/// A node moved by a stored amount: contour and node counted from 0 in what the filter gets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    pub contour: usize,
    pub node: usize,
    pub by: Pt,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Delta { moves: Vec<Move> },
    Weight { dx: f32, dy: f32 },
    Slant { degrees: f32 },
    /// `counts` are the pieces of each segment, kept so that all masters get the same points.
    Roughen { size: f32, amount: f32, seed: u32, counts: Vec<u16> },
    Envelope { top: f32, bottom: f32 },
    Wave { height: f32, waves: f32 },
    /// How far the corners of the box move: bottom left, bottom right, top right, top left.
    Perspective { corners: [f32; 8] },
    Extrude { dx: f32, dy: f32 },
    Shadow { dx: f32, dy: f32 },
    /// The open path of another glyph put on corners.
    CornerPart { part: String, scale: f32, at: Vec<(usize, usize)> },
    /// Another glyph repeated over the shape, in it or cut out of it.
    Pattern { part: String, across: f32, up: f32, gap: f32, cut: bool },
    /// Parts that meet or lie closer than `gap` flow together; `all` rounds every inner corner.
    Glue { radius: f32, gap: f32, all: bool },
    /// A grid over the box of the shape: how far its points move, row by row from the bottom left.
    Mesh { cols: usize, rows: usize, by: Vec<Pt> },
    /// Optical Gaussian blur re-traced at `threshold` (0.05..0.95, default 0.5).
    Blur { radius: f32, threshold: f32 },
}

fn num(v: f32) -> String {
    let t = format!("{:.3}", v);
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn nums(v: &[f32]) -> String {
    v.iter().map(|v| num(*v)).collect::<Vec<_>>().join(" ")
}

fn point_name(at: &(usize, usize)) -> String {
    format!("{}.{}", at.0, at.1)
}

fn point_of(word: &str) -> Result<(usize, usize), String> {
    word.split_once('.').and_then(|(c, n)| Some((c.parse().ok()?, n.parse().ok()?))).ok_or_else(|| format!("`{}` is not a point; write contour.node, such as 0.3", word))
}

/// `dx,dy`
fn pair_of(word: &str) -> Result<Pt, String> {
    let v = |t: &str| t.parse::<f32>().ok().filter(|v| v.abs() <= 100_000.0);
    word.split_once(',').and_then(|(x, y)| Some(Pt::new(v(x)?, v(y)?))).ok_or_else(|| format!("`{}` is not dx,dy", word))
}

/// The text of a filter.
pub fn line(f: &LiveFilter) -> String {
    match f {
        LiveFilter::SmartCorner { radius, g2_continuity } => format!("corners {} {}", num(*radius), num(*g2_continuity)),
        LiveFilter::InkTrap { depth, width, max_angle_deg, smoothing } => format!("inktrap {}", nums(&[*depth, *width, *max_angle_deg, *smoothing])),
        LiveFilter::PowerBrush { thickness, angle_deg, contrast } => format!("brush {}", nums(&[*thickness, *angle_deg, *contrast])),
        LiveFilter::Skin { source_glyph, target_node_index, adapt_orientation } => format!("skin {} {} {}", source_glyph, target_node_index, adapt_orientation),
        LiveFilter::Effect(e) => match e {
            Effect::Delta { moves } => moves.iter().fold("delta".to_string(), |s, m| format!("{} {}:{},{}", s, point_name(&(m.contour, m.node)), num(m.by.x), num(m.by.y))),
            Effect::Weight { dx, dy } => format!("weight {} {}", num(*dx), num(*dy)),
            Effect::Slant { degrees } => format!("slant {}", num(*degrees)),
            Effect::Roughen { size, amount, seed, counts } => {
                let c = counts.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(",");
                format!("roughen {} {} {}{}", num(*size), num(*amount), seed, if c.is_empty() { c } else { format!(" counts={}", c) })
            }
            Effect::Envelope { top, bottom } => format!("envelope {} {}", num(*top), num(*bottom)),
            Effect::Wave { height, waves } => format!("wave {} {}", num(*height), num(*waves)),
            Effect::Perspective { corners } => format!("perspective {}", nums(corners)),
            Effect::Extrude { dx, dy } => format!("extrude {} {}", num(*dx), num(*dy)),
            Effect::Shadow { dx, dy } => format!("shadow {} {}", num(*dx), num(*dy)),
            Effect::Pattern { part, across, up, gap, cut } => format!("pattern {} {} {} {} {}", num(*across), num(*up), num(*gap), if *cut { "cut" } else { "fill" }, part),
            Effect::Glue { radius, gap, all } => format!("glue {} {} {}", num(*radius), num(*gap), if *all { "all" } else { "joins" }),
            Effect::Blur { radius, threshold } => format!("blur {} {}", num(*radius), num(*threshold)),
            Effect::Mesh { cols, rows, by } => by.iter().fold(format!("mesh {} {}", cols, rows), |s, p| format!("{} {},{}", s, num(p.x), num(p.y))),
            Effect::CornerPart { part, scale, at } => format!("cornerpart {} {} {}", part, num(*scale), at.iter().map(point_name).collect::<Vec<_>>().join(" ")),
        },
    }
}

/// The filter a text stands for.
pub fn parse(text: &str) -> Result<LiveFilter, String> {
    let mut words = text.split_whitespace();
    let kind = words.next().ok_or("empty filter")?;
    let rest: Vec<&str> = words.collect();
    let n = |i: usize| rest.get(i).and_then(|w| w.parse::<f32>().ok()).filter(|v| v.is_finite() && v.abs() <= 100_000.0).ok_or_else(|| format!("filter `{}` needs a number as value {}", kind, i + 1));
    let e = LiveFilter::Effect;
    Ok(match kind {
        "corners" => LiveFilter::SmartCorner { radius: n(0)?, g2_continuity: n(1)? },
        "inktrap" => LiveFilter::InkTrap { depth: n(0)?, width: n(1)?, max_angle_deg: n(2)?, smoothing: n(3)? },
        "brush" => LiveFilter::PowerBrush { thickness: n(0)?, angle_deg: n(1)?, contrast: n(2)? },
        "skin" => LiveFilter::Skin { source_glyph: rest.first().ok_or("skin needs a glyph")?.to_string(), target_node_index: n(1)? as usize, adapt_orientation: rest.get(2) == Some(&"true") },
        "delta" => {
            let one = |w: &&str| -> Result<Move, String> {
                let bad = || format!("`{}` is not contour.node:dx,dy", w);
                let (at, by) = w.split_once(':').ok_or_else(bad)?;
                let (x, y) = by.split_once(',').ok_or_else(bad)?;
                let (contour, node) = point_of(at)?;
                let v = |t: &str| t.parse::<f32>().ok().filter(|v| v.abs() <= 100_000.0).ok_or_else(bad);
                Ok(Move { contour, node, by: Pt::new(v(x)?, v(y)?) })
            };
            e(Effect::Delta { moves: rest.iter().map(one).collect::<Result<_, _>>()? })
        }
        "weight" => e(Effect::Weight { dx: n(0)?, dy: n(1)? }),
        "slant" => e(Effect::Slant { degrees: n(0)? }),
        "roughen" => {
            let counts = rest.iter().find_map(|w| w.strip_prefix("counts=")).map_or(Vec::new(), |c| c.split(',').filter_map(|v| v.parse::<u16>().ok()).map(|v| v.clamp(1, MAX_PIECES)).collect());
            e(Effect::Roughen { size: n(0)?, amount: n(1)?, seed: n(2)? as u32, counts })
        }
        "envelope" => e(Effect::Envelope { top: n(0)?, bottom: n(1)? }),
        "wave" => e(Effect::Wave { height: n(0)?, waves: n(1)? }),
        "perspective" => {
            let mut corners = [0.0; 8];
            for (i, c) in corners.iter_mut().enumerate() {
                *c = n(i)?;
            }
            e(Effect::Perspective { corners })
        }
        "extrude" => e(Effect::Extrude { dx: n(0)?, dy: n(1)? }),
        "shadow" => e(Effect::Shadow { dx: n(0)?, dy: n(1)? }),
        "pattern" => {
            let cut = match rest.get(3) {
                Some(&"cut") => true,
                Some(&"fill") => false,
                _ => return Err("pattern needs cut or fill as value 4".into()),
            };
            e(Effect::Pattern { part: rest.get(4).ok_or("pattern needs a glyph")?.to_string(), across: n(0)?, up: n(1)?, gap: n(2)?, cut })
        }
        "glue" => e(Effect::Glue { radius: n(0)?, gap: n(1)?, all: rest.get(2) == Some(&"all") }),
        "blur" => e(Effect::Blur { radius: n(0)?, threshold: rest.get(1).map(|_| n(1)).transpose()?.unwrap_or(0.5) }),
        "mesh" => {
            let side = |i: usize| n(i).map(|v| v as usize).ok().filter(|v| (1..=shaping::MOST_MESH).contains(v)).ok_or_else(|| format!("a mesh has 1 to {} cells each way", shaping::MOST_MESH));
            let (cols, rows) = (side(0)?, side(1)?);
            let by: Vec<Pt> = rest[2..].iter().map(|w| pair_of(w)).collect::<Result<_, _>>()?;
            if by.len() != (cols + 1) * (rows + 1) {
                return Err(format!("a mesh of {} by {} needs {} points", cols, rows, (cols + 1) * (rows + 1)));
            }
            e(Effect::Mesh { cols, rows, by })
        }
        "cornerpart" => e(Effect::CornerPart { part: rest.first().ok_or("cornerpart needs a glyph")?.to_string(), scale: n(1)?, at: rest.iter().skip(2).map(|w| point_of(w)).collect::<Result<_, _>>()? }),
        _ => return Err(format!("unknown live filter `{}`", kind)),
    })
}

/// Is the filter only stored, with nothing drawn from it?
pub fn stored_only(f: &LiveFilter) -> bool {
    matches!(f, LiveFilter::PowerBrush { .. } | LiveFilter::Skin { .. })
}

/// The numbers of a filter that can differ between masters.
fn values(f: &LiveFilter) -> Vec<f32> {
    match f {
        LiveFilter::SmartCorner { radius, g2_continuity } => vec![*radius, *g2_continuity],
        LiveFilter::InkTrap { depth, width, max_angle_deg, smoothing } => vec![*depth, *width, *max_angle_deg, *smoothing],
        LiveFilter::PowerBrush { thickness, angle_deg, contrast } => vec![*thickness, *angle_deg, *contrast],
        LiveFilter::Skin { .. } => Vec::new(),
        LiveFilter::Effect(e) => match e {
            Effect::Delta { moves } => moves.iter().flat_map(|m| [m.by.x, m.by.y]).collect(),
            Effect::Weight { dx, dy } | Effect::Extrude { dx, dy } | Effect::Shadow { dx, dy } => vec![*dx, *dy],
            Effect::Slant { degrees } => vec![*degrees],
            Effect::Roughen { size, amount, .. } => vec![*size, *amount],
            Effect::Envelope { top, bottom } => vec![*top, *bottom],
            Effect::Wave { height, waves } => vec![*height, *waves],
            Effect::Perspective { corners } => corners.to_vec(),
            Effect::CornerPart { scale, .. } => vec![*scale],
            Effect::Pattern { across, up, gap, .. } => vec![*across, *up, *gap],
            Effect::Glue { radius, gap, .. } => vec![*radius, *gap],
            Effect::Blur { radius, threshold } => vec![*radius, *threshold],
            Effect::Mesh { by, .. } => by.iter().flat_map(|p| [p.x, p.y]).collect(),
        },
    }
}

fn set_values(f: &mut LiveFilter, v: &[f32]) {
    let mut it = v.iter().copied();
    let put = &mut |slot: &mut f32| {
        if let Some(v) = it.next() {
            *slot = v;
        }
    };
    match f {
        LiveFilter::SmartCorner { radius, g2_continuity } => [radius, g2_continuity].into_iter().for_each(put),
        LiveFilter::InkTrap { depth, width, max_angle_deg, smoothing } => [depth, width, max_angle_deg, smoothing].into_iter().for_each(put),
        LiveFilter::PowerBrush { thickness, angle_deg, contrast } => [thickness, angle_deg, contrast].into_iter().for_each(put),
        LiveFilter::Skin { .. } => {}
        LiveFilter::Effect(e) => match e {
            Effect::Delta { moves } => moves.iter_mut().for_each(|m| {
                put(&mut m.by.x);
                put(&mut m.by.y);
            }),
            Effect::Weight { dx, dy } | Effect::Extrude { dx, dy } | Effect::Shadow { dx, dy } => [dx, dy].into_iter().for_each(put),
            Effect::Slant { degrees } => put(degrees),
            Effect::Roughen { size, amount, .. } => [size, amount].into_iter().for_each(put),
            Effect::Envelope { top, bottom } => [top, bottom].into_iter().for_each(put),
            Effect::Wave { height, waves } => [height, waves].into_iter().for_each(put),
            Effect::Perspective { corners } => corners.iter_mut().for_each(put),
            Effect::CornerPart { scale, .. } => put(scale),
            Effect::Pattern { across, up, gap, .. } => [across, up, gap].into_iter().for_each(put),
            Effect::Glue { radius, gap, .. } => [radius, gap].into_iter().for_each(put),
            Effect::Blur { radius, threshold } => [radius, threshold].into_iter().for_each(put),
            Effect::Mesh { by, .. } => by.iter_mut().for_each(|p| {
                put(&mut p.x);
                put(&mut p.y);
            }),
        },
    }
}

fn lists(l: &GlyphLayer) -> impl Iterator<Item = &Vec<LiveFilter>> {
    l.elements.iter().map(|e| &e.filters).chain(std::iter::once(&l.filters))
}

fn lists_mut(l: &mut GlyphLayer) -> impl Iterator<Item = &mut Vec<LiveFilter>> {
    l.elements.iter_mut().map(|e| &mut e.filters).chain(std::iter::once(&mut l.filters))
}

/// All filter numbers of a layer, to mix between masters.
pub(crate) fn numbers(l: &GlyphLayer) -> Vec<f32> {
    lists(l).flatten().flat_map(values).collect()
}

pub(crate) fn set_numbers(l: &mut GlyphLayer, v: &[f32]) {
    let mut at = 0;
    for f in lists_mut(l).flatten() {
        let n = values(f).len();
        set_values(f, v.get(at..at + n).unwrap_or(&[]));
        at += n;
    }
}

/// The same filters on the same points, whatever their numbers.
pub(crate) fn same_filters(a: &GlyphLayer, b: &GlyphLayer) -> bool {
    let shape = |l: &GlyphLayer| {
        let of = |f: &LiveFilter| {
            let mut f = f.clone();
            let zeros = vec![0.0; values(&f).len()];
            set_values(&mut f, &zeros);
            line(&f)
        };
        lists(l).map(|list| list.iter().map(of).collect::<Vec<_>>()).filter(|l| !l.is_empty()).collect::<Vec<_>>()
    };
    shape(a) == shape(b)
}

pub fn has_filters(l: &GlyphLayer) -> bool {
    lists(l).any(|list| !list.is_empty())
}

/// The layer without any filter.
pub fn drawn(l: &GlyphLayer) -> GlyphLayer {
    let mut l = l.clone();
    lists_mut(&mut l).for_each(Vec::clear);
    l
}

/// The layer as it shows: components in place and filters applied, when it has filters.
pub(crate) fn shown<'a>(project: &FontProject, l: &'a GlyphLayer) -> Cow<'a, GlyphLayer> {
    if has_filters(l) {
        Cow::Owned(crate::ttf_compiler::flatten_layer_components(project, l, &l.master_name))
    } else {
        Cow::Borrowed(l)
    }
}

/// Can two masters be interpolated as drawn and as they show?
pub(crate) fn compatible(project: &FontProject, a: &GlyphLayer, b: &GlyphLayer) -> bool {
    crate::variations::can_interpolate(a, b) && (!(has_filters(a) || has_filters(b)) || crate::variations::can_interpolate(&shown(project, a), &shown(project, b)))
}

// Filters multiply each other's points, so a list, in a file or typed, has to have limits.
/// Filters of one list that run.
const MAX_FILTERS: usize = 32;
/// Points a filter may make.
const MAX_NODES: usize = 20_000;
/// Segments that extrude and shadow take: their unions grow with the square of them.
const MAX_UNION: usize = 300;
/// Furthest a point may go from the origin; fonts hold 16 bit numbers.
const MAX_COORD: f32 = 32_000.0;

thread_local!(static SKIPPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// Run `filters` over the contours of one master. A filter past the limits is left out.
pub(crate) fn apply(project: &FontProject, filters: &[LiveFilter], mut contours: Vec<Contour>, master: &str) -> Vec<Contour> {
    let skip = || SKIPPED.set(SKIPPED.get() + 1);
    let within = |c: &[Contour]| c.iter().flat_map(|c| &c.nodes).all(|n| n.pt.x.abs() <= MAX_COORD && n.pt.y.abs() <= MAX_COORD);
    for (i, f) in filters.iter().enumerate() {
        let points: usize = contours.iter().map(|c| c.nodes.len()).sum();
        if i >= MAX_FILTERS || grown(project, f, &contours, master) > points.max(MAX_NODES) {
            skip();
            continue;
        }
        let was = within(&contours).then(|| contours.clone());
        contours = one(project, f, contours, master);
        if let Some(was) = was.filter(|_| !within(&contours)) {
            skip();
            contours = was;
        }
    }
    contours
}

/// At least as many points as the filter would make.
fn grown(project: &FontProject, f: &LiveFilter, contours: &[Contour], master: &str) -> usize {
    let points: usize = contours.iter().map(|c| c.nodes.len()).sum();
    let segments: usize = contours.iter().flat_map(|c| &c.nodes).filter(|n| n.is_on_curve()).count();
    match f {
        LiveFilter::SmartCorner { .. } | LiveFilter::InkTrap { .. } => points * 4,
        LiveFilter::PowerBrush { .. } | LiveFilter::Skin { .. } => points,
        LiveFilter::Effect(e) => match e {
            Effect::Roughen { size, counts, .. } => {
                let real: usize = contours.iter().filter(|c| c.closed).map(|c| contour_segments(c).len()).sum();
                if counts.is_empty() {
                    piece_counts(contours, *size).iter().map(|c| *c as usize).sum()
                } else {
                    let sum: usize = counts.iter().map(|c| *c as usize).sum();
                    if counts.len() == real { sum } else { real * (sum / counts.len()).max(1) }
                }
            }
            Effect::Envelope { .. } | Effect::Perspective { .. } => segments * 6,
            Effect::Wave { waves, .. } => segments * 3 * (waves.abs() * 4.0).ceil().clamp(4.0, 16.0) as usize,
            Effect::CornerPart { part, at, .. } => points + at.len().min(points) * part_path(project, part, master).map_or(0, |p| p.nodes.len()),
            Effect::Extrude { .. } | Effect::Shadow { .. } | Effect::Glue { .. } if segments > MAX_UNION => usize::MAX,
            Effect::Glue { .. } => points * 4,
            Effect::Blur { .. } => segments * 12 + 60,
            Effect::Pattern { part, across, up, gap, .. } => shaping::skin_size(contours, &shaping::skin_part(project, part, master), *across, *up, *gap),
            Effect::Mesh { cols, rows, .. } => segments * 3 * shaping::mesh_pieces(*cols, *rows),
            _ => points,
        },
    }
}

/// Is a filter of this layer left out because of its size?
fn too_large(project: &FontProject, l: &GlyphLayer) -> bool {
    let before = SKIPPED.get();
    let _ = crate::ttf_compiler::flatten_layer_components(project, l, &l.master_name);
    SKIPPED.get() != before
}

const TOO_LARGE: &str = "the result would be too large for a font (over 20000 points, past 32000 units from the origin, over 32 filters, or a shape too detailed to extrude)";

/// Lengths of all filters of a layer times `k`, for a new em size.
pub(crate) fn scale(l: &mut GlyphLayer, k: f32) {
    let brackets = l.bracket_layers.iter_mut().flat_map(|b| &mut b.elements).map(|e| &mut e.filters);
    for f in l.elements.iter_mut().map(|e| &mut e.filters).chain(brackets).chain(std::iter::once(&mut l.filters)).flatten() {
        let mut v = values(f);
        // Angles, counts of waves, shares and the scale of a part (which is scaled itself) stay.
        let lengths = match f {
            LiveFilter::SmartCorner { .. } | LiveFilter::PowerBrush { .. } => 0..1,
            LiveFilter::InkTrap { .. } => 0..2,
            LiveFilter::Effect(Effect::Wave { .. }) => 0..1,
            LiveFilter::Effect(Effect::Slant { .. } | Effect::CornerPart { .. }) => 0..0,
            LiveFilter::Effect(Effect::Pattern { .. }) => 2..3,
            _ => 0..v.len(),
        };
        v[lengths].iter_mut().for_each(|v| *v *= k);
        set_values(f, &v);
    }
}

/// The glyphs a filter takes its shape from.
fn parts_mut(g: &mut Glyph) -> impl Iterator<Item = &mut String> {
    g.layers.values_mut().flat_map(lists_mut).flatten().filter_map(|f| match f {
        LiveFilter::Effect(Effect::CornerPart { part, .. } | Effect::Pattern { part, .. }) => Some(part),
        _ => None,
    })
}

pub(crate) fn rename_part(p: &mut FontProject, old: &str, new: &str) {
    p.glyphs.values_mut().flat_map(parts_mut).filter(|n| *n == old).for_each(|n| *n = new.to_string());
}

/// A glyph outside `but` that has `name` as a corner shape or a skin.
pub(crate) fn user_of_part<'a>(p: &'a FontProject, name: &str, but: &[String]) -> Option<&'a str> {
    let uses = |g: &&Glyph| {
        let mut all = g.layers.values().flat_map(lists).flatten();
        all.any(|f| matches!(f, LiveFilter::Effect(Effect::CornerPart { part, .. } | Effect::Pattern { part, .. }) if part == name))
    };
    p.glyphs.values().filter(|g| !but.contains(&g.name)).find(uses).map(|g| g.name.as_str())
}

/// Contours of the layer got other numbers: `to` says which one became which, none when it is
/// gone. Past a filter that draws all contours anew the old numbers mean nothing.
pub(crate) fn renumber(filters: &mut [LiveFilter], to: &dyn Fn(usize) -> Vec<usize>) {
    for f in filters {
        match f {
            LiveFilter::Effect(Effect::Delta { moves }) => *moves = moves.iter().flat_map(|m| to(m.contour).into_iter().map(|contour| Move { contour, ..*m })).collect(),
            LiveFilter::Effect(Effect::CornerPart { at, .. }) => *at = at.iter().flat_map(|a| to(a.0).into_iter().map(|c| (c, a.1))).collect(),
            LiveFilter::Effect(Effect::Extrude { .. } | Effect::Shadow { .. } | Effect::Pattern { .. } | Effect::Glue { .. } | Effect::Blur { .. }) => return,
            _ => {}
        }
    }
}

/// Count the pieces of rough edges again after the contours changed.
pub(crate) fn recount(project: &FontProject, l: &mut GlyphLayer) {
    for i in 0..l.filters.len() {
        if !matches!(&l.filters[i], LiveFilter::Effect(Effect::Roughen { counts, .. }) if !counts.is_empty()) {
            continue;
        }
        let so_far = GlyphLayer { filters: l.filters[..i].to_vec(), ..l.clone() };
        let flat = crate::ttf_compiler::flatten_layer_components(project, &so_far, &l.master_name);
        let input: Vec<Contour> = flat.all_contours().into_iter().cloned().collect();
        if let LiveFilter::Effect(Effect::Roughen { size, counts, .. }) = &mut l.filters[i] {
            *counts = piece_counts(&input, *size);
        }
    }
}

/// The piece counts of `lead`, for a master with the same filters.
pub(crate) fn same_counts(l: &mut GlyphLayer, lead: &GlyphLayer) {
    for (f, from) in l.filters.iter_mut().zip(&lead.filters) {
        if let (LiveFilter::Effect(Effect::Roughen { counts, .. }), LiveFilter::Effect(Effect::Roughen { counts: new, .. })) = (f, from) {
            counts.clone_from(new);
        }
    }
}

/// Does a filter name points by their numbers, which adding points would shift?
pub(crate) fn names_points(g: &Glyph) -> bool {
    let mut all = g.layers.values().flat_map(lists).flatten();
    all.any(|f| matches!(f, LiveFilter::Effect(Effect::Delta { .. } | Effect::CornerPart { .. })))
}

/// Make the filtered shape of a layer its drawing. Hidden elements and filters that draw nothing
/// are kept. `true`: the curved paths between masters had to go, as their points changed.
fn expand(project: &FontProject, l: &mut GlyphLayer) -> bool {
    let shape = |l: &GlyphLayer| l.all_contours().iter().map(|c| c.nodes.len()).collect::<Vec<_>>();
    let before = shape(&crate::ttf_compiler::flatten_layer_components(project, &drawn(l), &l.master_name));
    if l.filters.iter().all(stored_only) {
        for e in l.elements.iter_mut().filter(|e| !e.filters.iter().all(stored_only)) {
            let alone = GlyphLayer::new(l.master_name.clone(), l.advance_width, vec![crate::model::Element { visible: true, ..e.clone() }]);
            let flat = crate::ttf_compiler::flatten_layer_components(project, &alone, &alone.master_name);
            let contours = flat.all_contours().into_iter().cloned().collect();
            let filters = e.filters.iter().filter(|f| stored_only(f)).cloned().collect();
            *e = crate::model::Element { visible: e.visible, locked: e.locked, filters, ..crate::model::Element::outline(e.name.clone(), contours) };
        }
    } else {
        // The shapes of a swapped glyph take the filters of the glyph too.
        for i in 0..l.bracket_layers.len() {
            let alone = GlyphLayer { elements: l.bracket_layers[i].elements.clone(), filters: l.filters.clone(), ..GlyphLayer::new(l.master_name.clone(), l.bracket_layers[i].advance_width, Vec::new()) };
            l.bracket_layers[i].elements = crate::ttf_compiler::flatten_layer_components(project, &alone, &alone.master_name).elements;
        }
        let kept: Vec<LiveFilter> = lists(l).flatten().filter(|f| stored_only(f)).cloned().collect();
        let hidden: Vec<_> = l.elements.iter().filter(|e| !e.visible).cloned().collect();
        *l = crate::ttf_compiler::flatten_layer_components(project, l, &l.master_name);
        l.elements.extend(hidden);
        l.filters = kept;
    }
    let lost = !l.sigma_trajectories.is_empty() && shape(l) != before;
    if lost {
        l.sigma_trajectories.clear();
    }
    lost
}

fn closed_only(mut contours: Vec<Contour>, f: impl Fn(&Contour) -> Contour) -> Vec<Contour> {
    contours.iter_mut().filter(|c| c.closed).for_each(|c| *c = f(c));
    contours
}

fn moved(c: &Contour, m: [f32; 6]) -> Contour {
    crate::importers::transform_contour(c, &m)
}

fn one(project: &FontProject, f: &LiveFilter, contours: Vec<Contour>, master: &str) -> Vec<Contour> {
    match f {
        LiveFilter::SmartCorner { radius, g2_continuity } => closed_only(contours, |c| crate::geometry::apply_smart_corners(c, *radius, *g2_continuity)),
        LiveFilter::InkTrap { depth, width, max_angle_deg, .. } => closed_only(contours, |c| crate::geometry::apply_ink_traps(c, *depth, *width, *max_angle_deg)),
        LiveFilter::PowerBrush { .. } | LiveFilter::Skin { .. } => contours,
        LiveFilter::Effect(e) => match e {
            Effect::Delta { moves } => delta(contours, moves),
            Effect::Weight { dx, dy } => {
                let all: Vec<&Contour> = contours.iter().collect();
                contours.iter().map(|c| crate::contour_ops::offset(c, &all, *dx, *dy)).collect()
            }
            Effect::Slant { degrees } => {
                let t = degrees.clamp(-75.0, 75.0).to_radians().tan();
                contours.iter().map(|c| moved(c, [1.0, 0.0, t, 1.0, 0.0, 0.0])).collect()
            }
            Effect::Roughen { size, amount, seed, counts } => roughen(contours, *size, *amount, *seed, counts),
            Effect::Envelope { top, bottom } => warp(contours, 2, |u, v, p| (p.0, p.1 + 4.0 * u * (1.0 - u) * (*bottom as f64 + (*top - *bottom) as f64 * v))),
            Effect::Wave { height, waves } => {
                let pieces = (waves.abs() * 4.0).ceil().clamp(4.0, 16.0) as usize;
                warp(contours, pieces, |u, _, p| (p.0, p.1 + *height as f64 * (std::f64::consts::TAU * *waves as f64 * u).sin()))
            }
            Effect::Perspective { corners } => perspective(contours, corners),
            Effect::Extrude { dx, dy } => extrude(contours, *dx, *dy),
            Effect::Shadow { dx, dy } => shadow(contours, *dx, *dy),
            Effect::Pattern { part, across, up, gap, cut } => shaping::skin(contours, shaping::skin_part(project, part, master), *across, *up, *gap, *cut),
            Effect::Glue { radius, gap, all } => shaping::glue(contours, *radius, *gap, *all),
            Effect::Blur { radius, threshold } => shaping::blur(contours, *radius, *threshold),
            Effect::Mesh { cols, rows, by } => shaping::mesh(contours, *cols, *rows, by),
            Effect::CornerPart { part, scale, at } => corner_part(project, contours, part, *scale, at, master),
        },
    }
}

/// Move points; the handles of a moved point go with it unless they are moved themselves.
fn delta(mut contours: Vec<Contour>, moves: &[Move]) -> Vec<Contour> {
    for (ci, c) in contours.iter_mut().enumerate() {
        let n = c.nodes.len();
        let mine: std::collections::BTreeMap<usize, Pt> = moves.iter().filter(|m| m.contour == ci && m.node < n).map(|m| (m.node, m.by)).collect();
        let mut by = vec![Pt::new(0.0, 0.0); n];
        for (&i, &d) in &mine {
            by[i] = by[i].add(d);
            if !c.nodes[i].is_on_curve() {
                continue;
            }
            for j in [(i + n - 1) % n, (i + 1) % n] {
                let wraps = !c.closed && i.abs_diff(j) > 1;
                if !c.nodes[j].is_on_curve() && !mine.contains_key(&j) && !wraps {
                    by[j] = by[j].add(d);
                }
            }
        }
        c.nodes.iter_mut().zip(by).for_each(|(nd, d)| nd.pt = nd.pt.add(d));
    }
    contours
}

/// Drop shadow: the shape moved by dx, dy, cut away a quarter of the way to keep them apart.
pub(crate) fn shadow(src: Vec<Contour>, dx: f32, dy: f32) -> Vec<Contour> {
    if dx == 0.0 && dy == 0.0 {
        return src;
    }
    kept(0, &src, &[dx, dy], || shadow_of(&src, dx, dy))
}

fn shadow_of(src: &[Contour], dx: f32, dy: f32) -> Vec<Contour> {
    let rings = Rings::new(&polygons(src));
    // The union of edges that lie on each other can fail; a shift too small to see avoids that.
    robust(|nudge| {
        let (dx, dy) = (dx + nudge, dy + nudge * 0.6);
        let shift = |k: f32| -> Vec<Contour> { src.iter().map(|c| moved(c, [1.0, 0.0, 0.0, 1.0, dx * k, dy * k])).collect() };
        let mut all = src.to_vec();
        all.extend(boolean_contours(&shift(1.0), &shift(0.25), BoolOp::Subtract));
        let rings = rings.clone();
        let filled = move |p: P| {
            let at = |k: f64| rings.has((p.0 - dx as f64 * k, p.1 - dy as f64 * k));
            at(0.0) || (at(1.0) && !at(0.25))
        };
        (all, filled)
    })
    .0
}

/// The edges of polygons in level bands, so that a test of a point looks at few of them.
#[derive(Clone)]
struct Rings {
    y0: f64,
    per: f64,
    bands: Vec<Vec<(P, P)>>,
}

impl Rings {
    fn new(rings: &[Vec<P>]) -> Self {
        const BANDS: usize = 256;
        let (y0, y1) = rings.iter().flatten().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
        let per = BANDS as f64 / (y1 - y0).max(1.0);
        let mut bands = vec![Vec::new(); BANDS];
        for r in rings {
            for (i, &a) in r.iter().enumerate() {
                let b = r[(i + 1) % r.len()];
                let at = |y: f64| (((y - y0) * per) as usize).min(BANDS - 1);
                bands[at(a.1.min(b.1))..=at(a.1.max(b.1))].iter_mut().for_each(|band| band.push((a, b)));
            }
        }
        Rings { y0, per, bands }
    }

    /// Is the point inside, by the non-zero rule?
    fn has(&self, p: P) -> bool {
        let at = (p.1 - self.y0) * self.per;
        if !(0.0..=self.bands.len() as f64).contains(&at) {
            return false;
        }
        let edges = &self.bands[(at as usize).min(self.bands.len() - 1)];
        let turns = edges.iter().fold(0i32, |n, &(a, b)| {
            let side = (b.0 - a.0) * (p.1 - a.1) - (p.0 - a.0) * (b.1 - a.1);
            n + i32::from(a.1 <= p.1 && b.1 > p.1 && side > 0.0) - i32::from(a.1 > p.1 && b.1 <= p.1 && side < 0.0)
        });
        turns != 0
    }
}

fn polygons(c: &[Contour]) -> Vec<Vec<P>> {
    c.iter().filter(|c| c.closed).map(|c| crate::geometry::flatten_contour(c, 12).iter().map(|p| (p.x as f64, p.y as f64)).collect()).collect()
}

/// The unions are slow to check and the canvas asks for them often, so results are kept.
fn kept(kind: u8, src: &[Contour], numbers: &[f32], make: impl FnOnce() -> Vec<Contour>) -> Vec<Contour> {
    thread_local!(static KEPT: std::cell::RefCell<std::collections::HashMap<u64, Vec<Contour>>> = Default::default());
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    kind.hash(&mut h);
    numbers.iter().for_each(|n| n.to_bits().hash(&mut h));
    for c in src {
        (c.closed, c.nodes.len()).hash(&mut h);
        c.nodes.iter().for_each(|n| (n.pt.x.to_bits(), n.pt.y.to_bits(), n.kind as u8).hash(&mut h));
    }
    let key = h.finish();
    if let Some(v) = KEPT.with_borrow(|k| k.get(&key).cloned()) {
        return v;
    }
    let v = make();
    KEPT.with_borrow_mut(|k| {
        if k.len() >= 512 {
            k.clear();
        }
        k.insert(key, v.clone());
    });
    v
}

/// The first result that fills what it should, by a grid of test points; else the best. With it
/// the nudge that made it.
fn robust<F: Fn(P) -> bool>(make: impl Fn(f32) -> (Vec<Contour>, F)) -> (Vec<Contour>, f32) {
    let mut best: Option<(usize, Vec<Contour>, f32)> = None;
    for nudge in [0.0, 0.37, -0.53, 1.13, -1.71] {
        let (out, filled) = make(nudge);
        let rings = polygons(&out);
        let all = rings.iter().flatten().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |a, p| (a.0.min(p.0), a.1.min(p.1), a.2.max(p.0), a.3.max(p.1)));
        let (w, h) = ((all.2 - all.0).max(1.0) / 40.0, (all.3 - all.1).max(1.0) / 40.0);
        let mut wrong = if rings.is_empty() { usize::MAX } else { 0 };
        let banded = Rings::new(&rings);
        for i in 0..40 {
            for k in 0..40 {
                let p = (all.0 + w * (i as f64 + 0.47), all.1 + h * (k as f64 + 0.53));
                wrong = wrong.saturating_add(usize::from(banded.has(p) != filled(p)));
            }
        }
        // A few points on the very edge may differ.
        if wrong <= 8 {
            return (out, nudge);
        }
        if best.as_ref().is_none_or(|b| wrong < b.0) {
            best = Some((wrong, out, nudge));
        }
    }
    best.map(|b| (b.1, b.2)).unwrap_or_default()
}

/// The shape and all it passes over when moved by dx, dy.
fn extrude(src: Vec<Contour>, dx: f32, dy: f32) -> Vec<Contour> {
    let (closed, open): (Vec<_>, Vec<_>) = src.into_iter().partition(|c| c.closed && c.nodes.len() >= 2);
    if (dx == 0.0 && dy == 0.0) || closed.is_empty() {
        return closed.into_iter().chain(open).collect();
    }
    let mut out = kept(1, &closed, &[dx, dy], || extrude_of(&closed, dx, dy));
    out.extend(open);
    out
}

fn extrude_of(closed: &[Contour], dx: f32, dy: f32) -> Vec<Contour> {
    let rings = Rings::new(&polygons(closed));
    let (mut out, _) = robust(|nudge| {
        // Edges lying exactly on each other confuse the union, so level directions lean a little.
        let lean = |v: f32| if v.abs() < 0.3 { 0.3 + nudge } else { v + nudge * 0.6 };
        let (dx, dy) = (lean(dx), lean(dy));
        let filled = {
            let rings = rings.clone();
            move |p: P| (0..=32).any(|k| rings.has((p.0 - dx as f64 * k as f64 / 32.0, p.1 - dy as f64 * k as f64 / 32.0)))
        };
        (swept(closed, dx, dy), filled)
    });
    out.iter_mut().for_each(|c| {
        crate::contour_ops::normalize_start(c);
    });
    out
}

/// The union of the shape, its copy at dx, dy and the sides between them.
fn swept(closed: &[Contour], dx: f32, dy: f32) -> Vec<Contour> {
    let d = (dx as f64, dy as f64);
    let area = |c: &Contour| crate::geometry::signed_area(c);
    let outer = closed.iter().map(area).fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m });
    let mut all: Vec<Contour> = closed.to_vec();
    all.extend(closed.iter().map(|c| moved(c, [1.0, 0.0, 0.0, 1.0, dx, dy])));
    // The sides reach a hair into the shape and past its copy, so their edges do not lie on
    // those of the two.
    let over = 0.5 / (d.0 * d.0 + d.1 * d.1).sqrt().max(1.0);
    let by = |s: &Seg, k: f64| {
        let m = |p: P| (p.0 + d.0 * k, p.1 + d.1 * k);
        match *s {
            Seg::Line(a, b) => Seg::Line(m(a), m(b)),
            Seg::Quad(a, q, b) => Seg::Quad(m(a), m(q), m(b)),
            Seg::Cubic(a, b, c, e) => Seg::Cubic(m(a), m(b), m(c), m(e)),
        }
    };
    for seg in closed.iter().flat_map(contour_segments) {
        // A curve is cut where it runs along the direction, so no side folds over itself.
        let side = |t: f64| {
            let tan = seg.tangent(t);
            tan.0 * d.1 - tan.1 * d.0
        };
        let mut cuts = vec![0.0];
        for k in 0..16 {
            let (mut a, mut b) = (k as f64 / 16.0, (k + 1) as f64 / 16.0);
            if side(a) * side(b) < 0.0 {
                for _ in 0..30 {
                    let m = (a + b) * 0.5;
                    if side(a) * side(m) <= 0.0 { b = m } else { a = m }
                }
                cuts.push(a);
            }
        }
        cuts.push(1.0);
        for w in cuts.windows(2).filter(|w| w[1] - w[0] > 1e-4) {
            let s = seg.range(w[0], w[1]);
            let (front, back) = (by(&s, -over), by(&s, 1.0 + over).reversed());
            let ring = [front, Seg::Line(front.end(), back.start()), back, Seg::Line(back.end(), front.start())];
            let mut quad = build_contour(&ring);
            let a = area(&quad);
            // A side along the direction has no width: its quad would be a sliver.
            if a.abs() < (d.0 * d.0 + d.1 * d.1).sqrt() as f32 {
                continue;
            }
            if (a > 0.0) != (outer > 0.0) {
                crate::contour_ops::reverse(&mut quad);
            }
            all.push(quad);
        }
    }
    union_contours(&all).unwrap_or(all)
}

/// A segment as a cubic.
fn cubic(s: &Seg) -> [P; 4] {
    let mix = |a: P, b: P, t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    match *s {
        Seg::Line(a, b) => [a, mix(a, b, 1.0 / 3.0), mix(a, b, 2.0 / 3.0), b],
        Seg::Quad(a, q, b) => [a, mix(a, q, 2.0 / 3.0), mix(b, q, 2.0 / 3.0), b],
        Seg::Cubic(a, b, c, d) => [a, b, c, d],
    }
}

fn frame(contours: &[Contour]) -> (f64, f64, f64, f64) {
    let all = contours.iter().filter_map(Contour::bounds).fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    (all.0 as f64, all.1 as f64, (all.2 - all.0).max(1.0) as f64, (all.3 - all.1).max(1.0) as f64)
}

/// Every segment as `pieces` curves whose points are moved by `map(u, v, point)`, where u and v
/// are the place in the box around the shape.
fn warp(contours: Vec<Contour>, pieces: usize, map: impl Fn(f64, f64, P) -> P) -> Vec<Contour> {
    let (x0, y0, w, h) = frame(&contours);
    let at = |p: P| map((p.0 - x0) / w, (p.1 - y0) / h, p);
    closed_only(contours, |c| {
        let parts: Vec<Seg> = contour_segments(c)
            .iter()
            .flat_map(|s| {
                let [a, b, c, d] = cubic(s);
                let whole = Seg::Cubic(a, b, c, d);
                (0..pieces).map(move |k| whole.range(k as f64 / pieces as f64, (k + 1) as f64 / pieces as f64))
            })
            .map(|s| {
                let [a, b, c, d] = cubic(&s);
                Seg::Cubic(at(a), at(b), at(c), at(d))
            })
            .collect();
        if parts.is_empty() { c.clone() } else { build_contour(&parts) }
    })
}

fn perspective(contours: Vec<Contour>, c: &[f32; 8]) -> Vec<Contour> {
    let (x0, y0, w, h) = frame(&contours);
    // The unit square mapped to the four moved corners (Heckbert).
    let q = |i: usize, x: f64, y: f64| (x + c[2 * i] as f64, y + c[2 * i + 1] as f64);
    let (p0, p1, p2, p3) = (q(0, x0, y0), q(1, x0 + w, y0), q(2, x0 + w, y0 + h), q(3, x0, y0 + h));
    let (d1, d2) = ((p1.0 - p2.0, p1.1 - p2.1), (p3.0 - p2.0, p3.1 - p2.1));
    let s = (p0.0 - p1.0 + p2.0 - p3.0, p0.1 - p1.1 + p2.1 - p3.1);
    let den = d1.0 * d2.1 - d2.0 * d1.1;
    if den.abs() < 1e-6 {
        return contours;
    }
    let g = (s.0 * d2.1 - d2.0 * s.1) / den;
    let k = (d1.0 * s.1 - s.0 * d1.1) / den;
    let (a, b) = (p1.0 - p0.0 + g * p1.0, p3.0 - p0.0 + k * p3.0);
    let (d, e) = (p1.1 - p0.1 + g * p1.1, p3.1 - p0.1 + k * p3.1);
    warp(contours, 2, |u, v, _| {
        let z = (g * u + k * v + 1.0).max(0.05);
        ((a * u + b * v + p0.0) / z, (d * u + e * v + p0.1) / z)
    })
}

const MAX_PIECES: u16 = 64;

fn length(s: &Seg) -> f64 {
    let p: Vec<P> = (0..=8).map(|k| s.eval(k as f64 / 8.0)).collect();
    p.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum()
}

/// Pieces of every segment for a roughen filter of this size.
fn piece_counts(contours: &[Contour], size: f32) -> Vec<u16> {
    let of = |s: &Seg| (length(s) / size.max(4.0) as f64).round().clamp(1.0, MAX_PIECES as f64) as u16;
    contours.iter().filter(|c| c.closed).flat_map(contour_segments).map(|s| of(&s)).collect()
}

/// A number from -1 to 1 that is the same for the same input.
fn noise(seed: u32, a: usize, b: usize, c: usize) -> f64 {
    let mut x = (seed as u64) << 32 ^ (a as u64) << 40 ^ (b as u64) << 16 ^ c as u64;
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) % 2001) as f64 / 1000.0 - 1.0
}

fn roughen(contours: Vec<Contour>, size: f32, amount: f32, seed: u32, counts: &[u16]) -> Vec<Contour> {
    let segments: usize = contours.iter().filter(|c| c.closed).map(|c| contour_segments(c).len()).sum();
    // After the drawing gets other segments, all get the same number, so masters still agree.
    let even = (counts.iter().map(|c| *c as usize).sum::<usize>() / counts.len().max(1)).max(1) as u16;
    let kept = counts.len() == segments;
    let own = if counts.is_empty() { piece_counts(&contours, size) } else { Vec::new() };
    let mut seg_no = 0;
    contours
        .into_iter()
        .enumerate()
        .map(|(ci, c)| {
            if !c.closed {
                return c;
            }
            let mut nodes = Vec::new();
            for (si, s) in contour_segments(&c).iter().enumerate() {
                let n = if kept { counts[seg_no] } else { own.get(seg_no).copied().unwrap_or(even) };
                seg_no += 1;
                for k in 0..n {
                    let t = k as f64 / n as f64;
                    let (p, tan) = (s.eval(t), s.tangent(t));
                    let len = (tan.0 * tan.0 + tan.1 * tan.1).sqrt().max(1e-9);
                    let by = amount as f64 * noise(seed, ci, si, k as usize);
                    let (x, y) = (p.0 - tan.1 / len * by, p.1 + tan.0 / len * by);
                    nodes.push(Node::on(x.round() as f32, y.round() as f32, crate::model::NodeKind::Corner));
                }
            }
            if nodes.len() < 3 { c } else { Contour::new(nodes, true) }
        })
        .collect()
}

/// The open path of a corner glyph in one master.
fn part_path(project: &FontProject, part: &str, master: &str) -> Option<Contour> {
    let g = project.glyphs.get(part)?;
    let layer = g.layers.get(master).or_else(|| g.layers.values().next())?;
    layer.elements.iter().flat_map(|e| &e.contours).find(|c| !c.closed && c.nodes.len() >= 2).cloned()
}

/// Is this node a corner between two straight lines?
fn line_corner(c: &Contour, i: usize) -> bool {
    let n = c.nodes.len();
    c.closed && n >= 3 && i < n && c.nodes[i].is_on_curve() && c.nodes[(i + n - 1) % n].is_on_curve() && c.nodes[(i + 1) % n].is_on_curve()
}

/// The part is drawn with the corner at 0,0: x runs along the edge that leaves the corner, y
/// back along the edge that comes in.
fn corner_part(project: &FontProject, mut contours: Vec<Contour>, part: &str, scale: f32, at: &[(usize, usize)], master: &str) -> Vec<Contour> {
    let Some(mut path) = part_path(project, part, master) else { return contours };
    let first = path.nodes[0].pt;
    // Drawn the other way round: start on the incoming edge.
    if first.y.abs() < first.x.abs() {
        path.nodes.reverse();
    }
    let mut at: Vec<(usize, usize)> = at.to_vec();
    at.sort_unstable_by(|a, b| b.cmp(a));
    at.dedup();
    for (ci, i) in at {
        let Some(c) = contours.get_mut(ci) else { continue };
        if !line_corner(c, i) {
            continue;
        }
        let n = c.nodes.len();
        let p = c.nodes[i].pt;
        let (back, out) = (c.nodes[(i + n - 1) % n].pt.sub(p).norm(), c.nodes[(i + 1) % n].pt.sub(p).norm());
        let placed = path.nodes.iter().map(|nd| Node { pt: p.add(out.scale(nd.pt.x * scale)).add(back.scale(nd.pt.y * scale)), selected: false, name: None, kind: nd.kind });
        let placed: Vec<Node> = placed.collect();
        c.nodes.splice(i..=i, placed);
    }
    contours
}

/// Why the filtered masters of a glyph would not interpolate, if their drawings do.
fn apart(project: &FontProject, g: &Glyph) -> Option<String> {
    let home = project.default_master_name();
    let base = g.layers.get(&home).or_else(|| g.layers.values().next())?;
    let flat = |l: &GlyphLayer| crate::ttf_compiler::flatten_layer_components(project, l, &l.master_name);
    let shown_base = flat(base);
    let base_drawn = flat(&drawn(base));
    let boolean = lists(base).flatten().any(|f| matches!(f, LiveFilter::Effect(Effect::Extrude { .. } | Effect::Shadow { .. } | Effect::Pattern { .. } | Effect::Glue { .. } | Effect::Blur { .. })));
    for l in g.layers.values().filter(|l| l.master_name != base.master_name) {
        if !crate::variations::can_interpolate(&base_drawn, &flat(&drawn(l))) {
            continue;
        }
        let other = flat(l);
        let (a, b) = (shown_base.all_contours(), other.all_contours());
        let count = |c: &[&Contour]| format!("contours of {} points", c.iter().map(|c| c.nodes.len().to_string()).collect::<Vec<_>>().join("+"));
        if !crate::variations::can_interpolate(&shown_base, &other) {
            return Some(format!("in `{}` the result of `{}` would have {} in `{}` and {} in `{}`, which cannot interpolate", base.master_name, g.name, count(&a), base.master_name, count(&b), l.master_name));
        }
        // A union can start or order its contours differently with the same counts.
        let crossed = |x: &&Contour, y: &&Contour| {
            let n = x.nodes.len();
            let against = (0..n).filter(|&i| {
                let (p, q) = (x.nodes[(i + 1) % n].pt.sub(x.nodes[i].pt), y.nodes[(i + 1) % n].pt.sub(y.nodes[i].pt));
                p.x * q.x + p.y * q.y < 0.0
            });
            against.count() * 4 > n
        };
        if boolean && a.iter().zip(&b).any(|(x, y)| crossed(x, y)) {
            return Some(format!("the result of `{}` in `{}` runs differently from `{}`, so their points would not correspond", g.name, l.master_name, base.master_name));
        }
    }
    None
}

/// The filters of a layer in the order they are numbered: of the elements, then of the glyph.
pub fn slots(l: &GlyphLayer) -> Vec<(Option<usize>, usize)> {
    let elements = l.elements.iter().enumerate().flat_map(|(e, el)| (0..el.filters.len()).map(move |i| (Some(e), i)));
    elements.chain((0..l.filters.len()).map(|i| (None, i))).collect()
}

fn list_of(l: &mut GlyphLayer, element: Option<usize>) -> Option<&mut Vec<LiveFilter>> {
    match element {
        Some(e) => l.elements.get_mut(e).map(|e| &mut e.filters),
        None => Some(&mut l.filters),
    }
}

pub fn filter_at(l: &GlyphLayer, slot: (Option<usize>, usize)) -> Option<&LiveFilter> {
    match slot.0 {
        Some(e) => l.elements.get(e)?.filters.get(slot.1),
        None => l.filters.get(slot.1),
    }
}

/// One line for each filter of a layer.
pub fn describe(l: &GlyphLayer) -> Vec<String> {
    let text = |(n, slot): (usize, (Option<usize>, usize))| {
        let f = filter_at(l, slot)?;
        let on = match slot.0 {
            Some(e) => format!("element {} `{}`", e, l.elements[e].name),
            None => "glyph".to_string(),
        };
        Some(format!("{}: {}: {}{}", n, on, line(f), if stored_only(f) { " (stored only, not drawn)" } else { "" }))
    };
    slots(l).into_iter().enumerate().filter_map(text).collect()
}

/// The points of a mesh filter: where the grid has them, and where they are moved to.
pub(crate) fn mesh_points(project: &FontProject, l: &GlyphLayer, slot: (Option<usize>, usize)) -> Option<(usize, Vec<(Pt, Pt)>)> {
    let LiveFilter::Effect(Effect::Mesh { cols, rows, by }) = filter_at(l, slot)? else { return None };
    // What the filter gets: the filters before it have run.
    let so_far = match slot.0 {
        Some(e) => {
            let e = l.elements.get(e)?;
            GlyphLayer::new(l.master_name.clone(), l.advance_width, vec![crate::model::Element { filters: e.filters[..slot.1].to_vec(), visible: true, ..e.clone() }])
        }
        None => GlyphLayer { filters: l.filters[..slot.1].to_vec(), ..l.clone() },
    };
    let flat = crate::ttf_compiler::flatten_layer_components(project, &so_far, &l.master_name);
    let input: Vec<Contour> = flat.all_contours().into_iter().cloned().collect();
    if input.is_empty() {
        return None;
    }
    let (x0, y0, w, h) = frame(&input);
    let at = |k: usize| Pt::new((x0 + w * (k % (cols + 1)) as f64 / *cols as f64) as f32, (y0 + h * (k / (cols + 1)) as f64 / *rows as f64) as f32);
    Some((*cols, by.iter().enumerate().map(|(k, d)| (at(k), at(k).add(*d))).collect()))
}

/// Move one point of a mesh filter to `by` from its place in the grid.
pub(crate) fn set_mesh_point(l: &mut GlyphLayer, slot: (Option<usize>, usize), k: usize, to: Pt) -> bool {
    match list_of(l, slot.0).and_then(|list| list.get_mut(slot.1)) {
        Some(LiveFilter::Effect(Effect::Mesh { by, .. })) if k < by.len() => {
            by[k] = to;
            true
        }
        _ => false,
    }
}

/// The master whose layer numbers the filters.
fn lead<'a>(project: &FontProject, g: &'a Glyph) -> Option<&'a GlyphLayer> {
    g.layers.get(&project.default_master_name()).or_else(|| g.layers.values().next())
}

struct Options<'a> {
    words: Vec<&'a str>,
    element: Option<usize>,
    master: Option<&'a str>,
}

fn options(text: &str) -> Result<Options<'_>, String> {
    let mut o = Options { words: Vec::new(), element: None, master: None };
    let mut rest = text.trim();
    // A master name may hold spaces, so `in=` comes last.
    if let Some(i) = rest.find("in=").filter(|&i| i == 0 || rest[..i].ends_with(' ')) {
        o.master = Some(rest[i + 3..].trim().trim_matches('"'));
        rest = &rest[..i];
    }
    for w in rest.split_whitespace() {
        match w.strip_prefix("element=") {
            Some(v) => o.element = Some(v.parse().map_err(|_| format!("`{}` is not an element number", v))?),
            None => o.words.push(w),
        }
    }
    Ok(o)
}

fn number(words: &[&str], i: usize, usual: Option<f32>) -> Result<f32, String> {
    match words.get(i) {
        None => usual.ok_or_else(|| format!("needs a number as value {}", i + 1)),
        Some(w) => w.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() <= 100_000.0).ok_or_else(|| format!("`{}` is not a number that can be used", w)),
    }
}

/// A point of a mesh by its column and row from the bottom left, both from 0.
fn mesh_place(word: &str, cols: usize, rows: usize) -> Result<usize, String> {
    let (c, r) = point_of(word)?;
    if c > cols || r > rows {
        return Err(format!("the mesh has no point {}: columns go to {} and rows to {}", word, cols, rows));
    }
    Ok(r * (cols + 1) + c)
}

/// The new filter of an action on one glyph.
fn make(project: &FontProject, g: &Glyph, id: &str, o: &Options) -> Result<LiveFilter, String> {
    let w = &o.words;
    let n = |i: usize, usual: Option<f32>| number(w, i, usual);
    let e = LiveFilter::Effect;
    let lead = lead(project, g).ok_or("needs a layer")?;
    // What the new filter will get: earlier filters of the same list have run.
    let input = |lead: &GlyphLayer| -> Result<Vec<Contour>, String> {
        let flat = |l: &GlyphLayer| crate::ttf_compiler::flatten_layer_components(project, l, &l.master_name).all_contours().into_iter().cloned().collect();
        match o.element {
            Some(i) => {
                let el = lead.elements.get(i).ok_or_else(|| format!("`{}` has no element {}", g.name, i))?;
                Ok(flat(&GlyphLayer::new(lead.master_name.clone(), lead.advance_width, vec![el.clone()])))
            }
            None => Ok(flat(lead)),
        }
    };
    Ok(match id {
        "live_weight" => {
            let dx = n(0, None)?;
            e(Effect::Weight { dx, dy: n(1, Some(dx))? })
        }
        "live_slant" => e(Effect::Slant { degrees: n(0, None)? }),
        "live_roughen" => {
            let (size, amount) = (n(0, None)?, n(1, None)?);
            if size < 4.0 {
                return Err("the size of the pieces must be 4 or more".into());
            }
            e(Effect::Roughen { size, amount, seed: n(2, Some(1.0))? as u32, counts: piece_counts(&input(lead)?, size) })
        }
        "live_envelope" => e(Effect::Envelope { top: n(0, None)?, bottom: n(1, Some(0.0))? }),
        "live_wave" => e(Effect::Wave { height: n(0, None)?, waves: n(1, Some(1.0))? }),
        "live_perspective" => {
            let mut corners = [0.0; 8];
            for (i, c) in corners.iter_mut().enumerate() {
                *c = n(i, None)?;
            }
            e(Effect::Perspective { corners })
        }
        "live_extrude" => e(Effect::Extrude { dx: n(0, None)?, dy: n(1, None)? }),
        "live_shadow" => e(Effect::Shadow { dx: n(0, None)?, dy: n(1, None)? }),
        "live_corners" => LiveFilter::SmartCorner { radius: n(0, None)?, g2_continuity: n(1, Some(0.0))? },
        "live_ink_traps" => LiveFilter::InkTrap { depth: n(0, None)?, width: n(1, None)?, max_angle_deg: n(2, Some(105.0))?, smoothing: 0.0 },
        "live_delta" => {
            let by = Pt::new(n(0, None)?, n(1, None)?);
            let contours = input(lead)?;
            let drawn = match o.element {
                Some(i) => lead.elements.get(i).map(|e| e.contours.iter().collect::<Vec<_>>()).unwrap_or_default(),
                None => lead.elements.iter().filter(|e| e.visible).flat_map(|e| &e.contours).collect(),
            };
            let at: Vec<(usize, usize)> = if let Some(b) = w.get(2).and_then(|w| w.strip_prefix("box=")) {
                let v: Vec<f32> = b.split(',').filter_map(|v| v.parse().ok()).collect();
                let [x0, y0, x1, y1] = v[..] else { return Err("write the box as box=x0,y0,x1,y1".into()) };
                let inside = |p: Pt| p.x >= x0.min(x1) && p.x <= x0.max(x1) && p.y >= y0.min(y1) && p.y <= y0.max(y1);
                contours.iter().enumerate().flat_map(|(c, k)| k.nodes.iter().enumerate().filter(|(_, n)| inside(n.pt)).map(move |(i, _)| (c, i))).collect()
            } else if w.len() > 2 {
                w[2..].iter().map(|w| point_of(w)).collect::<Result<_, _>>()?
            } else {
                drawn.iter().enumerate().flat_map(|(c, k)| k.nodes.iter().enumerate().filter(|(_, n)| n.selected).map(move |(i, _)| (c, i))).collect()
            };
            if let Some(bad) = at.iter().find(|(c, i)| contours.get(*c).is_none_or(|k| *i >= k.nodes.len())) {
                return Err(format!("`{}` has no point {}", g.name, point_name(bad)));
            }
            if at.is_empty() {
                return Err("needs points: name them as contour.node, give box=x0,y0,x1,y1, or select them".into());
            }
            e(Effect::Delta { moves: at.into_iter().map(|(contour, node)| Move { contour, node, by }).collect() })
        }
        "live_skin" => {
            let part = w.first().ok_or("needs the glyph that holds the pattern")?.to_string();
            if part == g.name {
                return Err("needs another glyph as the pattern: a glyph cannot fill itself".into());
            }
            if shaping::skin_part(project, &part, &lead.master_name).is_empty() {
                return Err(format!("needs a glyph with closed outlines as the pattern; `{}` has none", part));
            }
            let cut = !w.contains(&"fill");
            let v: Vec<f32> = w[1..].iter().filter(|w| !matches!(**w, "fill" | "cut")).map(|w| number(&[w], 0, None)).collect::<Result<_, _>>()?;
            let (across, up, gap) = (v.first().copied().unwrap_or(1.0), v.get(1).or(v.first()).copied().unwrap_or(1.0), v.get(2).copied().unwrap_or(0.0));
            if across < 1.0 || up < 1.0 || across > shaping::MOST_TILES || up > shaping::MOST_TILES || gap < 0.0 {
                return Err(format!("the pattern repeats 1 to {} times each way, with a gap of 0 or more", shaping::MOST_TILES));
            }
            e(Effect::Pattern { part, across, up, gap, cut })
        }
        "live_glue" => {
            let all = w.contains(&"all");
            let v: Vec<f32> = w.iter().filter(|w| **w != "all").map(|w| number(&[w], 0, None)).collect::<Result<_, _>>()?;
            let (radius, gap) = (v.first().copied().ok_or("needs a radius")?, v.get(1).copied().unwrap_or(0.0));
            if radius < 0.0 || gap < 0.0 {
                return Err("radius and gap cannot be below 0".into());
            }
            let closed: Vec<Contour> = input(lead)?.into_iter().filter(|c| c.closed && c.nodes.len() >= 2).collect();
            if shaping::glue(closed.clone(), radius, gap, all) == closed {
                return Err("needs parts that overlap or lie closer than the gap; write `all` to round every inner corner".into());
            }
            e(Effect::Glue { radius, gap, all })
        }
        "live_blur" => {
            let v: Vec<f32> = w.iter().map(|w| number(&[w], 0, None)).collect::<Result<_, _>>()?;
            let (radius, threshold) = (v.first().copied().ok_or("needs a blur radius")?, v.get(1).copied().unwrap_or(0.5));
            if radius < 0.0 || !(0.05..=0.95).contains(&threshold) {
                return Err("blur radius must be >= 0 and threshold between 0.05 and 0.95".into());
            }
            let closed: Vec<Contour> = input(lead)?.into_iter().filter(|c| c.closed && c.nodes.len() >= 2).collect();
            if !closed.is_empty() && shaping::blur(closed, radius, threshold).is_empty() {
                return Err("nothing would be left: take a smaller radius or threshold".into());
            }
            e(Effect::Blur { radius, threshold })
        }
        "live_mesh" => {
            let side = |i: usize| w.get(i).map_or(Ok(2), |w| w.parse::<usize>().ok().filter(|v| (1..=shaping::MOST_MESH).contains(v)).ok_or_else(|| format!("a mesh has 1 to {} cells each way", shaping::MOST_MESH)));
            let (cols, rows) = (side(0)?, side(1)?);
            let mut by = vec![Pt::new(0.0, 0.0); (cols + 1) * (rows + 1)];
            for word in w.iter().skip(2) {
                let (at, to) = word.split_once(':').ok_or_else(|| format!("`{}` is not column.row:dx,dy", word))?;
                by[mesh_place(at, cols, rows)?] = pair_of(to)?;
            }
            e(Effect::Mesh { cols, rows, by })
        }
        "live_corner_part" => {
            let part = w.first().ok_or("needs the glyph that holds the corner shape")?.to_string();
            if part_path(project, &part, &lead.master_name).is_none() {
                return Err(format!("needs a glyph with an open path as the corner shape; `{}` has none", part));
            }
            let mut scale = 1.0;
            let mut at = Vec::new();
            let contours = input(lead)?;
            for word in &w[1..] {
                if let Some(v) = word.strip_prefix("scale=") {
                    scale = number(&[v], 0, None)?;
                } else if *word == "all" {
                    let outer = contours.iter().map(crate::geometry::signed_area).fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m });
                    for (c, k) in contours.iter().enumerate() {
                        let len = k.nodes.len();
                        // Corners that stick out of the filled area.
                        at.extend((0..len).filter(|&i| line_corner(k, i)).filter(|&i| {
                            let (a, p, b) = (k.nodes[(i + len - 1) % len].pt, k.nodes[i].pt, k.nodes[(i + 1) % len].pt);
                            let turn = (p.x - a.x) * (b.y - p.y) - (p.y - a.y) * (b.x - p.x);
                            turn * outer > 0.0
                        }).map(|i| (c, i)));
                    }
                } else {
                    at.push(point_of(word)?);
                }
            }
            if at.is_empty() {
                return Err("needs corners: name them as contour.node or write `all`".into());
            }
            if let Some(bad) = at.iter().find(|(c, i)| contours.get(*c).is_none_or(|k| !line_corner(k, *i))) {
                return Err(format!("point {} of `{}` is not a corner between two straight lines", point_name(bad), g.name));
            }
            e(Effect::CornerPart { part, scale, at })
        }
        _ => return Err(format!("unknown action `{}`", id)),
    })
}

/// Change one glyph. `Ok(None)` leaves it as it was; `true` says that curved paths were lost.
fn edit(project: &FontProject, g: &mut Glyph, id: &str, o: &Options) -> Result<Option<bool>, String> {
    if let Some(m) = o.master.filter(|m| !g.layers.contains_key(*m)) {
        return Err(format!("`{}` has no layer `{}`", g.name, m));
    }
    let lead_slots = lead(project, g).map(slots).unwrap_or_default();
    let slot = |i: usize| -> Result<(Option<usize>, usize), String> {
        let n: usize = o.words.get(i).and_then(|w| w.parse().ok()).ok_or("needs the number of the filter, counted from 0")?;
        lead_slots.get(n).copied().ok_or_else(|| format!("needs a filter number below {}; `{}` has {} filter(s)", lead_slots.len(), g.name, lead_slots.len()))
    };
    let here = |m: &str| o.master.is_none_or(|o| o == m);
    match id {
        "live_remove" => {
            if o.words.first() == Some(&"all") {
                if !g.layers.values().any(has_filters) {
                    return Ok(None);
                }
                g.layers.values_mut().for_each(|l| lists_mut(l).for_each(Vec::clear));
                return Ok(Some(false));
            }
            let (element, i) = slot(0)?;
            for l in g.layers.values_mut() {
                if let Some(list) = list_of(l, element).filter(|l| i < l.len()) {
                    list.remove(i);
                }
            }
        }
        "live_move" => {
            let (element, i) = slot(0)?;
            let to = slot(1)?;
            if to.0 != element {
                return Err("filters of an element and of the glyph keep to their own lists".into());
            }
            for l in g.layers.values_mut() {
                if let Some(list) = list_of(l, element).filter(|l| i < l.len() && to.1 < l.len()) {
                    let f = list.remove(i);
                    list.insert(to.1, f);
                }
            }
        }
        "live_set" => {
            let (element, i) = slot(0)?;
            let new: Vec<f32> = (1..o.words.len()).map(|i| number(&o.words, i, None)).collect::<Result<_, _>>()?;
            if new.is_empty() {
                return Err("needs the new values".into());
            }
            for l in g.layers.values_mut().filter(|l| here(&l.master_name)) {
                let Some(f) = list_of(l, element).and_then(|l| l.get_mut(i)) else { continue };
                let mut v = values(f);
                if matches!(f, LiveFilter::Effect(Effect::Delta { .. })) && new.len() == 2 {
                    v = v.iter().enumerate().map(|(k, _)| new[k % 2]).collect();
                } else if new.len() > v.len() {
                    return Err(format!("needs at most {} values for `{}`", v.len(), line(f)));
                } else {
                    v[..new.len()].copy_from_slice(&new);
                }
                set_values(f, &v);
            }
        }
        "live_mesh_move" => {
            let at = slot(0)?;
            let by = Pt::new(number(&o.words, 2, None)?, number(&o.words, 3, None)?);
            for l in g.layers.values_mut().filter(|l| here(&l.master_name)) {
                let Some(LiveFilter::Effect(Effect::Mesh { cols, rows, .. })) = filter_at(l, at) else { return Err(format!("needs a mesh: filter {} is none", o.words[0])) };
                let k = mesh_place(o.words.get(1).ok_or("needs a point of the mesh as column.row")?, *cols, *rows)?;
                set_mesh_point(l, at, k, by);
            }
        }
        "live_expand" => {
            let applied = |l: &GlyphLayer| lists(l).flatten().any(|f| !stored_only(f));
            if !g.layers.values().any(applied) {
                return Ok(None);
            }
            if g.layers.values().any(|l| too_large(project, l)) {
                return Err(format!("`{}` is not expanded: {}", g.name, TOO_LARGE));
            }
            let mut lost = false;
            for l in g.layers.values_mut().filter(|l| applied(l)) {
                lost |= expand(project, l);
            }
            return Ok(Some(lost));
        }
        _ => {
            let f = make(project, g, id, o)?;
            // Added to every master, so that they keep interpolating.
            if o.master.is_some() {
                return Err("needs no `in=`: a filter is added to every master; change one master with live_set".into());
            }
            for l in g.layers.values_mut() {
                if let Some(e) = o.element.filter(|e| *e >= l.elements.len()) {
                    return Err(format!("`{}` has no element {} in `{}`", g.name, e, l.master_name));
                }
                let list = list_of(l, o.element).expect("checked");
                if list.len() >= MAX_FILTERS {
                    return Err(format!("`{}` has {} filters there already, the most that run", g.name, list.len()));
                }
                list.push(f.clone());
            }
        }
    }
    Ok(Some(false))
}

/// The `Live filter` actions.
pub fn run_action(p: &mut FontProject, id: &str, text: &str, glyphs: &[String]) -> Result<String, String> {
    let o = options(text)?;
    if id == "live_list" {
        let mut out = Vec::new();
        for name in glyphs {
            let g = p.glyphs.get(name).ok_or_else(|| format!("no glyph named `{}`", name))?;
            let layer = o.master.map_or_else(|| lead(p, g), |m| g.layers.get(m));
            let lines = layer.map(describe).unwrap_or_default();
            if !lines.is_empty() {
                out.push(format!("{} in {}: {}", name, layer.map_or("", |l| &l.master_name), lines.join("; ")));
            }
        }
        return Ok(if out.is_empty() { "No live filters".to_string() } else { out.join("\n") });
    }
    let mut done = Vec::new();
    let mut lost = Vec::new();
    for name in glyphs {
        let mut g = p.glyphs.get(name).cloned().ok_or_else(|| format!("no glyph named `{}`", name))?;
        match edit(p, &mut g, id, &o) {
            Ok(Some(true)) => lost.push(name.as_str()),
            Ok(Some(false)) => {}
            Ok(None) => continue,
            Err(e) if glyphs.len() > 1 && e.starts_with("needs ") => continue,
            Err(e) => return Err(e),
        }
        if !matches!(id, "live_remove" | "live_expand") {
            if g.layers.values().any(|l| too_large(p, l)) {
                return Err(format!("refused: in `{}` {}", g.name, TOO_LARGE));
            }
            if let Some(why) = apart(p, &g) {
                return Err(format!("refused: {}", why));
            }
        }
        done.push(g);
    }
    let title = crate::actions::find(id).map_or(id, |a| a.title);
    let n = done.len();
    for g in done {
        p.glyphs.insert(g.name.clone(), g);
    }
    let paths = if lost.is_empty() { String::new() } else { format!("; the curved paths between masters of {} are gone, as their points changed", lost.join(", ")) };
    Ok(format!("{}: {} glyph(s){}", title, n, paths))
}

/// Components turned into outlines element by element, so the filters stay live.
pub(crate) fn decompose(project: &FontProject, l: &GlyphLayer, master: &str) -> GlyphLayer {
    let mut out = l.clone();
    for e in out.elements.iter_mut().filter(|e| e.component_ref.is_some()) {
        let alone = GlyphLayer::new(l.master_name.clone(), l.advance_width, vec![crate::model::Element { filters: Vec::new(), visible: true, ..e.clone() }]);
        let flat = crate::ttf_compiler::flatten_layer_components(project, &alone, master);
        let contours = flat.all_contours().into_iter().cloned().collect();
        *e = crate::model::Element { visible: e.visible, locked: e.locked, filters: std::mem::take(&mut e.filters), ..crate::model::Element::outline(e.name.clone(), contours) };
    }
    out
}

/// Key of the live filters of a glyph's layer in source files.
pub(crate) const KEY: &str = "glyphforge.liveFilters";

/// The filters of the glyph as lines, for source files. Those of single shapes go with the list
/// of shapes.
pub(crate) fn layer_text(l: &GlyphLayer) -> String {
    l.filters.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Read the lines of `layer_text`; lines that cannot be read are counted.
pub(crate) fn set_layer_text(l: &mut GlyphLayer, text: &str) -> usize {
    let mut lost = 0;
    for row in text.lines().map(str::trim).filter(|r| !r.is_empty()) {
        match parse(row) {
            Ok(f) => l.filters.push(f),
            Err(_) => lost += 1,
        }
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::run;
    use crate::boolean::winding;
    use crate::opentype::seed_demo_project;

    fn result(p: &FontProject, glyph: &str, master: &str) -> GlyphLayer {
        crate::ttf_compiler::flatten_layer_components(p, &p.glyphs[glyph].layers[master], master)
    }

    fn act(p: &mut FontProject, glyph: &str, id: &str, value: &str) -> Result<String, String> {
        run(p, id, value, &[glyph.to_string()])
    }

    fn points(l: &GlyphLayer) -> usize {
        l.all_contours().iter().map(|c| c.nodes.len()).sum()
    }

    #[test]
    fn filters_change_what_shows_and_keep_the_drawing() {
        for (id, value) in [("live_weight", "20 20"), ("live_slant", "10"), ("live_delta", "0 90 0.1 0.2"), ("live_roughen", "80 10 3"), ("live_envelope", "120 40"), ("live_wave", "60 2"), ("live_perspective", "0 0 0 0 -200 0 200 0"), ("live_corners", "60 0.6"), ("live_ink_traps", "40 30 179")] {
            let mut p = seed_demo_project();
            let drawn = p.glyphs["A"].layers["Regular"].elements.clone();
            let was = result(&p, "A", "Regular");
            act(&mut p, "A", id, value).unwrap_or_else(|e| panic!("{id}: {e}"));
            let layer = &p.glyphs["A"].layers["Regular"];
            assert_eq!(layer.elements, drawn, "{id}");
            assert_ne!(result(&p, "A", "Regular").all_contours(), was.all_contours(), "{id}");
            // Every master still interpolates, and the variable font builds.
            let layers: Vec<GlyphLayer> = ["Thin", "Regular", "Black"].map(|m| result(&p, "A", m)).to_vec();
            assert!(layers.windows(2).all(|w| crate::variations::can_interpolate(&w[0], &w[1])), "{id}");
            crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap_or_else(|e| panic!("{id}: {e}"));
            act(&mut p, "A", "live_remove", "all").unwrap();
            assert_eq!(result(&p, "A", "Regular").all_contours(), was.all_contours(), "{id}");
        }
    }

    #[test]
    fn extrude_fills_all_the_shape_passes_over() {
        let p = seed_demo_project();
        for g in ["dollar", "O", "A"] {
            let src: Vec<Contour> = p.glyphs[g].layers["Regular"].all_contours().into_iter().cloned().collect();
            let rings = polygons(&src);
            for (dx, dy) in [(60.0f32, -60.0f32), (80.0, 0.0), (0.0, -80.0), (-50.0, 70.0), (200.0, -200.0)] {
                let out = polygons(&extrude(src.clone(), dx, dy));
                let (mut wrong, mut inside) = (0, 0);
                for i in 0..100 {
                    for k in 0..100 {
                        let at = (-200.0 + i as f64 * 19.0, -400.0 + k as f64 * 22.0);
                        let want = (0..=40).any(|s| winding((at.0 - dx as f64 * s as f64 / 40.0, at.1 - dy as f64 * s as f64 / 40.0), &rings) != 0);
                        wrong += usize::from(want != (winding(at, &out) != 0));
                        inside += usize::from(want);
                    }
                }
                assert!(inside > 500 && wrong * 50 < inside, "{g} {dx} {dy}: {wrong} of {inside}");
            }
        }
    }

    #[test]
    fn a_filter_whose_masters_would_not_interpolate_is_refused() {
        let mut p = seed_demo_project();
        let was = p.clone();
        let e = act(&mut p, "A", "live_shadow", "60 -60").unwrap_err();
        assert!(e.contains("cannot interpolate") && e.contains("`Thin`"), "{e}");
        assert_eq!(p, was);
    }

    #[test]
    fn filters_are_listed_changed_moved_and_expanded() {
        let mut p = seed_demo_project();
        act(&mut p, "A", "live_slant", "10").unwrap();
        act(&mut p, "A", "live_weight", "10").unwrap();
        act(&mut p, "A", "live_weight", "5 5 element=0").unwrap();
        let list = act(&mut p, "A", "live_list", "").unwrap();
        assert!(list.contains("0: element 0 `Primary Outlines`: weight 5 5; 1: glyph: slant 10; 2: glyph: weight 10 10"), "{list}");
        act(&mut p, "A", "live_move", "2 1").unwrap();
        act(&mut p, "A", "live_set", "1 30 30 in=Black").unwrap();
        let line_of = |p: &FontProject, m: &str| line(&p.glyphs["A"].layers[m].filters[0]);
        assert_eq!((line_of(&p, "Black"), line_of(&p, "Regular")), ("weight 30 30".into(), "weight 10 10".into()));
        let shows = result(&p, "A", "Black").all_contours().into_iter().cloned().collect::<Vec<_>>();
        act(&mut p, "A", "live_expand", "").unwrap();
        let l = &p.glyphs["A"].layers["Black"];
        assert!(!has_filters(l));
        assert_eq!(l.all_contours().into_iter().cloned().collect::<Vec<_>>(), shows);
    }

    #[test]
    fn source_files_keep_the_drawing_so_filters_are_not_applied_twice() {
        let mut p = seed_demo_project();
        act(&mut p, "O", "live_slant", "20").unwrap();
        act(&mut p, "A", "live_weight", "9 element=0").unwrap();
        let dir = std::env::temp_dir().join(format!("gf-effects-twice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let home = p.default_master_name();
        for ext in ["ufo", "designspace", "glyphs", "fontra"] {
            let file = dir.join(format!("a.{ext}"));
            crate::formats_io::save_source(&p, &home, &file).unwrap();
            let back = crate::formats_io::open_any(&file).unwrap();
            let there = back.default_master_name();
            for glyph in ["O", "A"] {
                let was = p.glyphs[glyph].layers[&home].bounds();
                assert_eq!(back.glyphs[glyph].layers[&there].bounds(), was, "{ext} {glyph}: the drawing");
            }
            assert_eq!(result(&back, "O", &there).bounds(), result(&p, "O", &home).bounds(), "{ext}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filters_cannot_multiply_points_or_run_off_the_font() {
        for (id, value) in [("live_wave", "30 4"), ("live_envelope", "20 0"), ("live_roughen", "4 3")] {
            let mut p = seed_demo_project();
            let mut said = String::new();
            for _ in 0..40 {
                if let Err(e) = act(&mut p, "A", id, value) {
                    said = e;
                    break;
                }
            }
            assert!(!said.is_empty(), "{id}");
            assert!(points(&result(&p, "A", "Regular")) <= MAX_NODES, "{id}");
        }
        let mut p = seed_demo_project();
        for (id, value) in [("live_weight", "40000"), ("live_extrude", "100000 100000")] {
            let e = act(&mut p, "A", id, value).unwrap_err();
            assert!(e.contains("too large"), "{id}: {e}");
        }
        // From a file the same stacks are cut short instead.
        let wave = parse("wave 30 4").unwrap();
        p.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().filters = vec![wave; 100_000];
        assert!(points(&result(&p, "A", "Regular")) <= MAX_NODES);
        let e = act(&mut p, "A", "live_expand", "").unwrap_err();
        assert!(e.contains("not expanded"), "{e}");
        // A spiky shape of many segments would keep the union busy for minutes.
        let spikes: String = (0..400).map(|i| {
            let (a, r) = (i as f32 * std::f32::consts::TAU / 400.0, if i % 2 == 0 { 500.0 } else { 420.0 });
            format!("{} {:.1} {:.1} ", if i == 0 { "M" } else { "L" }, r * a.cos(), r * a.sin())
        }).collect();
        let mut p = seed_demo_project();
        for l in p.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.elements = vec![crate::model::Element::outline("Spikes", crate::contour_ops::parse_path(&format!("{spikes}Z")).unwrap())];
        }
        let e = act(&mut p, "A", "live_extrude", "60 -60").unwrap_err();
        assert!(e.contains("too large"), "{e}");
        assert!(parse("delta 0.0:inf,1").is_err() && parse("delta 0.0:1,nan").is_err());
    }

    #[test]
    fn expanding_keeps_what_the_filters_do_not_touch() {
        let mut p = seed_demo_project();
        act(&mut p, "A", "live_slant", "10").unwrap();
        let g = p.glyphs.get_mut("A").unwrap();
        for l in g.layers.values_mut() {
            let mut hidden = crate::model::Element::outline("Hidden", vec![Contour::rect(0.0, 0.0, 10.0, 10.0)]);
            hidden.visible = false;
            l.elements.push(hidden);
            l.filters.push(parse("brush 40 30 0.5").unwrap());
            l.bracket_layers.push(crate::model::BracketLayer {
                name: "A".into(),
                axis_tag: "wght".into(),
                min_value: 800.0,
                max_value: 900.0,
                more: Vec::new(),
                elements: vec![crate::model::Element::outline("Swap", vec![Contour::rect(0.0, 0.0, 100.0, 700.0)])],
                advance_width: 500.0,
            });
        }
        act(&mut p, "A", "live_expand", "").unwrap();
        let l = &p.glyphs["A"].layers["Regular"];
        assert!(l.elements.iter().any(|e| e.name == "Hidden" && !e.visible));
        assert_eq!(l.filters.iter().map(line).collect::<Vec<_>>(), ["brush 40 30 0.5"]);
        // The swapped shape showed slanted and still does.
        assert!(l.bracket_layers[0].elements[0].contours[0].bounds().unwrap().2 > 150.0);
    }

    #[test]
    fn corner_shapes_follow_renames_and_hold_their_glyph() {
        let mut p = seed_demo_project();
        run(&mut p, "new_glyph", "_corner 100", &[]).unwrap();
        for l in p.glyphs.get_mut("_corner").unwrap().layers.values_mut() {
            l.elements = vec![crate::model::Element::outline("Part", crate::contour_ops::parse_path("M 0 80 L -40 -40 L 80 0").unwrap())];
        }
        act(&mut p, "A", "live_corner_part", "_corner 0.3").unwrap();
        let shows = result(&p, "A", "Regular").bounds();
        let e = act(&mut p, "_corner", "delete_glyph", "").unwrap_err();
        assert!(e.contains("corner shape"), "{e}");
        act(&mut p, "_corner", "rename", "_c2").unwrap();
        assert_eq!(result(&p, "A", "Regular").bounds(), shows);
    }

    #[test]
    fn a_new_em_size_scales_the_filters() {
        let mut p = seed_demo_project();
        for (id, value) in [("live_weight", "20 10"), ("live_slant", "10"), ("live_delta", "0 90 0.1")] {
            act(&mut p, "A", id, value).unwrap();
        }
        let was = result(&p, "A", "Regular").bounds().unwrap();
        let upm = p.masters[0].metrics.upm;
        run(&mut p, "upm", &(upm * 2.0).to_string(), &[]).unwrap();
        let now = result(&p, "A", "Regular").bounds().unwrap();
        for (a, b) in [(was.0, now.0), (was.1, now.1), (was.2, now.2), (was.3, now.3)] {
            assert!((a * 2.0 - b).abs() < 1.0, "{was:?} {now:?}");
        }
    }

    #[test]
    fn colour_layers_and_master_matching_respect_filters() {
        let mut p = seed_demo_project();
        act(&mut p, "A", "live_slant", "10").unwrap();
        let shows = result(&p, "A", "Regular").bounds();
        let e = act(&mut p, "A", "color_split", "").unwrap_err();
        assert!(e.contains("live_expand"), "{e}");
        let layer = crate::color_fonts::add_own_layer(&mut p, "A", 0).map(|_| p.color.layers["A"][0].glyph.clone()).unwrap();
        assert_eq!(result(&p, &layer, "Regular").bounds(), shows);
        // Points added to one master would make a moved point another one.
        let mut p = seed_demo_project();
        act(&mut p, "A", "live_delta", "0 40 0.1").unwrap();
        p.glyphs.get_mut("A").unwrap().layers.get_mut("Black").unwrap().elements[0].contours[0].nodes.pop();
        let was = p.glyphs["A"].clone();
        let said = act(&mut p, "A", "match_masters", "").unwrap();
        assert!(said.contains("names points by number"), "{said}");
        assert_eq!(p.glyphs["A"], was);
    }

    #[test]
    fn filtered_glyphs_reach_exports_and_instances() {
        let mut p = seed_demo_project();
        let plain = crate::ttf_compiler::compile_static_ttf(&p, "Regular");
        act(&mut p, "A", "live_slant", "20").unwrap();
        assert_ne!(crate::ttf_compiler::compile_static_ttf(&p, "Regular"), plain);
        act(&mut p, "A", "live_set", "0 0 in=Thin").unwrap();
        // Numbers that differ between masters are mixed with the outlines.
        let at = crate::instances::instantiate(&p, &[("wght".to_string(), 250.0)].into(), "Mid").unwrap();
        let layer = &at.glyphs["A"].layers["Mid"];
        assert_eq!(line(&layer.filters[0]), "slant 10");
    }

    #[test]
    fn a_corner_shape_sits_on_chosen_corners() {
        let mut p = seed_demo_project();
        run(&mut p, "new_glyph", "_corner 100", &[]).unwrap();
        let g = p.glyphs.get_mut("_corner").unwrap();
        for l in g.layers.values_mut() {
            l.elements = vec![crate::model::Element::outline("Part", crate::contour_ops::parse_path("M 0 80 L -40 -40 L 80 0").unwrap())];
        }
        let was = points(&result(&p, "A", "Regular"));
        act(&mut p, "A", "live_corner_part", "_corner 0.3").unwrap();
        for m in ["Thin", "Regular", "Black"] {
            assert_eq!(points(&result(&p, "A", m)), was + 2, "{m}");
        }
        let e = act(&mut p, "A", "live_corner_part", "A 0.3").unwrap_err();
        assert!(e.contains("open path"), "{e}");
    }

    /// Is a place of the filtered glyph filled?
    fn ink(p: &FontProject, m: &str, x: f64, y: f64) -> bool {
        let l = result(p, "A", m);
        let all: Vec<Contour> = l.all_contours().into_iter().cloned().collect();
        Rings::new(&polygons(&all)).has((x, y))
    }

    fn draw(p: &mut FontProject, name: &str, d: &dyn Fn(f32) -> String) {
        for (k, l) in p.glyphs.get_mut(name).unwrap().layers.values_mut().enumerate() {
            l.elements = vec![crate::model::Element::outline("Drawn", crate::contour_ops::parse_path(&d(k as f32 * 10.0)).unwrap())];
            (l.filters, l.bracket_layers, l.sigma_trajectories) = Default::default();
        }
    }

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> String {
        format!("M {x0} {y0} L {x1} {y0} L {x1} {y1} L {x0} {y1} Z ")
    }

    #[test]
    fn a_skin_fills_or_cuts_the_shape_and_stays_inside_it() {
        let mut p = seed_demo_project();
        draw(&mut p, "A", &|d| rect(0.0, 0.0, 400.0 + d, 400.0));
        draw(&mut p, "O", &|_| rect(10.0, 10.0, 60.0, 60.0));
        act(&mut p, "A", "live_skin", "O 4 4 50").unwrap();
        for m in ["Thin", "Black"] {
            assert_eq!(result(&p, "A", m).all_contours().len(), 17, "{m}");
            assert!(!ink(&p, m, 50.0, 50.0) && ink(&p, m, 2.0, 2.0) && ink(&p, m, 101.0, 200.0), "{m}");
        }
        act(&mut p, "A", "live_remove", "all").unwrap();
        act(&mut p, "A", "live_skin", "O 4 4 50 fill").unwrap();
        assert!(ink(&p, "Thin", 50.0, 50.0) && !ink(&p, "Thin", 2.0, 2.0));
        // Cut at a slanted edge, with no gap, so that edges of cells lie on those of the shape.
        for l in p.glyphs.get_mut("A").unwrap().layers.values_mut() {
            (l.filters, l.elements) = (Vec::new(), vec![crate::model::Element::outline("Drawn", crate::contour_ops::parse_path("M 0 0 L 400 0 L 0 400 Z").unwrap())]);
        }
        act(&mut p, "A", "live_skin", "O 5 5 20 fill").unwrap();
        assert!(ink(&p, "Thin", 40.0, 40.0) && ink(&p, "Thin", 200.0, 195.0) && !ink(&p, "Thin", 215.0, 215.0) && !ink(&p, "Thin", 80.0, 40.0));
        // The pattern is kept with its glyph's name.
        act(&mut p, "O", "rename", "tile").unwrap();
        assert!(line(&p.glyphs["A"].layers["Thin"].filters[0]).ends_with("fill tile"));
        for bad in ["A 2 2", "space 2 2", "tile 0 2", "tile 90 90", "nothing 2 2"] {
            assert!(act(&mut p, "A", "live_skin", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn glue_joins_parts_and_fills_the_corners_where_they_meet() {
        let mut p = seed_demo_project();
        // A stem and a bar across it.
        draw(&mut p, "A", &|d| rect(100.0, 0.0, 200.0 + d, 500.0) + &rect(0.0, 200.0, 400.0, 300.0));
        act(&mut p, "A", "live_glue", "40").unwrap();
        for m in ["Thin", "Black"] {
            let l = result(&p, "A", m);
            // Twelve corners, four of them now curves of two ends and two handles.
            assert_eq!((l.all_contours().len(), points(&l)), (1, 8 + 4 * 4), "{m}");
            assert!(ink(&p, m, 95.0, 305.0) && !ink(&p, m, 70.0, 330.0) && !ink(&p, m, 40.0, 340.0), "{m}");
        }
        // Side by side, 20 apart.
        draw(&mut p, "A", &|_| rect(0.0, 0.0, 100.0, 300.0) + &rect(120.0, 0.0, 220.0, 200.0));
        let e = act(&mut p, "A", "live_glue", "30").unwrap_err();
        assert!(e.contains("closer than the gap"), "{e}");
        act(&mut p, "A", "live_glue", "30 24").unwrap();
        let l = result(&p, "A", "Thin");
        assert_eq!(l.all_contours().len(), 1);
        assert!(ink(&p, "Thin", 110.0, 100.0) && ink(&p, "Thin", 104.0, 204.0) && !ink(&p, "Thin", 135.0, 235.0));
        assert_eq!(l.all_contours()[0].bounds().map(|b| [b.0.round(), b.1.round(), b.2.round(), b.3.round()]), Some([0.0, 0.0, 220.0, 300.0]));
        // One outline has its inner corner rounded only when all are wanted.
        draw(&mut p, "A", &|_| "M 0 0 L 300 0 L 300 100 L 100 100 L 100 300 L 0 300 Z".into());
        assert!(act(&mut p, "A", "live_glue", "30").is_err());
        act(&mut p, "A", "live_glue", "30 0 all").unwrap();
        assert!(ink(&p, "Thin", 104.0, 104.0) && !ink(&p, "Thin", 125.0, 125.0));
    }

    #[test]
    fn a_mesh_moves_the_shape_with_its_points() {
        let mut p = seed_demo_project();
        draw(&mut p, "A", &|d| rect(0.0, 0.0, 400.0 + d, 400.0));
        act(&mut p, "A", "live_mesh", "2 2").unwrap();
        let bounds = |p: &FontProject, m: &str| result(p, "A", m).all_contours()[0].bounds().unwrap();
        assert_eq!(bounds(&p, "Thin").3, 400.0);
        act(&mut p, "A", "live_mesh_move", "0 1.2 0 80").unwrap();
        // The middle of the top edge goes up by it, the corners stay.
        let top = |p: &FontProject, m: &str| result(p, "A", m).all_contours()[0].nodes.iter().filter(|n| n.is_on_curve()).map(|n| n.pt.y).fold(0.0, f32::max);
        assert!((top(&p, "Thin") - 480.0).abs() < 0.1, "{}", top(&p, "Thin"));
        assert!(ink(&p, "Black", 210.0, 460.0) && !ink(&p, "Black", 20.0, 440.0) && !ink(&p, "Black", 210.0, -10.0));
        act(&mut p, "A", "live_mesh_move", "0 0.0 -50 0 in=Black").unwrap();
        assert_eq!((bounds(&p, "Thin").0, bounds(&p, "Black").0), (0.0, -50.0));
        let l = &p.glyphs["A"].layers["Black"];
        let (cols, at) = mesh_points(&p, l, (None, 0)).unwrap();
        assert_eq!((cols, at.len(), at[0].1, at[7].0.y, at[7].1.y), (2, 9, Pt::new(-50.0, 0.0), 400.0, 480.0));
        for bad in ["0 3.0 1 1", "0 1.1 5", "4 0.0 1 1"] {
            assert!(act(&mut p, "A", "live_mesh_move", bad).is_err(), "{bad}");
        }
        assert!(act(&mut p, "A", "live_mesh", "9 1").is_err());
        act(&mut p, "A", "live_mesh", "1 1 1.1:30,0").unwrap();
        assert_eq!(p.glyphs["A"].layers["Thin"].filters.len(), 2);
    }

    #[test]
    fn every_filter_reads_back_from_its_text() {
        for t in ["corners 18 0.75", "inktrap 26 24 55 0.4", "brush 40 30 0.5", "skin a.part 2 true", "delta 0.1:10,-5 1.0:0,2.5", "weight 10 5", "slant -12", "roughen 40 6 1 counts=3,4,5", "envelope 80 -20", "wave 30 2", "perspective 1 2 3 4 5 6 7 8", "extrude 40 -40", "shadow 40 -40", "cornerpart _c 1.5 0.1 0.2", "pattern 8 6 10 cut period", "pattern 1 1 0 fill O", "glue 30 12 joins", "glue 5 0 all", "mesh 1 2 0,0 5,-3 0,0 1,1 2,2 3.5,3"] {
            assert_eq!(line(&parse(t).unwrap()), t);
        }
        for bad in ["sparkle 1", "mesh 9 9 0,0", "mesh 2 2 0,0", "pattern 1 1 0 x", "glue 1"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn filters_are_saved_in_project_and_source_files() {
        let mut p = seed_demo_project();
        act(&mut p, "A", "live_slant", "10").unwrap();
        act(&mut p, "A", "live_weight", "5 element=0").unwrap();
        let dir = std::env::temp_dir().join(format!("gf-effects-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.gforge");
        crate::project_io::save_project(&p, &file).unwrap();
        assert_eq!(crate::project_io::load_project(&file).unwrap().glyphs["A"], p.glyphs["A"]);
        for ext in ["designspace", "glyphs", "fontra"] {
            let file = dir.join(format!("a.{ext}"));
            crate::formats_io::save_source(&p, &p.default_master_name(), &file).unwrap_or_else(|e| panic!("{ext}: {e}"));
            let back = crate::formats_io::open_any(&file).unwrap_or_else(|e| panic!("{ext}: {e}"));
            let l = &back.glyphs["A"].layers[&back.default_master_name()];
            assert_eq!(l.filters.iter().map(line).collect::<Vec<_>>(), ["slant 10"], "{ext}");
            assert_eq!(l.elements[0].filters.iter().map(line).collect::<Vec<_>>(), ["weight 5 5"], "{ext}");
            let said = crate::formats_io::not_kept(&p, &file).join("; ");
            assert!(!said.contains("live filters"), "{ext}: {said}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blur_live_filter_parses_and_softens_outline() {
        let f = parse("blur 24 0.5").expect("parse blur");
        assert_eq!(line(&f), "blur 24 0.5");
        let f_default = parse("blur 18").expect("parse blur with default threshold");
        assert_eq!(line(&f_default), "blur 18 0.5");

        let sq = Contour {
            closed: true,
            nodes: vec![
                Node { pt: Pt::new(100.0, 100.0), kind: crate::model::NodeKind::Corner, selected: false, name: None },
                Node { pt: Pt::new(400.0, 100.0), kind: crate::model::NodeKind::Corner, selected: false, name: None },
                Node { pt: Pt::new(400.0, 400.0), kind: crate::model::NodeKind::Corner, selected: false, name: None },
                Node { pt: Pt::new(100.0, 400.0), kind: crate::model::NodeKind::Corner, selected: false, name: None },
            ],
        };
        let blurred = shaping::blur(vec![sq.clone()], 24.0, 0.5);
        assert!(!blurred.is_empty(), "blur must return closed contour(s)");
        assert!(blurred[0].closed);
        assert!(blurred[0].nodes.len() > sq.nodes.len(), "blurred outline should be smoothed with rounded corners");
        assert!(blurred[0].nodes.iter().all(|n| n.pt.x.is_finite() && n.pt.y.is_finite()));
        // Curves, not a chain of points; level edges stay where they are and corners are cut.
        let c = &blurred[0];
        assert!(c.nodes.len() < 60 && c.nodes.iter().any(|n| !n.is_on_curve()), "{} points", c.nodes.len());
        let b = crate::geometry::flatten_contour(c, 16).iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y)));
        assert!((b.0 - 100.0).abs() < 1.5 && (b.2 - 400.0).abs() < 1.5 && (b.1 - 100.0).abs() < 1.5 && (b.3 - 400.0).abs() < 1.5, "{b:?}");
        let (was, now) = (crate::geometry::signed_area(&sq), crate::geometry::signed_area(c));
        assert!(was * now > 0.0 && now.abs() < was.abs() - 400.0 && now.abs() > was.abs() * 0.95, "{was} {now}");
        // An open contour is left alone.
        let open = Contour { closed: false, ..sq.clone() };
        assert_eq!(shaping::blur(vec![sq.clone(), open.clone()], 24.0, 0.5).last(), Some(&open));
        // Zero radius is a clean no-op
        assert_eq!(shaping::blur(vec![sq.clone()], 0.0, 0.5), vec![sq]);
    }
}
