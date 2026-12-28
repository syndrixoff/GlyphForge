//! FontLab 9 Vector, Drawing, Measurement & Audit Engine for **GlyphForge**.
//!
//! Implements:
//! - Cubic & quadratic Bézier evaluation, flattening, and Cu2Qu conversion
//! - **The Stem Tool** (horizontal, vertical, diagonal stem detection + live thickness/move/rotate)
//! - **Smooth Smart Corners** (G2 curvature continuity / squircle joins) & **Genius** node balancing
//! - **Live Ink Traps** (depth, width, max angle, smoothing)
//! - **Oblique / Italicize** (slant + horizontal width compensation)
//! - **Power Brush** (calligraphic variable-width stroke expansion)
//! - **Trowel** (local contour simplification) & **Cleaner** (rectangular area erase)
//! - **Quick Measurement & Thickness Rainbow** (curved/diagonal thickness heatmap)
//! - **Glyphtracy-style Autotrace** (bitmap-to-clean-Bézier vectorization)
//! - **Font Audit / Contour Doctor** (winding, extrema, zero-handles, collinear nodes)

use crate::model::{Contour, GlyphLayer, Node, NodeKind, Pt};

/// Evaluate a cubic Bézier curve at `t in [0, 1]`.
pub fn eval_cubic(p0: Pt, p1: Pt, p2: Pt, p3: Pt, t: f32) -> Pt {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    Pt::new(
        uu * u * p0.x + 3.0 * uu * t * p1.x + 3.0 * u * tt * p2.x + tt * t * p3.x,
        uu * u * p0.y + 3.0 * uu * t * p1.y + 3.0 * u * tt * p2.y + tt * t * p3.y,
    )
}

/// Evaluate a quadratic Bézier curve at `t in [0, 1]`.
pub fn eval_quad(p0: Pt, p1: Pt, p2: Pt, t: f32) -> Pt {
    let u = 1.0 - t;
    Pt::new(
        u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x,
        u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y,
    )
}

/// Flatten a contour into dense polyline points for rendering, area, and measurement.
pub fn flatten_contour(contour: &Contour, steps_per_curve: usize) -> Vec<Pt> {
    let nodes = &contour.nodes;
    let n = nodes.len();
    if n == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    let start_idx = nodes.iter().position(|nd| nd.is_on_curve()).unwrap_or(0);
    let mut cur = start_idx;
    let limit = if contour.closed { n } else { n.saturating_sub(1) };

    // Between two quadratic handles the curve passes halfway.
    let from = |cur: usize| if nodes[cur].kind == NodeKind::OffCurveQuad { nodes[cur].pt.lerp(nodes[(cur + 1) % n].pt, 0.5) } else { nodes[cur].pt };
    out.push(from(cur));
    while i < limit {
        let next1 = (cur + 1) % n;
        if nodes[next1].is_on_curve() {
            out.push(nodes[next1].pt);
            cur = next1;
            i += 1;
        } else if nodes[next1].kind == NodeKind::OffCurveCubic {
            let next2 = (cur + 2) % n;
            let next3 = (cur + 3) % n;
            let p0 = nodes[cur].pt;
            let p1 = nodes[next1].pt;
            let p2 = nodes[next2].pt;
            let p3 = nodes[next3].pt;
            for s in 1..=steps_per_curve {
                let t = s as f32 / steps_per_curve as f32;
                out.push(eval_cubic(p0, p1, p2, p3, t));
            }
            cur = next3;
            i += 3;
        } else {
            // Quadratic off-curve
            let next2 = (cur + 2) % n;
            let p0 = from(cur);
            let p1 = nodes[next1].pt;
            let p2 = if nodes[next2].is_on_curve() {
                nodes[next2].pt
            } else {
                p1.lerp(nodes[next2].pt, 0.5)
            };
            for s in 1..=steps_per_curve {
                let t = s as f32 / steps_per_curve as f32;
                out.push(eval_quad(p0, p1, p2, t));
            }
            cur = if nodes[next2].is_on_curve() { next2 } else { next1 };
            i += if nodes[next2].is_on_curve() { 2 } else { 1 };
        }
    }
    out
}

/// Signed shoelace area of a closed contour (`> 0` CCW in Y-up, `< 0` CW in Y-up).
pub fn signed_area(contour: &Contour) -> f32 {
    let pts = flatten_contour(contour, 10);
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

/// Detected stroke stem for FontLab 9's **Stem Tool**.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedStem {
    pub p_a: Pt,
    pub p_b: Pt,
    pub thickness: f32,
    pub angle_deg: f32,
    pub is_vertical: bool,
    pub is_horizontal: bool,
}

/// Detect horizontal, vertical, and diagonal stems by opposite-edge sampling.
pub fn detect_stems(layer: &GlyphLayer) -> Vec<DetectedStem> {
    let mut segments: Vec<(Pt, Pt, Pt)> = Vec::new();
    for c in layer.all_contours() {
        let pts = flatten_contour(c, 8);
        for w in pts.windows(2) {
            let d = w[1].sub(w[0]);
            if d.len() > 24.0 {
                let mid = w[0].lerp(w[1], 0.5);
                let normal = Pt::new(-d.y, d.x).norm();
                segments.push((mid, normal, d.norm()));
            }
        }
    }

    let mut stems = Vec::new();
    for i in 0..segments.len() {
        let (ma, na, ta) = segments[i];
        let mut best: Option<(f32, Pt)> = None;
        for (j, &(mb, nb, _)) in segments.iter().enumerate() {
            if i == j {
                continue;
            }
            // Opposite normals (anti-parallel)
            let dot = na.x * nb.x + na.y * nb.y;
            if dot > -0.92 {
                continue;
            }
            let diff = mb.sub(ma);
            let dist = diff.len();
            if !(30.0..=320.0).contains(&dist) {
                continue;
            }
            // Alignment along normal
            let align = (diff.x * na.x + diff.y * na.y).abs() / dist;
            if align < 0.85 {
                continue;
            }
            if best.map(|(d, _)| dist < d).unwrap_or(true) {
                best = Some((dist, mb));
            }
        }
        if let Some((thickness, mb)) = best {
            // Deduplicate nearby stem midpoints
            let mid = ma.lerp(mb, 0.5);
            if stems.iter().any(|s: &DetectedStem| s.p_a.lerp(s.p_b, 0.5).dist(mid) < 120.0) {
                continue;
            }
            let angle_deg = ta.y.atan2(ta.x).to_degrees().abs() % 180.0;
            let is_vertical = (angle_deg - 90.0).abs() < 12.0;
            let is_horizontal = angle_deg < 12.0 || (180.0 - angle_deg) < 12.0;
            stems.push(DetectedStem {
                p_a: ma,
                p_b: mb,
                thickness,
                angle_deg,
                is_vertical,
                is_horizontal,
            });
        }
    }
    stems
}

/// Apply FontLab 9 **Stem Tool** relative weight delta to all contours in a layer
/// by offsetting each node outward along its local unit normal.
pub fn apply_stem_delta(layer: &mut GlyphLayer, delta_thickness: f32) {
    let half = delta_thickness * 0.5;
    for el in &mut layer.elements {
        if el.locked {
            continue;
        }
        for c in &mut el.contours {
            let n = c.nodes.len();
            if n < 3 {
                continue;
            }
            let orig: Vec<Pt> = c.nodes.iter().map(|nd| nd.pt).collect();
            let sign = if signed_area(c) < 0.0 { 1.0 } else { -1.0 };
            for i in 0..n {
                let prev = orig[(i + n - 1) % n];
                let cur = orig[i];
                let next = orig[(i + 1) % n];
                let t1 = cur.sub(prev).norm();
                let t2 = next.sub(cur).norm();
                let n1 = Pt::new(-t1.y, t1.x);
                let n2 = Pt::new(-t2.y, t2.x);
                let avg = n1.add(n2).norm();
                c.nodes[i].pt = cur.add(avg.scale(half * sign));
            }
        }
    }
}

