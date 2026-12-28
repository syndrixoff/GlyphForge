//! Pure-Rust binary TrueType (`.ttf`) and Variable Font (`-VF.ttf`) compiler for **GlyphForge**.
//!
//! Compiles any [`FontProject`] directly into spec-compliant, installable OpenType/TrueType
//! binaries with **zero external font-compiler dependencies**:
//! - Static `.ttf` (`compile_static_ttf`): `OS/2`, `cmap` (format 4 + 12), `glyf`, `head`,
//!   `hhea`, `hmtx`, `loca` (32-bit), `maxp` (1.0), `name` (UTF-16BE), `post` (2.0).
//! - Variable `-VF.ttf` (`compile_variable_ttf`): all static tables plus `fvar` (axes + named
//!   instances), `STAT` (1.2), and `gvar` (1.0 per-glyph point deltas + phantom advance-width
//!   deltas + intermediate **Sigma** non-linear residual regions!).
//! - Variable `-VF.otf` (`try_compile_variable_otf`): the same with cubic outlines in `CFF2`.

use std::collections::BTreeMap;

mod cff2;

use crate::model::{Contour, DesignAxis, ElementKind, FontMetrics, FontProject, Glyph, GlyphLayer, NodeKind, Pt};
use crate::variations::interpolate_glyph_at_weight;

// ============================================================================
// Binary Big-Endian Writer & OpenType Primitives
// ============================================================================

struct BinWriter {
    buf: Vec<u8>,
}

impl BinWriter {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn tag(&mut self, t: &str) {
        let b = t.as_bytes();
        for i in 0..4 {
            self.buf.push(*b.get(i).unwrap_or(&b' '));
        }
    }

    fn fixed(&mut self, v: f32) {
        self.i32((v * 65536.0).round() as i32);
    }

    fn f2dot14(&mut self, v: f32) {
        let clamped = v.clamp(-2.0, 1.999939);
        self.i16((clamped * 16384.0).round() as i16);
    }

    fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    fn pad4(&mut self) {
        while self.buf.len() % 4 != 0 {
            self.buf.push(0);
        }
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

fn calc_table_checksum(data: &[u8]) -> u32 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i] as u32;
        let b1 = *data.get(i + 1).unwrap_or(&0) as u32;
        let b2 = *data.get(i + 2).unwrap_or(&0) as u32;
        let b3 = *data.get(i + 3).unwrap_or(&0) as u32;
        let word = (b0 << 24) | (b1 << 16) | (b2 << 8) | b3;
        sum = sum.wrapping_add(word);
        i += 4;
    }
    sum
}

// ============================================================================
// TrueType Quadratic Contour Representation (Deterministic for gvar)
// ============================================================================

#[derive(Debug, Clone, Copy)]
struct TtPoint {
    x: i16,
    y: i16,
    on_curve: bool,
    /// The node of the contour it comes from; `NO_NODE` for points made on the way.
    node: u32,
}

const NO_NODE: u32 = u32::MAX;

#[derive(Debug, Clone)]
struct CompiledGlyph {
    name: String,
    unicode: Option<u32>,
    /// Further code points mapped to the same glyph.
    extra_unicodes: Vec<u32>,
    advance_width: u16,
    contours: Vec<Vec<TtPoint>>,
    /// Glyph index and offset of each part when the glyph is stored as a composite; `contours`
    /// still holds the whole outline.
    parts: Vec<(u16, i16, i16)>,
    /// Flags of the parts that a kept program was written for.
    part_flags: Vec<u16>,
    /// The points are laid out for the kept program of the glyph.
    kept: bool,
    /// For each contour its number in the drawing.
    sources: Vec<usize>,
    /// Holds points for the hint commands of the glyph.
    pinned: bool,
    /// Its shapes run into one another, which the font says.
    overlaps: bool,
}

impl CompiledGlyph {
    fn all_unicodes(&self) -> impl Iterator<Item = u32> + '_ {
        self.unicode.into_iter().chain(self.extra_unicodes.iter().copied())
    }

    fn total_points(&self) -> usize {
        self.contours.iter().map(|c| c.len()).sum()
    }

    fn flat_points(&self) -> Vec<TtPoint> {
        let mut out = Vec::with_capacity(self.total_points());
        for c in &self.contours {
            out.extend_from_slice(c);
        }
        out
    }

    fn bbox(&self) -> Option<(i16, i16, i16, i16)> {
        let mut x0 = i16::MAX;
        let mut y0 = i16::MAX;
        let mut x1 = i16::MIN;
        let mut y1 = i16::MIN;
        let mut any = false;
        for c in &self.contours {
            for p in c {
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
                any = true;
            }
        }
        if any {
            Some((x0, y0, x1, y1))
        } else {
            None
        }
    }

    fn lsb(&self) -> i16 {
        self.bbox().map(|b| b.0).unwrap_or(0)
    }

    /// The glyph as the auto-hinter sees it: same contours, same point order as `glyf`.
    fn hint_glyph(&self) -> crate::tt_hinter::HintGlyph {
        crate::tt_hinter::HintGlyph {
            unicodes: self.all_unicodes().collect(),
            contours: self
                .contours
                .iter()
                .map(|c| c.iter().map(|p| (p.x, p.y, p.on_curve)).collect())
                .collect(),
            manual: Vec::new(),
        }
    }
}

/// A layer (components already flattened) as the hinter sees it, for PostScript hints.
pub(crate) fn hint_outline(unicodes: Vec<u32>, layer: &GlyphLayer) -> crate::tt_hinter::HintGlyph {
    let mut g = layer_to_compiled_glyph("", None, layer, &PointPlan::default()).hint_glyph();
    g.unicodes = unicodes;
    g
}

/// Deterministic cubic-to-quadratic TrueType converter.
///
/// Every straight segment emits 1 on-curve point; every quadratic segment emits
/// `(off, on)`; every cubic segment becomes as many quadratic arcs as `splits` says for it.
/// Masters that share one split list get identical point counts, as `gvar` needs.
fn contour_to_tt_points(contour: &Contour, splits: &mut impl Iterator<Item = u8>) -> Vec<TtPoint> {
    let nodes = &contour.nodes;
    let n = nodes.len();
    if n == 0 {
        return Vec::new();
    }
    let Some(start_idx) = nodes.iter().position(|nd| nd.is_on_curve()) else {
        return Vec::new();
    };

    let mut pts = Vec::new();
    let push_pt = |pts: &mut Vec<TtPoint>, p: Pt, on: bool, node: usize| {
        pts.push(TtPoint {
            x: p.x.round().clamp(-crate::checks::MAX_COORD, crate::checks::MAX_COORD) as i16,
            y: p.y.round().clamp(-crate::checks::MAX_COORD, crate::checks::MAX_COORD) as i16,
            on_curve: on,
            node: node as u32,
        });
    };

    let mut cur_idx = start_idx;
    let mut visited = 0usize;
    let mut cur_pt = nodes[cur_idx].pt;
    push_pt(&mut pts, cur_pt, true, start_idx);

    while visited < n {
        let next1 = (cur_idx + 1) % n;
        let n1 = &nodes[next1];
        if n1.is_on_curve() {
            if next1 != start_idx {
                push_pt(&mut pts, n1.pt, true, next1);
            }
            cur_pt = n1.pt;
            cur_idx = next1;
            visited += 1;
        } else if n1.kind == NodeKind::OffCurveQuad {
            let next2 = (cur_idx + 2) % n;
            push_pt(&mut pts, n1.pt, false, next1);
            if nodes[next2].is_on_curve() {
                let p2 = nodes[next2].pt;
                if next2 != start_idx {
                    push_pt(&mut pts, p2, true, next2);
                }
                cur_pt = p2;
                cur_idx = next2;
                visited += 2;
            } else {
                // Two off-curve points in a row: TrueType implies the on-curve midpoint,
                // so only the control point is emitted and the walk continues from it.
                cur_pt = n1.pt.lerp(nodes[next2].pt, 0.5);
                cur_idx = next1;
                visited += 1;
            }
        } else {
            // Cubic segment: cur_pt (P0), n1 (C1), n2 (C2), n3 (P3)
            let next2 = (cur_idx + 2) % n;
            let next3 = (cur_idx + 3) % n;
            let p0 = cur_pt;
            let c1 = n1.pt;
            let c2 = nodes[next2].pt;
            let p3 = nodes[next3].pt;

            // Each part of the cubic becomes the quadratic with the closest control point.
            let parts = splits.next().unwrap_or(2).max(1) as usize;
            let at = |t: f32| {
                let (a, b, c) = (p0.lerp(c1, t), c1.lerp(c2, t), c2.lerp(p3, t));
                let (d, e) = (a.lerp(b, t), b.lerp(c, t));
                (d.lerp(e, t), e.sub(d).scale(3.0)) // point, derivative
            };
            let step = 1.0 / parts as f32;
            for k in 0..parts {
                let ((a, da), (b, db)) = (at(k as f32 * step), at((k + 1) as f32 * step));
                // (3 h0 + 3 h1 - a - b) / 4 with the part's own handles h0 and h1.
                let q = a.add(b).scale(0.5).add(da.sub(db).scale(step * 0.25));
                push_pt(&mut pts, q, false, NO_NODE as usize);
                if k + 1 < parts {
                    push_pt(&mut pts, b, true, NO_NODE as usize);
                } else if next3 != start_idx {
                    push_pt(&mut pts, p3, true, next3);
                }
            }
            cur_pt = p3;
            cur_idx = next3;
            visited += 3;
        }
    }

    pts
}

/// How the outlines of one glyph become TrueType points, shared by all masters exported
/// together so that their points correspond.
#[derive(Default)]
struct PointPlan {
    /// Quadratic arcs per cubic segment, in drawing order.
    splits: Vec<u8>,
    /// Points that need not be stored: on-curve points halfway between two control points.
    implied: Vec<bool>,
    /// Which point stands where, for a glyph with instructions of its own.
    order: Option<Vec<Vec<usize>>>,
    /// Contour and node of the points that hint commands need.
    pins: Vec<(usize, usize)>,
}

/// Quadratic arcs needed per cubic segment to stay within half a unit per 1000 of em.
fn cubic_splits(layer: &GlyphLayer, tolerance: f32) -> Vec<u8> {
    let mut out = Vec::new();
    for c in layer.all_contours().into_iter().filter(|c| c.closed) {
        let n = c.nodes.len();
        let Some(start) = c.nodes.iter().position(|nd| nd.is_on_curve()) else { continue };
        let mut i = 0;
        while i < n {
            let p = |k: usize| c.nodes[(start + i + k) % n].pt;
            if c.nodes[(start + i + 1) % n].kind == NodeKind::OffCurveCubic {
                // Distance between a cubic and its best quadratic: sqrt(3)/36 |p3 - 3 c2 + 3 c1 - p0|.
                let d = p(3).sub(p(0)).add(p(1).sub(p(2)).scale(3.0));
                let error = d.len() * 0.0481;
                out.push((error / tolerance).cbrt().ceil().clamp(1.0, 8.0) as u8);
                i += 3;
            } else {
                i += 1;
            }
        }
    }
    out
}

/// The same plan with every contour written out in full, also those with one or two points.
fn whole(plan: &PointPlan) -> PointPlan {
    PointPlan { splits: plan.splits.clone(), implied: Vec::new(), order: Some(Vec::new()), pins: Vec::new() }
}

/// Plan for the given masters of a glyph; `drop_implied` leaves out implied points.
fn point_plan(project: &FontProject, glyph: &Glyph, masters: &[&str], upm: f32, drop_implied: bool) -> PointPlan {
    let mut plan = PointPlan::default();
    let layers: Vec<GlyphLayer> = masters
        .iter()
        .filter_map(|m| glyph.layers.get(*m).map(|l| flatten_layer_components(project, l, m)))
        .collect();
    for (i, l) in layers.iter().enumerate() {
        let s = cubic_splits(l, upm / 2000.0);
        if i == 0 {
            plan.splits = s;
        } else if s.len() == plan.splits.len() {
            plan.splits.iter_mut().zip(s).for_each(|(a, b)| *a = (*a).max(b));
        }
    }
    if let (Some(l), false) = (layers.first(), glyph.tt_commands.is_empty()) {
        let contours: Vec<Contour> = l.all_contours().into_iter().cloned().collect();
        let list = crate::tt_commands::on_master(project, glyph, &l.master_name, &contours).list;
        plan.pins = list.iter().flat_map(|c| &c.points).map(|s| (s.contour, s.node)).collect();
    }
    // One master with implied points left out is a font without instructions.
    let code = glyph.instructions.as_ref().filter(|_| plan.pins.is_empty() && project.instructions.is_some() && (masters.len() > 1 || !drop_implied));
    if let Some(code) = code {
        let written = |l: &GlyphLayer| layer_to_compiled_glyph("", None, l, &whole(&plan)).hint_glyph().contours;
        let mut all: Vec<_> = layers.iter().map(written).collect();
        // The program was written for the default master, so that one tells whether it fits.
        let home = project.default_master_name();
        let first = glyph.layers.get(&home).filter(|_| !masters.contains(&home.as_str())).map(|l| flatten_layer_components(project, l, &home));
        all.splice(0..0, first.iter().map(written));
        plan.order = crate::tt_code::order(&code.shape, &all);
    }
    if drop_implied && plan.order.is_none() {
        for (i, l) in layers.iter().enumerate() {
            let g = layer_to_compiled_glyph("", None, l, &plan);
            let mask: Vec<bool> = g
                .contours
                .iter()
                .zip(&g.sources)
                .flat_map(|(c, &source)| {
                    let n = c.len();
                    let pins = &plan.pins;
                    // The first point stays, so every contour keeps an on-curve start.
                    (0..n).map(move |k| {
                        let (a, p, b) = (c[(k + n - 1) % n], c[k], c[(k + 1) % n]);
                        let half = |a: i16, p: i16, b: i16| (2 * p as i32 - a as i32 - b as i32).abs() <= 1;
                        k > 0 && !pins.contains(&(source, p.node as usize)) && p.on_curve && !a.on_curve && !b.on_curve && half(a.x, p.x, b.x) && half(a.y, p.y, b.y)
                    })
                })
                .collect();
            if i == 0 {
                plan.implied = mask;
            } else if mask.len() == plan.implied.len() {
                plan.implied.iter_mut().zip(mask).for_each(|(a, b)| *a &= b);
            }
        }
    }
    plan
}

/// Contours of a layer with visible **component** elements resolved against the project
/// (element `scale` then `offset` applied, nested components followed up to 8 levels).
pub(crate) fn resolved_layer_contours(
    project: &FontProject,
    layer: &GlyphLayer,
    master_name: &str,
    depth: usize,
) -> Vec<Contour> {
    let master_name = crate::smart::home(project, master_name);
    let mut out: Vec<Contour> = Vec::new();
    for el in layer.elements.iter().filter(|e| e.visible) {
        let start = out.len();
        out.extend(el.contours.iter().cloned());
        let is_ref = matches!(el.kind, ElementKind::Component | ElementKind::Reference);
        if let (true, Some(target)) = (is_ref && depth < 8, el.component_ref.as_ref()) {
            add_part(project, &mut out, el, target, master_name, depth);
        }
        if !el.filters.is_empty() {
            let own = out.split_off(start);
            out.extend(crate::effects::apply(project, &el.filters, own, master_name));
        }
    }
    crate::effects::apply(project, &layer.filters, out, master_name)
}

fn add_part(project: &FontProject, out: &mut Vec<Contour>, el: &crate::model::Element, target: &str, master_name: &str, depth: usize) {
        let Some(part) = project.glyphs.get(target) else { return };
        let between = if part.layers.contains_key(master_name) || project.masters.len() < 2 { None } else { crate::instances::shape_between(project, target, master_name) };
        let moved = if el.location.is_empty() { None } else { crate::instances::part_at(project, part, master_name, &el.location) };
        let Some(target_layer) = moved.as_ref().or_else(|| part.layers.get(master_name)).or(between.as_ref()).or_else(|| part.layers.values().next()) else {
            return;
        };
        let m = [el.scale.x, 0.0, 0.0, el.scale.y, el.offset.x, el.offset.y];
        for c in resolved_layer_contours(project, target_layer, master_name, depth + 1) {
            out.push(crate::importers::transform_contour(&c, &m));
        }
}

/// Does the outline differ from the contours that are drawn?
fn needs_flattening(layer: &GlyphLayer) -> bool {
    crate::effects::has_filters(layer) || layer.elements.iter().any(|e| {
        e.visible
            && e.component_ref.is_some()
            && matches!(e.kind, ElementKind::Component | ElementKind::Reference)
    })
}

/// A copy of `layer` in which component elements are replaced by their resolved outlines and
/// live filters are applied.
pub(crate) fn flatten_layer_components(
    project: &FontProject,
    layer: &GlyphLayer,
    master_name: &str,
) -> GlyphLayer {
    if !needs_flattening(layer) {
        return layer.clone();
    }
    let mut flat = layer.clone();
    if flat.hints.is_empty() {
        flat.hints = part_hints(project, layer, master_name, 0).unwrap_or_default();
    }
    flat.elements = vec![crate::model::Element::outline(
        "Flattened",
        resolved_layer_contours(project, layer, master_name, 0),
    )];
    flat.filters.clear();
    flat
}