/// FontLab 9 **Smooth Smart Corners (G2 squircle continuity)** on corner nodes.
pub fn apply_smart_corners(contour: &Contour, radius: f32, g2_continuity: f32) -> Contour {
    let n = contour.nodes.len();
    if n < 3 || !contour.closed || radius <= 0.5 {
        return contour.clone();
    }
    // G2 squircle kappa (classic circular = 0.55228, G2 superellipse = up to 0.72)
    let kappa = 0.55228 + g2_continuity.clamp(0.0, 1.0) * 0.16;
    let mut out = Vec::new();
    for i in 0..n {
        let cur = &contour.nodes[i];
        let prev = &contour.nodes[(i + n - 1) % n];
        let next = &contour.nodes[(i + 1) % n];
        if cur.kind == NodeKind::Corner && prev.is_on_curve() && next.is_on_curve() {
            let v_in = prev.pt.sub(cur.pt);
            let v_out = next.pt.sub(cur.pt);
            let l_in = v_in.len();
            let l_out = v_out.len();
            let r = radius.min(l_in * 0.42).min(l_out * 0.42);
            if r > 1.0 {
                let p_in = cur.pt.add(v_in.norm().scale(r));
                let p_out = cur.pt.add(v_out.norm().scale(r));
                let c1 = p_in.lerp(cur.pt, kappa);
                let c2 = p_out.lerp(cur.pt, kappa);
                out.push(Node::on(p_in.x, p_in.y, NodeKind::Genius));
                out.push(Node::off_cubic(c1.x, c1.y));
                out.push(Node::off_cubic(c2.x, c2.y));
                out.push(Node::on(p_out.x, p_out.y, NodeKind::Genius));
                continue;
            }
        }
        out.push(cur.clone());
    }
    Contour::new(out, true)
}

/// FontLab 9 **Live Ink Trap** filter: carves a tapered notch into acute corner joins.
pub fn apply_ink_traps(contour: &Contour, depth: f32, width: f32, max_angle_deg: f32) -> Contour {
    let n = contour.nodes.len();
    if n < 3 || depth <= 0.5 {
        return contour.clone();
    }
    let mut out = Vec::new();
    for i in 0..n {
        let cur = &contour.nodes[i];
        let prev = &contour.nodes[(i + n - 1) % n];
        let next = &contour.nodes[(i + 1) % n];
        if cur.kind == NodeKind::Corner && prev.is_on_curve() && next.is_on_curve() {
            let v1 = prev.pt.sub(cur.pt).norm();
            let v2 = next.pt.sub(cur.pt).norm();
            let dot = (v1.x * v2.x + v1.y * v2.y).clamp(-1.0, 1.0);
            let angle = dot.acos().to_degrees();
            if angle <= max_angle_deg {
                let bisect = v1.add(v2).norm();
                let notch_dir = bisect.scale(-1.0);
                let hw = width * 0.5;
                let a = cur.pt.add(v1.scale(hw));
                let b = cur.pt.add(notch_dir.scale(depth)).add(v1.scale(hw * 0.35));
                let c = cur.pt.add(notch_dir.scale(depth)).add(v2.scale(hw * 0.35));
                let d = cur.pt.add(v2.scale(hw));
                out.push(Node::on(a.x, a.y, NodeKind::Corner));
                out.push(Node::on(b.x, b.y, NodeKind::Corner));
                out.push(Node::on(c.x, c.y, NodeKind::Corner));
                out.push(Node::on(d.x, d.y, NodeKind::Corner));
                continue;
            }
        }
        out.push(cur.clone());
    }
    Contour::new(out, contour.closed)
}

/// FontLab 9 **Oblique / Italicize** with horizontal width compensation.
pub fn apply_oblique(layer: &mut GlyphLayer, angle_deg: f32, width_comp: f32) {
    let tan_a = angle_deg.to_radians().tan();
    let x_scale = width_comp.clamp(0.75, 1.25);
    for el in layer.elements.iter_mut().filter(|e| !e.locked) {
        for c in &mut el.contours {
            for nd in &mut c.nodes {
                nd.pt.x = nd.pt.x * x_scale + nd.pt.y * tan_a;
            }
        }
    }
    layer.advance_width *= x_scale;
}

/// FontLab 9 **Power Brush**: expand a centerline polyline into a calligraphic ribbon contour
/// with configurable thickness, nib angle, and contrast ratio.
pub fn expand_power_brush(centerline: &[Pt], thickness: f32, nib_angle_deg: f32, contrast: f32) -> Contour {
    if centerline.len() < 2 {
        return Contour::new(Vec::new(), true);
    }
    let rad = nib_angle_deg.to_radians();
    let nib_dir = Pt::new(rad.cos(), rad.sin());
    let mut left = Vec::with_capacity(centerline.len());
    let mut right = Vec::with_capacity(centerline.len());

    for i in 0..centerline.len() {
        let tang = if i == 0 {
            centerline[1].sub(centerline[0]).norm()
        } else if i + 1 == centerline.len() {
            centerline[i].sub(centerline[i - 1]).norm()
        } else {
            centerline[i + 1].sub(centerline[i - 1]).norm()
        };
        let norm = Pt::new(-tang.y, tang.x);
        // Modulate width by angle relative to calligraphic nib
        let align = (tang.x * nib_dir.x + tang.y * nib_dir.y).abs();
        let w = thickness * (1.0 - contrast.clamp(0.0, 0.85) * align);
        let half = w * 0.5;
        left.push(Node::on(
            centerline[i].x + norm.x * half,
            centerline[i].y + norm.y * half,
            NodeKind::Smooth,
        ));
        right.push(Node::on(
            centerline[i].x - norm.x * half,
            centerline[i].y - norm.y * half,
            NodeKind::Smooth,
        ));
    }
    right.reverse();
    left.extend(right);
    Contour::new(left, true)
}

/// FontLab 9 **Trowel** tool: simplify a contour by removing redundant nodes within `epsilon` UPM.
pub fn trowel_simplify(contour: &Contour, epsilon: f32) -> Contour {
    if contour.nodes.len() <= 4 {
        return contour.clone();
    }
    let mut kept = Vec::new();
    let n = contour.nodes.len();
    for i in 0..n {
        let prev = &contour.nodes[(i + n - 1) % n];
        let cur = &contour.nodes[i];
        let next = &contour.nodes[(i + 1) % n];
        if !cur.is_on_curve() {
            kept.push(cur.clone());
            continue;
        }
        // Perpendicular distance from `cur` to segment `prev -> next`
        let ab = next.pt.sub(prev.pt);
        let len = ab.len();
        if len < 1e-4 {
            continue;
        }
        let cross = ((cur.pt.x - prev.pt.x) * ab.y - (cur.pt.y - prev.pt.y) * ab.x).abs();
        let perp = cross / len;
        if perp >= epsilon || kept.len() < 3 {
            kept.push(cur.clone());
        }
    }
    Contour::new(kept, contour.closed)
}

/// FontLab 9 **Cleaner** tool: erase all nodes falling inside a dragged rectangle `(x0, y0, x1, y1)`.
pub fn cleaner_erase_rect(layer: &mut GlyphLayer, x0: f32, y0: f32, x1: f32, y1: f32) -> usize {
    let (lx, rx) = (x0.min(x1), x0.max(x1));
    let (by, ty) = (y0.min(y1), y0.max(y1));
    let mut removed = 0usize;
    for el in &mut layer.elements {
        if !el.editable() {
            continue;
        }
        for c in &mut el.contours {
            let before = c.nodes.len();
            c.nodes.retain(|nd| {
                !(nd.pt.x >= lx && nd.pt.x <= rx && nd.pt.y >= by && nd.pt.y <= ty)
            });
            removed += before - c.nodes.len();
        }
        el.contours.retain(|c| c.nodes.len() >= 3);
    }
    removed
}

/// Sample point for FontLab 9 **Thickness Rainbow** overlay.
#[derive(Debug, Clone, Copy)]
pub struct ThicknessSample {
    pub p_a: Pt,
    pub p_b: Pt,
    pub thickness: f32,
    pub rgb: [u8; 3],
}

/// Compute **Thickness Rainbow** heatmap samples along curved and diagonal stems.
pub fn compute_thickness_rainbow(layer: &GlyphLayer, target_stem: f32) -> Vec<ThicknessSample> {
    let stems = detect_stems(layer);
    stems
        .into_iter()
        .map(|s| {
            let ratio = s.thickness / target_stem.max(1.0);
            let rgb = if ratio < 0.85 {
                [56, 204, 248] // thin -> cyan
            } else if ratio <= 1.15 {
                [72, 224, 146] // balanced -> emerald
            } else if ratio <= 1.35 {
                [252, 196, 68] // heavy -> amber
            } else {
                [248, 86, 108] // too heavy -> crimson
            };
            ThicknessSample {
                p_a: s.p_a,
                p_b: s.p_b,
                thickness: s.thickness,
                rgb,
            }
        })
        .collect()
}

/// Audit finding severity for **Font Audit / Contour Doctor**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditSeverity {
    Pass,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditIssue {
    pub code: &'static str,
    pub severity: AuditSeverity,
    pub message: String,
    pub contour_idx: Option<usize>,
}

fn point_in_polygon(p: Pt, poly: &[Pt]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Run deterministic **Font Audit** on a glyph layer.
///
/// Real problems are reported as `Warning` / `Error`:
/// `OPEN_CONTOUR`, `DEGENERATE_AREA`, `ZERO_SEGMENT` (two on-curve nodes on the same spot),
/// `ZERO_HANDLE`, and `WRONG_DIRECTION` (a counter winding the same way as the shape around
/// it, or an outer shape winding against the glyph's other outer shapes).
///
/// A layer without any problem yields exactly one informational `Pass` entry (`CLEAN`, or
/// `EMPTY_GLYPH` for a layer without outlines) so a UI always has a line to show. Use
/// [`audit_glyph_problems`] to get the problems only.
pub fn audit_glyph_layer(layer: &GlyphLayer) -> Vec<AuditIssue> {
    let mut issues = Vec::new();
    let contours = layer.all_contours();
    if contours.is_empty() {
        issues.push(AuditIssue {
            code: "EMPTY_GLYPH",
            severity: AuditSeverity::Pass,
            message: format!("No visible contours (adv={:.0}u)", layer.advance_width),
            contour_idx: None,
        });
        return issues;
    }

    // Flattened outline + signed area of every closed contour, for the direction check.
    let mut polys: Vec<Option<(Vec<Pt>, f32)>> = Vec::with_capacity(contours.len());

    for (ci, c) in contours.iter().enumerate() {
        if !c.closed {
            issues.push(AuditIssue {
                code: "OPEN_CONTOUR",
                severity: AuditSeverity::Error,
                message: format!("Contour #{} is not closed", ci),
                contour_idx: Some(ci),
            });
            polys.push(None);
            continue;
        }
        let area = signed_area(c);
        if area.abs() < 10.0 {
            issues.push(AuditIssue {
                code: "DEGENERATE_AREA",
                severity: AuditSeverity::Error,
                message: format!("Contour #{} has near-zero area ({:.1})", ci, area),
                contour_idx: Some(ci),
            });
            polys.push(None);
        } else {
            polys.push(Some((flatten_contour(c, 6), area)));
        }
        // Zero-length segments (duplicate on-curve nodes) and zero-length handles
        let n = c.nodes.len();
        let mut zero_segment = false;
        let mut zero_handle = false;
        for i in 0..n {
            let (a, b) = (&c.nodes[i], &c.nodes[(i + 1) % n]);
            if n < 2 || a.pt.dist(b.pt) >= 0.5 {
                continue;
            }
            if a.is_on_curve() && b.is_on_curve() {
                zero_segment = true;
            } else if a.is_on_curve() != b.is_on_curve() {
                zero_handle = true;
            }
        }
        if zero_segment {
            issues.push(AuditIssue {
                code: "ZERO_SEGMENT",
                severity: AuditSeverity::Warning,
                message: format!("Contour #{} has two nodes on the same spot", ci),
                contour_idx: Some(ci),
            });
        }
        if zero_handle {
            issues.push(AuditIssue {
                code: "ZERO_HANDLE",
                severity: AuditSeverity::Warning,
                message: format!("Contour #{} contains a zero-length handle", ci),
                contour_idx: Some(ci),
            });
        }
    }

    // Direction: a contour lying completely inside `d` other contours must wind against the
    // outer shapes when `d` is odd (a counter) and with them when `d` is even.
    let depth_of = |ci: usize| -> usize {
        let Some((pts, _)) = &polys[ci] else { return 0 };
        polys
            .iter()
            .enumerate()
            .filter(|(oi, other)| {
                *oi != ci
                    && other
                        .as_ref()
                        .map(|(opts, _)| pts.iter().all(|p| point_in_polygon(*p, opts)))
                        .unwrap_or(false)
            })
            .count()
    };
    let depths: Vec<usize> = (0..polys.len()).map(depth_of).collect();
    let outer_sign = polys
        .iter()
        .zip(depths.iter())
        .filter(|(_, d)| **d == 0)
        .filter_map(|(p, _)| p.as_ref().map(|(_, area)| *area))
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
        .map(|a| a.signum());
    if let Some(outer_sign) = outer_sign {
        for (ci, poly) in polys.iter().enumerate() {
            let Some((_, area)) = poly else { continue };
            let expected = if depths[ci] % 2 == 0 { outer_sign } else { -outer_sign };
            if area.signum() != expected {
                issues.push(AuditIssue {
                    code: "WRONG_DIRECTION",
                    severity: AuditSeverity::Warning,
                    message: if depths[ci] % 2 == 1 {
                        format!("Counter #{} winds the same way as the shape around it (it will fill in)", ci)
                    } else {
                        format!("Contour #{} winds against the other outer contours", ci)
                    },
                    contour_idx: Some(ci),
                });
            }
        }
    }

    if issues.is_empty() {
        issues.push(AuditIssue {
            code: "CLEAN",
            severity: AuditSeverity::Pass,
            message: format!(
                "{} closed contours verified (0 errors, adv={:.0}u)",
                contours.len(),
                layer.advance_width
            ),
            contour_idx: None,
        });
    }
    issues
}

/// The real problems of a layer only: [`audit_glyph_layer`] without its informational
/// `Pass` entry. Empty for a clean (or intentionally empty) glyph.
pub fn audit_glyph_problems(layer: &GlyphLayer) -> Vec<AuditIssue> {
    audit_glyph_layer(layer)
        .into_iter()
        .filter(|i| i.severity != AuditSeverity::Pass)
        .collect()
}

/// One segment of a closed outline: a line, a quadratic or a cubic, by its handles.
struct KnifeSeg {
    /// Its number in the outline.
    no: usize,
    /// First point; `implied` when it lies between two quadratic handles and has no node.
    start: Node,
    implied: bool,
    handles: Vec<Node>,
}

/// Segments of a closed contour in order, None when its handles do not form curves.
fn knife_segments(nodes: &[Node]) -> Option<Vec<KnifeSeg>> {
    let n = nodes.len();
    let between = |a: &Node, b: &Node| Node::on((a.pt.x + b.pt.x) * 0.5, (a.pt.y + b.pt.y) * 0.5, NodeKind::Smooth);
    let first = nodes.iter().position(|nd| nd.is_on_curve());
    let mut segs: Vec<KnifeSeg> = Vec::new();
    for k in 0..n {
        let node = &nodes[(first.unwrap_or(0) + k) % n];
        if node.is_on_curve() {
            segs.push(KnifeSeg { no: segs.len(), start: node.clone(), implied: false, handles: Vec::new() });
            continue;
        }
        let quad = node.kind == NodeKind::OffCurveQuad;
        match segs.last_mut() {
            None if quad => segs.push(KnifeSeg { no: 0, start: between(&nodes[n - 1], node), implied: true, handles: vec![node.clone()] }),
            None => return None,
            Some(seg) => match seg.handles.last() {
                Some(last) if last.kind != node.kind => return None,
                Some(last) if quad => {
                    let start = between(last, node);
                    segs.push(KnifeSeg { no: segs.len(), start, implied: true, handles: vec![node.clone()] });
                }
                _ => seg.handles.push(node.clone()),
            },
        }
    }
    let whole = |s: &KnifeSeg| match s.handles.first().map(|h| h.kind) {
        Some(NodeKind::OffCurveCubic) => s.handles.len() == 2,
        _ => true,
    };
    segs.iter().all(whole).then_some(segs)
}

/// De Casteljau: the control points of both halves of a Bézier segment cut at `t`.
fn split_bezier(pts: &[(f64, f64)], t: f64) -> (Vec<(f64, f64)>, Vec<(f64, f64)>) {
    let mut row = pts.to_vec();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while let (Some(a), Some(b)) = (row.first(), row.last()) {
        left.push(*a);
        right.push(*b);
        row = row.windows(2).map(|w| (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)).collect();
    }
    right.reverse();
    (left, right)
}

/// Parameters where a segment changes sides of the cut, with the side it leaves.
/// `d` holds the distances of its control points from the line. A point on the line
/// counts as above it, so a closed outline always has as many cuts up as down.
fn side_changes(d: &[f64]) -> Vec<(f64, bool)> {
    let at = |t: f64| {
        let mut row = d.to_vec();
        while row.len() > 1 {
            row = row.windows(2).map(|w| w[0] * (1.0 - t) + w[1] * t).collect();
        }
        row[0]
    };
    // Between turning points the distance only grows or only shrinks.
    let slope: Vec<f64> = d.windows(2).map(|w| w[1] - w[0]).collect();
    let mut stops = match slope[..] {
        [a, b] => vec![a / (a - b)],
        [a, b, c] => {
            let (qa, qb) = (a - 2.0 * b + c, b - a);
            let root = (qb * qb - qa * a).max(0.0).sqrt();
            let q = -(qb + if qb < 0.0 { -root } else { root });
            vec![q / qa, a / q]
        }
        _ => Vec::new(),
    };
    stops.retain(|t| *t > 0.0 && *t < 1.0);
    stops.push(1.0);
    stops.sort_by(f64::total_cmp);
    let mut out = Vec::new();
    let mut from = 0.0;
    for to in stops {
        let above = at(from) >= 0.0;
        if above != (at(to) >= 0.0) {
            let (mut lo, mut hi) = (from, to);
            for _ in 0..50 {
                let mid = (lo + hi) * 0.5;
                if (at(mid) >= 0.0) == above { lo = mid } else { hi = mid }
            }
            out.push(((lo + hi) * 0.5, above));
        }
        from = to;
    }
    out
}

/// **Knife Tool**: Slice a closed contour along the cut segment `(a, b)`.
///
/// Every stretch of the cut that runs through the shape from edge to edge parts it. Curves
/// are split where the cut meets them and stay curves; other nodes and the outline direction
/// do not change. Open contours, and cuts that do not cross the shape, give the contour back.
///
/// An outline and the holes in it are cut together, so a ring gives two open halves and not
/// halves of its edges. Shapes that only overlap are cut one by one.
pub fn slice_contours_with_line(contours: &[Contour], a: Pt, b: Pt) -> Vec<Contour> {
    let flat: Vec<Vec<Pt>> = contours.iter().map(|c| if c.closed { flatten_contour(c, 12) } else { Vec::new() }).collect();
    let area = |p: &[Pt]| (0..p.len()).map(|i| { let q = p[(i + 1) % p.len()]; p[i].x as f64 * q.y as f64 - q.x as f64 * p[i].y as f64 }).sum::<f64>();
    let inside = |p: Pt, ring: &[Pt]| {
        (0..ring.len()).filter(|&i| {
            let (u, v) = (ring[i], ring[(i + 1) % ring.len()]);
            (u.y > p.y) != (v.y > p.y) && p.x < u.x + (p.y - u.y) / (v.y - u.y) * (v.x - u.x)
        }).count() % 2 == 1
    };
    let areas: Vec<f64> = flat.iter().map(|p| area(p)).collect();
    // The smallest outline around each one, when it runs the other way.
    let around: Vec<Option<usize>> = (0..contours.len())
        .map(|i| {
            (0..contours.len())
                .filter(|&o| o != i && !flat[i].is_empty() && areas[o].abs() > areas[i].abs() && flat[i].iter().all(|p| inside(*p, &flat[o])))
                .min_by(|x, y| areas[*x].abs().total_cmp(&areas[*y].abs()))
                .filter(|&o| (areas[o] > 0.0) != (areas[i] > 0.0))
        })
        .collect();
    let root = |mut i: usize| {
        while let Some(o) = around[i] {
            i = o;
        }
        i
    };
    let mut groups: std::collections::BTreeMap<usize, Vec<Contour>> = Default::default();
    for (i, c) in contours.iter().enumerate() {
        groups.entry(root(i)).or_default().push(c.clone());
    }
    let parts: Vec<(Vec<Contour>, bool)> = groups.into_values().map(|g| { let out = slice_shape_with_line(&g, a, b); let cut = out != g; (out, cut) }).collect();
    if parts.iter().all(|(_, cut)| !cut) {
        return contours.to_vec();
    }
    parts.into_iter().flat_map(|(out, _)| out).collect()
}

/// The cut itself, over the outlines of one shape.
fn slice_shape_with_line(contours: &[Contour], a: Pt, b: Pt) -> Vec<Contour> {
    // Closer than this, in font units, two points are the same.
    const NEAR: f64 = 0.01;
    enum Step {
        Seg(KnifeSeg),
        Cut(usize),
    }
    let whole = || contours.to_vec();
    let (ax, ay) = (a.x as f64, a.y as f64);
    let (dx, dy) = (b.x as f64 - ax, b.y as f64 - ay);
    let len = dx.hypot(dy);
    if len.is_nan() || len < NEAR {
        return whole();
    }
    // The segments of all outlines in one list; `ring_of` gives the outline of each.
    let mut segs: Vec<KnifeSeg> = Vec::new();
    let mut rings: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
    for (c, contour) in contours.iter().enumerate().filter(|(_, c)| c.closed && c.nodes.len() >= 2) {
        let Some(own) = knife_segments(&contour.nodes).filter(|own| !own.is_empty()) else { continue };
        let from = segs.len();
        segs.extend(own.into_iter().map(|s| KnifeSeg { no: from + s.no, ..s }));
        rings.push((c, from..segs.len()));
    }
    let ring_of: Vec<usize> = rings.iter().enumerate().flat_map(|(r, (_, own))| own.clone().map(move |_| r)).collect();
    let next = |i: usize| if i + 1 == rings[ring_of[i]].1.end { rings[ring_of[i]].1.start } else { i + 1 };
    let before = |i: usize| if i == rings[ring_of[i]].1.start { rings[ring_of[i]].1.end - 1 } else { i - 1 };
    let (dx, dy) = (dx / len, dy / len);
    let off_line = |p: (f64, f64)| (p.1 - ay) * dx - (p.0 - ax) * dy;
    let along = |p: (f64, f64)| (p.0 - ax) * dx + (p.1 - ay) * dy;
    let xy = |n: &Node| (n.pt.x as f64, n.pt.y as f64);

    let count = segs.len();
    let shapes: Vec<Vec<(f64, f64)>> = (0..count)
        .map(|i| {
            let s = &segs[i];
            std::iter::once(&s.start).chain(&s.handles).chain([&segs[next(i)].start]).map(xy).collect()
        })
        .collect();
    let mut dist: Vec<Vec<f64>> = shapes.iter().map(|p| p.iter().map(|q| off_line(*q)).collect()).collect();
    // A node on the line, or a run of them, goes to the side the outline does not come from:
    // where the outline only touches the cut, that parts the shape at the touching place.
    let on_line = |d: f64| d.abs() < NEAR * 0.1;
    for (_, own) in &rings {
        let ring: Vec<f64> = own.clone().flat_map(|i| dist[i][..dist[i].len() - 1].to_vec()).collect();
        let mut at = 0;
        for i in own.clone() {
            if on_line(ring[at]) {
                let n = ring.len();
                let came = (1..n).map(|k| ring[(at + n - k) % n]).find(|d| !on_line(*d)).unwrap_or(0.0);
                let side = if came > 0.0 { -1e-9 } else { 1e-9 };
                dist[i][0] = side;
                *dist[before(i)].last_mut().expect("a segment has two ends") = side;
            }
            at += shapes[i].len() - 1;
        }
    }
    let changes: Vec<Vec<(f64, bool)>> = dist.iter().map(|d| side_changes(d)).collect();

    // Crossings in the order of the cut, each joined with the next one that goes back.
    let mut order: Vec<(f64, bool, usize)> = Vec::new();
    for (pts, found) in shapes.iter().zip(&changes) {
        for (t, down) in found {
            order.push((along(split_bezier(pts, *t).1[0]), *down, order.len()));
        }
    }
    let mut partner: Vec<Option<usize>> = vec![None; order.len()];
    order.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut waiting: Vec<(f64, bool, usize)> = Vec::new();
    for k in 0..order.len() {
        // Of two crossings at one place, the one that closes the open stretch goes first.
        if let (Some(open), Some(next)) = (waiting.last(), order.get(k + 1)) {
            if open.1 == order[k].1 && next.1 != open.1 && next.0 - order[k].0 <= NEAR {
                order.swap(k, k + 1);
            }
        }
        let hit = order[k];
        match waiting.last().copied() {
            Some(open) if open.1 != hit.1 => {
                waiting.pop();
                if open.0 >= -NEAR && hit.0 <= len + NEAR && hit.0 - open.0 > NEAR {
                    partner[open.2] = Some(hit.2);
                    partner[hit.2] = Some(open.2);
                }
            }
            _ => waiting.push(hit),
        }
    }
    if partner.iter().all(Option::is_none) {
        return whole();
    }

    // Walk each outline once: its segments, split at the crossings, and the cuts between them.
    let mut steps: Vec<Vec<Step>> = rings.iter().map(|_| Vec::new()).collect();
    let mut cut_nodes: Vec<Node> = Vec::new();
    let starts: Vec<Node> = segs.iter().map(|s| s.start.clone()).collect();
    let mut split = vec![false; count];
    for (i, seg) in segs.into_iter().enumerate() {
        let steps = &mut steps[ring_of[i]];
        let mut rest = seg;
        let mut pts = shapes[i].clone();
        let mut done = 0.0;
        let mut after = Vec::new();
        for (t, _) in &changes[i] {
            let id = cut_nodes.len();
            let (left, right) = split_bezier(&pts, ((t - done) / (1.0 - done)).clamp(0.0, 1.0));
            let p = right[0];
            let near = |q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) < NEAR;
            // At a node the outline parts there, no new point is needed.
            let end = &starts[next(i)];
            let on_node = if near(xy(&starts[i])) { Some(&starts[i]) } else if near(xy(end)) { Some(end) } else { None };
            let mut node = on_node.cloned().unwrap_or_else(|| Node::on(p.0 as f32, p.1 as f32, NodeKind::Corner));
            node.kind = NodeKind::Corner;
            cut_nodes.push(node.clone());
            if partner[id].is_none() {
                continue;
            }
            // A loop can come back to its own node, so the place on the curve decides.
            if on_node.is_some() && (*t < 0.5) == near(xy(&starts[i])) {
                if *t < 0.5 { steps.push(Step::Cut(id)) } else { after.push(Step::Cut(id)) }
                continue;
            }
            let handles = |from: &[(f64, f64)]| -> Vec<Node> {
                let inner = &from[1..from.len() - 1];
                inner.iter().zip(&rest.handles).map(|(q, h)| Node { pt: Pt::new(q.0 as f32, q.1 as f32), ..h.clone() }).collect()
            };
            let (first, second) = (handles(&left), handles(&right));
            steps.push(Step::Seg(KnifeSeg { no: i, start: rest.start.clone(), implied: rest.implied, handles: first }));
            steps.push(Step::Cut(id));
            rest = KnifeSeg { no: i, start: node, implied: false, handles: second };
            pts = right;
            done = *t;
            split[i] = true;
        }
        steps.push(Step::Seg(rest));
        steps.extend(after);
    }
    // Next to a split quadratic an implied point is no longer halfway: it becomes a node.
    for step in steps.iter_mut().flatten() {
        if let Step::Seg(s) = step {
            s.implied &= !(split[s.no] || split[before(s.no)]);
        }
    }

    let mut place = vec![(0, 0); cut_nodes.len()];
    for (r, own) in steps.iter().enumerate() {
        for (at, step) in own.iter().enumerate() {
            if let Step::Cut(id) = step {
                place[*id] = (r, at);
            }
        }
    }
    // Outlines the cut does not part stay as they are.
    let parted = |r: usize| steps[r].iter().any(|s| matches!(s, Step::Cut(_)));
    let mut kept: Vec<Contour> = Vec::new();
    for (c, contour) in contours.iter().enumerate() {
        if !rings.iter().position(|(of, _)| *of == c).is_some_and(parted) {
            kept.push(contour.clone());
        }
    }
    let mut dropped = false;
    let mut seen = vec![false; cut_nodes.len()];
    let mut out = Vec::new();
    for first in 0..cut_nodes.len() {
        if partner[first].is_none() || seen[first] {
            continue;
        }
        // From a crossing along the outline to the next one, over the cut, and on.
        let mut nodes = Vec::new();
        let mut from = first;
        while !seen[from] {
            seen[from] = true;
            nodes.push(cut_nodes[from].clone());
            let steps = &steps[place[from].0];
            let mut at = (place[from].1 + 1) % steps.len();
            let mut fresh = true;
            from = loop {
                match &steps[at] {
                    Step::Cut(id) => {
                        if !fresh {
                            nodes.push(cut_nodes[*id].clone());
                        }
                        break partner[*id].unwrap_or(first);
                    }
                    Step::Seg(s) => {
                        if !fresh && !s.implied {
                            nodes.push(s.start.clone());
                        }
                        nodes.extend(s.handles.iter().cloned());
                        fresh = false;
                    }
                }
                at = (at + 1) % steps.len();
            };
        }
        // An edge that lies on the cut is no piece of its own.
        if nodes.iter().any(|n| off_line(xy(n)).abs() > NEAR) {
            out.push(Contour::new(nodes, true));
        } else {
            dropped = true;
        }
    }
    // Only an edge along the cut was taken off: nothing was parted.
    if dropped && out.len() < 2 {
        return whole();
    }
    out.extend(kept);
    out
}