/// The hints of the parts of a layer, moved along with them; `None` unless every part has some.
fn part_hints(project: &FontProject, layer: &GlyphLayer, master: &str, depth: usize) -> Option<Vec<crate::model::Hint>> {
    let master = crate::smart::home(project, master);
    let mut out = Vec::new();
    for e in layer.elements.iter().filter(|e| e.visible) {
        let name = match &e.component_ref {
            // A part placed elsewhere has its stems elsewhere.
            Some(n) if depth < 8 && e.location.is_empty() => n,
            None if e.contours.is_empty() => continue,
            _ => return None,
        };
        let g = project.glyphs.get(name)?;
        let part = g.layers.get(master).or_else(|| g.layers.values().next())?;
        let hints = if part.hints.is_empty() { part_hints(project, part, master, depth + 1)? } else { part.hints.clone() };
        for mut h in hints {
            let (k, d) = if h.is_vertical { (e.scale.x, e.offset.x) } else { (e.scale.y, e.offset.y) };
            h.transform(k, d);
            out.push(h);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The hints set by hand for a layer: its own, or those of its parts.
fn own_hints(project: &FontProject, layer: &GlyphLayer, master: &str) -> Vec<crate::model::Hint> {
    if layer.hints.is_empty() { part_hints(project, layer, master, 0).unwrap_or_default() } else { layer.hints.clone() }
}

/// The compiled glyphs as the hinter sees them, with the hints set by hand.
fn hinter_outlines(project: &FontProject, glyphs: &[CompiledGlyph], master: &str, upm: f32) -> Vec<crate::tt_hinter::HintGlyph> {
    let mut outlines: Vec<crate::tt_hinter::HintGlyph> = glyphs.iter().map(|g| g.hint_glyph()).collect();
    for (o, g) in outlines.iter_mut().zip(glyphs).filter(|(o, _)| !o.contours.is_empty()) {
        if let Some(l) = project.glyphs.get(&g.name).and_then(|g| g.layers.get(master).or_else(|| g.layers.values().next())) {
            o.manual = crate::hints::live(&own_hints(project, l, master), &o.contours, upm);
        }
    }
    outlines
}

/// The program of a glyph, right in every one of `others` too.
fn glyph_program(o: &crate::tt_hinter::HintGlyph, hints: &crate::tt_hinter::FontHints, others: &[crate::tt_hinter::OtherMaster]) -> crate::tt_hinter::GlyphProgram {
    if o.manual.is_empty() {
        crate::tt_hinter::hint_glyph(&o.contours, hints, others)
    } else {
        crate::tt_hinter::hint_glyph_by_hand(&o.contours, hints, &o.manual, others)
    }
}

/// What the programs of a variable font are made from.
struct VariableValues {
    outlines: Vec<crate::tt_hinter::HintGlyph>,
    hints: crate::tt_hinter::FontHints,
    /// The height of every point of every glyph, by master.
    heights: Vec<Vec<Option<Vec<i16>>>>,
    /// Control values of the default master, of the full masters and of all masters.
    base: Vec<i16>,
    full: Vec<Vec<i16>>,
    cvts: Vec<Vec<i16>>,
}

fn variable_values(project: &FontProject, model: &VariationModel, glyphs: &[CompiledGlyph], upm: f32) -> VariableValues {
    let home = &model.default_master;
    let outlines = hinter_outlines(project, glyphs, home, upm);
    let hints = crate::hints::measure(project, home, &outlines);
    let heights: Vec<Vec<Option<Vec<i16>>>> = model
        .masters
        .iter()
        .map(|m| {
            let of = |cg: &CompiledGlyph| {
                let g = project.glyphs.get(&cg.name).filter(|_| !cg.contours.is_empty())?;
                let (def, l) = (g.layers.get(home)?, g.layers.get(&m.name)?);
                let there = crate::effects::compatible(project, def, l).then(|| project_glyph_to_compiled(project, g, l, &m.name, &variable_plan(project, model, g)))?;
                Some(there.flat_points().iter().map(|p| p.y).collect::<Vec<i16>>()).filter(|ys| ys.len() == cg.total_points())
            };
            glyphs.iter().map(of).collect()
        })
        .collect();

    // Partial masters hold too few glyphs to measure: they get what the full ones give there.
    let wide = model.font_wide(project);
    let base: Vec<i16> = crate::tt_hinter::encode_cvt(&hints).chunks(2).map(|b| i16::from_be_bytes([b[0], b[1]])).collect();
    let full: Vec<Vec<i16>> = wide
        .masters
        .iter()
        .map(|m| {
            let at = model.masters.iter().position(|o| o.name == m.name).unwrap_or(0);
            let mut cvt = crate::tt_hinter::cvt_elsewhere(&outlines, &hints, &heights[at]);
            // What was set by hand in both masters is taken as it is.
            if let (Some(a), Some(b)) = (project.hinting.get(home), project.hinting.get(&m.name)) {
                if !a.zones.is_empty() && a.zones.iter().map(|z| z.top).eq(b.zones.iter().map(|z| z.top)) {
                    b.zones.iter().enumerate().for_each(|(i, z)| (cvt[2 * i], cvt[2 * i + 1]) = (z.flat, z.shoot));
                }
                if a.std_h > 0 && b.std_h > 0 {
                    cvt[hints.stem_cvt() as usize] = b.std_h;
                }
            }
            if hints.upright > 0 {
                cvt[hints.stem_cvt() as usize + 1] = crate::hints::font_hints(project, &m.name).upright;
            }
            cvt
        })
        .collect();
    let diffs: Vec<Vec<f32>> = (0..base.len()).map(|i| full.iter().map(|c| (c[i] as i32 - base[i] as i32) as f32).collect()).collect();
    let cvts: Vec<Vec<i16>> = model
        .masters
        .iter()
        .map(|m| base.iter().zip(&diffs).map(|(b, d)| (*b as f32 + wide.value_at(d, &m.loc)).round().clamp(-16000.0, 16000.0) as i16).collect())
        .collect();
    VariableValues { outlines, hints, heights, base, full, cvts }
}

/// Glyph programs for a variable font, and the control values of every full master.
fn hint_variable(project: &FontProject, model: &VariationModel, glyphs: &[CompiledGlyph], upm: f32) -> (Vec<crate::tt_hinter::GlyphProgram>, crate::tt_hinter::FontHints, Vec<Vec<i16>>) {
    let VariableValues { outlines, hints, heights, base, full, cvts } = variable_values(project, model, glyphs, upm);
    let mut programs: Vec<_> = outlines
        .iter()
        .enumerate()
        .map(|(g, o)| {
            let others: Vec<_> = heights.iter().zip(&cvts).filter_map(|(h, cvt)| Some(crate::tt_hinter::OtherMaster { ys: h[g].clone()?, cvt })).collect();
            glyph_program(o, &hints, &others)
        })
        .collect();
    let there: Vec<(&str, &[i16])> = model.masters.iter().zip(&cvts).map(|(m, c)| (m.name.as_str(), c.as_slice())).collect();
    run_commands(project, &model.default_master, glyphs, (Some(model), &there), &base, &crate::tt_commands::Values::automatic(&hints), &mut programs);

    (programs, hints, full)
}

/// `cvar`: how the control values vary. `full` has them for every master of `wide`.
fn encode_cvar(wide: &VariationModel, base: &[i16], full: &[Vec<i16>]) -> Option<Vec<u8>> {
    let diffs = (0..base.len()).map(|i| full.iter().map(|c| c.get(i).map_or(0.0, |v| (*v as i32 - base[i] as i32) as f32)).collect::<Vec<f32>>());
    let rows: Vec<Vec<i16>> = diffs.map(|d| wide.deltas(&d)).collect();
    let tuples: Vec<(&Support, Vec<u8>)> = wide
        .masters
        .iter()
        .enumerate()
        .map(|(m, vm)| (&vm.support, rows.iter().map(|r| r[m]).collect::<Vec<i16>>()))
        .filter(|(_, d)| d.iter().any(|v| *v != 0))
        .map(|(s, d)| (s, [vec![0], pack_deltas(&d)].concat())) // 0: for all control values
        .collect();
    (!tuples.is_empty()).then(|| {
        let mut w = BinWriter::new();
        w.u16(1); // version 1.0
        w.u16(0);
        w.bytes(&tuple_variations(&tuples, 4));
        w.finish()
    })
}

/// What a hinted font holds besides `glyf`.
struct HintTables {
    programs: Vec<crate::tt_hinter::GlyphProgram>,
    limits: crate::tt_hinter::HintLimits,
    defined: u16,
    tables: Vec<(&'static str, Vec<u8>)>,
    flags: u16,
}

/// Programs of the glyphs that are hinted by commands, in place of those they have. `others`
/// names further masters with their control values.
fn run_commands(project: &FontProject, master: &str, glyphs: &[CompiledGlyph], others: (Option<&VariationModel>, &[(&str, &[i16])]), cvt: &[i16], values: &crate::tt_commands::Values, programs: &mut [crate::tt_hinter::GlyphProgram]) {
    for (cg, program) in glyphs.iter().zip(programs).filter(|(g, _)| g.pinned) {
        let (p, _) = command_program(project, master, cg, others, cvt, values);
        if !p.code.is_empty() {
            *program = p;
        }
    }
}

fn command_program(project: &FontProject, master: &str, cg: &CompiledGlyph, others: (Option<&VariationModel>, &[(&str, &[i16])]), cvt: &[i16], values: &crate::tt_commands::Values) -> (crate::tt_hinter::GlyphProgram, Vec<(usize, String)>) {
    let Some((g, l)) = project.glyphs.get(&cg.name).and_then(|g| Some((g, g.layers.get(master)?))) else { return Default::default() };
    let list = crate::tt_commands::on_master(project, g, master, &resolved_layer_contours(project, l, master, 0)).list;
    let points = |g: &CompiledGlyph| g.flat_points().iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
    let mut places: Vec<crate::tt_commands::Place> = vec![(points(cg), cvt)];
    if let Some(model) = others.0 {
        for &(name, cvt) in others.1 {
            places.extend(elsewhere(project, model, g, cg, name).map(|c| (points(&c), cvt)));
        }
    }
    let numbers = node_numbers(cg);
    crate::tt_commands::compile(&list, &|s| numbers.get(&(s.contour, s.node)).copied(), &places, values)
}

/// A glyph of a variable font as another master has it, where that has the same points.
fn elsewhere(project: &FontProject, model: &VariationModel, g: &Glyph, cg: &CompiledGlyph, master: &str) -> Option<CompiledGlyph> {
    let (def, l) = (g.layers.get(&model.default_master)?, g.layers.get(master)?);
    let there = crate::effects::compatible(project, def, l).then(|| project_glyph_to_compiled(project, g, l, master, &variable_plan(project, model, g)))?;
    (there.total_points() == cg.total_points()).then_some(there)
}

/// The number of the point that each node became, by contour and node.
fn node_numbers(g: &CompiledGlyph) -> BTreeMap<(usize, usize), u16> {
    let nodes = g.contours.iter().zip(&g.sources).flat_map(|(c, s)| c.iter().map(|p| (*s, p.node as usize)));
    nodes.enumerate().filter(|(_, n)| n.1 != NO_NODE as usize).map(|(i, n)| (n, i.min(0xFFFF) as u16)).collect()
}

/// The control values an automatically hinted font has: hints of the default master, and the
/// values of every master of a variable font.
type CommandValues = std::rc::Rc<(crate::tt_hinter::FontHints, Vec<(String, Vec<i16>)>)>;

/// They depend on every glyph, so they are kept until an outline changes.
fn command_values(project: &FontProject, home: &str, model: Option<&VariationModel>) -> CommandValues {
    thread_local!(static KEPT: std::cell::RefCell<Option<(u64, CommandValues)>> = const { std::cell::RefCell::new(None) });
    let key = values_key(project);
    if let Some(v) = KEPT.with_borrow(|k| k.as_ref().filter(|k| k.0 == key).map(|k| k.1.clone())) {
        return v;
    }
    let hints = crate::hints::font_hints(project, home);
    let there = model.map_or(Vec::new(), |model| {
        let glyphs = collect_compiled_glyphs(project, home, PointUse::Variable(model));
        let v = variable_values(project, model, &glyphs, hints.upm as f32);
        model.masters.iter().map(|m| m.name.clone()).zip(v.cvts).collect()
    });
    let v = CommandValues::new((hints, there));
    KEPT.set(Some((key, v.clone())));
    v
}

/// Changes with everything the control values are measured from.
fn values_key(project: &FontProject) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let pt = |h: &mut std::collections::hash_map::DefaultHasher, p: Pt| (p.x.to_bits(), p.y.to_bits()).hash(h);
    format!("{:?}{:?}{:?}{:?}", project.masters, project.axes, project.axis_maps, project.hinting).hash(&mut h);
    project.glyphs.values().any(|g| g.tt_commands.list.iter().any(|c| c.across)).hash(&mut h);
    for (name, g) in &project.glyphs {
        (name, g.unicode, &g.extra_unicodes).hash(&mut h);
        for (m, l) in &g.layers {
            m.hash(&mut h);
            l.hints.iter().for_each(|x| format!("{:?}", x).hash(&mut h));
            l.filters.iter().for_each(|x| format!("{:?}", x).hash(&mut h));
            for e in l.elements.iter().filter(|e| e.visible) {
                e.component_ref.hash(&mut h);
                (pt(&mut h, e.offset), pt(&mut h, e.scale));
                e.filters.iter().for_each(|x| format!("{:?}", x).hash(&mut h));
                e.location.iter().for_each(|(t, v)| (t, v.to_bits()).hash(&mut h));
                for c in &e.contours {
                    (c.closed, c.nodes.len()).hash(&mut h);
                    c.nodes.iter().for_each(|n| (pt(&mut h, n.pt), std::mem::discriminant(&n.kind).hash(&mut h)).1);
                }
            }
        }
    }
    h.finish()
}

/// Remarks on the hint commands of a glyph, by their number.
pub(crate) fn command_notes(project: &FontProject, name: &str) -> Vec<(usize, String)> {
    let Some(g) = project.glyphs.get(name).filter(|g| !g.tt_commands.is_empty()) else { return Vec::new() };
    let home = project.default_master_name();
    let model = build_variation_model(project).ok();
    let usage = model.as_ref().map_or(PointUse::Hinted, PointUse::Variable);
    let Some(cg) = compile_glyph(project, &home, g, &usage) else { return Vec::new() };
    let (cvt, values, all) = match &project.instructions {
        Some(f) => {
            let upm = project.masters.iter().find(|m| m.name == home).map_or(1000.0, |m| m.metrics.upm);
            let cvt = f.cvt_in(&home).to_vec();
            let values = crate::tt_commands::Values::listed(&cvt, upm as i32);
            (cvt, values, model.as_ref().map_or(Vec::new(), |m| own_values(project, m, f)))
        }
        None => {
            let v = command_values(project, &home, model.as_ref());
            let cvt = crate::tt_hinter::encode_cvt(&v.0).chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]])).collect();
            (cvt, crate::tt_commands::Values::automatic(&v.0), v.1.clone())
        }
    };
    let there: Vec<(&str, &[i16])> = all.iter().map(|(n, c)| (n.as_str(), c.as_slice())).collect();
    command_program(project, &home, &cg, (model.as_ref(), &there), &cvt, &values).1
}

/// Control values of the full masters of a font with instructions of its own.
fn own_values(project: &FontProject, model: &VariationModel, f: &crate::tt_code::FontCode) -> Vec<(String, Vec<i16>)> {
    let full = |name: &str| project.masters.iter().any(|m| m.name == name && !m.partial);
    model.masters.iter().filter(|m| full(&m.name)).map(|m| (m.name.clone(), f.cvt_in(&m.name).to_vec())).collect()
}

/// The automatic hints of glyphs as commands, and how many edges had no point to hold on to.
pub(crate) fn automatic_commands<'a>(project: &'a FontProject, both: bool) -> impl Fn(&str) -> Option<(Vec<crate::tt_commands::Command>, usize)> + 'a {
    let home = project.default_master_name();
    let model = build_variation_model(project).ok();
    let hints = crate::hints::font_hints(project, &home);
    move |name| commands_from(project, name, both, &home, model.as_ref(), &hints)
}

fn commands_from(project: &FontProject, name: &str, both: bool, home: &str, model: Option<&VariationModel>, hints: &crate::tt_hinter::FontHints) -> Option<(Vec<crate::tt_commands::Command>, usize)> {
    let g = &Glyph { tt_commands: Default::default(), ..project.glyphs.get(name)?.clone() };
    let l = g.layers.get(home)?;
    // Every point is written out, so that each edge finds one.
    let cg = compile_glyph(project, home, g, &PointUse::Hinted)?;
    let mut o = cg.hint_glyph();
    o.manual = crate::hints::live(&own_hints(project, l, home), &o.contours, hints.upm as f32);
    let numbers: BTreeMap<u16, (usize, usize)> = node_numbers(&cg).into_iter().map(|(n, i)| (i, n)).collect();
    let nodes = crate::tt_commands::outline(project, g, home)?;
    let spot = |i: u16| numbers.get(&i).and_then(|&(contour, node)| Some(crate::tt_commands::Spot { contour, node, at: nodes.get(contour)?.get(node)?.0 }));
    let place = |c: &[Vec<(Pt, u8)>], fallback: &CompiledGlyph| -> Vec<(i16, i16)> {
        let at = |(i, p): (usize, (i16, i16))| numbers.get(&(i as u16)).and_then(|n| c.get(n.0)?.get(n.1)).map_or(p, |q| (q.0.x.round() as i16, q.0.y.round() as i16));
        fallback.flat_points().iter().map(|p| (p.x, p.y)).enumerate().map(at).collect()
    };
    let others: Vec<Vec<(i16, i16)>> = model
        .iter()
        .flat_map(|m| &m.masters)
        .filter(|m| g.layers.get(&m.name).is_some_and(|o| crate::effects::compatible(project, l, o)))
        .filter_map(|m| crate::tt_commands::outline(project, g, &m.name))
        .map(|c| place(&c, &cg))
        .collect();
    Some(crate::tt_commands::from_automatic(&o, hints, &others, &spot, both))
}

/// The instructions the project has itself, with the control values of `master`. A program made
/// for another outline is left out.
fn own_instructions(project: &FontProject, master: &str, glyphs: &mut [CompiledGlyph], model: Option<&VariationModel>) -> Option<HintTables> {
    let font = project.instructions.as_ref()?;
    let names: Vec<String> = glyphs.iter().map(|g| g.name.clone()).collect();
    let program = |g: &mut CompiledGlyph| {
        let code = project.glyphs.get(&g.name).and_then(|g| g.instructions.as_ref())?;
        if g.parts.is_empty() {
            return g.kept.then(|| code.code.clone());
        }
        let parts: Vec<&str> = g.parts.iter().map(|p| names[p.0 as usize].as_str()).collect();
        g.part_flags = crate::tt_code::part_flags(&code.shape, &parts)?;
        Some(code.code.clone())
    };
    let mut programs: Vec<_> = glyphs.iter_mut().map(|g| crate::tt_hinter::GlyphProgram { code: program(g).unwrap_or_default(), max_stack: 0 }).collect();
    if glyphs.iter().any(|g| g.pinned) {
        let upm = project.masters.iter().find(|m| m.name == master).or_else(|| project.masters.first()).map_or(1000.0, |m| m.metrics.upm);
        let all = model.map_or(Vec::new(), |m| own_values(project, m, font));
        let there: Vec<(&str, &[i16])> = all.iter().map(|(n, c)| (n.as_str(), c.as_slice())).collect();
        let cvt = font.cvt_in(master);
        run_commands(project, master, glyphs, (model, &there), cvt, &crate::tt_commands::Values::listed(cvt, upm as i32), &mut programs);
    }
    let l = &font.limits;
    let longest = programs.iter().map(|p| p.code.len()).chain([font.fpgm.len(), font.prep.len()]).max().unwrap_or(0);
    let limits = crate::tt_hinter::HintLimits {
        max_zones: l.zones,
        max_twilight_points: l.twilight,
        max_storage: l.storage,
        max_function_defs: l.functions,
        max_stack_elements: programs.iter().map(|p| p.max_stack).max().unwrap_or(0).max(l.stack),
        max_size_of_instructions: longest.min(u16::MAX as usize) as u16,
    };
    let cvt = font.cvt_in(master).iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut tables: Vec<(&'static str, Vec<u8>)> = vec![("cvt ", cvt), ("fpgm", font.fpgm.clone()), ("gasp", font.gasp.clone()), ("prep", font.prep.clone())];
    tables.retain(|t| !t.1.is_empty());
    Some(HintTables { programs, limits, defined: l.defined, tables, flags: 0x0003 | font.flags & 0x001C })
}

/// Tables around automatic glyph programs. Composites carry none: their parts are hinted.
fn automatic_tables(glyphs: &[CompiledGlyph], mut programs: Vec<crate::tt_hinter::GlyphProgram>, hints: &crate::tt_hinter::FontHints) -> HintTables {
    programs.iter_mut().zip(glyphs).filter(|(_, g)| !g.parts.is_empty()).for_each(|(p, _)| *p = Default::default());
    let tables = vec![
        ("cvt ", crate::tt_hinter::encode_cvt(hints)),
        ("fpgm", crate::tt_hinter::encode_fpgm()),
        ("gasp", crate::tt_hinter::encode_gasp()),
        ("prep", crate::tt_hinter::encode_prep(hints)),
    ];
    HintTables { limits: hints.limits(&programs), programs, defined: 0, tables, flags: 0x000B }
}

fn code_shape(g: &CompiledGlyph, glyphs: &[CompiledGlyph]) -> String {
    if g.parts.is_empty() {
        crate::tt_code::shape_of(&g.hint_glyph().contours)
    } else {
        let flags = |i: usize| g.part_flags.get(i).copied().unwrap_or(0x0004);
        crate::tt_code::shape_of_parts(g.parts.iter().enumerate().map(|(i, p)| (glyphs[p.0 as usize].name.as_str(), flags(i))))
    }
}

/// The automatic instructions, as they would be exported, ready to be edited.
pub(crate) fn automatic_code(project: &FontProject) -> (crate::tt_code::FontCode, BTreeMap<String, crate::tt_code::GlyphCode>) {
    let bare = FontProject { instructions: None, undo_stack: Vec::new(), redo_stack: Vec::new(), ..project.clone() };
    let home = bare.default_master_name();
    let mut masters = BTreeMap::new();
    let (glyphs, t) = if let Ok(model) = build_variation_model(&bare) {
        let glyphs = collect_compiled_glyphs(&bare, &home, PointUse::Variable(&model));
        let upm = bare.masters.iter().find(|m| m.name == home).map_or(1000.0, |m| m.metrics.upm);
        let (programs, hints, full) = hint_variable(&bare, &model, &glyphs, upm);
        masters = model.font_wide(&bare).masters.iter().map(|m| m.name.clone()).zip(full).collect();
        let t = automatic_tables(&glyphs, programs, &hints);
        (glyphs, t)
    } else {
        let glyphs = collect_compiled_glyphs(&bare, &home, PointUse::Hinted);
        let t = automatic_static(&bare, &home, &glyphs);
        (glyphs, t)
    };
    let table = |tag: &str| t.tables.iter().find(|x| x.0 == tag).map_or(Vec::new(), |x| x.1.clone());
    let cvt: Vec<i16> = table("cvt ").chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]])).collect();
    masters.retain(|_, m| *m != cvt);
    let code = glyphs.iter().zip(&t.programs).filter(|(_, p)| !p.code.is_empty()).map(|(g, p)| (g.name.clone(), crate::tt_code::GlyphCode { code: p.code.clone(), shape: code_shape(g, &glyphs) })).collect();
    (crate::tt_code::FontCode { fpgm: table("fpgm"), prep: table("prep"), gasp: table("gasp"), cvt, masters, limits: t.limits.into(), flags: 0x0008 }, code)
}

/// Zones and standard stem are measured from this master; every program numbers the points as
/// `glyf` stores them.
fn automatic_static(project: &FontProject, master: &str, glyphs: &[CompiledGlyph]) -> HintTables {
    let upm = project.masters.iter().find(|m| m.name == master).or_else(|| project.masters.first()).map_or(1000.0, |m| m.metrics.upm);
    let outlines = hinter_outlines(project, glyphs, master, upm);
    let hints = crate::hints::measure(project, master, &outlines);
    let mut programs: Vec<_> = outlines.iter().map(|o| glyph_program(o, &hints, &[])).collect();
    static_commands(project, master, glyphs, &hints, &mut programs);
    automatic_tables(glyphs, programs, &hints)
}