/// The same for one outline alone.
#[cfg(test)]
fn slice_contour_with_line(contour: &Contour, a: Pt, b: Pt) -> Vec<Contour> {
    slice_contours_with_line(std::slice::from_ref(contour), a, b)
}

/// Cut a whole layer, element by element. Returns how many elements were parted.
pub fn slice_layer_with_line(layer: &mut GlyphLayer, a: Pt, b: Pt) -> usize {
    let mut parted = 0;
    for el in &mut layer.elements {
        let out = slice_contours_with_line(&el.contours, a, b);
        if out != el.contours {
            el.contours = out;
            parted += 1;
        }
    }
    parted
}

/// Cut a glyph in one master and, where the pieces then still match, in the others too.
/// There the cut runs at the same place of the glyph's box. Returns the number of parted
/// elements and the masters that could not follow and are unchanged.
pub fn slice_glyph_with_line(glyph: &mut crate::model::Glyph, master: &str, a: Pt, b: Pt) -> (usize, Vec<String>) {
    let bounds = |l: &GlyphLayer| {
        let pts: Vec<Pt> = l.elements.iter().flat_map(|e| &e.contours).flat_map(|c| flatten_contour(c, 8)).collect();
        pts.first().map(|f| pts.iter().fold((*f, *f), |(lo, hi), p| (Pt::new(lo.x.min(p.x), lo.y.min(p.y)), Pt::new(hi.x.max(p.x), hi.y.max(p.y)))))
    };
    let Some(old) = glyph.layers.get(master).cloned() else { return (0, Vec::new()) };
    let mut new = old.clone();
    let parted = slice_layer_with_line(&mut new, a, b);
    if parted == 0 {
        return (0, Vec::new());
    }
    let mut left = Vec::new();
    for (name, layer) in glyph.layers.iter_mut().filter(|(n, l)| *n != master && crate::variations::can_interpolate(&old, l)) {
        let (Some(f), Some(t)) = (bounds(&old), bounds(layer)) else { continue };
        let along = |v: f32, f: (f32, f32), t: (f32, f32)| if f.1 - f.0 > 0.5 { t.0 + (v - f.0) * (t.1 - t.0) / (f.1 - f.0) } else { v + t.0 - f.0 };
        let there = |p: Pt| Pt::new(along(p.x, (f.0.x, f.1.x), (t.0.x, t.1.x)), along(p.y, (f.0.y, f.1.y), (t.0.y, t.1.y)));
        let mut cut = layer.clone();
        slice_layer_with_line(&mut cut, there(a), there(b));
        if crate::variations::can_interpolate(&new, &cut) { *layer = cut } else { left.push(name.clone()) }
    }
    glyph.layers.insert(master.to_string(), new);
    (parted, left)
}

/// Remove the node at `idx` from `contour` and keep every segment readable: a cubic
/// segment always has two handles. An on-curve node takes the cubic handle on each side
/// with it; where a line met a curve, the missing handle is put on the line's far end.
/// Quadratic control points stay, their on-curve point is then implied. A cubic handle
/// takes its partner with it, which leaves a line. False when `idx` is out of range.
pub fn remove_node_with_handles(contour: &mut Contour, idx: usize) -> bool {
    remove_nodes_with_handles(contour, &[idx]) > 0
}

/// The same for several nodes at once; the numbers are those before the call.
/// Returns how many of them were there to remove.
pub fn remove_nodes_with_handles(contour: &mut Contour, picked: &[usize]) -> usize {
    let mut ids: Vec<Option<usize>> = (0..contour.nodes.len()).map(Some).collect();
    let mut picked: Vec<usize> = picked.iter().copied().filter(|i| *i < ids.len()).collect();
    picked.sort_unstable();
    picked.dedup();
    // On-curve points first: they take their handles with them.
    picked.sort_by_key(|i| !contour.nodes[*i].is_on_curve());
    for id in &picked {
        if let Some(now) = ids.iter().position(|i| *i == Some(*id)) {
            remove_tracked(contour, now, &mut ids);
        }
    }
    picked.len()
}