/// Hint commands in an automatically hinted font of one master.
fn static_commands(project: &FontProject, master: &str, glyphs: &[CompiledGlyph], hints: &crate::tt_hinter::FontHints, programs: &mut [crate::tt_hinter::GlyphProgram]) {
    let cvt: Vec<i16> = crate::tt_hinter::encode_cvt(hints).chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]])).collect();
    run_commands(project, master, glyphs, (None, &[]), &cvt, &crate::tt_commands::Values::automatic(hints), programs);
}

/// A glyph with everything it is composed of, itself first, as a hinted font of `master` has them.
fn compiled_family(project: &FontProject, master: &str, glyph: &Glyph) -> Vec<CompiledGlyph> {
    let name = &glyph.name;
    let mut names = vec![name.clone()];
    let mut at = 0;
    while at < names.len() && names.len() < 256 {
        let layer = project.glyphs.get(&names[at]).and_then(|g| g.layers.get(master));
        for part in layer.into_iter().flat_map(|l| &l.elements).filter_map(|e| e.component_ref.as_ref()) {
            if !names.contains(part) {
                names.push(part.clone());
            }
        }
        at += 1;
    }
    let mut glyphs: Vec<CompiledGlyph> = names.iter().filter_map(|n| compile_glyph(project, master, if n == name { glyph } else { project.glyphs.get(n)? }, &PointUse::Hinted)).collect();
    if glyphs.first().is_some_and(|g| g.name != *name) {
        return Vec::new();
    }
    find_composites(project, master, &mut glyphs, None);
    glyphs
}

/// The layout of the points that a program for the present outline counts by.
pub(crate) fn instruction_shape(project: &FontProject, name: &str) -> Option<String> {
    let bare = Glyph { instructions: None, tt_commands: Default::default(), ..project.glyphs.get(name)?.clone() };
    let home = project.default_master_name();
    let family = compiled_family(project, &home, &bare);
    let g = family.first()?;
    if !g.parts.is_empty() || project.masters.len() < 2 {
        return Some(code_shape(g, &family));
    }
    // In a variable font only points implied in every master are left out.
    let Ok(model) = build_variation_model(project) else { return Some(code_shape(g, &family)) };
    let g = compile_glyph(project, &home, &bare, &PointUse::Variable(&model))?;
    Some(code_shape(&g, &family))
}

/// One glyph of a hinted font for the interpreter. `auto` has the measures for automatic
/// programs, for a project without instructions of its own.
pub(crate) fn hinted_piece(project: &FontProject, master: &str, name: &str, auto: Option<&crate::tt_hinter::FontHints>) -> Option<crate::tt_interp::Glyph> {
    let project = &*crate::instances::outline_view(project, master);
    let mut glyphs = compiled_family(project, master, project.glyphs.get(name)?);
    let programs = match (own_instructions(project, master, &mut glyphs, None), auto) {
        (Some(t), _) => t.programs,
        (None, Some(h)) => {
            let outlines = hinter_outlines(project, &glyphs, master, h.upm as f32);
            let mut programs: Vec<_> = outlines.iter().zip(&glyphs).map(|(o, g)| if g.parts.is_empty() { glyph_program(o, h, &[]) } else { Default::default() }).collect();
            static_commands(project, master, &glyphs, h, &mut programs);
            programs
        }
        _ => vec![Default::default(); glyphs.len()],
    };
    fn piece(glyphs: &[CompiledGlyph], programs: &[crate::tt_hinter::GlyphProgram], i: usize, depth: u32) -> crate::tt_interp::Glyph {
        let g = &glyphs[i];
        let part = |(k, p): (usize, &(u16, i16, i16))| (piece(glyphs, programs, p.0 as usize, depth + 1), p.1, p.2, g.part_flags.get(k).copied().unwrap_or(0x0004));
        crate::tt_interp::Glyph {
            contours: if g.parts.is_empty() { g.hint_glyph().contours } else { Vec::new() },
            advance: g.advance_width as i32,
            code: programs[i].code.clone(),
            parts: if depth < 8 { g.parts.iter().enumerate().map(part).collect() } else { Vec::new() },
        }
    }
    (!glyphs.is_empty()).then(|| piece(&glyphs, &programs, 0, 0))
}

/// Tuple variation count, data offset, headers and data, as in `gvar` and `cvar`. The offset
/// counts from `before` bytes ahead of this.
fn tuple_variations(tuples: &[(&Support, Vec<u8>)], before: usize) -> Vec<u8> {
    let mut headers = BinWriter::new();
    for (support, data) in tuples {
        headers.u16(data.len() as u16);
        let mut index: u16 = 0x8000 | 0x2000; // EMBEDDED_PEAK_TUPLE | PRIVATE_POINT_NUMBERS
        // A region that is not the plain "0 to peak" tent needs explicit start and end.
        let intermediate = support.iter().any(|&(lo, peak, hi)| peak != 0.0 && (lo != peak.min(0.0) || hi != peak.max(0.0)));
        if intermediate {
            index |= 0x4000; // INTERMEDIATE_REGION
        }
        headers.u16(index);
        support.iter().for_each(|s| headers.f2dot14(s.1));
        if intermediate {
            support.iter().for_each(|s| headers.f2dot14(if s.1 == 0.0 { 0.0 } else { s.0 }));
            support.iter().for_each(|s| headers.f2dot14(if s.1 == 0.0 { 0.0 } else { s.2 }));
        }
    }
    let headers = headers.finish();
    let mut out = BinWriter::new();
    out.u16(tuples.len() as u16); // no shared point numbers
    out.u16((before + 4 + headers.len()) as u16);
    out.bytes(&headers);
    tuples.iter().for_each(|t| out.bytes(&t.1));
    out.finish()
}

fn project_glyph_to_compiled(
    project: &FontProject,
    glyph: &Glyph,
    layer: &GlyphLayer,
    master_name: &str,
    plan: &PointPlan,
) -> CompiledGlyph {
    let mut cg = if needs_flattening(layer) {
        let flat = flatten_layer_components(project, layer, master_name);
        layer_to_compiled_glyph(&glyph.name, glyph.unicode, &flat, plan)
    } else {
        layer_to_compiled_glyph(&glyph.name, glyph.unicode, layer, plan)
    };
    cg.extra_unicodes = glyph.extra_unicodes.clone();
    // Some sources give `space` no code point.
    if cg.name == "space" && cg.unicode.is_none() && !project.glyphs.values().any(|g| g.all_unicodes().contains(&0x20)) {
        cg.unicode = Some(0x20);
    }
    cg
}

fn layer_to_compiled_glyph(name: &str, unicode: Option<u32>, layer: &GlyphLayer, plan: &PointPlan) -> CompiledGlyph {
    let mut contours = Vec::new();
    let mut splits = plan.splits.iter().copied();
    let mut implied = plan.implied.iter().copied();
    let mut sources = Vec::new();
    for (source, c) in layer.all_contours().into_iter().enumerate() {
        if !c.closed {
            continue; // open paths have no fill
        }
        let mut pts = contour_to_tt_points(c, &mut splits);
        if let Some(order) = &plan.order {
            sources.push(source);
            contours.push(order.get(contours.len()).map_or_else(|| pts.clone(), |o| o.iter().filter_map(|i| pts.get(*i).copied()).collect()));
        } else if pts.len() >= 3 {
            sources.push(source);
            pts.retain(|_| !implied.next().unwrap_or(false));
            contours.push(pts);
        }
    }
    CompiledGlyph {
        name: name.to_string(),
        unicode,
        extra_unicodes: Vec::new(),
        advance_width: layer.advance_width.round().clamp(0.0, crate::checks::MAX_WIDTH) as u16,
        contours,
        parts: Vec::new(),
        part_flags: Vec::new(),
        kept: plan.order.is_some(),
        sources,
        pinned: !plan.pins.is_empty(),
        overlaps: false,
    }
}

fn make_notdef_glyph(upm: f32) -> CompiledGlyph {
    // Clean hollow box .notdef (outer CW, inner CCW), drawn for UPM 2048 and scaled.
    let k = upm / 2048.0;
    let pt = |x: f32, y: f32| TtPoint {
        x: (x * k).round() as i16,
        y: (y * k).round() as i16,
        on_curve: true,
        node: NO_NODE,
    };
    let outer = vec![pt(120.0, 0.0), pt(120.0, 1440.0), pt(960.0, 1440.0), pt(960.0, 0.0)];
    let inner = vec![pt(240.0, 120.0), pt(840.0, 120.0), pt(840.0, 1320.0), pt(240.0, 1320.0)];
    CompiledGlyph {
        name: ".notdef".into(),
        unicode: None,
        extra_unicodes: Vec::new(),
        advance_width: (1080.0 * k).round() as u16,
        contours: vec![outer, inner],
        parts: Vec::new(),
        part_flags: Vec::new(),
        kept: false,
        sources: Vec::new(),
        pinned: false,
        overlaps: false,
    }
}

/// Advance width of the `space` glyph synthesized when a project has none
/// (shared by the TrueType and CFF compilers so both export the same glyph set).
pub(crate) fn synthesized_space_advance(upm: f32) -> f32 {
    (540.0 * upm / 2048.0).round()
}

fn make_space_glyph(upm: f32) -> CompiledGlyph {
    CompiledGlyph {
        name: "space".into(),
        unicode: Some(0x0020),
        extra_unicodes: Vec::new(),
        advance_width: synthesized_space_advance(upm) as u16,
        contours: Vec::new(),
        parts: Vec::new(),
        part_flags: Vec::new(),
        kept: false,
        sources: Vec::new(),
        pinned: false,
        overlaps: false,
    }
}

/// Seconds since 1904-01-01 (the `head` LONGDATETIME epoch), fixed once per process so
/// repeated exports in one session are byte-identical. `SOURCE_DATE_EPOCH` (Unix seconds)
/// overrides it for reproducible builds.
pub(crate) fn font_timestamp() -> i64 {
    static STAMP: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *STAMP.get_or_init(|| {
        let unix = std::env::var("SOURCE_DATE_EPOCH")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0)
            });
        unix + 2_082_844_800
    })
}

// ============================================================================
// Individual OpenType / TrueType Table Builders
// ============================================================================

fn encode_glyf_and_loca(glyphs: &[CompiledGlyph]) -> (Vec<u8>, Vec<u8>) {
    encode_glyf_and_loca_with_hints(glyphs, None)
}

/// `programs`, when given, holds one TrueType program per glyph. The programs number the
/// points in contour order, which is the order the points are written here
/// (`CompiledGlyph::flat_points`, see `CompiledGlyph::hint_glyph`).
fn encode_glyf_and_loca_with_hints(
    glyphs: &[CompiledGlyph],
    programs: Option<&[crate::tt_hinter::GlyphProgram]>,
) -> (Vec<u8>, Vec<u8>) {
    let mut glyf = BinWriter::new();
    let mut loca = BinWriter::new();

    for (gi, g) in glyphs.iter().enumerate() {
        let start_offset = glyf.buf.len() as u32;
        loca.u32(start_offset);

        if g.contours.is_empty() {
            continue;
        }
        let (x_min, y_min, x_max, y_max) = g.bbox().unwrap_or((0, 0, 0, 0));
        let program: &[u8] = programs.and_then(|p| p.get(gi)).map_or(&[], |p| &p.code);
        if !g.parts.is_empty() {
            [-1, x_min, y_min, x_max, y_max].into_iter().for_each(|v| glyf.i16(v));
            for (i, &(gid, dx, dy)) in g.parts.iter().enumerate() {
                let small = [dx, dy].iter().all(|v| (-128..=127).contains(v));
                // Offsets in units, rounded to the pixel grid.
                let last = i + 1 == g.parts.len();
                let code = if last && !program.is_empty() { 0x0100 } else { 0 };
                let overlap = if i == 0 && g.overlaps { 0x0400 } else { 0 };
                glyf.u16(0x0002 | overlap | g.part_flags.get(i).unwrap_or(&0x0004) | !small as u16 | if last { 0 } else { 0x0020 } | code);
                glyf.u16(gid);
                if small {
                    glyf.bytes(&[dx as i8 as u8, dy as i8 as u8]);
                } else {
                    glyf.i16(dx);
                    glyf.i16(dy);
                }
            }
            if !program.is_empty() {
                glyf.u16(program.len() as u16);
                glyf.bytes(program);
            }
            glyf.pad4();
            continue;
        }
        glyf.i16(g.contours.len() as i16);
        glyf.i16(x_min);
        glyf.i16(y_min);
        glyf.i16(x_max);
        glyf.i16(y_max);

        // endPtsOfContours
        let mut end_pt: i32 = -1;
        for c in &g.contours {
            end_pt += c.len() as i32;
            glyf.u16(end_pt as u16);
        }

        let pts = g.flat_points();
        glyf.u16(program.len() as u16);
        glyf.bytes(program);
        let mut flags = Vec::with_capacity(pts.len());
        let mut x_deltas = Vec::with_capacity(pts.len());
        let mut y_deltas = Vec::with_capacity(pts.len());

        let mut prev_x: i32 = 0;
        let mut prev_y: i32 = 0;
        for p in &pts {
            let dx = p.x as i32 - prev_x;
            let dy = p.y as i32 - prev_y;
            prev_x = p.x as i32;
            prev_y = p.y as i32;

            let mut fl: u8 = if p.on_curve { 0x01 } else { 0x00 };
            if dx == 0 {
                fl |= 0x10; // X_IS_SAME
            } else if (-255..=255).contains(&dx) {
                fl |= 0x02; // X_SHORT_VECTOR
                if dx > 0 {
                    fl |= 0x10; // positive
                }
            }
            if dy == 0 {
                fl |= 0x20; // Y_IS_SAME
            } else if (-255..=255).contains(&dy) {
                fl |= 0x04; // Y_SHORT_VECTOR
                if dy > 0 {
                    fl |= 0x20; // positive
                }
            }
            flags.push(fl);
            x_deltas.push(dx);
            y_deltas.push(dy);
        }

        if let (true, Some(first)) = (g.overlaps, flags.first_mut()) {
            *first |= 0x40; // OVERLAP_SIMPLE
        }

        // Runs of equal flags are stored once with a repeat count.
        let mut i = 0;
        while i < flags.len() {
            let run = flags[i..].iter().take(256).take_while(|f| **f == flags[i]).count();
            if run > 2 {
                glyf.bytes(&[flags[i] | 0x08, (run - 1) as u8]);
            } else {
                glyf.bytes(&flags[i..i + run]);
            }
            i += run;
        }
        for &dx in &x_deltas {
            if dx == 0 {
                continue;
            } else if (-255..=255).contains(&dx) {
                glyf.u8(dx.unsigned_abs() as u8);
            } else {
                glyf.i16(dx as i16);
            }
        }
        for &dy in &y_deltas {
            if dy == 0 {
                continue;
            } else if (-255..=255).contains(&dy) {
                glyf.u8(dy.unsigned_abs() as u8);
            } else {
                glyf.i16(dy as i16);
            }
        }

        // Pad each glyph record to 4-byte boundary for fast alignment
        glyf.pad4();
    }

    // Final sentinel offset in loca
    loca.u32(glyf.buf.len() as u32);
    (glyf.finish(), loca.finish())
}

/// The style of one master or instance, as `OS/2`, `head` and `name` tell it.
pub(crate) struct Style {
    /// Name 1: the family, with the words that name 2 cannot hold.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub weight_class: u16,
    pub width_class: u16,
    pub typo_metrics: bool,
    pub wws: bool,
}

impl Style {
    pub(crate) fn of(project: &FontProject, master_name: &str) -> Self {
        let master = project.masters.iter().find(|m| m.name == master_name).or_else(|| project.masters.first());
        let at = |tag: &str| master.and_then(|m| m.location.get(tag).copied());
        // Words end at spaces, hyphens and inner capitals: `SemiBoldItalic` has three.
        let mut words: Vec<String> = Vec::new();
        let mut last = ' ';
        for c in master_name.chars() {
            if words.is_empty() || (c.is_uppercase() && last.is_lowercase()) || (!is_gap(c) && is_gap(last)) {
                words.push(String::new());
            }
            if let Some(w) = words.last_mut() {
                w.push(c);
            }
            last = c;
        }
        let (mut bold, mut rest, mut before) = (false, String::new(), String::new());
        let mut italic = master.is_some_and(|m| m.metrics.italic_angle != 0.0) || at("ital").is_some_and(|v| v >= 0.5) || at("slnt").is_some_and(|v| v != 0.0);
        for w in &words {
            let word = w.trim_end_matches(is_gap).to_lowercase();
            match word.as_str() {
                "italic" | "oblique" => italic = true,
                // `Semi Bold` and its like are weights of their own.
                "bold" if !["semi", "demi", "extra", "ultra"].contains(&before.as_str()) => bold = true,
                "regular" => {}
                _ => rest.push_str(w),
            }
            before = word;
        }
        let rest = rest.trim_matches(is_gap);
        let family = if rest.is_empty() { project.family_name.clone() } else { format!("{} {}", project.family_name, rest) };
        let steps = [50.0, 62.5, 75.0, 87.5, 100.0, 112.5, 125.0, 150.0, 200.0f32];
        let nearest = |width: f32| (0..steps.len()).min_by(|a, b| (steps[*a] - width).abs().total_cmp(&(steps[*b] - width).abs())).map_or(5, |i| i as u16 + 1);
        Style {
            family,
            bold,
            italic,
            weight_class: at("wght").or(project.info.weight_class.map(f32::from)).unwrap_or(400.0).round().clamp(1.0, 1000.0) as u16,
            width_class: at("wdth").map(nearest).or(project.info.width_class).unwrap_or(5).clamp(1, 9),
            typo_metrics: project.info.typo_metrics.unwrap_or(true),
            wws: project.info.wws,
        }
    }

    /// Name 2: one of the four styles that every application links.
    pub(crate) fn linked(&self) -> &'static str {
        match (self.bold, self.italic) {
            (false, false) => "Regular",
            (true, false) => "Bold",
            (false, true) => "Italic",
            (true, true) => "Bold Italic",
        }
    }

    pub(crate) fn mac_style(&self) -> u16 {
        self.bold as u16 | (self.italic as u16) << 1
    }

    /// ITALIC, BOLD or REGULAR, USE_TYPO_METRICS unless the font turned it off, and WWS if it had it.
    pub(crate) fn fs_selection(&self) -> u16 {
        let style = self.italic as u16 | (self.bold as u16) << 5;
        (self.wws as u16) << 8 | (self.typo_metrics as u16) << 7 | if style == 0 { 0x0040 } else { style }
    }
}

fn is_gap(c: char) -> bool {
    c == ' ' || c == '-' || c == '_'
}

/// Name records of a static font. Names 16 and 17 are there when 1 and 2 cannot say it all.
pub(crate) fn static_names(project: &FontProject, master_name: &str) -> Vec<(u16, String)> {
    let style = Style::of(project, master_name);
    let ps_name = format!("{}-{}", project.family_name.replace(' ', ""), master_name.replace(' ', ""));
    let mut names = vec![
        (1, style.family.clone()),
        (2, style.linked().to_string()),
        (3, format!("GlyphForge;{};{}", ps_name, project.version)),
        (4, format!("{} {}", project.family_name, master_name)),
        (5, format!("Version {}", project.version)),
        (6, ps_name),
    ];
    names.extend(crate::font_info::name_records(project));
    if style.family != project.family_name || style.linked() != master_name {
        names.extend([(16, project.family_name.clone()), (17, master_name.to_string())]);
    }
    names
}

fn encode_head(
    upm: u16,
    bbox: (i16, i16, i16, i16),
    style: &Style,
    flags: u16,
    version: &str,
) -> Vec<u8> {
    let mut w = BinWriter::new();
    w.u16(1); // majorVersion
    w.u16(0); // minorVersion
    w.fixed(crate::font_info::revision(version)); // fontRevision
    w.u32(0); // checkSumAdjustment (patched after full SFNT assembly)
    w.u32(0x5F0F_3CF5); // magicNumber
    w.u16(flags);
    w.u16(upm);
    w.i64(font_timestamp()); // created (seconds since 1904-01-01)
    w.i64(font_timestamp()); // modified
    w.i16(bbox.0);
    w.i16(bbox.1);
    w.i16(bbox.2);
    w.i16(bbox.3);
    w.u16(style.mac_style()); // macStyle
    w.u16(8); // lowestRecPPEM
    w.i16(2); // fontDirectionHint
    w.i16(1); // indexToLocFormat = 1 (32-bit loca)
    w.i16(0); // glyphDataFormat
    w.finish()
}