fn remove_tracked(contour: &mut Contour, idx: usize, ids: &mut Vec<Option<usize>>) {
    let n = contour.nodes.len();
    let closed = contour.closed;
    let at = |i: usize, step: isize| -> Option<usize> {
        let j = i as isize + step;
        if closed { Some(j.rem_euclid(n as isize) as usize).filter(|j| *j != i) } else { (0..n as isize).contains(&j).then_some(j as usize) }
    };
    let cubic = |i: Option<usize>| i.filter(|i| contour.nodes[*i].kind == NodeKind::OffCurveCubic);
    let mut drop = vec![idx];
    let mut fill = None;
    if contour.nodes[idx].is_on_curve() {
        let (before, after) = (cubic(at(idx, -1)), cubic(at(idx, 1)));
        drop.extend(before.into_iter().chain(after));
        let neighbours = (at(idx, -1), at(idx, 1));
        match (before, after, neighbours) {
            // Curve then line: the far end of the line gets a handle on itself.
            (Some(_), None, (_, Some(q))) if contour.nodes[q].is_on_curve() => fill = Some((q, contour.nodes[q].pt)),
            // Line then curve: the same at the start of the line.
            (None, Some(_), (Some(p), _)) if contour.nodes[p].is_on_curve() => fill = Some((p + 1, contour.nodes[p].pt)),
            // The end of an open contour: its last curve goes, both handles with it.
            (Some(b), None, (_, None)) => drop.extend(cubic(at(b, -1))),
            (None, Some(a), (None, _)) => drop.extend(cubic(at(a, 1))),
            _ => {}
        }
    } else if contour.nodes[idx].kind == NodeKind::OffCurveCubic {
        // Handles come in pairs after an on-curve point: the first has that point before it.
        let first = at(idx, -1).is_some_and(|p| contour.nodes[p].is_on_curve());
        drop.extend(cubic(at(idx, if first { 1 } else { -1 })));
    }
    let mut out = Vec::with_capacity(n);
    let mut out_ids = Vec::with_capacity(n);
    for i in 0..=n {
        if let Some((_, pt)) = fill.filter(|(at, _)| *at == i) {
            out.push(Node::off_cubic(pt.x, pt.y));
            out_ids.push(None);
        }
        if i < n && !drop.contains(&i) {
            out.push(contour.nodes[i].clone());
            out_ids.push(ids[i]);
        }
    }
    contour.nodes = out;
    *ids = out_ids;
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    use crate::model::Element;

    fn layer(contours: Vec<Contour>) -> GlyphLayer {
        GlyphLayer::new("Regular", 600.0, vec![Element::outline("o", contours)])
    }

    fn reversed(mut c: Contour) -> Contour {
        c.nodes.reverse();
        c
    }

    fn codes(l: &GlyphLayer) -> Vec<&'static str> {
        audit_glyph_problems(l).iter().map(|i| i.code).collect()
    }

    #[test]
    fn audit_reports_only_real_problems() {
        // A clean ring (outer + opposite counter): no problem, one informational Pass line.
        let outer = Contour::rect(0.0, 0.0, 500.0, 700.0);
        let counter = reversed(Contour::rect(100.0, 100.0, 400.0, 600.0));
        let clean = layer(vec![outer.clone(), counter.clone()]);
        assert!(audit_glyph_problems(&clean).is_empty());
        let all = audit_glyph_layer(&clean);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].code, all[0].severity), ("CLEAN", AuditSeverity::Pass));
        // Same when both are drawn the other way round (PostScript direction).
        assert!(codes(&layer(vec![reversed(outer.clone()), reversed(counter.clone())])).is_empty());
        // An empty glyph (space) is not a problem either.
        assert!(audit_glyph_problems(&layer(Vec::new())).is_empty());
        // Two separate, even overlapping, outer shapes are fine.
        let second = Contour::rect(300.0, 300.0, 900.0, 900.0);
        assert!(codes(&layer(vec![outer.clone(), second])).is_empty());

        // Counter winding like its outer contour: it would fill in.
        let filled = layer(vec![outer.clone(), reversed(counter.clone())]);
        assert_eq!(codes(&filled), ["WRONG_DIRECTION"]);
        assert_eq!(audit_glyph_problems(&filled)[0].contour_idx, Some(1));

        // Open contour, duplicate node, zero-length handle, degenerate sliver.
        let mut open = outer.clone();
        open.closed = false;
        assert_eq!(codes(&layer(vec![open])), ["OPEN_CONTOUR"]);
        let mut dup = outer.clone();
        let first = dup.nodes[0].clone();
        dup.nodes.insert(0, first);
        assert_eq!(codes(&layer(vec![dup])), ["ZERO_SEGMENT"]);
        let mut handle = outer.clone();
        handle.nodes.insert(1, Node::off_cubic(0.0, 0.0));
        handle.nodes.insert(2, Node::off_cubic(0.0, 350.0));
        assert_eq!(codes(&layer(vec![handle])), ["ZERO_HANDLE"]);
        let sliver = Contour::new(
            vec![
                Node::on(0.0, 0.0, NodeKind::Corner),
                Node::on(150.0, 0.05, NodeKind::Corner),
                Node::on(300.0, 0.0, NodeKind::Corner),
            ],
            true,
        );
        assert_eq!(codes(&layer(vec![sliver])), ["DEGENERATE_AREA"]);
    }
}

#[cfg(test)]
mod node_delete_tests {
    use super::*;