fn encode_hhea(metrics: &FontMetrics, glyphs: &[CompiledGlyph]) -> Vec<u8> {
    let (asc, desc, gap) = metrics.hhea_values();
    let (ascender, descender, line_gap) =
        (asc.round() as i16, desc.round() as i16, gap.round() as i16);
    let mut adv_max: u16 = 0;
    let mut min_lsb: i16 = i16::MAX;
    let mut min_rsb: i16 = i16::MAX;
    let mut max_extent: i16 = 0;
    for g in glyphs {
        adv_max = adv_max.max(g.advance_width);
        if let Some((x0, _, x1, _)) = g.bbox() {
            let lsb = x0;
            let rsb = g.advance_width as i32 - x1 as i32;
            min_lsb = min_lsb.min(lsb);
            min_rsb = min_rsb.min(rsb.clamp(-32000, 32000) as i16);
            max_extent = max_extent.max(x1);
        }
    }
    if min_lsb == i16::MAX {
        min_lsb = 0;
        min_rsb = 0;
    }
    let mut w = BinWriter::new();
    w.u16(1); // majorVersion
    w.u16(0); // minorVersion
    w.i16(ascender);
    w.i16(descender);
    w.i16(line_gap);
    w.u16(adv_max);
    w.i16(min_lsb);
    w.i16(min_rsb);
    w.i16(max_extent);
    w.i16(1); // caretSlopeRise
    w.i16(0); // caretSlopeRun
    w.i16(0); // caretOffset
    w.i16(0);
    w.i16(0);
    w.i16(0);
    w.i16(0);
    w.i16(0); // metricDataFormat
    w.u16(glyphs.len() as u16); // numberOfHMetrics
    w.finish()
}

fn encode_hmtx(glyphs: &[CompiledGlyph]) -> Vec<u8> {
    let mut w = BinWriter::new();
    for g in glyphs {
        w.u16(g.advance_width);
        w.i16(g.lsb());
    }
    w.finish()
}

/// `vhea` and `vmtx` for a font where some glyph has vertical metrics; `glyphs` in glyph order
/// with the top and bottom of each outline.
pub(crate) fn vertical_tables<'a>(project: &FontProject, metrics: &FontMetrics, master: &str, glyphs: impl Iterator<Item = (&'a str, Option<(i16, i16)>)>) -> Vec<(&'static str, Vec<u8>)> {
    if !project.has_vertical() {
        return Vec::new();
    }
    let mut vmtx = BinWriter::new();
    let (mut count, mut tallest, mut top, mut bottom, mut extent) = (0u16, 0u16, i16::MAX, i16::MAX, 0i16);
    for (name, bounds) in glyphs {
        let (height, origin) = project.glyphs.get(name).map_or_else(|| metrics.usual_vertical(), |g| project.vertical_of(g, master));
        let height = height.round().clamp(0.0, 65535.0) as u16;
        let tsb = bounds.map_or(0, |b| (origin.round() as i32 - i32::from(b.1)).clamp(-32768, 32767) as i16);
        if let Some((y0, y1)) = bounds {
            let drawn = i32::from(y1) - i32::from(y0);
            top = top.min(tsb);
            bottom = bottom.min((i32::from(height) - i32::from(tsb) - drawn).clamp(-32768, 32767) as i16);
            extent = extent.max((i32::from(tsb) + drawn).clamp(-32768, 32767) as i16);
        }
        vmtx.u16(height);
        vmtx.i16(tsb);
        tallest = tallest.max(height);
        count += 1;
    }
    let half = (metrics.upm / 2.0).round();
    let (up, down, gap) = project.vhea.unwrap_or((half, -half, 0.0));
    let mut vhea = BinWriter::new();
    vhea.u16(1);
    vhea.u16(0x1000);
    for v in [up, down, gap] {
        vhea.i16(v.round().clamp(-32768.0, 32767.0) as i16);
    }
    vhea.u16(tallest);
    for v in [if top == i16::MAX { 0 } else { top }, if bottom == i16::MAX { 0 } else { bottom }, extent, 0, 1, 0, 0, 0, 0, 0, 0] {
        vhea.i16(v);
    }
    vhea.u16(count);
    vec![("vhea", vhea.finish()), ("vmtx", vmtx.finish())]
}

fn encode_maxp(glyphs: &[CompiledGlyph]) -> Vec<u8> {
    encode_maxp_with_hints(glyphs, None)
}

fn encode_maxp_with_hints(
    glyphs: &[CompiledGlyph],
    limits: Option<(crate::tt_hinter::HintLimits, u16)>,
) -> Vec<u8> {
    let (limits, defined) = limits.map_or((None, 0), |l| (Some(l.0), l.1));
    let limits = limits.unwrap_or(crate::tt_hinter::HintLimits {
        max_zones: 2,
        max_twilight_points: 0,
        max_storage: 0,
        max_function_defs: 0,
        max_stack_elements: 0,
        max_size_of_instructions: 0,
    });
    let max_pts = glyphs.iter().map(|g| g.total_points()).max().unwrap_or(0) as u16;
    let max_contours = glyphs.iter().map(|g| g.contours.len()).max().unwrap_or(0) as u16;
    let mut w = BinWriter::new();
    w.u32(0x0001_0000); // version 1.0 (TrueType)
    w.u16(glyphs.len() as u16);
    w.u16(max_pts);
    w.u16(max_contours);
    let composite = |f: fn(&CompiledGlyph) -> usize| glyphs.iter().filter(|g| !g.parts.is_empty()).map(f).max().unwrap_or(0) as u16;
    w.u16(composite(|g| g.total_points())); // maxCompositePoints
    w.u16(composite(|g| g.contours.len())); // maxCompositeContours
    w.u16(limits.max_zones);
    w.u16(limits.max_twilight_points);
    w.u16(limits.max_storage);
    w.u16(limits.max_function_defs);
    w.u16(defined); // maxInstructionDefs
    w.u16(limits.max_stack_elements);
    w.u16(limits.max_size_of_instructions);
    fn depth(glyphs: &[CompiledGlyph], g: &CompiledGlyph) -> u16 {
        g.parts.iter().map(|p| 1 + depth(glyphs, &glyphs[p.0 as usize])).max().unwrap_or(0)
    }
    w.u16(composite(|g| g.parts.len())); // maxComponentElements
    w.u16(glyphs.iter().map(|g| depth(glyphs, g)).max().unwrap_or(0)); // maxComponentDepth
    w.finish()
}

/// Sizes and places of subscripts, superscripts and the strikeout, as in `OS/2`.
pub(crate) fn script_values(upm: f32) -> [i16; 10] {
    [1331.0, 1433.0, 0.0, 286.0, 1331.0, 1433.0, 0.0, 983.0, 102.0, 530.0].map(|v: f32| (v * upm / 2048.0).round() as i16)
}

/// Position and thickness of the underline.
pub(crate) fn underline_of(project: &FontProject, upm: f32) -> (i16, i16) {
    let (pos, size) = project.underline.unwrap_or((-0.1 * upm, 0.05 * upm));
    (pos.round() as i16, size.round() as i16)
}

fn encode_os2(project: &FontProject, m: &FontMetrics, glyphs: &[CompiledGlyph], style: &Style) -> Vec<u8> {
    let avg_w = if glyphs.is_empty() {
        1024i16
    } else {
        let sum: u32 = glyphs.iter().map(|g| g.advance_width as u32).sum();
        (sum / glyphs.len() as u32) as i16
    };
    let mut first_cp: u16 = 0x0020;
    let mut last_cp: u16 = 0x0020;
    for g in glyphs {
        for cp in g.all_unicodes() {
            if cp <= 0xFFFF {
                first_cp = first_cp.min(cp as u16);
                last_cp = last_cp.max(cp as u16);
            }
        }
    }
    let (win_ascent, win_descent) = m.win_values();

    let mut w = BinWriter::new();
    w.u16(4); // version 4
    w.i16(avg_w);
    w.u16(style.weight_class);
    w.u16(style.width_class);
    w.u16(project.info.fs_type.unwrap_or(0));
    script_values(m.upm).into_iter().for_each(|v| w.i16(v));
    w.i16(0); // sFamilyClass
    w.bytes(&[2, 0, 5, 3, 0, 0, 0, 2, 0, 4]); // panose (sans-serif)
    w.u32(0x0000_0001); // ulUnicodeRange1 (Basic Latin)
    w.u32(0);
    w.u32(0);
    w.u32(0);
    w.bytes(&project.info.vendor_tag()); // achVendID
    w.u16(style.fs_selection());
    w.u16(first_cp);
    w.u16(last_cp);
    w.i16(m.typo_ascender.round() as i16);
    w.i16(m.typo_descender.round() as i16);
    w.i16(m.typo_line_gap.round() as i16); // sTypoLineGap
    w.u16(win_ascent.max(0.0).round() as u16); // usWinAscent
    w.u16(win_descent.max(0.0).round() as u16); // usWinDescent
    w.u32(0x0000_0001); // ulCodePageRange1 (Latin 1)
    w.u32(0);
    w.i16(m.x_height.round() as i16);
    w.i16(m.cap_height.round() as i16);
    w.u16(0); // usDefaultChar
    w.u16(0x0020); // usBreakChar
    w.u16(2); // usMaxContext
    w.finish()
}

/// How much text a `name` table can hold, in bytes.
pub(crate) const NAME_ROOM: usize = 65_535;

/// A name nobody gave, such as the designer of a new font, gets no record.
fn given_names(entries: &[(u16, String)]) -> Vec<(u16, String)> {
    entries.iter().filter(|(id, text)| *id >= 256 || !text.is_empty()).cloned().collect()
}

pub(crate) fn encode_name(entries: &[(u16, String)]) -> Vec<u8> {
    let mut sorted = given_names(entries);
    sorted.sort_by_key(|(id, _)| *id);

    let mut strings_blob: Vec<u8> = Vec::new();
    let mut records: Vec<(u16, u16, u16)> = Vec::with_capacity(sorted.len());
    for (name_id, text) in &sorted {
        let offset = strings_blob.len() as u16;
        let mut utf16 = Vec::new();
        for u in text.encode_utf16() {
            utf16.extend_from_slice(&u.to_be_bytes());
        }
        // Offsets have 16 bits. `check` reports a font with too much text.
        if strings_blob.len() + utf16.len() > NAME_ROOM {
            continue;
        }
        let len = utf16.len() as u16;
        strings_blob.extend_from_slice(&utf16);
        records.push((*name_id, len, offset));
    }

    let mut w = BinWriter::new();
    w.u16(0); // format 0
    w.u16(records.len() as u16);
    let storage_offset = 6 + (records.len() * 12) as u16;
    w.u16(storage_offset);

    for (name_id, len, offset) in records {
        w.u16(3); // platformID = Windows
        w.u16(1); // encodingID = Unicode BMP
        w.u16(0x0409); // languageID = en-US
        w.u16(name_id);
        w.u16(len);
        w.u16(offset);
    }
    w.bytes(&strings_blob);
    w.finish()
}

/// Segments of the BMP `cmap` with the place in the list of glyph numbers that follows them.
///
/// The table has a 16-bit length. When one segment per run of glyphs is too much, as in fonts for
/// Chinese and Japanese, short runs side by side share a segment and list their glyphs. What does
/// not fit even then is only in the full table (format 12).
fn fit_segments(segments: Vec<(u16, u16, i16)>, map: &BTreeMap<u16, u16>) -> (Vec<(u16, u16, i16, Option<usize>)>, Vec<u16>) {
    const ROOM: usize = 65_535 - 16;
    let alone = |s: &(u16, u16, i16)| (s.0, s.1, s.2, None);
    if segments.len() * 8 <= ROOM {
        return (segments.iter().map(alone).collect(), Vec::new());
    }
    let short = |s: &(u16, u16, i16)| s.1 - s.0 < 4;
    let (mut out, mut listed) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < segments.len() {
        let mut n = 1;
        while i + n < segments.len() && short(&segments[i]) && short(&segments[i + n]) && segments[i + n - 1].1 as u32 + 1 == segments[i + n].0 as u32 && segments[i + n].0 != 0xFFFF {
            n += 1;
        }
        let (from, to) = (segments[i].0, segments[i + n - 1].1);
        let glyphs = (to - from) as usize + 1;
        if glyphs * 2 + 8 < n * 8 {
            out.push((from, to, 0, Some(listed.len())));
            listed.extend((from..=to).map(|cp| map.get(&cp).copied().unwrap_or(0)));
        } else {
            out.extend(segments[i..i + n].iter().map(alone));
        }
        i += n;
    }
    let end = out.pop();
    while (out.len() + 1) * 8 + listed.len() * 2 > ROOM {
        if let Some((_, _, _, Some(at))) = out.pop() {
            listed.truncate(at);
        }
    }
    out.extend(end);
    (out, listed)
}

fn encode_cmap(glyphs: &[CompiledGlyph]) -> Vec<u8> {
    let mut bmp_map: BTreeMap<u16, u16> = BTreeMap::new();
    let mut full_map: BTreeMap<u32, u16> = BTreeMap::new();
    for (gid, g) in glyphs.iter().enumerate() {
        for cp in g.all_unicodes() {
            // The first glyph claiming a code point keeps it.
            full_map.entry(cp).or_insert(gid as u16);
            if cp <= 0xFFFF {
                bmp_map.entry(cp as u16).or_insert(gid as u16);
            }
        }
    }

    // Build Format 4 subtable (BMP)
    let mut segments: Vec<(u16, u16, i16)> = Vec::new();
    for (&cp, &gid) in &bmp_map {
        let delta = (gid as i32 - cp as i32) as i16;
        if let Some(last) = segments.last_mut() {
            if cp == last.1.saturating_add(1) && delta == last.2 {
                last.1 = cp;
                continue;
            }
        }
        segments.push((cp, cp, delta));
    }
    segments.push((0xFFFF, 0xFFFF, 1)); // sentinel

    let (segments, listed) = fit_segments(segments, &bmp_map);

    let seg_count = segments.len() as u16;
    let seg_count_x2 = seg_count * 2;
    let mut max_p2: u16 = 1;
    let mut entry_sel: u16 = 0;
    while max_p2 * 2 <= seg_count {
        max_p2 *= 2;
        entry_sel += 1;
    }
    let search_range = max_p2 * 2;
    let range_shift = seg_count_x2 - search_range;

    let mut fmt4 = BinWriter::new();
    let fmt4_len = 16 + seg_count * 8 + listed.len() as u16 * 2;
    fmt4.u16(4); // format
    fmt4.u16(fmt4_len);
    fmt4.u16(0); // language
    fmt4.u16(seg_count_x2);
    fmt4.u16(search_range);
    fmt4.u16(entry_sel);
    fmt4.u16(range_shift);
    for &(_, end, _, _) in &segments {
        fmt4.u16(end);
    }
    fmt4.u16(0); // reservedPad
    for &(start, _, _, _) in &segments {
        fmt4.u16(start);
    }
    for &(_, _, delta, _) in &segments {
        fmt4.i16(delta);
    }
    for (i, s) in segments.iter().enumerate() {
        // Counted from the place of this very number.
        fmt4.u16(s.3.map_or(0, |at| ((segments.len() - i + at) * 2) as u16));
    }
    for gid in listed {
        fmt4.u16(gid);
    }
    let fmt4_bytes = fmt4.finish();

    // Build Format 12 subtable (Full Unicode)
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (&cp, &gid) in &full_map {
        if let Some(last) = groups.last_mut() {
            if cp == last.1 + 1 && gid as u32 == last.2 + (cp - last.0) {
                last.1 = cp;
                continue;
            }
        }
        groups.push((cp, cp, gid as u32));
    }
    let mut fmt12 = BinWriter::new();
    fmt12.u16(12);
    fmt12.u16(0);
    fmt12.u32(16 + (groups.len() as u32) * 12);
    fmt12.u32(0); // language
    fmt12.u32(groups.len() as u32);
    for (s, e, g) in groups {
        fmt12.u32(s);
        fmt12.u32(e);
        fmt12.u32(g);
    }
    let fmt12_bytes = fmt12.finish();

    // Assemble cmap table with 2 encoding records: (3, 1) and (3, 10)
    let mut w = BinWriter::new();
    w.u16(0); // version
    w.u16(2); // numTables
    let off4: u32 = 4 + 2 * 8;
    let off12: u32 = off4 + fmt4_bytes.len() as u32;
    w.u16(3);
    w.u16(1);
    w.u32(off4);
    w.u16(3);
    w.u16(10);
    w.u32(off12);
    w.bytes(&fmt4_bytes);
    w.bytes(&fmt12_bytes);
    w.finish()
}

fn encode_post(glyphs: &[CompiledGlyph], renamed: &BTreeMap<String, String>, italic_angle: f32, (ul_pos, ul_size): (i16, i16)) -> Vec<u8> {
    let mut w = BinWriter::new();
    // Version 2 numbers names from 258 in 16 bits; a font with more goes without names (version 3).
    let named = glyphs.len() < 65_535 - 258;
    w.u32(if named { 0x0002_0000 } else { 0x0003_0000 });
    w.fixed(italic_angle); // italicAngle
    w.i16(ul_pos); // underlinePosition
    w.i16(ul_size); // underlineThickness
    w.u32(0); // isFixedPitch
    w.u32(0);
    w.u32(0);
    w.u32(0);
    w.u32(0);

    if !named {
        return w.finish();
    }
    w.u16(glyphs.len() as u16);
    let mut extra_names: Vec<String> = Vec::new();
    for g in glyphs {
        let idx = match g.name.as_str() {
            ".notdef" => 0u16,
            "space" => 3u16,
            _ => {
                let id = 258 + extra_names.len() as u16;
                extra_names.push(renamed.get(&g.name).unwrap_or(&g.name).clone());
                id
            }
        };
        w.u16(idx);
    }
    for nm in extra_names {
        let b = nm.as_bytes();
        let len = b.len().min(255);
        w.u8(len as u8);
        w.bytes(&b[..len]);
    }
    w.finish()
}

// ============================================================================
// Variable Font Tables: fvar, STAT, gvar (with Sigma Intermediate Regions!)
// ============================================================================

fn encode_fvar(axes: &[DesignAxis], axis_name_ids: &[u16], instances: &[(u16, Vec<f32>)]) -> Vec<u8> {
    let axis_count = axes.len() as u16;
    let instance_size = 4 + axis_count * 4;
    let mut w = BinWriter::new();
    w.u16(1); // majorVersion
    w.u16(0); // minorVersion
    w.u16(16); // axesArrayOffset
    w.u16(2); // reserved
    w.u16(axis_count);
    w.u16(20); // axisSize
    w.u16(instances.len() as u16);
    w.u16(instance_size);

    for (axis, &name_id) in axes.iter().zip(axis_name_ids.iter()) {
        w.tag(&axis.tag);
        w.fixed(axis.min);
        w.fixed(axis.default);
        w.fixed(axis.max);
        w.u16(0); // flags
        w.u16(name_id);
    }

    for (name_id, coords) in instances {
        w.u16(*name_id);
        w.u16(0); // flags
        for &c in coords {
            w.fixed(c);
        }
    }
    w.finish()
}

/// The number of a name: 2 where the linked style says the same, else one from 256 on, added
/// when it is new.
pub(crate) fn name_id(entries: &mut Vec<(u16, String)>, text: &str) -> u16 {
    if let Some(e) = entries.iter().find(|e| (e.0 == 2 || e.0 >= 256) && e.1 == text) {
        return e.0;
    }
    let next = entries.iter().map(|e| e.0 + 1).max().unwrap_or(256).max(256);
    entries.push((next, text.to_string()));
    next
}

/// The `STAT` that a static font was opened with.
pub(crate) fn static_stat(project: &FontProject, entries: &mut Vec<(u16, String)>) -> Option<(&'static str, Vec<u8>)> {
    crate::stat::for_static(project).map(|s| ("STAT", s.encode(|n| name_id(entries, n))))
}

/// OpenType packed point-delta encoder (`gvar` / `HVAR` format).
fn pack_deltas(deltas: &[i16]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < deltas.len() {
        // Zero run (0x80..=0xBF)
        if deltas[i] == 0 {
            let mut run = 0;
            while i + run < deltas.len() && deltas[i + run] == 0 && run < 64 {
                run += 1;
            }
            out.push(0x80 | ((run - 1) as u8));
            i += run;
            continue;
        }
        // i8 run (0x00..=0x3F)
        if (-128..=127).contains(&deltas[i]) {
            let mut run = 0;
            while i + run < deltas.len()
                && (-128..=127).contains(&deltas[i + run])
                && deltas[i + run] != 0
                && run < 64
            {
                run += 1;
            }
            out.push((run - 1) as u8);
            for k in 0..run {
                out.push((deltas[i + k] as i8) as u8);
            }
            i += run;
            continue;
        }
        // i16 run (0x40..=0x7F)
        let mut run = 0;
        while i + run < deltas.len() && !(-128..=127).contains(&deltas[i + run]) && run < 64 {
            run += 1;
        }
        out.push(0x40 | ((run - 1) as u8));
        for k in 0..run {
            out.extend_from_slice(&deltas[i + k].to_be_bytes());
        }
        i += run;
    }
    out
}

struct GvarRegion {
    /// `(start, peak, end)` per model axis; an axis with peak 0 takes no part.
    support: Vec<(f32, f32, f32)>,
    dx: Vec<f32>,
    dy: Vec<f32>,
}

/// One non-default master, anywhere in the design space.
#[derive(Debug, Clone)]
pub(crate) struct VarMaster {
    pub(crate) name: String,
    /// Normalized coordinate per model axis, in `-1.0..=1.0`.
    pub(crate) loc: Vec<f32>,
    /// Region in which this master's delta applies: `(start, peak, end)` per axis.
    pub(crate) support: Vec<(f32, f32, f32)>,
}

/// The design space a project can really export: only axes along which a master moves.
#[derive(Debug, Clone)]
pub(crate) struct VariationModel {
    pub(crate) default_master: String,
    /// Varying axes with `min`/`default`/`max` taken from the master locations.
    pub(crate) axes: Vec<DesignAxis>,
    /// `avar` map per axis (empty = linear).
    maps: Vec<Vec<(f32, f32)>>,
    /// `avar` version 2, kept while the axes are those it was made for.
    avar2: Option<crate::gvar_import::Avar2>,
    /// Sorted so that every master only depends on the ones before it.
    pub(crate) masters: Vec<VarMaster>,
}

impl VariationModel {
    /// The place among the masters that a location on the axes leads to: `avar` version 2 moves it.
    pub(crate) fn place(&self, at: &mut BTreeMap<String, f32>) {
        let Some(v) = &self.avar2 else { return };
        let from: Vec<f32> = self.axes.iter().enumerate().map(|(i, a)| self.normalize(i, at.get(&a.tag).copied().unwrap_or(a.default))).collect();
        for (i, (a, n)) in self.axes.iter().zip(v.apply(&from)).enumerate() {
            if n != from[i] {
                at.insert(a.tag.clone(), denormalize_axis(a, &self.maps[i], n, true));
            }
        }
    }

    /// Differences from the default master -> deltas of the regions.
    pub(crate) fn deltas(&self, diff: &[f32]) -> Vec<i16> {
        let mut out: Vec<f32> = Vec::with_capacity(diff.len());
        for (vm, d) in self.masters.iter().zip(diff) {
            let earlier: f32 = self.masters.iter().zip(&out).map(|(e, v)| v * support_scalar(&vm.loc, &e.support)).sum();
            out.push((d - earlier).round());
        }
        out.iter().map(|d| d.clamp(-32768.0, 32767.0) as i16).collect()
    }

    /// The same for numbers that need more than 16 bits.
    pub(crate) fn long_deltas(&self, diff: &[f64]) -> Vec<i32> {
        let mut out: Vec<f64> = Vec::with_capacity(diff.len());
        for (vm, d) in self.masters.iter().zip(diff) {
            let earlier: f64 = self.masters.iter().zip(&out).map(|(e, v)| v * support_scalar(&vm.loc, &e.support) as f64).sum();
            out.push((d - earlier).round());
        }
        out.iter().map(|d| *d as i32).collect()
    }

    /// The value at `loc`, given the differences of the masters from the default one.
    pub(crate) fn value_at(&self, diff: &[f32], loc: &[f32]) -> f32 {
        let mut deltas: Vec<f32> = Vec::with_capacity(diff.len());
        for (vm, d) in self.masters.iter().zip(diff) {
            let earlier: f32 = self.masters.iter().zip(&deltas).map(|(e, v)| v * support_scalar(&vm.loc, &e.support)).sum();
            deltas.push(d - earlier);
        }
        self.masters.iter().zip(&deltas).map(|(m, d)| d * support_scalar(loc, &m.support)).sum()
    }

    /// The model of a glyph that only some of the masters have.
    pub(crate) fn only(&self, have: &[bool]) -> std::borrow::Cow<'_, VariationModel> {
        if have.iter().all(|h| *h) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut part = self.clone();
        let mut have = have.iter();
        part.masters.retain(|_| have.next() == Some(&true));
        set_supports(&mut part.masters, part.axes.len());
        std::borrow::Cow::Owned(part)
    }

    /// The model of what belongs to the whole font: partial masters have no say in it.
    pub(crate) fn font_wide(&self, project: &FontProject) -> std::borrow::Cow<'_, VariationModel> {
        let partial = |name: &str| project.masters.iter().any(|m| m.partial && m.name == name);
        self.only(&self.masters.iter().map(|m| !partial(&m.name)).collect::<Vec<_>>())
    }

    pub(crate) fn normalize(&self, axis: usize, v: f32) -> f32 {
        normalize_axis(&self.axes[axis], &self.maps[axis], v, self.avar2.is_some())
    }
}

/// The length of an axis below or above its default. `linked`: `avar` version 2 can lead to a
/// side the axis does not have, which then counts as long as the other.
fn axis_side(a: &DesignAxis, below: bool, linked: bool) -> f32 {
    let (down, up) = (a.default - a.min, a.max - a.default);
    let (own, other) = if below { (down, up) } else { (up, down) };
    if own > 0.0 || !linked { own.max(0.0) } else if other > 0.0 { other } else { 1.0 }
}

/// User value -> normalized coordinate, through the axis map.
fn normalize_axis(a: &DesignAxis, map: &[(f32, f32)], v: f32, linked: bool) -> f32 {
    let side = axis_side(a, v < a.default, linked);
    let n = if side > 0.0 { (v - a.default) / side } else { 0.0 };
    // F2Dot14 precision, so that equal positions compare equal.
    (crate::gvar_import::apply_map(map, n.clamp(-1.0, 1.0), false) * 16384.0).round() / 16384.0
}

/// The value on an axis that normalizes to `v`.
pub(crate) fn denormalize_axis(a: &DesignAxis, map: &[(f32, f32)], v: f32, linked: bool) -> f32 {
    let n = crate::gvar_import::apply_map(map, v, true);
    a.default + n * axis_side(a, n < 0.0, linked)
}

/// What to tell the user when an imported `avar` version 2 is no longer used.
pub fn avar2_warning(project: &FontProject) -> Option<&'static str> {
    let lost = project.avar2.is_some() && build_variation_model(project).is_ok_and(|m| m.avar2.is_none());
    lost.then_some("the axes were changed, so the way they move each other (`avar` version 2) no longer fits: it is left out, and so are axes without masters")
}

/// How much of a region's delta applies at `loc`.
pub(crate) fn support_scalar(loc: &[f32], support: &[(f32, f32, f32)]) -> f32 {
    let mut scalar = 1.0f32;
    for (a, &(lower, peak, upper)) in support.iter().enumerate() {
        if peak == 0.0 || lower > peak || peak > upper || (lower < 0.0 && upper > 0.0) {
            continue;
        }
        let v = loc[a];
        if (v - peak).abs() < 1e-6 {
            continue;
        }
        if v <= lower || upper <= v {
            return 0.0;
        }
        scalar *= if v < peak { (v - lower) / (peak - lower) } else { (v - upper) / (peak - upper) };
    }
    scalar
}

pub(crate) fn build_variation_model(project: &FontProject) -> Result<VariationModel, String> {
    let default_master = project.default_master_name();
    let Some(def) = project.masters.iter().find(|m| m.name == default_master) else {
        return Err("Variable export needs at least one master".to_string());
    };
    if project.masters.len() < 2 {
        return Err(format!(
            "Nothing to vary: the project has a single master (`{}`), so there is no design axis to export. Export a static font instead.",
            default_master
        ));
    }
    let loc = |m: &crate::model::MasterDef, a: &DesignAxis| -> f32 {
        m.location.get(&a.tag).copied().unwrap_or(a.default)
    };

    // Under `avar` version 2 an axis can act through others only, so all stay as they are.
    let avar2 = project.avar2.clone().filter(|v| v.fits(&project.axes, &project.axis_maps) && project.axes.iter().all(|a| loc(def, a) == a.default));

    // Axes along which at least one master moves, spanning exactly the masters.
    let mut axes: Vec<DesignAxis> = Vec::new();
    let mut maps: Vec<Vec<(f32, f32)>> = Vec::new();
    for pa in &project.axes {
        if avar2.is_some() {
            axes.push(pa.clone());
            maps.push(project.axis_maps.get(&pa.tag).cloned().unwrap_or_default());
            continue;
        }
        let d = loc(def, pa);
        let values: Vec<f32> = project.masters.iter().map(|m| loc(m, pa)).collect();
        if values.iter().all(|v| (v - d).abs() <= 0.01) {
            continue;
        }
        let min = values.iter().copied().fold(d, f32::min);
        let max = values.iter().copied().fold(d, f32::max);
        axes.push(DesignAxis { tag: pa.tag.clone(), name: pa.name.clone(), min, default: d, max });
        maps.push(project.axis_maps.get(&pa.tag).cloned().unwrap_or_default());
    }
    if axes.is_empty() || project.masters.iter().all(|m| axes.iter().all(|a| (loc(m, a) - loc(def, a)).abs() <= 0.01)) {
        return Err(format!(
            "Nothing to vary: no master differs from `{}` along a design axis. Export a static font instead.",
            default_master
        ));
    }

    let normalize = |ai: usize, v: f32| normalize_axis(&axes[ai], &maps[ai], v, avar2.is_some());

    let mut masters: Vec<VarMaster> = Vec::new();
    for m in project.masters.iter().filter(|m| m.name != default_master) {
        let l: Vec<f32> = axes
            .iter()
            .enumerate()
            .map(|(ai, a)| normalize(ai, m.location.get(&a.tag).copied().unwrap_or(a.default)))
            .collect();
        if l.iter().all(|v| *v == 0.0) || masters.iter().any(|o| o.loc == l) {
            continue;
        }
        masters.push(VarMaster { name: m.name.clone(), loc: l, support: Vec::new() });
    }
    set_supports(&mut masters, axes.len());
    Ok(VariationModel { default_master, axes, maps, avar2, masters })
}

/// The drawings with their regions.
pub(crate) fn with_supports(mut masters: Vec<VarMaster>, n_axes: usize) -> Vec<VarMaster> {
    set_supports(&mut masters, n_axes);
    masters
}