    #[test]
    fn deleting_on_curve_node_takes_its_adjacent_handles() {
        // Closed cubic loop: on(0) off off on(1) off off on(2) off off.
        let mut c = Contour::new(
            vec![
                Node::on(0.0, 0.0, NodeKind::Smooth),
                Node::off_cubic(0.0, 10.0),
                Node::off_cubic(10.0, 10.0),
                Node::on(10.0, 0.0, NodeKind::Smooth),
                Node::off_cubic(10.0, -10.0),
                Node::off_cubic(20.0, -10.0),
                Node::on(20.0, 0.0, NodeKind::Smooth),
                Node::off_cubic(20.0, 10.0),
                Node::off_cubic(0.0, 5.0),
            ],
            true,
        );
        assert!(remove_node_with_handles(&mut c, 3));
        // The node and the two handles that belonged only to it are gone.
        assert_eq!(c.nodes.len(), 6);
        let off = c.nodes.iter().filter(|n| !n.is_on_curve()).count();
        let on = c.nodes.iter().filter(|n| n.is_on_curve()).count();
        assert_eq!((on, off), (2, 4));
        // The segment from node 0 to node 2 keeps its outgoing handle at (0,10)
        // and the incoming handle of node 2 at (20,10).
        let pts: Vec<(f32, f32)> = c.nodes.iter().map(|n| (n.pt.x, n.pt.y)).collect();
        assert_eq!(pts, vec![(0.0, 0.0), (0.0, 10.0), (20.0, -10.0), (20.0, 0.0), (20.0, 10.0), (0.0, 5.0)]);
    }

    fn square_with_curve() -> Contour {
        // on(0) line on(1) curve on(3) line back.
        Contour::new(vec![
            Node::on(0.0, 0.0, NodeKind::Corner),
            Node::on(10.0, 0.0, NodeKind::Corner),
            Node::off_cubic(15.0, 0.0),
            Node::off_cubic(20.0, 5.0),
            Node::on(20.0, 10.0, NodeKind::Corner),
        ], true)
    }

    /// Every cubic segment has exactly two handles, also over the end of the list.
    fn paired(c: &Contour) -> bool {
        let start = c.nodes.iter().position(|n| n.is_on_curve()).unwrap();
        let mut run = 0;
        (1..=c.nodes.len()).all(|i| {
            let on = c.nodes[(start + i) % c.nodes.len()].is_on_curve();
            let ok = !on || run == 0 || run == 2;
            run = if on { 0 } else { run + 1 };
            ok
        })
    }

    #[test]
    fn cubic_segments_keep_two_handles_whichever_point_goes() {
        for i in 0..5 {
            let mut c = square_with_curve();
            assert!(remove_node_with_handles(&mut c, i));
            assert!(paired(&c), "node {i}: {:?}", c.nodes);
        }
        // Rotated, so the segments run over the end of the list.
        for turn in 1..5 {
            for i in 0..5 {
                let mut c = square_with_curve();
                c.nodes.rotate_left(turn);
                remove_node_with_handles(&mut c, i);
                assert!(paired(&c), "turn {turn} node {i}: {:?}", c.nodes);
            }
        }
    }

    #[test]
    fn several_points_go_together_and_curves_stay_whole() {
        for mask in 1u32..32 {
            let picked: Vec<usize> = (0..5).filter(|i| mask & (1 << i) != 0).collect();
            let mut c = square_with_curve();
            let left = c.nodes.iter().enumerate().filter(|(i, n)| n.is_on_curve() && !picked.contains(i)).count();
            assert_eq!(remove_nodes_with_handles(&mut c, &picked), picked.len());
            assert_eq!(c.nodes.iter().filter(|n| n.is_on_curve()).count(), left);
            assert!(left == 0 || paired(&c), "{picked:?}: {:?}", c.nodes);
        }
    }

    #[test]
    fn the_end_of_an_open_curve_takes_the_whole_curve() {
        let mut c = square_with_curve();
        c.closed = false;
        assert!(remove_node_with_handles(&mut c, 4));
        assert_eq!(c.nodes.len(), 2);
    }

    #[test]
    fn quadratic_control_points_stay() {
        let q = |x, y| Node::on(x, y, NodeKind::OffCurveQuad);
        let mut c = Contour::new(vec![Node::on(0.0, 0.0, NodeKind::Smooth), q(0.0, 5.0), Node::on(5.0, 5.0, NodeKind::Smooth), q(10.0, 5.0), Node::on(10.0, 0.0, NodeKind::Smooth)], true);
        assert!(remove_node_with_handles(&mut c, 2));
        assert_eq!(c.nodes.len(), 4);
    }

    #[test]
    fn deleting_on_curve_node_next_to_line_keeps_other_nodes() {
        let mut c = Contour::new(
            vec![
                Node::on(0.0, 0.0, NodeKind::Corner),
                Node::on(10.0, 0.0, NodeKind::Corner),
                Node::on(10.0, 10.0, NodeKind::Corner),
            ],
            true,
        );
        assert!(remove_node_with_handles(&mut c, 1));
        assert_eq!(c.nodes.len(), 2);
        assert!(!remove_node_with_handles(&mut c, 9));
    }

    #[test]
    fn deleting_a_cubic_handle_leaves_a_line() {
        let mut c = Contour::new(
            vec![
                Node::on(0.0, 0.0, NodeKind::Corner),
                Node::off_cubic(3.0, 3.0),
                Node::off_cubic(6.0, 3.0),
                Node::on(10.0, 0.0, NodeKind::Corner),
            ],
            false,
        );
        assert!(remove_node_with_handles(&mut c, 1));
        assert_eq!(c.nodes.len(), 2);
    }
}

#[cfg(test)]
mod knife_tests {
    use super::*;

    fn ring(pts: &[(f32, f32, NodeKind)]) -> Contour {
        Contour::new(pts.iter().map(|p| Node::on(p.0, p.1, p.2)).collect(), true)
    }

    fn circle() -> Contour {
        use NodeKind::{OffCurveCubic as H, Smooth as S};
        ring(&[
            (100.0, 0.0, S), (100.0, 55.0, H), (55.0, 100.0, H),
            (0.0, 100.0, S), (-55.0, 100.0, H), (-100.0, 55.0, H),
            (-100.0, 0.0, S), (-100.0, -55.0, H), (-55.0, -100.0, H),
            (0.0, -100.0, S), (55.0, -100.0, H), (100.0, -55.0, H),
        ])
    }

    fn count(c: &Contour, kind: NodeKind) -> usize {
        c.nodes.iter().filter(|n| n.kind == kind).count()
    }

    /// Exact area by the segments of the contour, and that they can be read.
    fn area(c: &Contour) -> f64 {
        let segs = knife_segments(&c.nodes).expect("readable curves");
        let mut sum = 0.0;
        for (i, s) in segs.iter().enumerate() {
            let pts: Vec<Pt> = std::iter::once(&s.start).chain(&s.handles).chain([&segs[(i + 1) % segs.len()].start]).map(|n| n.pt).collect();
            let at = |t: f32| match pts[..] {
                [a, b] => a.lerp(b, t),
                [a, b, c] => eval_quad(a, b, c, t),
                _ => eval_cubic(pts[0], pts[1], pts[2], pts[3], t),
            };
            for k in 0..200 {
                let (p, q) = (at(k as f32 / 200.0), at((k + 1) as f32 / 200.0));
                sum += (p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64) * 0.5;
            }
        }
        sum
    }

    fn cut(c: &Contour, a: (f32, f32), b: (f32, f32), pieces: usize) -> Vec<Contour> {
        let out = slice_contour_with_line(c, Pt::new(a.0, a.1), Pt::new(b.0, b.1));
        assert_eq!(out.len(), pieces, "{out:?}");
        let total = area(c);
        let parts: Vec<f64> = out.iter().map(area).collect();
        assert!((parts.iter().sum::<f64>() - total).abs() < total.abs() * 1e-4, "{parts:?} of {total}");
        assert!(parts.iter().all(|p| p.signum() == total.signum()), "direction: {parts:?}");
        out
    }

    fn o() -> Vec<Contour> {
        let mut hole = circle();
        hole.nodes.reverse();
        hole.nodes.iter_mut().for_each(|n| n.pt = Pt::new(n.pt.x * 0.5, n.pt.y * 0.5));
        vec![circle(), hole]
    }

    #[test]
    fn a_ring_parts_into_two_halves() {
        let total: f64 = o().iter().map(area).sum();
        for turned in [false, true] {
            let (a, b) = (Pt::new(-200.0, 7.0), Pt::new(200.0, 7.0));
            let out = if turned { slice_contours_with_line(&o(), b, a) } else { slice_contours_with_line(&o(), a, b) };
            assert_eq!(out.len(), 2, "{out:?}");
            let parts: Vec<f64> = out.iter().map(area).collect();
            assert!((parts.iter().sum::<f64>() - total).abs() < total * 1e-4 && parts.iter().all(|p| *p > total * 0.4), "{parts:?} of {total}");
        }
    }

    #[test]
    fn a_cut_into_the_counter_opens_the_ring() {
        let total: f64 = o().iter().map(area).sum();
        let out = slice_contours_with_line(&o(), Pt::new(-200.0, 7.0), Pt::new(0.0, 7.0));
        assert_eq!(out.len(), 1, "{out:?}");
        assert!((area(&out[0]) - total).abs() < total * 1e-4);
    }

    #[test]
    fn shapes_that_overlap_are_cut_apart_from_each_other() {
        for turned in [false, true] {
            let mut second = circle();
            second.nodes.iter_mut().for_each(|n| n.pt.x += 120.0);
            if turned {
                second.nodes.reverse();
            }
            let out = slice_contours_with_line(&[circle(), second], Pt::new(-200.0, 7.0), Pt::new(400.0, 7.0));
            assert_eq!(out.len(), 4);
            // No piece reaches over both circles.
            assert!(out.iter().all(|c| c.nodes.iter().all(|n| n.pt.x < 101.0) || c.nodes.iter().all(|n| n.pt.x > 19.0)));
        }
    }

    #[test]
    fn outlines_beside_the_cut_stay() {
        let mut dot = circle();
        dot.nodes.iter_mut().for_each(|n| n.pt.y += 400.0);
        let out = slice_contours_with_line(&[dot.clone(), circle()], Pt::new(-200.0, 7.0), Pt::new(200.0, 7.0));
        assert_eq!(out.len(), 3);
        assert!(out.contains(&dot));
    }

    #[test]
    fn matching_masters_are_cut_together() {
        let layer = |k: f32| {
            let mut c = o();
            c.iter_mut().flat_map(|c| &mut c.nodes).for_each(|n| n.pt.x *= k);
            GlyphLayer::new("m", 200.0, vec![crate::model::Element::outline("o", c)])
        };
        let mut g = crate::model::Glyph::new("o", None);
        g.layers.insert("Light".into(), layer(1.0));
        g.layers.insert("Bold".into(), layer(1.4));
        let mut odd = layer(1.0);
        odd.elements[0].contours.pop();
        g.layers.insert("Odd".into(), odd.clone());
        assert_eq!(slice_glyph_with_line(&mut g, "Light", Pt::new(-200.0, 7.0), Pt::new(200.0, 7.0)), (1, vec![]));
        assert!(crate::variations::can_interpolate(&g.layers["Light"], &g.layers["Bold"]));
        assert_eq!(g.layers["Bold"].elements[0].contours.len(), 2);
        assert_eq!(g.layers["Odd"], odd, "a master that did not match is not touched");
    }

    #[test]
    fn cubic_circle_stays_cubic() {
        let c = circle();
        let out = cut(&c, (-200.0, 30.0), (200.0, 47.0), 2);
        for p in &out {
            assert_eq!(count(p, NodeKind::Corner), 2);
            assert!(p.nodes.len() <= 14);
        }
        // Six segments, two handles each, and every old on-curve node once.
        assert_eq!(out.iter().map(|p| count(p, NodeKind::OffCurveCubic)).sum::<usize>(), 12);
        for n in c.nodes.iter().filter(|n| n.is_on_curve()) {
            assert_eq!(out.iter().filter(|p| p.nodes.contains(n)).count(), 1);
        }
        let mut back = c.clone();
        back.nodes.reverse();
        cut(&back, (-200.0, 30.0), (200.0, 47.0), 2);
        // Through two nodes: no new points at all.
        let half = cut(&c, (-200.0, 0.0), (200.0, 0.0), 2);
        assert!(half.iter().all(|p| p.nodes.len() == 7));
    }

    #[test]
    fn quadratics_with_implied_points_stay_quadratic() {
        use NodeKind::{Corner as C, OffCurveQuad as Q};
        // No on-curve node at all, as TrueType allows.
        let round = ring(&[(0.0, 0.0, Q), (100.0, 0.0, Q), (100.0, 100.0, Q), (0.0, 100.0, Q)]);
        let out = cut(&round, (-10.0, 20.0), (110.0, 35.0), 2);
        assert_eq!(out.iter().map(|p| count(p, Q)).sum::<usize>(), 6);
        cut(&round, (50.0, -10.0), (50.0, 110.0), 2);
        let mixed = ring(&[(0.0, 0.0, C), (50.0, -40.0, Q), (100.0, 0.0, Q), (120.0, 60.0, Q), (60.0, 90.0, C), (0.0, 90.0, C)]);
        let out = cut(&mixed, (70.0, -90.0), (40.0, 190.0), 2);
        assert_eq!(out.iter().map(|p| count(p, Q)).sum::<usize>(), 4);
    }

    #[test]
    fn many_crossings_and_cuts_that_end_inside() {
        use NodeKind::Corner as C;
        // A comb with three teeth: four crossings part two teeth, six part all.
        let comb = ring(&[
            (0.0, 0.0, C), (250.0, 0.0, C), (250.0, 100.0, C), (200.0, 100.0, C), (200.0, 20.0, C), (150.0, 20.0, C),
            (150.0, 100.0, C), (100.0, 100.0, C), (100.0, 20.0, C), (50.0, 20.0, C), (50.0, 100.0, C), (0.0, 100.0, C),
        ]);
        cut(&comb, (-10.0, 60.0), (260.0, 60.0), 4);
        cut(&comb, (260.0, 60.0), (-10.0, 60.0), 4);
        cut(&comb, (-10.0, 60.0), (170.0, 60.0), 3);
        // Along the bottoms of the gaps, which lie on the cut.
        cut(&comb, (-10.0, 20.0), (260.0, 20.0), 4);
        // Through the tip of a notch: one piece below, two above.
        let notch = ring(&[(0.0, 0.0, C), (100.0, 0.0, C), (100.0, 100.0, C), (50.0, 50.0, C), (0.0, 100.0, C)]);
        cut(&notch, (-10.0, 50.0), (110.0, 50.0), 3);
        cut(&notch, (110.0, 50.0), (-10.0, 50.0), 3);
        // Ends inside, misses, or follows an edge: nothing is cut.
        for (a, b) in [((-10.0, 60.0), (25.0, 60.0)), ((-10.0, 200.0), (260.0, 200.0)), ((-10.0, 0.0), (260.0, 0.0)), ((-10.0, 100.0), (260.0, 100.0))] {
            assert_eq!(cut(&comb, a, b, 1), [comb.clone()]);
        }
        // One cubic segment crossed twice.
        use NodeKind::OffCurveCubic as H;
        let hump = ring(&[(0.0, 0.0, C), (0.0, 120.0, H), (100.0, 120.0, H), (100.0, 0.0, C)]);
        let out = cut(&hump, (-10.0, 50.0), (110.0, 50.0), 2);
        assert_eq!(out.iter().map(|p| count(p, H)).sum::<usize>(), 6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_of_quadratic_handles_are_drawn_through_their_joins() {
        let q = Node::off_quad;
        let on = |x, y| Node::on(x, y, NodeKind::Smooth);
        let run = Contour::new(vec![on(0.0, 0.0), q(0.0, 100.0), q(100.0, 200.0), on(200.0, 200.0)], true);
        let full = Contour::new(vec![on(0.0, 0.0), q(0.0, 100.0), on(50.0, 150.0), q(100.0, 200.0), on(200.0, 200.0)], true);
        assert_eq!(flatten_contour(&run, 8), flatten_contour(&full, 8));
        // Handles alone, the way many TrueType fonts store a circle.
        let ring = Contour::new(vec![q(0.0, 0.0), q(0.0, 100.0), q(100.0, 100.0), q(100.0, 0.0)], true);
        let pts = flatten_contour(&ring, 8);
        assert_eq!((pts[0], pts[8], pts[32]), (Pt::new(0.0, 50.0), Pt::new(50.0, 100.0), Pt::new(0.0, 50.0)));
        assert!(pts.iter().all(|p| (p.dist(Pt::new(50.0, 50.0)) - 50.0).abs() < 4.0));
    }
}