/// Sort the masters and give each its region, as in the standard OpenType variation model.
fn set_supports(masters: &mut [VarMaster], n_axes: usize) {
    // Fewer axes first, then the ones in line with masters on the axes themselves, then nearer
    // to the default: every master's box is cut by earlier ones.
    let rank = |m: &VarMaster| m.loc.iter().filter(|v| **v != 0.0).count();
    let on_axis: Vec<(usize, f32)> = masters.iter().filter(|m| rank(m) == 1).flat_map(|m| m.loc.iter().copied().enumerate().filter(|(_, v)| *v != 0.0)).collect();
    let in_line = |m: &VarMaster| m.loc.iter().enumerate().filter(|(a, v)| **v == 0.0 || on_axis.contains(&(*a, **v))).count();
    masters.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then_with(|| in_line(b).cmp(&in_line(a))).then_with(|| {
            a.loc
                .iter()
                .zip(&b.loc)
                .map(|(x, y)| x.abs().total_cmp(&y.abs()).then(x.total_cmp(y)))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    let (mut min_v, mut max_v) = (vec![0.0f32; n_axes], vec![0.0f32; n_axes]);
    for m in masters.iter() {
        for a in 0..n_axes {
            min_v[a] = min_v[a].min(m.loc[a]);
            max_v[a] = max_v[a].max(m.loc[a]);
        }
    }
    let mut regions: Vec<Vec<(f32, f32, f32)>> = masters
        .iter()
        .map(|m| {
            (0..n_axes)
                .map(|a| {
                    let v = m.loc[a];
                    if v > 0.0 {
                        (0.0, v, max_v[a])
                    } else if v < 0.0 {
                        (min_v[a], v, 0.0)
                    } else {
                        (0.0, 0.0, 0.0)
                    }
                })
                .collect()
        })
        .collect();
    for i in 0..regions.len() {
        for j in 0..i {
            let prev = regions[j].clone();
            let same_axes = (0..n_axes).all(|a| (prev[a].1 != 0.0) == (regions[i][a].1 != 0.0));
            if !same_axes {
                continue;
            }
            let relevant = (0..n_axes).all(|a| {
                let (lower, peak, upper) = regions[i][a];
                peak == 0.0 || prev[a].1 == peak || (lower < prev[a].1 && prev[a].1 < upper)
            });
            if !relevant {
                continue;
            }
            let mut best: Vec<(usize, (f32, f32, f32))> = Vec::new();
            let mut best_ratio = -1.0f32;
            for a in 0..n_axes {
                if prev[a].1 == 0.0 {
                    continue;
                }
                let val = prev[a].1;
                let (lower, peak, upper) = regions[i][a];
                let (cut, ratio) = if val < peak {
                    ((val, peak, upper), (val - peak) / (lower - peak))
                } else if peak < val {
                    ((lower, peak, val), (val - peak) / (upper - peak))
                } else {
                    continue;
                };
                if ratio > best_ratio {
                    best.clear();
                    best_ratio = ratio;
                }
                if ratio == best_ratio {
                    best.push((a, cut));
                }
            }
            for (a, cut) in best {
                regions[i][a] = cut;
            }
        }
    }
    for (m, r) in masters.iter_mut().zip(regions) {
        m.support = r;
    }
}

/// `avar`: the non-linear axis maps, identity for axes without one.
fn encode_avar(model: &VariationModel) -> Vec<u8> {
    let mut w = BinWriter::new();
    w.u16(1);
    w.u16(0);
    w.u16(0);
    w.u16(model.axes.len() as u16);
    for map in &model.maps {
        let identity = [(-1.0f32, -1.0f32), (0.0, 0.0), (1.0, 1.0)];
        let pairs: &[(f32, f32)] = if map.len() >= 3 { map } else { &identity };
        w.u16(pairs.len() as u16);
        for (a, b) in pairs {
            w.f2dot14(*a);
            w.f2dot14(*b);
        }
    }
    w.finish()
}

/// Design axes a variable export of `project` will contain: only axes along which at
/// least one master really moves. Empty when there is nothing to vary.
pub fn variation_axes(project: &FontProject) -> Vec<DesignAxis> {
    build_variation_model(project).map(|m| m.axes).unwrap_or_default()
}

/// Delta of an untouched point between two touched ones, along one axis, as the format defines it.
fn inferred_delta(at: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let ((pa, da), (pb, db)) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    if pa == pb {
        return if da == db { da } else { 0.0 };
    }
    if at <= pa {
        da
    } else if at >= pb {
        db
    } else {
        da + (at - pa) / (pb - pa) * (db - da)
    }
}

/// Points whose deltas have to be stored; all others follow from their neighbours to within half
/// a unit. The four phantom points come last.
fn needed_points(g: &CompiledGlyph, dx: &[f32], dy: &[f32]) -> Vec<usize> {
    if !g.parts.is_empty() {
        return (0..dx.len()).filter(|&i| dx[i].round() != 0.0 || dy[i].round() != 0.0).collect();
    }
    let mut keep = Vec::new();
    let mut start = 0;
    for c in &g.contours {
        let n = c.len();
        let d = |i: usize| (dx[start + i % n], dy[start + i % n]);
        let p = |i: usize| (c[i % n].x as f32, c[i % n].y as f32);
        let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() <= 0.5 && (a.1 - b.1).abs() <= 0.5;
        if (0..n).all(|i| d(i).0.round() == 0.0 && d(i).1.round() == 0.0) {
            start += n;
            continue;
        }
        // Rounded, because the stored deltas are.
        let r = |i: usize| (d(i).0.round(), d(i).1.round());
        keep.push(start);
        if !(1..n).all(|i| close(d(i), r(0))) {
            let mut from = 0;
            while from < n {
                // The furthest point from which everything in between still follows.
                let mut to = from + 1;
                while to < n && (from + 1..=to).all(|i| {
                    let q = p(i);
                    let end = to + 1;
                    close(
                        d(i),
                        (
                            inferred_delta(q.0, (p(from).0, r(from).0), (p(end).0, r(end).0)),
                            inferred_delta(q.1, (p(from).1, r(from).1), (p(end).1, r(end).1)),
                        ),
                    )
                }) {
                    to += 1;
                }
                if to < n {
                    keep.push(start + to);
                }
                from = to;
            }
            // One touched point alone would move the whole contour.
            if keep.last() == Some(&start) {
                keep.push(start + n - 1);
            }
        }
        start += n;
    }
    keep.extend((start..start + 4).filter(|&i| dx[i].round() != 0.0 || dy[i].round() != 0.0));
    keep
}

/// Packed point numbers: a count, then runs of differences.
fn pack_points(points: &[usize]) -> Vec<u8> {
    let mut out = Vec::new();
    if points.len() < 0x80 {
        out.push(points.len() as u8);
    } else {
        out.extend_from_slice(&(0x8000 | points.len() as u16).to_be_bytes());
    }
    let mut prev = 0;
    let steps: Vec<usize> = points.iter().map(|&p| p - std::mem::replace(&mut prev, p)).collect();
    let mut i = 0;
    while i < steps.len() {
        let wide = steps[i] > 0xFF;
        let run = steps[i..].iter().take(128).take_while(|s| (**s > 0xFF) == wide).count();
        out.push((run - 1) as u8 | if wide { 0x80 } else { 0 });
        for s in &steps[i..i + run] {
            if wide {
                out.extend_from_slice(&(*s as u16).to_be_bytes());
            } else {
                out.push(*s as u8);
            }
        }
        i += run;
    }
    out
}

/// What each region adds to the points of a glyph. `base` holds the points in the default
/// master, `at` gives them for another layer (`None` when it does not match). `sigma` says that
/// the curved paths of points between masters count too.
fn glyph_regions(
    model: &VariationModel,
    glyph: &Glyph,
    base: &[(f32, f32)],
    at: &dyn Fn(&GlyphLayer, &str) -> Option<Vec<(f32, f32)>>,
    sigma: bool,
) -> Vec<GvarRegion> {
    let Some(def_layer) = glyph.layers.get(&model.default_master) else {
        return Vec::new();
    };
    let make_deltas = |layer: &GlyphLayer, master: &str| -> Option<(Vec<f32>, Vec<f32>)> {
        let pts = at(layer, master).filter(|p| p.len() == base.len())?;
        Some(base.iter().zip(&pts).map(|(a, b)| (b.0 - a.0, b.1 - a.1)).unzip())
    };

    // Only the masters that have this glyph shape its regions.
    let diffs: Vec<Option<(Vec<f32>, Vec<f32>)>> = model
        .masters
        .iter()
        .map(|vm| glyph.layers.get(&vm.name).filter(|l| crate::variations::can_interpolate(def_layer, l)).and_then(|l| make_deltas(l, &vm.name)))
        .collect();
    let part = model.only(&diffs.iter().map(Option::is_some).collect::<Vec<_>>());
    let mut diffs: BTreeMap<&str, (Vec<f32>, Vec<f32>)> = model.masters.iter().zip(diffs).filter_map(|(m, d)| Some((m.name.as_str(), d?))).collect();

    let mut regions: Vec<GvarRegion> = Vec::new();
    // Deltas of the master at the positive end of `wght`, for the Sigma residual below.
    let mut heavy_deltas: Option<(usize, Vec<f32>, Vec<f32>)> = None;

    for vm in &part.masters {
        let Some((mut dx, mut dy)) = diffs.remove(vm.name.as_str()) else { continue };
        // Take away what the earlier masters already contribute at this location.
        for r in &regions {
            let sc = support_scalar(&vm.loc, &r.support);
            if sc != 0.0 {
                for i in 0..dx.len() {
                    dx[i] -= r.dx[i] * sc;
                    dy[i] -= r.dy[i] * sc;
                }
            }
        }
        let on_axis: Vec<usize> = (0..vm.loc.len()).filter(|&a| vm.loc[a] != 0.0).collect();
        if let [axis] = on_axis.as_slice() {
            if model.axes[*axis].tag == "wght" && vm.loc[*axis] > 0.999 && regions.iter().all(|r| r.support[*axis].1 <= 0.0) {
                heavy_deltas = Some((*axis, dx.clone(), dy.clone()));
            }
        }
        regions.push(GvarRegion { support: vm.support.clone(), dx, dy });
    }
    regions.retain(|r| r.dx.iter().any(|d| d.round() != 0.0) || r.dy.iter().any(|d| d.round() != 0.0));

    // FontLab 9 Sigma Non-Linear Trajectory -> Intermediate gvar Region at wght=600!
    // Bakes the non-linear residual directly into the binary Variable Font.
    // (`interpolate_glyph_at_weight` works on the Thin/Regular/Black master naming.)
    if let (false, Some((axis, bdx, bdy)), true) = (
        !sigma || def_layer.sigma_trajectories.is_empty(),
        &heavy_deltas,
        model.default_master == "Regular",
    ) {
        let (axis_def, axis_max) = (model.axes[*axis].default, model.axes[*axis].max);
        if axis_max > axis_def + 2.0 {
            let sigma_wght = 600.0f32.clamp(axis_def + 1.0, axis_max - 1.0);
            let peak = (sigma_wght - axis_def) / (axis_max - axis_def);
            if let Some(sigma_layer) = interpolate_glyph_at_weight(glyph, sigma_wght) {
                if let Some((sdx, sdy)) = make_deltas(&sigma_layer, &model.default_master) {
                    let mut res_x = Vec::with_capacity(sdx.len());
                    let mut res_y = Vec::with_capacity(sdy.len());
                    for i in 0..sdx.len() {
                        res_x.push(sdx[i] - (bdx[i] * peak).round());
                        res_y.push(sdy[i] - (bdy[i] * peak).round());
                    }
                    if res_x.iter().any(|&d| d != 0.0) || res_y.iter().any(|&d| d != 0.0) {
                        let mut support = vec![(0.0, 0.0, 0.0); model.axes.len()];
                        support[*axis] = (0.0, peak, 1.0);
                        regions.push(GvarRegion { support, dx: res_x, dy: res_y });
                    }
                }
            }
        }
    }

    regions
}

/// `VVAR`: advance heights that differ between masters. `None` when none does.
fn encode_vvar(project: &FontProject, model: &VariationModel, order: &[&str]) -> Option<Vec<u8>> {
    if !project.has_vertical() {
        return None;
    }
    let rows: Vec<Vec<(Support, i16)>> = order.iter().map(|name| {
        let Some(g) = project.glyphs.get(*name) else { return Vec::new() };
        let have: Vec<bool> = model.masters.iter().map(|m| g.layers.contains_key(&m.name)).collect();
        let part = model.only(&have);
        let home = project.vertical_of(g, &model.default_master).0.round();
        let diffs: Vec<f32> = part.masters.iter().map(|m| project.vertical_of(g, &m.name).0.round() - home).collect();
        part.masters.iter().zip(part.deltas(&diffs)).filter(|(_, d)| *d != 0).map(|(m, d)| (m.support.clone(), d)).collect()
    }).collect();
    rows.iter().any(|r| !r.is_empty()).then(|| metric_variations(model.axes.len(), &rows, 4))
}

/// The `gvar` data of a glyph, and its advance deltas for `HVAR`.
fn build_glyph_variation_data(
    project: &FontProject,
    model: &VariationModel,
    glyph: &Glyph,
    default_compiled: &CompiledGlyph,
) -> (Vec<u8>, Vec<(Support, i16)>) {
    let Some(def_layer) = glyph.layers.get(&model.default_master) else {
        return Default::default();
    };
    let plan = variable_plan(project, model, glyph);
    let composite = !default_compiled.parts.is_empty();
    // 4 TrueType phantom points follow: (0,0), (advanceWidth,0), (0,0), (0,0). An empty glyph
    // still varies its advance through them.
    // The last two are the ends of the vertical advance.
    let upright = project.has_vertical();
    let with_phantoms = |mut pts: Vec<(f32, f32)>, advance: u16, master: &str| {
        let (height, origin) = if upright { project.vertical_of(glyph, master) } else { (0.0, 0.0) };
        pts.extend([(0.0, 0.0), (advance as f32, 0.0), (0.0, origin.round()), (0.0, origin.round() - height.round())]);
        pts
    };
    let points = |g: &CompiledGlyph, layer: &GlyphLayer, master: &str| {
        let pts = if composite {
            // A composite varies through one point per part: its offset.
            layer.elements.iter().filter(|e| e.visible).map(|e| (e.offset.x.round(), e.offset.y.round())).collect()
        } else {
            g.flat_points().iter().map(|p| (p.x as f32, p.y as f32)).collect()
        };
        with_phantoms(pts, g.advance_width, master)
    };
    let at = |layer: &GlyphLayer, master: &str| Some(points(&project_glyph_to_compiled(project, glyph, layer, master, &plan), layer, master));
    let regions = glyph_regions(model, glyph, &points(default_compiled, def_layer, &model.default_master), &at, !composite);
    if regions.is_empty() {
        return Default::default();
    }
    // The advance delta of each region, for `HVAR` (second phantom point).
    let advances = regions.iter().map(|r| (r.support.clone(), r.dx[r.dx.len() - 3].round() as i16)).collect();

    let mut tuples = Vec::with_capacity(regions.len());
    for r in &regions {
        let round = |v: &[f32]| -> Vec<i16> { v.iter().map(|d| d.round().clamp(-32768.0, 32767.0) as i16).collect() };
        let (dx, dy) = (round(&r.dx), round(&r.dy));
        let mut tuple_data = vec![0x00]; // all points in glyph
        tuple_data.extend_from_slice(&pack_deltas(&dx));
        tuple_data.extend_from_slice(&pack_deltas(&dy));
        // Points a rasterizer works out by itself (IUP) can be left out.
        let keep = needed_points(default_compiled, &r.dx, &r.dy);
        if keep.len() < dx.len() && !keep.is_empty() {
            let mut fewer = pack_points(&keep);
            fewer.extend_from_slice(&pack_deltas(&keep.iter().map(|&i| dx[i]).collect::<Vec<_>>()));
            fewer.extend_from_slice(&pack_deltas(&keep.iter().map(|&i| dy[i]).collect::<Vec<_>>()));
            if fewer.len() < tuple_data.len() {
                tuple_data = fewer;
            }
        }

        tuples.push((&r.support, tuple_data));
    }
    let mut out = BinWriter::new();
    out.bytes(&tuple_variations(&tuples, 0));
    out.pad4();
    (out.finish(), advances)
}

/// The point plan shared by the default master and every master compatible with it.
fn variable_plan(project: &FontProject, model: &VariationModel, glyph: &Glyph) -> PointPlan {
    let Some(def) = glyph.layers.get(&model.default_master) else { return PointPlan::default() };
    let mut names = vec![model.default_master.as_str()];
    names.extend(model.masters.iter().map(|m| m.name.as_str()).filter(|n| {
        glyph.layers.get(*n).is_some_and(|l| crate::effects::compatible(project, def, l))
    }));
    let upm = project.masters.iter().find(|m| m.name == model.default_master).map_or(1000.0, |m| m.metrics.upm);
    // Hints set by hand look for the points they were set on.
    let by_hand = !own_hints(project, def, &model.default_master).is_empty();
    point_plan(project, glyph, &names, upm, !by_hand)
}

/// `(start, peak, end)` per axis.
type Support = Vec<(f32, f32, f32)>;

/// An ItemVariationStore with one delta row per item, a column per region.
fn encode_variation_store(axis_count: usize, regions: &[Support], rows: &[Vec<i16>]) -> Vec<u8> {
    encode_variation_stores(axis_count, regions, &[((0..regions.len() as u16).collect(), rows)])
}

/// An ItemVariationStore with several data sets: the regions each one uses, and its rows.
fn encode_variation_stores(axis_count: usize, regions: &[Support], sets: &[(Vec<u16>, &[Vec<i16>])]) -> Vec<u8> {
    let mut w = BinWriter::new();
    w.u16(1); // format
    let list = 8 + 4 * sets.len();
    w.u32(list as u32); // region list
    w.u16(sets.len() as u16);
    let mut at = list + 4 + regions.len() * axis_count * 6;
    for (used, rows) in sets {
        w.u32(at as u32);
        at += 6 + 2 * used.len() + 2 * used.len() * rows.len();
    }
    w.u16(axis_count as u16);
    w.u16(regions.len() as u16);
    for &(lo, peak, hi) in regions.iter().flatten() {
        let on = if peak == 0.0 { 0.0 } else { 1.0 };
        for v in [lo * on, peak, hi * on] {
            w.f2dot14(v);
        }
    }
    for (used, rows) in sets {
        w.u16(rows.len() as u16);
        w.u16(if rows.is_empty() { 0 } else { used.len() as u16 }); // every column is 16 bits wide
        w.u16(used.len() as u16);
        used.iter().for_each(|i| w.u16(*i));
        rows.iter().flatten().for_each(|d| w.i16(*d));
    }
    w.finish()
}

/// `HVAR`: advance deltas, identical to the ones in `gvar`, one row per glyph.
fn encode_hvar(axis_count: usize, advances: &[Vec<(Support, i16)>]) -> Vec<u8> {
    metric_variations(axis_count, advances, 3)
}

/// `HVAR` and `VVAR` alike: the store, then `maps` offsets to index maps, all left out.
fn metric_variations(axis_count: usize, advances: &[Vec<(Support, i16)>], maps: u32) -> Vec<u8> {
    let mut regions: Vec<Support> = Vec::new();
    for (s, _) in advances.iter().flatten() {
        if !regions.contains(s) {
            regions.push(s.clone());
        }
    }
    let rows: Vec<Vec<i16>> = advances
        .iter()
        .map(|g| regions.iter().map(|r| g.iter().find(|(s, _)| s == r).map_or(0, |(_, d)| *d)).collect())
        .collect();
    let mut w = BinWriter::new();
    w.u16(1);
    w.u16(0);
    w.u32(8 + 4 * maps); // variation store
    for _ in 0..maps {
        w.u32(0); // no index map: item n is glyph n
    }
    w.bytes(&encode_variation_store(axis_count, &regions, &rows));
    w.finish()
}

/// `MVAR`: font-wide metrics that differ between masters. `None` when they are all equal.
fn encode_mvar(project: &FontProject, model: &VariationModel) -> Option<Vec<u8>> {
    let metrics = |name: &str| project.masters.iter().find(|m| m.name == name).map(|m| &m.metrics);
    let base = metrics(&model.default_master)?;
    type Get = fn(&FontMetrics) -> f32;
    let fields: [(&[u8; 4], Get); 7] = [
        (b"cpht", |m| m.cap_height),
        (b"hasc", |m| m.typo_ascender),
        (b"hcla", |m| m.win_values().0),
        (b"hcld", |m| m.win_values().1),
        (b"hdsc", |m| m.typo_descender),
        (b"hlgp", |m| m.typo_line_gap),
        (b"xhgt", |m| m.x_height),
    ];
    let mut rows: Vec<Vec<i16>> = Vec::new();
    let mut tags: Vec<&[u8; 4]> = Vec::new();
    for (tag, get) in fields {
        let mut deltas: Vec<f32> = Vec::new();
        for (i, vm) in model.masters.iter().enumerate() {
            let mut d = metrics(&vm.name).map_or(0.0, |m| get(m).round() - get(base).round());
            for (e, earlier) in model.masters[..i].iter().zip(&deltas) {
                d -= earlier * support_scalar(&vm.loc, &e.support);
            }
            deltas.push(d);
        }
        if deltas.iter().any(|d| d.round() != 0.0) {
            rows.push(deltas.iter().map(|d| d.round().clamp(-32768.0, 32767.0) as i16).collect());
            tags.push(tag);
        }
    }
    if tags.is_empty() {
        return None;
    }
    let supports: Vec<Support> = model.masters.iter().map(|m| m.support.clone()).collect();
    let mut w = BinWriter::new();
    w.u16(1);
    w.u16(0);
    w.u16(0);
    w.u16(8); // value record size
    w.u16(tags.len() as u16);
    w.u16((12 + 8 * tags.len()) as u16);
    for (i, tag) in tags.iter().enumerate() {
        w.bytes(&tag[..]);
        w.u16(0);
        w.u16(i as u16);
    }
    w.bytes(&encode_variation_store(model.axes.len(), &supports, &rows));
    Some(w.finish())
}

/// `gvar`, and the advance deltas per glyph for `HVAR`.
fn encode_gvar(project: &FontProject, model: &VariationModel, glyphs: &[CompiledGlyph]) -> (Vec<u8>, Vec<Vec<(Support, i16)>>) {
    let mut advances = Vec::with_capacity(glyphs.len());
    let mut data_array = Vec::new();
    let mut offsets: Vec<u32> = Vec::with_capacity(glyphs.len() + 1);

    for cg in glyphs {
        offsets.push(data_array.len() as u32);
        let (data, adv) = project.glyphs.get(&cg.name).map(|g| build_glyph_variation_data(project, model, g, cg)).unwrap_or_default();
        data_array.extend_from_slice(&data);
        advances.push(adv);
    }
    offsets.push(data_array.len() as u32);

    let mut w = BinWriter::new();
    w.u16(1); // majorVersion
    w.u16(0); // minorVersion
    w.u16(model.axes.len() as u16); // axisCount
    w.u16(0); // sharedTupleCount
    w.u32(20); // sharedTuplesOffset
    w.u16(glyphs.len() as u16); // glyphCount
    w.u16(0x0001); // flags = 32-bit offsets
    let array_offset = 20 + (offsets.len() as u32) * 4;
    w.u32(array_offset);
    for off in offsets {
        w.u32(off);
    }
    w.bytes(&data_array);
    (w.finish(), advances)
}

// ============================================================================
// SFNT Assembly & Public Compilation API
// ============================================================================

fn assemble_sfnt(tables: Vec<(&'static str, Vec<u8>)>) -> Vec<u8> {
    assemble_sfnt_as(0x0001_0000, tables) // TrueType outlines
}

fn assemble_sfnt_as(version: u32, mut tables: Vec<(&'static str, Vec<u8>)>) -> Vec<u8> {
    // An empty table is left out: `encode_gdef_for` gives nothing for a font with no use of GDEF.
    tables.retain(|t| !t.1.is_empty());
    tables.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

    let num_tables = tables.len() as u16;
    let mut max_p2: u16 = 1;
    let mut entry_sel: u16 = 0;
    while max_p2 * 2 <= num_tables {
        max_p2 *= 2;
        entry_sel += 1;
    }
    let search_range = max_p2 * 16;
    let range_shift = num_tables * 16 - search_range;

    let mut w = BinWriter::new();
    w.u32(version);
    w.u16(num_tables);
    w.u16(search_range);
    w.u16(entry_sel);
    w.u16(range_shift);

    let mut offset = 12 + (tables.len() as u32) * 16;
    let mut head_offset = 0usize;

    for (tag, data) in &tables {
        if *tag == "head" {
            head_offset = offset as usize;
        }
        let checksum = calc_table_checksum(data);
        let length = data.len() as u32;
        w.tag(tag);
        w.u32(checksum);
        w.u32(offset);
        w.u32(length);
        offset += (length + 3) & !3;
    }

    for (_, data) in &tables {
        w.bytes(data);
        w.pad4();
    }

    let mut sfnt = w.finish();
    // Patch head.checkSumAdjustment = 0xB1B0AFBA - fullFontChecksum
    let full_sum = calc_table_checksum(&sfnt);
    let adj = 0xB1B0_AFBAu32.wrapping_sub(full_sum);
    if head_offset + 12 <= sfnt.len() {
        sfnt[head_offset + 8..head_offset + 12].copy_from_slice(&adj.to_be_bytes());
    }
    sfnt
}

pub(crate) use crate::instances::view as static_view;

/// Whether an export adds a `space` glyph. Not to a font whose colour tables are kept as they
/// are: they name glyphs by number, and a new glyph would shift the numbers.
pub(crate) fn lacks_space(project: &FontProject) -> bool {
    let c = &project.color;
    let kept = !c.raw.is_empty() && c.raw_order.len() == project.glyphs.len() && c.raw_order.iter().all(|n| project.glyphs.get(n).is_some());
    !kept && !project.glyphs.iter().any(|(n, g)| n == "space" || g.all_unicodes().contains(&0x20))
}

/// Glyph names in the order of a static export.
pub(crate) fn static_glyph_names(project: &FontProject) -> Vec<String> {
    let project = &*crate::glyph_meta::exported(project);
    let mut out = vec![".notdef".to_string()];
    if lacks_space(project) {
        out.push("space".into());
    }
    out.extend(project.ordered_glyphs().into_iter().filter(|(n, g)| *n != ".notdef" && !g.layers.is_empty()).map(|(n, _)| n.clone()));
    out
}

/// What the compiled glyphs are for.
enum PointUse<'a> {
    Static,
    /// Every on-curve point is stored, so instructions can refer to it.
    Hinted,
    Variable(&'a VariationModel),
}

fn compile_glyph(project: &FontProject, master_name: &str, g: &Glyph, points: &PointUse) -> Option<CompiledGlyph> {
    let upm = project.masters.iter().find(|m| m.name == master_name).or_else(|| project.masters.first()).map_or(2048.0, |m| m.metrics.upm);
    let ly = g.layers.get(master_name).or_else(|| g.layers.get("Regular")).or_else(|| g.layers.values().next())?;
    let plan = match points {
        PointUse::Variable(model) => variable_plan(project, model, g),
        other => point_plan(project, g, &[ly.master_name.as_str()], upm, !matches!(other, PointUse::Hinted)),
    };
    Some(project_glyph_to_compiled(project, g, ly, master_name, &plan))
}

fn collect_compiled_glyphs(project: &FontProject, master_name: &str, points: PointUse) -> Vec<CompiledGlyph> {
    let upm = project
        .masters
        .iter()
        .find(|m| m.name == master_name)
        .or_else(|| project.masters.first())
        .map(|m| m.metrics.upm)
        .unwrap_or(2048.0);
    let compile = |g: &Glyph| compile_glyph(project, master_name, g, &points);

    // Glyph 0 is the project's own `.notdef` when it has one, otherwise a synthesized box.
    let notdef = project
        .glyphs
        .get(".notdef")
        .and_then(compile)
        .map(|mut g| {
            g.unicode = None;
            g.extra_unicodes.clear();
            g
        })
        .unwrap_or_else(|| make_notdef_glyph(upm));
    let mut glyphs = vec![notdef];

    // A `space` is synthesized only when the project neither has one nor maps U+0020.
    if lacks_space(project) {
        glyphs.push(make_space_glyph(upm));
    }
    for (gname, g) in project.ordered_glyphs() {
        if gname == ".notdef" {
            continue;
        }
        if let Some(cg) = compile(g) {
            glyphs.push(cg);
        }
    }
    let model = if let PointUse::Variable(m) = &points { Some(*m) } else { None };
    find_composites(project, master_name, &mut glyphs, model);
    glyphs
}

fn mark_overlaps(glyphs: &mut [CompiledGlyph], overlapping: &std::collections::BTreeSet<String>) {
    glyphs.iter_mut().for_each(|g| g.overlaps = overlapping.contains(&g.name));
}

/// Offsets of a layer that is nothing but unscaled components, by glyph index.
fn layer_parts(layer: &GlyphLayer, gids: &BTreeMap<String, u16>) -> Option<Vec<(u16, i16, i16)>> {
    let parts: Option<Vec<_>> = layer
        .elements
        .iter()
        .filter(|e| e.visible)
        .map(|e| {
            let whole = |v: f32| (v - v.round()).abs() < 0.01 && v.abs() < 16000.0;
            let plain = e.contours.is_empty() && e.scale == crate::model::Pt::new(1.0, 1.0) && whole(e.offset.x) && whole(e.offset.y);
            let gid = gids.get(e.component_ref.as_ref().filter(|_| e.location.is_empty())?).copied()?;
            plain.then_some((gid, e.offset.x.round() as i16, e.offset.y.round() as i16))
        })
        .collect();
    parts.filter(|p| !p.is_empty())
}

/// Do the parts, moved into place, give this outline? Written out midpoints may be rounded
/// another way.
fn parts_match(whole: &CompiledGlyph, parts: &[(u16, i16, i16)], of: &dyn Fn(u16) -> Option<Vec<Vec<TtPoint>>>) -> bool {
    let mut at = 0;
    for &(gid, dx, dy) in parts {
        let Some(child) = of(gid) else { return false };
        for c in child {
            let fits = whole.contours.get(at).is_some_and(|w| {
                let n = w.len();
                n == c.len()
                    && (0..n).all(|i| {
                        let (a, b) = (w[i], c[i]);
                        let slack = (a.on_curve && !w[(i + 1) % n].on_curve && !w[(i + n - 1) % n].on_curve) as i32;
                        a.on_curve == b.on_curve && (a.x as i32 - b.x as i32 - dx as i32).abs() <= slack && (a.y as i32 - b.y as i32 - dy as i32).abs() <= slack
                    })
            });
            if !fits {
                return false;
            }
            at += 1;
        }
    }
    at == whole.contours.len()
}

/// Store glyphs made only of components as composites, where that keeps every point.
fn find_composites(project: &FontProject, master: &str, glyphs: &mut [CompiledGlyph], model: Option<&VariationModel>) {
    let gids: BTreeMap<String, u16> = glyphs.iter().enumerate().map(|(i, g)| (g.name.clone(), i as u16)).collect();
    let pick = |g: &'_ Glyph, m: &str| -> Option<GlyphLayer> { g.layers.get(m).cloned() };
    let upm = project.masters.iter().find(|m| m.name == master).or_else(|| project.masters.first()).map_or(2048.0, |m| m.metrics.upm);
    // Outline of a part in the usual point order, not the one its own program asks for.
    let usual = |gid: u16, m: &str| -> Option<Vec<Vec<TtPoint>>> {
        let g = Glyph { instructions: None, tt_commands: Default::default(), ..project.glyphs.get(&glyphs[gid as usize].name)?.clone() };
        let plan = match model {
            Some(model) => variable_plan(project, model, &g),
            None => point_plan(project, &g, &[m], upm, false),
        };
        Some(project_glyph_to_compiled(project, &g, g.layers.get(m)?, m, &plan).contours)
    };
    let mut found = Vec::new();
    for (i, cg) in glyphs.iter().enumerate() {
        // Commands of a glyph made of parts need its points written out.
        let Some(g) = project.glyphs.get(&cg.name).filter(|_| !cg.pinned) else { continue };
        let Some(parts) = pick(g, master).and_then(|l| layer_parts(&l, &gids)) else { continue };
        if cg.contours.is_empty() || parts.iter().any(|p| p.0 as usize == i) || !parts_match(cg, &parts, &|gid| if glyphs[gid as usize].kept || glyphs[gid as usize].pinned { usual(gid, master) } else { Some(glyphs[gid as usize].contours.clone()) }) {
            continue;
        }
        // In a variable font the parts have to give the outline of every other master too.
        let everywhere = model.map_or(true, |model| {
            let plan = variable_plan(project, model, g);
            model.masters.iter().all(|vm| {
                // Without a drawing in this master the parts are simply interpolated.
                let Some(l) = g.layers.get(&vm.name) else { return true };
                layer_parts(l, &gids).is_some_and(|q| {
                    q.iter().map(|p| p.0).eq(parts.iter().map(|p| p.0)) && parts_match(&project_glyph_to_compiled(project, g, l, &vm.name, &plan), &q, &|gid| usual(gid, &vm.name))
                })
            })
        });
        if everywhere {
            found.push((i, parts));
        }
    }
    for (i, parts) in found {
        glyphs[i].parts = parts;
    }
}

/// A font of bitmap pictures alone has no outlines to carry: an empty `glyf` beside `CBDT`
/// would have some renderers draw nothing.
fn drop_empty_outlines(project: &FontProject, tables: &mut Vec<(&'static str, Vec<u8>)>) {
    let drawn = project.glyphs.values().flat_map(|g| g.layers.values()).flat_map(|l| &l.elements).any(|e| !e.contours.is_empty() || e.component_ref.is_some());
    if !drawn && tables.iter().any(|t| t.0 == "CBDT") {
        tables.retain(|t| !["glyf", "loca", "cvt ", "fpgm", "prep", "gasp"].contains(&t.0));
    }
}

/// `COLR`/`CPAL`, other colour tables and kept snapshots for this glyph order: of a variable
/// font, or of one master.
fn color_tables(project: &FontProject, glyphs: &[CompiledGlyph], of: Result<&VariationModel, &str>) -> Vec<(&'static str, Vec<u8>)> {
    let order: Vec<String> = glyphs.iter().map(|g| g.name.clone()).collect();
    let mut out = crate::color_fonts::export_color(project, &order, of.ok());
    out.extend(crate::font_snapshots::table(project, &order, of.err()));
    out
}

fn global_bbox(glyphs: &[CompiledGlyph]) -> (i16, i16, i16, i16) {
    let mut x0 = i16::MAX;
    let mut y0 = i16::MAX;
    let mut x1 = i16::MIN;
    let mut y1 = i16::MIN;
    for g in glyphs {
        if let Some((gx0, gy0, gx1, gy1)) = g.bbox() {
            x0 = x0.min(gx0);
            y0 = y0.min(gy0);
            x1 = x1.max(gx1);
            y1 = y1.max(gy1);
        }
    }
    if x0 == i16::MAX {
        (0, 0, 1000, 1000)
    } else {
        (x0, y0, x1, y1)
    }
}

/// Fast minimal TrueType binary for OpenType shaping (`proof::Shaper` / Notepad).
///
/// Preserves exact glyph order, `cmap`, `hmtx`, `hhea`, `OS/2`, `GDEF`, `GPOS`, and `GSUB`
/// while skipping outline overlap-removal (`settle`) and Bézier-to-`glyf` conversion.
/// Without `GPOS` a shaper places marks by the size of the glyphs: then it is the whole font.
pub(crate) fn compile_shaping_ttf(project: &FontProject, master_name: &str) -> Vec<u8> {
    let whole = project;
    let project = &*crate::glyph_meta::exported(project);
    let project = &*static_view(project, master_name);
    let style = Style::of(project, master_name);
    let metrics = project
        .masters
        .iter()
        .find(|m| m.name == master_name)
        .or_else(|| project.masters.first())
        .map(|m| m.metrics.clone())
        .unwrap_or_default();

    let empty_glyph = |name: String, unicode: Option<u32>, extra_unicodes: Vec<u32>, advance_width: u16| CompiledGlyph {
        name,
        unicode,
        extra_unicodes,
        advance_width,
        contours: Vec::new(),
        parts: Vec::new(),
        part_flags: Vec::new(),
        kept: false,
        sources: Vec::new(),
        pinned: false,
        overlaps: false,
    };

    let mut glyphs: Vec<CompiledGlyph> = Vec::with_capacity(project.glyphs.len() + 2);
    let nd_aw = project
        .glyphs
        .get(".notdef")
        .and_then(|g| g.layers.get(master_name).or_else(|| g.layers.values().next()))
        .map_or(500, |l| l.advance_width.round().clamp(0.0, u16::MAX as f32) as u16);
    glyphs.push(empty_glyph(".notdef".into(), None, Vec::new(), nd_aw));

    if lacks_space(project) {
        let sp_aw = (metrics.upm * 0.25).round().clamp(0.0, u16::MAX as f32) as u16;
        glyphs.push(empty_glyph("space".into(), Some(0x20), Vec::new(), sp_aw));
    }

    for (gname, glyph) in project.ordered_glyphs() {
        if gname == ".notdef" || glyph.layers.is_empty() {
            continue;
        }
        let aw = glyph
            .layers
            .get(master_name)
            .or_else(|| glyph.layers.get("Regular"))
            .or_else(|| glyph.layers.values().next())
            .map_or(0, |l| l.advance_width.round().clamp(0.0, u16::MAX as f32) as u16);
        glyphs.push(empty_glyph(gname.clone(), glyph.unicode, glyph.extra_unicodes.clone(), aw));
    }

    let (glyf, loca) = encode_glyf_and_loca(&glyphs);
    let bbox = (0, metrics.descender.round() as i16, metrics.upm.round() as i16, metrics.ascender.round() as i16);
    let name_entries = static_names(project, master_name);
    let glyph_order: Vec<(String, Option<u32>)> = glyphs.iter().map(|g| (g.name.clone(), g.unicode)).collect();
    let name_to_gid: BTreeMap<String, u16> = glyphs.iter().enumerate().map(|(i, g)| (g.name.clone(), i as u16)).collect();

    let mut tables = vec![
        ("GDEF", crate::ot_layout::static_gdef(project, &glyph_order, &name_to_gid, master_name)),
        ("OS/2", encode_os2(project, &metrics, &glyphs, &style)),
        ("cmap", encode_cmap(&glyphs)),
        ("glyf", glyf),
        ("head", encode_head(metrics.upm.round() as u16, bbox, &style, 0x000B, &project.version)),
        ("hhea", encode_hhea(&metrics, &glyphs)),
        ("hmtx", encode_hmtx(&glyphs)),
        ("loca", loca),
        ("maxp", encode_maxp(&glyphs)),
        ("name", encode_name(&name_entries)),
        ("post", encode_post(&glyphs, &crate::glyph_meta::export_names(project), metrics.italic_angle, underline_of(project, metrics.upm))),
    ];
    let Some(gpos) = crate::ot_layout::encode_gpos(project, &name_to_gid, None) else { return compile_static_ttf(whole, master_name) };
    tables.push(("GPOS", gpos));
    if let Some(gsub) = crate::ot_layout::encode_gsub(project, &name_to_gid) {
        tables.push(("GSUB", gsub));
    }
    assemble_sfnt(tables)
}

/// Compile a single static master (e.g. `"Regular"`, `"Thin"`, `"Black"`) into a
/// spec-compliant, installable TrueType `.ttf` binary.
pub fn compile_static_ttf(project: &FontProject, master_name: &str) -> Vec<u8> {
    let project = &*crate::glyph_meta::exported(project);
    let project = &*static_view(project, master_name);
    let (project, overlapping) = crate::outline_export::settle(project, &crate::outline_export::Target { clockwise: true, master: Some(master_name) });
    let project = &*project;
    let mut glyphs = collect_compiled_glyphs(project, master_name, PointUse::Static);
    mark_overlaps(&mut glyphs, &overlapping);
    let style = Style::of(project, master_name);
    let metrics = project
        .masters
        .iter()
        .find(|m| m.name == master_name)
        .or_else(|| project.masters.first())
        .map(|m| m.metrics.clone())
        .unwrap_or_default();

    let (glyf, loca) = encode_glyf_and_loca(&glyphs);
    let bbox = global_bbox(&glyphs);
    let mut name_entries = static_names(project, master_name);
    let stat = static_stat(project, &mut name_entries);

    let glyph_order: Vec<(String, Option<u32>)> = glyphs
        .iter()
        .map(|g| (g.name.clone(), g.unicode))
        .collect();
    let name_to_gid: BTreeMap<String, u16> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| (g.name.clone(), i as u16))
        .collect();

    let mut tables = vec![
        ("GDEF", crate::ot_layout::static_gdef(project, &glyph_order, &name_to_gid, master_name)),
        ("OS/2", encode_os2(project, &metrics, &glyphs, &style)),
        ("cmap", encode_cmap(&glyphs)),
        ("glyf", glyf),
        ("head", encode_head(metrics.upm.round() as u16, bbox, &style, 0x000B, &project.version)),
        ("hhea", encode_hhea(&metrics, &glyphs)),
        ("hmtx", encode_hmtx(&glyphs)),
        ("loca", loca),
        ("maxp", encode_maxp(&glyphs)),
        ("name", encode_name(&[name_entries, project.layout.name_records()].concat())),
        ("post", encode_post(&glyphs, &crate::glyph_meta::export_names(project), metrics.italic_angle, underline_of(project, metrics.upm))),
    ];
    if let Some(gpos) = crate::ot_layout::encode_gpos(project, &name_to_gid, None) {
        tables.push(("GPOS", gpos));
    }
    if let Some(gsub) = crate::ot_layout::encode_gsub(project, &name_to_gid) {
        tables.push(("GSUB", gsub));
    }
    tables.extend(vertical_tables(project, &metrics, master_name, glyphs.iter().map(|g| (g.name.as_str(), g.bbox().map(|b| (b.1, b.3))))));
    tables.extend(color_tables(project, &glyphs, Err(master_name)));
    tables.extend(stat);
    drop_empty_outlines(project, &mut tables);
    assemble_sfnt(tables)
}

/// Compile the full multi-master [`FontProject`] into a spec-compliant, installable
/// OpenType Variable Font (`-VF.ttf`) with `fvar`, `STAT`, and `gvar` (including
/// FontLab 9 **Sigma** non-linear intermediate delta regions!).
///
/// Only design axes along which a master really moves are written. A project with nothing
/// to vary (for example a single-master import) cannot be a variable font: this function
/// then falls back to a **static** font of the default master. Use
/// [`try_compile_variable_ttf`] to get the reason as an error instead.
pub fn compile_variable_ttf(project: &FontProject) -> Vec<u8> {
    try_compile_variable_ttf(project)
        .unwrap_or_else(|_| compile_static_ttf(project, &project.default_master_name()))
}

/// Like [`compile_variable_ttf`], but refuses with a clear message when the project has
/// no axis that varies instead of silently producing a static font.
/// A box of the design space (axis index, normalized minimum and maximum) and the lookups on there.
type SwapRecord = (Vec<(usize, f32, f32)>, Vec<u16>);

/// Turn bracket layers into glyphs of their own and substitutions that switch to them.
/// `None` when no glyph has a bracket layer on an exported axis.
fn bracket_swaps(project: &FontProject, model: &VariationModel) -> Result<Option<(FontProject, Vec<SwapRecord>)>, String> {
    // The same range in several glyphs is one lookup.
    type Area = Vec<(usize, f32, f32)>;
    let mut ranges: Vec<(Area, Vec<(String, String)>)> = Vec::new();
    let (swaps, extra) = crate::variations::swaps(project);
    'swap: for (from, to, conditions) in swaps {
        let mut area = Area::new();
        for (tag, min, max) in conditions {
            let Some(a) = model.axes.iter().position(|a| a.tag == tag) else {
                // An axis nothing varies on is not exported: the font stays at its default.
                match project.axes.iter().find(|a| a.tag == tag) {
                    Some(a) if min <= a.default && a.default <= max => continue,
                    _ => continue 'swap,
                }
            };
            let range = (a, model.normalize(a, min), model.normalize(a, max));
            if range.1 >= range.2 {
                continue 'swap;
            }
            area.push(range);
        }
        area.sort_by_key(|r| r.0);
        match ranges.iter_mut().find(|r| r.0 == area) {
            Some(r) => r.1.push((from, to)),
            None => ranges.push((area, vec![(from, to)])),
        }
    }
    if ranges.is_empty() {
        return Ok(None);
    }
    if ranges.len() > 8 {
        return Err(format!("{} different bracket ranges: at most 8 can be exported", ranges.len()));
    }
    let mut p = FontProject { undo_stack: Vec::new(), redo_stack: Vec::new(), ..project.clone() };
    p.glyphs.extend(extra.into_iter().map(|g| (g.name.clone(), g)));
    if !p.layout.has_gsub() {
        crate::fea::adopt(&mut p);
    }
    let l = &mut p.layout;
    let first = l.lookups.len() as u16;
    for (_, pairs) in &ranges {
        l.lookups.push(crate::gsub::Lookup { kind: 1, flag: 0, mark_set: None, subtables: vec![crate::gsub::Subtable::Single(pairs.clone())] });
        for (from, to) in pairs {
            if let Some(c) = l.glyph_class.get(from).copied() {
                l.glyph_class.insert(to.clone(), c);
            }
        }
    }
    let feature = l.features.iter().position(|f| f.0 == "rvrn").unwrap_or(l.features.len()) as u16;
    if feature as usize == l.features.len() {
        l.features.push(("rvrn".into(), Vec::new()));
    }
    let always = l.features[feature as usize].1.clone();
    if l.langsys.is_empty() {
        l.langsys.push(crate::gsub::LangSys { script: "DFLT".into(), lang: "dflt".into(), required: None, features: Vec::new() });
    }
    l.langsys.iter_mut().for_each(|s| {
        s.features.retain(|f| *f != feature);
        s.features.insert(0, feature);
    });

    // The first matching record wins, so overlaps come first with the lookups of all their ranges.
    let mut records: Vec<SwapRecord> = Vec::new();
    let mut subsets: Vec<u32> = (1..1u32 << ranges.len()).collect();
    subsets.sort_by_key(|s| std::cmp::Reverse(s.count_ones()));
    for set in subsets {
        let mut area: Vec<(usize, f32, f32)> = Vec::new();
        let members: Vec<usize> = (0..ranges.len()).filter(|i| set & (1 << i) != 0).collect();
        for &i in &members {
            for &(a, lo, hi) in &ranges[i].0 {
                match area.iter_mut().find(|b| b.0 == a) {
                    Some(b) => (b.1, b.2) = (b.1.max(lo), b.2.min(hi)),
                    None => area.push((a, lo, hi)),
                }
            }
        }
        if area.iter().all(|b| b.1 <= b.2) && !records.iter().any(|r| r.0 == area) {
            records.push((area, always.iter().copied().chain(members.iter().map(|&i| first + i as u16)).collect()));
        }
    }
    Ok(Some((p, records)))
}

/// `GSUB` 1.1: the `rvrn` feature gets other lookups inside each record's box.
fn with_feature_variations(gsub: &[u8], layout: &crate::gsub::LayoutModel, records: &[SwapRecord]) -> Vec<u8> {
    let feature = layout.features.iter().position(|f| f.0 == "rvrn").unwrap_or(0) as u16;
    let mut out = BinWriter::new();
    out.u16(1);
    out.u16(1);
    for at in [4, 6, 8] {
        out.u16(u16::from_be_bytes([gsub[at], gsub[at + 1]]) + 4);
    }
    out.u32(gsub.len() as u32 + 4);
    out.bytes(&gsub[10..]);

    let mut w = BinWriter::new();
    w.u16(1);
    w.u16(0);
    w.u32(records.len() as u32);
    let mut body = BinWriter::new();
    let base = 8 + records.len() * 8;
    for (area, lookups) in records {
        w.u32((base + body.buf.len()) as u32);
        body.u16(area.len() as u16);
        for i in 0..area.len() {
            body.u32((2 + area.len() * 4 + i * 8) as u32);
        }
        for (axis, lo, hi) in area {
            body.u16(1);
            body.u16(*axis as u16);
            body.f2dot14(*lo);
            body.f2dot14(*hi);
        }
        w.u32((base + body.buf.len()) as u32);
        body.u16(1);
        body.u16(0);
        body.u16(1);
        body.u16(feature);
        body.u32(12);
        body.u16(0);
        body.u16(lookups.len() as u16);
        lookups.iter().for_each(|l| body.u16(*l));
    }
    w.bytes(&body.finish());
    out.bytes(&w.finish());
    out.finish()
}

#[derive(Clone, Copy, PartialEq)]
enum Outlines {
    /// `glyf` and `gvar`, hinted like static fonts.
    Quadratic,
    QuadraticUnhinted,
    /// `CFF2`.
    Cubic,
}

pub fn try_compile_variable_ttf(project: &FontProject) -> Result<Vec<u8>, String> {
    compile_variable(project, Outlines::Quadratic)
}

/// [`try_compile_variable_ttf`] without instructions.
pub fn try_compile_variable_ttf_unhinted(project: &FontProject) -> Result<Vec<u8>, String> {
    compile_variable(project, Outlines::QuadraticUnhinted)
}

/// A variable `.otf`: cubic outlines and stem hints in a `CFF2` table, everything else as in
/// [`try_compile_variable_ttf`].
pub fn try_compile_variable_otf(project: &FontProject) -> Result<Vec<u8>, String> {
    compile_variable(project, Outlines::Cubic)
}

fn compile_variable(project: &FontProject, outlines: Outlines) -> Result<Vec<u8>, String> {
    let project = &*crate::glyph_meta::exported(project);
    let cubic = outlines == Outlines::Cubic;
    let model = build_variation_model(project)?;
    let swaps = bracket_swaps(project, &model)?;
    let project = swaps.as_ref().map_or(project, |s| &s.0);
    let default_master = model.default_master.clone();
    let (project, overlapping) = crate::outline_export::settle(project, &crate::outline_export::Target { clockwise: !cubic, master: None });
    let project = &*project;
    let mut glyphs = collect_compiled_glyphs(project, &default_master, PointUse::Variable(&model));
    mark_overlaps(&mut glyphs, &overlapping);
    let own = if outlines == Outlines::Quadratic { own_instructions(project, &default_master, &mut glyphs, Some(&model)) } else { None };
    let mut head_flags = 0x000B;
    let default_def = project.masters.iter().find(|m| m.name == default_master);
    let metrics = default_def.map(|m| m.metrics.clone()).unwrap_or_default();
    let style = Style::of(project, &default_master);

    // The outlines: `CFF2`, or `glyf` with `gvar`. `extents` is what the metrics tables measure.
    let mut extents = std::borrow::Cow::Borrowed(&glyphs);
    let (mut tables, advances) = if cubic {
        let cff = cff2::encode(project, &model, &glyphs, metrics.upm.round());
        for (g, b) in extents.to_mut().iter_mut().zip(&cff.boxes) {
            let corner = |x: i16, y: i16| TtPoint { x, y, on_curve: true, node: NO_NODE };
            g.contours = b.iter().map(|b| vec![corner(b.0, b.1), corner(b.2, b.3)]).collect();
        }
        (vec![("CFF2", cff.table), ("maxp", crate::otf_cff::encode_otf_maxp(glyphs.len() as u16))], cff.advances)
    } else {
        let (gvar, advances) = encode_gvar(project, &model, &glyphs);
        let mut tables = vec![("gvar", gvar)];
        let (glyf, loca) = if outlines == Outlines::Quadratic {
            let wide = model.font_wide(project);
            let (hinted, cvar) = match (own, &project.instructions) {
                (Some(t), Some(f)) => {
                    let full: Vec<Vec<i16>> = wide.masters.iter().map(|m| f.cvt_in(&m.name).to_vec()).collect();
                    (t, encode_cvar(&wide, &f.cvt, &full))
                }
                _ => {
                    let (programs, hints, full) = hint_variable(project, &model, &glyphs, metrics.upm);
                    let base: Vec<i16> = crate::tt_hinter::encode_cvt(&hints).chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]])).collect();
                    (automatic_tables(&glyphs, programs, &hints), encode_cvar(&wide, &base, &full))
                }
            };
            head_flags = hinted.flags;
            tables.extend(cvar.map(|t| ("cvar", t)));
            tables.extend(hinted.tables);
            tables.push(("maxp", encode_maxp_with_hints(&glyphs, Some((hinted.limits, hinted.defined)))));
            encode_glyf_and_loca_with_hints(&glyphs, Some(&hinted.programs))
        } else {
            tables.push(("maxp", encode_maxp(&glyphs)));
            encode_glyf_and_loca(&glyphs)
        };
        tables.extend([("glyf", glyf), ("loca", loca)]);
        (tables, advances)
    };
    let order: Vec<&str> = glyphs.iter().map(|g| g.name.as_str()).collect();
    tables.extend(crate::varc::encode_varc(project, &model, &order).map(|t| ("VARC", t)));
    tables.extend(encode_vvar(project, &model, &order).map(|t| ("VVAR", t)));
    let bbox = global_bbox(&extents);
    let ps_name = format!("{}-VF", project.family_name.replace(' ', ""));
    let mut name_entries = vec![
        (1, project.family_name.clone()),
        (2, style.linked().to_string()),
        (3, format!("GlyphForge;{};{}", ps_name, project.version)),
        (4, format!("{} Variable", project.family_name)),
        (5, format!("Version {}", project.version)),
        (6, ps_name),
        (16, project.family_name.clone()),
        (17, default_master.clone()),
    ];
    name_entries.extend(crate::font_info::name_records(project));

    // Axis & Named Instance Name IDs (256+)
    let mut next_id: u16 = 256;
    let mut axis_name_ids = Vec::new();
    for axis in &model.axes {
        name_entries.push((next_id, axis.name.clone()));
        axis_name_ids.push(next_id);
        next_id += 1;
    }

    // One named instance per usable master, ordered along the axes, default included.
    let default_coords: Vec<f32> = model.axes.iter().map(|a| a.default).collect();
    let mut instance_specs: Vec<(String, Vec<f32>)> = vec![(default_master.clone(), default_coords.clone())];
    // Named instances the project carries win over one-per-master.
    let named: Vec<(String, Vec<f32>)> = project
        .instances
        .iter()
        // A named instance past the end of an axis is not allowed in `fvar`.
        .filter(|i| crate::instances::outside(project, &i.1).is_none())
        .map(|(n, loc)| (n.clone(), model.axes.iter().map(|a| loc.get(&a.tag).copied().unwrap_or(a.default).clamp(a.min, a.max)).collect()))
        .collect();
    let wide = model.font_wide(project);
    // Under `avar` version 2 no setting of the axes need lead to a master.
    for vm in wide.masters.iter().filter(|_| model.avar2.is_none()) {
        let coords: Vec<f32> = (0..model.axes.len()).map(|a| denormalize_axis(&model.axes[a], &model.maps[a], vm.loc[a], false)).collect();
        instance_specs.push((vm.name.clone(), coords));
    }
    if !named.is_empty() {
        instance_specs = named;
    } else {
        instance_specs.sort_by(|a, b| {
            a.1.iter()
                .zip(b.1.iter())
                .map(|(x, y)| x.total_cmp(y))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    let stat = crate::stat::for_font(project, &model.axes, &instance_specs);
    let mut instances = Vec::new();
    for (iname, coords) in instance_specs {
        name_entries.push((next_id, iname));
        instances.push((next_id, coords));
        next_id += 1;
    }

    let stat = stat.encode(|n| name_id(&mut name_entries, n));

    let glyph_order: Vec<(String, Option<u32>)> = glyphs
        .iter()
        .map(|g| (g.name.clone(), g.unicode))
        .collect();
    let name_to_gid: BTreeMap<String, u16> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| (g.name.clone(), i as u16))
        .collect();

    // Kerning and anchors that differ between masters.
    let others: Vec<String> = wide.masters.iter().map(|m| m.name.clone()).collect();
    let mut varied = crate::gpos::Varied::new(project, &name_to_gid, &others);
    let mut gdef = crate::ot_layout::encode_gdef_for(project, &glyph_order);
    let all: Vec<String> = std::iter::once(default_master.clone()).chain(others).collect();
    gdef = crate::carets::add(gdef, project, &name_to_gid, &all, &mut varied.rows);
    if !varied.rows.is_empty() {
        // Varied kerning or anchors need a GDEF, even one with no classes of its own.
        let base = if gdef.is_empty() { crate::ot_layout::encode_gdef(&glyph_order) } else { gdef };
        let supports: Vec<Support> = wide.masters.iter().map(|m| m.support.clone()).collect();
        let rows: Vec<Vec<i16>> = varied.rows.iter().map(|r| wide.deltas(r)).collect();
        gdef = crate::ot_layout::gdef_with_store(&base, &encode_variation_store(model.axes.len(), &supports, &rows));
    }

    tables.extend([
        ("GDEF", gdef),
        ("OS/2", encode_os2(project, &metrics, &glyphs, &style)),
        ("STAT", stat),
        ("cmap", encode_cmap(&glyphs)),
        ("fvar", encode_fvar(&model.axes, &axis_name_ids, &instances)),
        ("HVAR", encode_hvar(model.axes.len(), &advances)),
        ("head", encode_head(metrics.upm.round() as u16, bbox, &style, head_flags, &project.version)),
        ("hhea", encode_hhea(&metrics, &extents)),
        ("hmtx", encode_hmtx(&extents)),
        // Heights come from the default master.
        ("name", encode_name(&[name_entries, project.layout.name_records()].concat())),
        ("post", encode_post(&glyphs, &crate::glyph_meta::export_names(project), metrics.italic_angle, underline_of(project, metrics.upm))),
    ]);
    tables.extend(vertical_tables(project, &metrics, &default_master, extents.iter().map(|g| (g.name.as_str(), g.bbox().map(|b| (b.1, b.3))))));
    if let Some(v) = &model.avar2 {
        tables.push(("avar", v.table.clone()));
    } else if model.maps.iter().any(|m| m.len() >= 3) {
        tables.push(("avar", encode_avar(&model)));
    }
    if let Some(mvar) = encode_mvar(project, &wide) {
        tables.push(("MVAR", mvar));
    }
    if let Some(gpos) = crate::ot_layout::encode_gpos(project, &name_to_gid, Some(&varied)) {
        tables.push(("GPOS", gpos));
    }
    if let Some(mut gsub) = crate::ot_layout::encode_gsub(project, &name_to_gid) {
        if let Some((_, records)) = &swaps {
            gsub = with_feature_variations(&gsub, &project.layout, records);
        }
        tables.push(("GSUB", gsub));
    }
    tables.extend(color_tables(project, &glyphs, Ok(&model)));
    Ok(assemble_sfnt_as(if cubic { u32::from_be_bytes(*b"OTTO") } else { 0x0001_0000 }, tables))
}

/// Compile a single static master with **pure-Rust TrueType Auto-Hinting**
/// (`cvt `, `fpgm`, `prep`, `gasp`, and per-glyph alignment-zone bytecode).
pub fn compile_static_ttf_hinted(project: &FontProject, master_name: &str) -> Vec<u8> {
    let project = &*crate::glyph_meta::exported(project);
    let project = &*static_view(project, master_name);
    let (project, overlapping) = crate::outline_export::settle(project, &crate::outline_export::Target { clockwise: true, master: Some(master_name) });
    let project = &*project;
    let mut glyphs = collect_compiled_glyphs(project, master_name, PointUse::Hinted);
    mark_overlaps(&mut glyphs, &overlapping);
    let style = Style::of(project, master_name);
    let metrics = project
        .masters
        .iter()
        .find(|m| m.name == master_name)
        .or_else(|| project.masters.first())
        .map(|m| m.metrics.clone())
        .unwrap_or_default();

    let hinted = own_instructions(project, master_name, &mut glyphs, None).unwrap_or_else(|| automatic_static(project, master_name, &glyphs));
    let (glyf, loca) = encode_glyf_and_loca_with_hints(&glyphs, Some(&hinted.programs));
    let bbox = global_bbox(&glyphs);
    let mut name_entries = static_names(project, master_name);
    let stat = static_stat(project, &mut name_entries);

    let glyph_order: Vec<(String, Option<u32>)> = glyphs
        .iter()
        .map(|g| (g.name.clone(), g.unicode))
        .collect();
    let name_to_gid: BTreeMap<String, u16> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| (g.name.clone(), i as u16))
        .collect();

    let mut tables = vec![
        ("GDEF", crate::ot_layout::static_gdef(project, &glyph_order, &name_to_gid, master_name)),
        ("OS/2", encode_os2(project, &metrics, &glyphs, &style)),
        ("cmap", encode_cmap(&glyphs)),
        ("glyf", glyf),
        ("head", encode_head(metrics.upm.round() as u16, bbox, &style, hinted.flags, &project.version)),
        ("hhea", encode_hhea(&metrics, &glyphs)),
        ("hmtx", encode_hmtx(&glyphs)),
        ("loca", loca),
        ("maxp", encode_maxp_with_hints(&glyphs, Some((hinted.limits, hinted.defined)))),
        ("name", encode_name(&[name_entries, project.layout.name_records()].concat())),
        ("post", encode_post(&glyphs, &crate::glyph_meta::export_names(project), metrics.italic_angle, underline_of(project, metrics.upm))),
    ];
    tables.extend(hinted.tables);
    if let Some(gpos) = crate::ot_layout::encode_gpos(project, &name_to_gid, None) {
        tables.push(("GPOS", gpos));
    }
    if let Some(gsub) = crate::ot_layout::encode_gsub(project, &name_to_gid) {
        tables.push(("GSUB", gsub));
    }
    tables.extend(vertical_tables(project, &metrics, master_name, glyphs.iter().map(|g| (g.name.as_str(), g.bbox().map(|b| (b.1, b.3))))));
    tables.extend(color_tables(project, &glyphs, Err(master_name)));
    tables.extend(stat);
    drop_empty_outlines(project, &mut tables);
    assemble_sfnt(tables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Element, MasterDef, Node};

    fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
        let n = u16::from_be_bytes([font[4], font[5]]) as usize;
        (0..n).map(|i| 12 + i * 16).find(|&o| &font[o..o + 4] == tag).map(|o| {
            let off = u32::from_be_bytes(font[o + 8..o + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(font[o + 12..o + 16].try_into().unwrap()) as usize;
            &font[off..off + len]
        })
    }

    fn fvar_axes(font: &[u8]) -> Vec<(String, f32, f32, f32)> {
        let fvar = table(font, b"fvar").expect("fvar");
        let count = u16::from_be_bytes([fvar[8], fvar[9]]) as usize;
        (0..count)
            .map(|i| {
                let o = 16 + i * 20;
                let fixed = |at: usize| {
                    i32::from_be_bytes(fvar[at..at + 4].try_into().unwrap()) as f32 / 65536.0
                };
                (
                    String::from_utf8_lossy(&fvar[o..o + 4]).into_owned(),
                    fixed(o + 4),
                    fixed(o + 8),
                    fixed(o + 12),
                )
            })
            .collect()
    }

    #[test]
    fn a_cmap_with_very_many_runs_of_glyphs_fits_its_length() {
        let font = |codes: &dyn Fn(u32) -> u32, n: u32| -> Vec<u8> {
            let glyphs: Vec<CompiledGlyph> = (0..n).map(|i| CompiledGlyph { unicode: (i > 0).then(|| codes(i)), ..make_space_glyph(1000.0) }).collect();
            encode_cmap(&glyphs)
        };
        let word = |t: &[u8], at: usize| u16::from_be_bytes([t[at], t[at + 1]]) as usize;
        let look = |t: &[u8], cp: usize| {
            let n = word(t, 26) / 2;
            let i = (0..n).find(|i| word(t, 34 + i * 2) >= cp).unwrap();
            let (start, delta, at) = (word(t, 36 + (n + i) * 2), word(t, 36 + (2 * n + i) * 2), 36 + (3 * n + i) * 2);
            if start > cp { 0 } else if word(t, at) == 0 { (cp + delta) & 0xFFFF } else { word(t, at + word(t, at) + (cp - start) * 2) }
        };
        // Neighbours swapped: each code is a run of its own, 20000 of them.
        let t = font(&|i| 0x4E00 + (i ^ 1), 20_000);
        assert_eq!(word(&t, 22), u32::from_be_bytes([t[16], t[17], t[18], t[19]]) as usize - 20, "the length is true");
        assert!((2..20_000).all(|i| look(&t, 0x4E00 + (i ^ 1)) == i));
        assert_eq!((look(&t, 0x4DFF), look(&t, 0xFFF0)), (0, 0));
        // Codes that all stand alone do not fit: the first ones do.
        let t = font(&|i| i * 3, 20_000);
        assert_eq!((look(&t, 3), look(&t, 24_000), look(&t, 59_997)), (1, 8000, 0));
    }

    #[test]
    fn implied_on_curve_points_are_not_turned_into_corners() {
        // Four off-curve points (a TrueType "all implied" circle) plus one explicit on-curve.
        let c = Contour::new(
            vec![
                Node::on(50.0, 0.0, NodeKind::Smooth),
                Node::off_quad(100.0, 0.0),
                Node::off_quad(100.0, 100.0),
                Node::off_quad(0.0, 100.0),
                Node::off_quad(0.0, 0.0),
            ],
            true,
        );
        let pts = contour_to_tt_points(&c, &mut std::iter::empty());
        assert_eq!(pts.len(), 5);
        assert_eq!(pts.iter().filter(|p| p.on_curve).count(), 1);
        assert!(pts[0].on_curve);
    }

    #[test]
    fn variable_export_only_has_axes_that_vary() {
        // Demo project: masters Thin/Regular/Black move on `wght`; nothing moves on `wdth`.
        let demo = crate::opentype::seed_demo_project();
        assert_eq!(demo.axes.len(), 2);
        let vf = try_compile_variable_ttf(&demo).expect("demo is variable");
        assert_eq!(fvar_axes(&vf), vec![("wght".to_string(), 100.0, 400.0, 900.0)]);
        let gvar = table(&vf, b"gvar").unwrap();
        assert_eq!(u16::from_be_bytes([gvar[4], gvar[5]]), 1, "gvar axisCount");
        let stat = table(&vf, b"STAT").unwrap();
        assert_eq!(u16::from_be_bytes([stat[6], stat[7]]), 1, "STAT designAxisCount");
        assert_eq!(variation_axes(&demo).len(), 1);

        // A one-master project has nothing to vary: clear error, static fallback, no fvar.
        let mut solo = demo.clone();
        solo.masters.retain(|m| m.name == "Regular");
        let err = try_compile_variable_ttf(&solo).unwrap_err();
        assert!(err.contains("Nothing to vary"), "{}", err);
        assert!(variation_axes(&solo).is_empty());
        let fallback = compile_variable_ttf(&solo);
        assert!(table(&fallback, b"fvar").is_none());
        assert!(table(&fallback, b"gvar").is_none());
        assert!(table(&fallback, b"glyf").is_some());

        // Masters that all sit at the same location do not make an axis either.
        let mut flat = demo.clone();
        for m in &mut flat.masters {
            m.location.insert("wght".into(), 400.0);
        }
        assert!(try_compile_variable_ttf(&flat).is_err());
    }

    #[test]
    fn intermediate_masters_and_custom_axis_names_export() {
        let mut p = FontProject::new("Tents");
        p.axes = vec![DesignAxis { tag: "opsz".into(), name: "Optical".into(), min: 8.0, default: 8.0, max: 144.0 }];
        p.masters.clear();
        for (name, v) in [("Text", 8.0f32), ("Sub", 42.0), ("Display", 144.0)] {
            let mut location = BTreeMap::new();
            location.insert("opsz".to_string(), v);
            p.masters.push(MasterDef { name: name.into(), location, metrics: FontMetrics::default(), partial: false });
        }
        let mut g = Glyph::new("box", Some(0x25A1));
        for (name, w) in [("Text", 500.0f32), ("Sub", 620.0), ("Display", 700.0)] {
            let el = Element::outline("o", vec![Contour::rect(0.0, 0.0, w, 700.0)]);
            g.layers.insert(name.into(), GlyphLayer::new(name, w + 100.0, vec![el]));
        }
        p.glyphs.insert("box".into(), g);
        assert_eq!(p.default_master_name(), "Text");
        let vf = try_compile_variable_ttf(&p).expect("variable");
        assert_eq!(fvar_axes(&vf), vec![("opsz".to_string(), 8.0, 8.0, 144.0)]);
        // gvar for `box` (gid 2) holds two tuples: the intermediate master and the end master.
        let gvar = table(&vf, b"gvar").unwrap();
        let arr = u32::from_be_bytes(gvar[16..20].try_into().unwrap()) as usize;
        let off = u32::from_be_bytes(gvar[20 + 2 * 4..24 + 2 * 4].try_into().unwrap()) as usize;
        let tuple_count = u16::from_be_bytes([gvar[arr + off], gvar[arr + off + 1]]) & 0x0FFF;
        assert_eq!(tuple_count, 2);
    }

    #[test]
    fn static_export_uses_project_glyphs_metrics_and_all_unicodes() {
        let mut p = FontProject::new("Metrics");
        let metrics = FontMetrics {
            upm: 1000.0,
            typo_ascender: 800.0,
            typo_descender: -200.0,
            typo_line_gap: 90.0,
            hhea_ascender: Some(1069.0),
            hhea_descender: Some(-293.0),
            hhea_line_gap: Some(7.0),
            win_ascent: Some(1124.0),
            win_descent: Some(395.0),
            ..FontMetrics::default()
        };
        p.set_single_master("Book", 350.0, metrics);
        let mut space = Glyph::new("space", Some(0x20));
        space.extra_unicodes = vec![0x200C, 0x200D];
        space.layers.insert("Book".into(), GlyphLayer::new("Book", 260.0, Vec::new()));
        p.glyphs.insert("space".into(), space);
        // `base` is drawn, `comp` only references it (scaled x0.5, moved by 100,50).
        let mut base = Glyph::new("base", Some(0x41));
        let el = Element::outline("o", vec![Contour::rect(0.0, 0.0, 400.0, 600.0)]);
        base.layers.insert("Book".into(), GlyphLayer::new("Book", 500.0, vec![el]));
        p.glyphs.insert("base".into(), base);
        let mut comp = Glyph::new("comp", Some(0x42));
        let mut cel = Element::component("ref", "base", Pt::new(100.0, 50.0));
        cel.scale = Pt::new(0.5, 0.5);
        comp.layers.insert("Book".into(), GlyphLayer::new("Book", 300.0, vec![cel]));
        p.glyphs.insert("comp".into(), comp);

        let glyphs = collect_compiled_glyphs(&p, "Book", PointUse::Static);
        assert_eq!(glyphs.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), [".notdef", "space", "base", "comp"]);
        assert_eq!(glyphs[1].advance_width, 260, "the project's own space is kept");
        assert_eq!(glyphs[3].bbox(), Some((100, 50, 300, 350)), "component element is resolved");

        let ttf = compile_static_ttf(&p, "Book");
        let be16 = |t: &[u8], o: usize| i16::from_be_bytes([t[o], t[o + 1]]);
        let head = table(&ttf, b"head").unwrap();
        assert_eq!(be16(head, 18), 1000);
        let hhea = table(&ttf, b"hhea").unwrap();
        assert_eq!((be16(hhea, 4), be16(hhea, 6), be16(hhea, 8)), (1069, -293, 7));
        let os2 = table(&ttf, b"OS/2").unwrap();
        assert_eq!(be16(os2, 4), 350);
        assert_eq!((be16(os2, 68), be16(os2, 70), be16(os2, 72)), (800, -200, 90));
        assert_eq!((be16(os2, 74), be16(os2, 76)), (1124, 395));
        // Re-import: U+200C and U+200D still map to `space`.
        let back = crate::importers::import_ttf_bytes(&ttf).expect("reimport");
        assert_eq!(back.glyphs["space"].all_unicodes(), vec![0x20, 0x200C, 0x200D]);
        assert_eq!(back.masters[0].name, "Book");
    }

    #[test]
    fn shaping_ttf_matches_static_glyph_order_and_skips_outlines() {
        let demo = crate::opentype::seed_demo_project();
        let full = compile_static_ttf(&demo, "Regular");
        let shaping = compile_shaping_ttf(&demo, "Regular");

        let maxp_full = table(&full, b"maxp").expect("full maxp");
        let maxp_shaping = table(&shaping, b"maxp").expect("shaping maxp");
        assert_eq!(
            u16::from_be_bytes([maxp_full[4], maxp_full[5]]),
            u16::from_be_bytes([maxp_shaping[4], maxp_shaping[5]]),
            "shaping TTF must match static TTF numGlyphs / GID layout"
        );
        assert!(table(&shaping, b"cmap").is_some());
        assert!(table(&shaping, b"hmtx").is_some());
        assert_eq!(
            table(&full, b"GPOS").is_some(),
            table(&shaping, b"GPOS").is_some(),
            "GPOS presence must match"
        );
        assert!(
            shaping.len() < full.len(),
            "shaping TTF ({}) should be smaller than full outline TTF ({})",
            shaping.len(),
            full.len()
        );
        let shaper = crate::proof::Shaper::new(&demo, "Regular");
        let (placed, adv) = shaper.line(&demo, "Regular", "AO", &crate::proof::ShapeOptions::default());
        assert_eq!(placed.len(), 2);
        assert_eq!(placed[0].0, "A");
        assert_eq!(placed[1].0, "O");
        assert!(adv > 0.0);
    }
}
