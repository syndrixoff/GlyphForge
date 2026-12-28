//! **GlyphForge Importers** — Pure-Rust, zero-dependency importers for:
//! 1. **FontLab 8/9 `.vfj` (JSON)** — parses `info`, `upm`, `axes`, `masters`, `kerningClasses`,
//!    `glyphs`, `unicode`, `layers`, `advanceWidth`, `anchors`, and all FontLab `.vfj` node formats
//!    (`"x y"`, `"x y s"`, `"x y o"`, `"c1x c1y c2x c2y x y"`, `"c1x c1y c2x c2y x y s"`).
//! 2. **Binary TrueType `.ttf`** — parses `head`, `maxp`, `hhea`, `hmtx`, `cmap` (format 4 & 12),
//!    `loca` (short & long), `glyf` (simple contours with implied on-curve midpoints), and `name`.

use std::collections::BTreeMap;

use crate::gsub::{class_def, count_at, coverage, fit, link, note_damage, spend, start_table};
use crate::model::{
    Anchor, Contour, DesignAxis, Element, FontMetrics, FontProject, Glyph, GlyphLayer, MasterDef,
    Node, NodeKind, Pt,
};

// =============================================================================
// 1. Minimal Zero-Dependency JSON Parser (Fast, Streaming Slice Parser)
// =============================================================================

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum JsonVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
    pub(crate) fn get(&self, key: &str) -> Option<&JsonVal> {
        match self {
            JsonVal::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            JsonVal::Num(n) => Some(*n),
            JsonVal::Str(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        }
    }
    pub(crate) fn as_arr(&self) -> Option<&[JsonVal]> {
        match self {
            JsonVal::Arr(a) => Some(a.as_slice()),
            _ => None,
        }
    }
    pub(crate) fn as_obj(&self) -> Option<&[(String, JsonVal)]> {
        match self {
            JsonVal::Obj(o) => Some(o.as_slice()),
            _ => None,
        }
    }
}

pub(crate) struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    pub(crate) fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\n' | b'\r' | b'\t' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    pub(crate) fn parse_val(&mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        let b = self.peek().ok_or_else(|| "Unexpected EOF in JSON".to_string())?;
        match b {
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b'"' => self.parse_str().map(JsonVal::Str),
            b't' => {
                self.pos += 4;
                Ok(JsonVal::Bool(true))
            }
            b'f' => {
                self.pos += 5;
                Ok(JsonVal::Bool(false))
            }
            b'n' => {
                self.pos += 4;
                Ok(JsonVal::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_num(),
            other => Err(format!(
                "Unexpected byte '{}' at offset {}",
                other as char, self.pos
            )),
        }
    }

    fn parse_obj(&mut self) -> Result<JsonVal, String> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonVal::Obj(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_str()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("Expected ':' at offset {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_val()?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("Expected ',' or '}}' at offset {}", self.pos)),
            }
        }
        Ok(JsonVal::Obj(entries))
    }

    fn parse_arr(&mut self) -> Result<JsonVal, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonVal::Arr(items));
        }
        loop {
            let v = self.parse_val()?;
            items.push(v);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("Expected ',' or ']' at offset {}", self.pos)),
            }
        }
        Ok(JsonVal::Arr(items))
    }

    fn parse_str(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("Expected '\"' at offset {}", self.pos));
        }
        self.pos += 1;
        let start = self.pos;
        // Fast path: scan for closing quote without escapes
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                let s = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|e| format!("Invalid UTF-8: {}", e))?
                    .to_string();
                self.pos += 1;
                return Ok(s);
            }
            if b == b'\\' {
                break;
            }
            self.pos += 1;
        }
        // Slow path with escape handling (byte-accurate so multi-byte UTF-8 survives)
        let mut out: Vec<u8> = self.bytes[start..self.pos].to_vec();
        let push_char = |out: &mut Vec<u8>, ch: char| {
            let mut tmp = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
        };
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return String::from_utf8(out).map_err(|e| format!("Invalid UTF-8: {}", e));
            }
            if b == b'\\' && self.pos < self.bytes.len() {
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'/' => out.push(b'/'),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0C),
                    b'u' if self.pos + 4 <= self.bytes.len() => {
                        let hex4 = |bytes: &[u8], at: usize| -> Option<u32> {
                            std::str::from_utf8(bytes.get(at..at + 4)?)
                                .ok()
                                .and_then(|h| u32::from_str_radix(h, 16).ok())
                        };
                        let mut cp = hex4(self.bytes, self.pos).unwrap_or(0xFFFD);
                        self.pos += 4;
                        // UTF-16 surrogate pair: \uD83D\uDE00
                        if (0xD800..0xDC00).contains(&cp)
                            && self.bytes.get(self.pos) == Some(&b'\\')
                            && self.bytes.get(self.pos + 1) == Some(&b'u')
                        {
                            if let Some(lo) = hex4(self.bytes, self.pos + 2) {
                                if (0xDC00..0xE000).contains(&lo) {
                                    cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                                    self.pos += 6;
                                }
                            }
                        }
                        push_char(&mut out, char::from_u32(cp).unwrap_or('\u{FFFD}'));
                    }
                    other => out.push(other),
                }
            } else {
                out.push(b);
            }
        }
        Err("Unterminated JSON string".to_string())
    }

    fn parse_num(&mut self) -> Result<JsonVal, String> {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9' => self.pos += 1,
                _ => break,
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|e| format!("Invalid number UTF-8: {}", e))?;
        let n = s
            .parse::<f64>()
            .map_err(|_| format!("Invalid JSON number `{}`", s))?;
        Ok(JsonVal::Num(n))
    }
}

// =============================================================================
// 2. Native FontLab 8/9 `.vfj` Importer
// =============================================================================

/// Parse a single FontLab `.vfj` contour node list into GlyphForge `Contour` nodes.

fn eval_cubic_pt(p0: Pt, p1: Pt, p2: Pt, p3: Pt, t: f32) -> Pt {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    Pt::new(
        uu * u * p0.x + 3.0 * uu * t * p1.x + 3.0 * u * tt * p2.x + tt * t * p3.x,
        uu * u * p0.y + 3.0 * uu * t * p1.y + 3.0 * u * tt * p2.y + tt * t * p3.y,
    )
}

fn flatten_open_contour(c: &Contour, steps: usize) -> Vec<Pt> {
    let n = c.nodes.len();
    if n == 0 {
        return Vec::new();
    }
    let mut pts = vec![c.nodes[0].pt];
    let mut i = 0usize;
    while i + 1 < n {
        if c.nodes[i + 1].is_on_curve() {
            pts.push(c.nodes[i + 1].pt);
            i += 1;
        } else if c.nodes[i + 1].kind == NodeKind::OffCurveCubic && i + 3 < n {
            let p0 = c.nodes[i].pt;
            let p1 = c.nodes[i + 1].pt;
            let p2 = c.nodes[i + 2].pt;
            let p3 = c.nodes[i + 3].pt;
            for s in 1..=steps {
                pts.push(eval_cubic_pt(p0, p1, p2, p3, s as f32 / steps as f32));
            }
            i += 3;
        } else if i + 2 < n {
            let p0 = c.nodes[i].pt;
            let p1 = c.nodes[i + 1].pt;
            let p2 = c.nodes[i + 2].pt;
            for s in 1..=steps {
                let t = s as f32 / steps as f32;
                let u = 1.0 - t;
                pts.push(Pt::new(
                    u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x,
                    u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y,
                ));
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    // Deduplicate consecutive near-identical points
    let mut clean: Vec<Pt> = Vec::with_capacity(pts.len());
    for p in pts {
        if clean.last().map(|l| l.dist(p) > 0.5).unwrap_or(true) {
            clean.push(p);
        }
    }
    clean
}

/// Expand an open centerline polyline into a closed CW TrueType outline with round caps.
fn expand_round_stroke(pts: &[Pt], thickness: f32) -> Contour {
    let r = (thickness * 0.5).max(1.0);
    if pts.is_empty() {
        return Contour::new(Vec::new(), true);
    }
    if pts.len() == 1 {
        let p = pts[0];
        let mut nodes = Vec::with_capacity(12);
        for k in 0..12 {
            let a = -(k as f32) * std::f32::consts::TAU / 12.0;
            nodes.push(Node::on(p.x + r * a.cos(), p.y + r * a.sin(), NodeKind::Smooth));
        }
        return Contour::new(nodes, true);
    }

    let n = pts.len();
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);

    for i in 0..n {
        let tang = if i == 0 {
            pts[1].sub(pts[0]).norm()
        } else if i + 1 == n {
            pts[n - 1].sub(pts[n - 2]).norm()
        } else {
            let t1 = pts[i].sub(pts[i - 1]).norm();
            let t2 = pts[i + 1].sub(pts[i]).norm();
            let avg = t1.add(t2);
            if avg.len() > 1e-4 { avg.norm() } else { t2 }
        };
        // Left normal (-ty, tx), Right normal (ty, -tx) -> produces CW outer contour in Y-up!
        let nl = Pt::new(-tang.y, tang.x);
        left.push(Pt::new(pts[i].x + nl.x * r, pts[i].y + nl.y * r));
        right.push(Pt::new(pts[i].x - nl.x * r, pts[i].y - nl.y * r));
    }

    let mut nodes: Vec<Node> = Vec::with_capacity(n * 2 + 12);
    for p in &left {
        nodes.push(Node::on(p.x, p.y, NodeKind::Corner));
    }
    // Round end cap (from left[n-1] around pts[n-1] to right[n-1])
    let t_end = pts[n - 1].sub(pts[n - 2]).norm();
    let ang_l = t_end.x.atan2(-t_end.y); // angle of left normal (-ty, tx)
    for k in 1..6 {
        let a = ang_l - (k as f32) * std::f32::consts::PI / 6.0;
        nodes.push(Node::on(
            pts[n - 1].x + r * a.cos(),
            pts[n - 1].y + r * a.sin(),
            NodeKind::Smooth,
        ));
    }
    for p in right.iter().rev() {
        nodes.push(Node::on(p.x, p.y, NodeKind::Corner));
    }
    // Round start cap (from right[0] around pts[0] to left[0])
    let t_start = pts[1].sub(pts[0]).norm();
    let ang_r = (-t_start.x).atan2(t_start.y); // angle of right normal (ty, -tx)
    for k in 1..6 {
        let a = ang_r - (k as f32) * std::f32::consts::PI / 6.0;
        nodes.push(Node::on(
            pts[0].x + r * a.cos(),
            pts[0].y + r * a.sin(),
            NodeKind::Smooth,
        ));
    }
    Contour::new(nodes, true)
}

fn parse_vfj_contour_nodes(node_strs: &[JsonVal], closed: bool) -> Contour {
    let mut nodes: Vec<Node> = Vec::with_capacity(node_strs.len() * 2);
    for nv in node_strs {
        let Some(ns) = nv.as_str() else { continue };
        let toks: Vec<&str> = ns.split_whitespace().collect();
        if toks.len() < 2 {
            continue;
        }
        let last_flag = toks.last().copied().unwrap_or("");
        let is_flag = matches!(last_flag, "s" | "o" | "c" | "g");
        let num_count = if is_flag { toks.len() - 1 } else { toks.len() };
        let nums: Vec<f32> = toks[..num_count]
            .iter()
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();

        match (nums.len(), last_flag) {
            // Cubic curve segment: "c1x c1y  c2x c2y  x y [s]"
            (6, flag) => {
                nodes.push(Node::off_cubic(nums[0], nums[1]));
                nodes.push(Node::off_cubic(nums[2], nums[3]));
                let kind = if flag == "s" {
                    NodeKind::Smooth
                } else if flag == "g" {
                    NodeKind::Genius
                } else {
                    NodeKind::Corner
                };
                nodes.push(Node::on(nums[4], nums[5], kind));
            }
            // Quadratic curve pair: "qx qy x y c"
            (4, "c") => {
                nodes.push(Node::off_quad(nums[0], nums[1]));
                nodes.push(Node::on(nums[2], nums[3], NodeKind::Corner));
            }
            // Off-curve quadratic point: "x y o"
            (2, "o") => {
                nodes.push(Node::off_quad(nums[0], nums[1]));
            }
            // On-curve point: "x y [s|g]"
            (2, flag) => {
                let kind = if flag == "s" {
                    NodeKind::Smooth
                } else if flag == "g" {
                    NodeKind::Genius
                } else {
                    NodeKind::Corner
                };
                nodes.push(Node::on(nums[0], nums[1], kind));
            }
            _ => {}
        }
    }
    // Closed contours: make implied TrueType on-curve points explicit and start on-curve.
    if closed {
        nodes = explicit_quad_midpoints(nodes);
    }
    Contour::new(nodes, true)
}

/// 2D affine transform `[a, b, c, d, e, f]`: `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
pub(crate) type Affine = [f32; 6];

pub(crate) const AFFINE_IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Make every TrueType-style implied on-curve point explicit: between two consecutive
/// quadratic off-curve nodes an on-curve midpoint is inserted, and the contour is rotated
/// to start on an on-curve node. Every consumer (canvas, CFF, audit, TTF compiler) can then
/// treat quadratic segments as plain `(on, off, on)` triples.
pub(crate) fn explicit_quad_midpoints(nodes: Vec<Node>) -> Vec<Node> {
    let n = nodes.len();
    if n == 0 {
        return nodes;
    }
    let mut out: Vec<Node> = Vec::with_capacity(n * 2);
    for i in 0..n {
        let cur = &nodes[i];
        let next = &nodes[(i + 1) % n];
        out.push(cur.clone());
        if cur.kind == NodeKind::OffCurveQuad && next.kind == NodeKind::OffCurveQuad {
            let mid = cur.pt.lerp(next.pt, 0.5);
            out.push(Node::on(mid.x, mid.y, NodeKind::Smooth));
        }
    }
    if let Some(first_on) = out.iter().position(|nd| nd.is_on_curve()) {
        if first_on > 0 {
            out.rotate_left(first_on);
        }
    }
    out
}

/// Apply an affine transform to a contour. A mirroring transform (negative determinant)
/// reverses the node order so the winding direction — and with it the counters — survive.
pub(crate) fn transform_contour(c: &Contour, m: &Affine) -> Contour {
    let mut nodes: Vec<Node> = c
        .nodes
        .iter()
        .map(|nd| {
            let mut o = nd.clone();
            o.pt = Pt::new(
                m[0] * nd.pt.x + m[2] * nd.pt.y + m[4],
                m[1] * nd.pt.x + m[3] * nd.pt.y + m[5],
            );
            o
        })
        .collect();
    if m[0] * m[3] - m[1] * m[2] < 0.0 {
        nodes.reverse();
        if let Some(first_on) = nodes.iter().position(|nd| nd.is_on_curve()) {
            nodes.rotate_left(first_on);
        }
    }
    Contour::new(nodes, c.closed)
}

fn vfj_transform(tr: Option<&JsonVal>) -> Affine {
    let Some(t) = tr else { return AFFINE_IDENTITY };
    let num = |keys: &[&str], default: f32| -> f32 {
        keys.iter()
            .find_map(|k| t.get(k).and_then(|v| v.as_f64()))
            .map(|v| v as f32)
            .unwrap_or(default)
    };
    [
        num(&["xScale"], 1.0),
        num(&["yxScale", "yxSkew"], 0.0),
        num(&["xyScale", "xySkew"], 0.0),
        num(&["yScale"], 1.0),
        num(&["xOffset"], 0.0),
        num(&["yOffset"], 0.0),
    ]
}

fn parse_unicode_list(gv: &JsonVal) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    if let Some(s) = gv.get("unicode").and_then(|v| v.as_str()) {
        for part in s.split(',') {
            if let Ok(cp) = u32::from_str_radix(part.trim(), 16) {
                if !out.contains(&cp) {
                    out.push(cp);
                }
            }
        }
    }
    // FontLab writes several code points as a decimal `unicodes` array.
    if let Some(list) = gv.get("unicodes").and_then(|v| v.as_arr()) {
        for item in list {
            let cp = match item {
                JsonVal::Num(n) => Some(*n as u32),
                JsonVal::Str(s) => u32::from_str_radix(s.trim(), 16).ok(),
                _ => None,
            };
            if let Some(cp) = cp {
                if !out.contains(&cp) {
                    out.push(cp);
                }
            }
        }
    }
    out
}

/// Parse FontLab `.vfj` JSON text into a complete `FontProject`.
///
/// Only the masters and axes that the file really declares are imported: a single-master
/// file yields one master and no design axis.
pub fn import_vfj_json(src: &str) -> Result<FontProject, String> {
    let mut parser = JsonParser::new(src);
    let root = parser.parse_val()?;
    let font = root
        .get("font")
        .ok_or_else(|| "Invalid .vfj: missing top-level `font` object".to_string())?;

    let family_name = font
        .get("info")
        .and_then(|i| i.get("tfn").or_else(|| i.get("sgn")))
        .and_then(|v| v.as_str())
        .unwrap_or("Imported VFJ")
        .to_string();

    let mut project = FontProject::new(family_name);
    project.font_guides.clear();
    project.designer.clear(); // only what the file says
    if let Some(info) = font.get("info") {
        if let Some(d) = info.get("designer").and_then(|v| v.as_str()) {
            project.designer = d.to_string();
        }
        if let Some(v) = info.get("version").and_then(|v| v.as_str()) {
            project.version = crate::font_info::version_text(v);
        }
        for f in crate::font_info::FIELDS {
            project.info.set_name(f.name_id, info.get(f.glyphs2).and_then(|v| v.as_str()).unwrap_or(""));
        }
        project.info.set_vendor(info.get("vendorID").and_then(|v| v.as_str()).unwrap_or(""));
        project.info.fs_type = info.get("embedding").and_then(|v| u16::from_str_radix(v.as_str()?, 16).ok());
        if let Some(JsonVal::Bool(on)) = info.get("useTypoMetrics") {
            project.info.typo_metrics = Some(*on);
        }
    }

    // Axes: only the ones the file declares. `shortName` is what master locations are keyed by.
    project.axes.clear();
    let mut short_to_tag: BTreeMap<String, String> = BTreeMap::new();
    if let Some(axes) = font.get("axes").and_then(|v| v.as_arr()) {
        for ax in axes {
            let tag = ax
                .get("tag")
                .and_then(|v| v.as_str())
                .unwrap_or("wght")
                .to_string();
            let name = ax
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&tag)
                .to_string();
            if let Some(short) = ax.get("shortName").and_then(|v| v.as_str()) {
                short_to_tag.insert(short.to_string(), tag.clone());
            }
            short_to_tag.insert(name.clone(), tag.clone());
            let num = |keys: &[&str]| -> Option<f32> {
                keys.iter()
                    .find_map(|k| ax.get(k).and_then(|v| v.as_f64()))
                    .map(|v| v as f32)
            };
            let min = num(&["min", "minimum", "designMinimum"]);
            let max = num(&["max", "maximum", "designMaximum"]);
            let default = num(&["default"]);
            let min_v = min.or(default).unwrap_or(0.0);
            let max_v = max.or(default).unwrap_or(min_v);
            project.axes.push(DesignAxis {
                tag,
                name,
                min: min_v,
                default: default.unwrap_or(min_v).clamp(min_v.min(max_v), max_v.max(min_v)),
                max: max_v,
            });
        }
    }

    let upm = font.get("upm").and_then(|v| v.as_f64()).unwrap_or(1000.0) as f32;
    let default_master = font
        .get("defaultMaster")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    // Masters: exactly the ones in the file, with their real vertical metrics.
    project.masters.clear();
    let mut kerning_sources: Vec<(String, &JsonVal)> = Vec::new();
    if let Some(masters) = font.get("masters").and_then(|v| v.as_arr()) {
        for m in masters {
            let Some(fm) = m.get("fontMaster") else { continue };
            let name = fm
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Regular")
                .to_string();
            let num = |key: &str| fm.get(key).and_then(|v| v.as_f64()).map(|v| v as f32);
            let scale = upm / 1000.0;
            let ascender = num("ascender").unwrap_or(800.0 * scale);
            let descender = num("descender").unwrap_or(-200.0 * scale);
            let line_gap = num("lineGap").unwrap_or(0.0);
            let mut metrics = FontMetrics {
                upm,
                ascender,
                descender,
                cap_height: num("capsHeight").unwrap_or(700.0 * scale),
                x_height: num("xHeight").unwrap_or(500.0 * scale),
                italic_angle: num("italicAngle").unwrap_or(0.0),
                typo_ascender: ascender,
                typo_descender: descender,
                typo_line_gap: line_gap,
                hhea_ascender: None,
                hhea_descender: None,
                hhea_line_gap: None,
                win_ascent: None,
                win_descent: None,
            };
            if let Some(other) = fm.get("otherData") {
                let onum = |key: &str| other.get(key).and_then(|v| v.as_f64()).map(|v| v as f32);
                if matches!(other.get("hhea_use_custom"), Some(JsonVal::Bool(true))) {
                    metrics.hhea_ascender = onum("hhea_ascender");
                    metrics.hhea_descender = onum("hhea_descender");
                    metrics.hhea_line_gap = onum("hhea_line_gap");
                }
            }
            // GlyphForge's own exports carry an exact copy of every metric.
            if let Some(gm) = fm.get("glyphforgeMetrics") {
                let gnum = |key: &str| match gm.get(key) {
                    Some(JsonVal::Num(n)) => Some(*n as f32),
                    _ => None,
                };
                metrics.ascender = gnum("ascender").unwrap_or(metrics.ascender);
                metrics.descender = gnum("descender").unwrap_or(metrics.descender);
                metrics.typo_ascender = gnum("typoAscender").unwrap_or(metrics.typo_ascender);
                metrics.typo_descender = gnum("typoDescender").unwrap_or(metrics.typo_descender);
                metrics.typo_line_gap = gnum("typoLineGap").unwrap_or(metrics.typo_line_gap);
                metrics.hhea_ascender = gnum("hheaAscender");
                metrics.hhea_descender = gnum("hheaDescender");
                metrics.hhea_line_gap = gnum("hheaLineGap");
                metrics.win_ascent = gnum("winAscent");
                metrics.win_descent = gnum("winDescent");
                project.underline = project.underline.or(gnum("underlinePosition").zip(gnum("underlineThickness")));
            }
            let mut location: BTreeMap<String, f32> = BTreeMap::new();
            if let Some(loc) = fm.get("location").and_then(|v| v.as_obj()) {
                for (k, v) in loc {
                    if let Some(val) = v.as_f64() {
                        // A font with one master has no axes to give the short names.
                        let usual = match k.as_str() { "wt" => "wght", "wd" => "wdth", "oz" => "opsz", "sl" => "slnt", "it" => "ital", k => k };
                        let tag = short_to_tag.get(k).cloned().unwrap_or_else(|| usual.to_string());
                        location.insert(tag, val as f32);
                    }
                }
            }
            if location.is_empty() {
                if let Some(w) = num("weight") {
                    location.insert("wght".into(), w);
                }
            }
            if project.masters.is_empty() {
                project.info.width_class = num("width").filter(|v| (1.0..=9.0).contains(v)).map(|v| v as u16);
            }
            if let Some(kern) = fm.get("kerning") {
                kerning_sources.push((name.clone(), kern));
            }
            project.masters.push(MasterDef { name, location, metrics, partial: false });
        }
    }
    if project.masters.is_empty() {
        let metrics = FontMetrics::for_upm(upm);
        project.set_single_master(default_master.as_deref().unwrap_or("Regular"), 400.0, metrics);
    }
    // Drop axes on which no master moves (FontLab keeps none for single-master fonts).
    if project.masters.len() < 2 {
        project.axes.clear();
    }

    // Kerning: the model holds one kerning table, taken from the default master.
    let kern_src = kerning_sources
        .iter()
        .find(|(n, _)| Some(n) == default_master.as_ref())
        .or_else(|| kerning_sources.first());
    if let Some((_, kern)) = kern_src {
        if let Some(kclasses) = kern.get("kerningClasses").and_then(|v| v.as_arr()) {
            for kc in kclasses {
                if let (Some(cname), Some(names)) = (
                    kc.get("name").and_then(|v| v.as_str()),
                    kc.get("names").and_then(|v| v.as_arr()),
                ) {
                    let members: Vec<String> = names
                        .iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect();
                    if !members.is_empty() {
                        project.kerning_classes.insert(cname.to_string(), members);
                    }
                }
            }
        }
        if let Some(pairs_obj) = kern.get("pairs").and_then(|v| v.as_obj()) {
            for (left_key, right_val) in pairs_obj {
                if let Some(right_entries) = right_val.as_obj() {
                    for (right_key, val_json) in right_entries {
                        if let Some(v) = val_json.as_f64() {
                            let vi = v.round() as i32;
                            if vi != 0 {
                                project
                                    .kerning_pairs
                                    .insert((left_key.clone(), right_key.clone()), vi);
                            }
                        }
                    }
                }
            }
        }
    }

    // GlyphForge's own exports keep the feature text verbatim in `glyphforgeFea`.
    let own_fea = font.get("glyphforgeFea").and_then(|v| v.as_str());

    // Parse OpenType glyph classes from font.classes (FontLab stores `@class` definitions here)
    let mut fea_chunks: Vec<String> = Vec::new();
    if let Some(classes) = font.get("classes").and_then(|v| v.as_arr()) {
        for c in classes {
            if let (Some(cname), Some(names)) = (
                c.get("name").and_then(|v| v.as_str()),
                c.get("names").and_then(|v| v.as_arr()),
            ) {
                let members: Vec<&str> = names.iter().filter_map(|v| v.as_str()).collect();
                if !members.is_empty() {
                    let at_name = if cname.starts_with('@') {
                        cname.to_string()
                    } else {
                        format!("@{}", cname)
                    };
                    fea_chunks.push(format!("{} = [{}];", at_name, members.join(" ")));
                }
            }
        }
    }

    // Parse OpenType AFDKO `.fea` features from font.openTypeFeatures
    if let Some(ot_feats) = font.get("openTypeFeatures").and_then(|v| v.as_arr()) {
        for item in ot_feats {
            if let Some(code) = item
                .get("feature")
                .or_else(|| item.get("prefix"))
                .and_then(|v| v.as_str())
            {
                let trimmed = code.trim();
                if !trimmed.is_empty() {
                    fea_chunks.push(trimmed.to_string());
                }
            }
        }
    }
    if let Some(fea) = own_fea {
        project.opentype_fea = fea.to_string();
    } else if !fea_chunks.is_empty() {
        project.opentype_fea = fea_chunks.join("\n\n");
    }

    // Parse glyphs
    let glyphs_arr = font
        .get("glyphs")
        .and_then(|v| v.as_arr())
        .ok_or_else(|| "Invalid .vfj: missing `font.glyphs` array".to_string())?;

    // (glyph, layer, referenced glyph, transform)
    let mut pending_components: Vec<(String, String, String, Affine)> = Vec::new();

    for gv in glyphs_arr {
        let gname = gv
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("unnamed")
            .to_string();
        let unicodes = parse_unicode_list(gv);

        let mut glyph = Glyph::new(gname.clone(), unicodes.first().copied());
        glyph.extra_unicodes = unicodes.iter().skip(1).copied().collect();
        let own = |key: &str| gv.get(key).and_then(|v| v.as_str()).unwrap_or_default();
        glyph.snapshots = crate::project_io::snapshots_from_text(&gname, own("glyphforgeSnapshots"), &mut project.notes);
        crate::color_fonts::read_pictures(&mut project.color, &gname, own("glyphforgePictures"));
        if let Some(layers) = gv.get("layers").and_then(|v| v.as_arr()) {
            for lv in layers {
                let lname = lv
                    .get("name")
                    .and_then(|v| v.as_str())
                    .or(default_master.as_deref())
                    .unwrap_or("Regular")
                    .to_string();
                let adv = lv
                    .get("advanceWidth")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(upm as f64 * 0.5) as f32;

                let mut contours: Vec<Contour> = Vec::new();
                if let Some(elements) = lv.get("elements").and_then(|v| v.as_arr()) {
                    for el in elements {
                        let stroke_thickness = el
                            .get("stroke")
                            .and_then(|s| s.get("thickness"))
                            .and_then(|v| v.as_f64())
                            .or_else(|| {
                                el.get("pen")
                                    .and_then(|p| p.get("penWidth"))
                                    .and_then(|v| v.as_f64())
                            })
                            .map(|v| v as f32);
                        let affine = vfj_transform(el.get("transform"));
                        let is_identity = affine == AFFINE_IDENTITY;

                        let comp_obj = el
                            .get("component")
                            .or_else(|| el.get("elementData").and_then(|ed| ed.get("component")));
                        if let Some(comp) = comp_obj {
                            if let Some(ref_name) = comp.get("glyphName").and_then(|v| v.as_str()) {
                                pending_components.push((
                                    gname.clone(),
                                    lname.clone(),
                                    ref_name.to_string(),
                                    affine,
                                ));
                            }
                        }

                        if let Some(ed) = el.get("elementData") {
                            if let Some(cs) = ed.get("contours").and_then(|v| v.as_arr()) {
                                for cv in cs {
                                    let is_open = matches!(cv.get("open"), Some(JsonVal::Bool(true)));
                                    if let Some(ns) = cv.get("nodes").and_then(|v| v.as_arr()) {
                                        let mut c = parse_vfj_contour_nodes(ns, !is_open);
                                        if c.nodes.is_empty() {
                                            continue;
                                        }
                                        if is_open {
                                            c.closed = false;
                                            if let Some(th) = stroke_thickness {
                                                if th > 1.0 {
                                                    let poly = flatten_open_contour(&c, 8);
                                                    let expanded = expand_round_stroke(&poly, th);
                                                    if !expanded.nodes.is_empty() {
                                                        c = expanded;
                                                    }
                                                }
                                            }
                                        }
                                        if !is_identity {
                                            c = transform_contour(&c, &affine);
                                        }
                                        contours.push(c);
                                    }
                                }
                            }
                        }
                    }
                }

                let mut layer = GlyphLayer::new(
                    lname.clone(),
                    adv,
                    vec![Element::outline("VFJ Outlines", contours)],
                );

                // Parse anchors
                if let Some(anchors) = lv.get("anchors").and_then(|v| v.as_arr()) {
                    for av in anchors {
                        if let (Some(aname), Some(pt_str)) = (
                            av.get("name").and_then(|v| v.as_str()),
                            av.get("point").and_then(|v| v.as_str()),
                        ) {
                            let coords: Vec<f32> = pt_str
                                .split_whitespace()
                                .filter_map(|t| t.parse::<f32>().ok())
                                .collect();
                            if coords.len() >= 2 {
                                layer.anchors.push(Anchor {
                                    name: aname.to_string(),
                                    pt: Pt::new(coords[0], coords[1]),
                                });
                            }
                        }
                    }
                }

                glyph.layers.insert(lname, layer);
            }
        }
        project.glyphs.insert(gname, glyph);
    }

    // Resolve component references into concrete contours with the full element transform.
    // A component is only expanded once the glyph it points at has no unresolved component
    // of its own, so nesting of any depth works; a reference cycle is left unresolved.
    loop {
        let waiting: std::collections::BTreeSet<(String, String)> = pending_components
            .iter()
            .map(|(g, l, _, _)| (g.clone(), l.clone()))
            .collect();
        let mut unresolved = Vec::new();
        let mut progressed = false;
        for (gname, lname, ref_name, affine) in pending_components {
            let Some(ref_glyph) = project.glyphs.get(&ref_name) else {
                progressed = true; // dangling reference: drop it
                continue;
            };
            let ref_layer_name = if ref_glyph.layers.contains_key(&lname) {
                Some(lname.clone())
            } else {
                ref_glyph.layers.keys().next().cloned()
            };
            let Some(ref_layer_name) = ref_layer_name else {
                progressed = true;
                continue;
            };
            if waiting.contains(&(ref_name.clone(), ref_layer_name.clone())) {
                unresolved.push((gname, lname, ref_name, affine));
                continue;
            }
            let transformed: Vec<Contour> = ref_glyph.layers[&ref_layer_name]
                .all_contours()
                .into_iter()
                .map(|c| transform_contour(c, &affine))
                .collect();
            progressed = true;
            if let Some(layer) = project.glyphs.get_mut(&gname).and_then(|g| g.layers.get_mut(&lname)) {
                if let Some(el) = layer.elements.first_mut() {
                    el.contours.extend(transformed);
                } else {
                    layer.elements.push(Element::outline("VFJ Components", transformed));
                }
            }
        }
        pending_components = unresolved;
        if pending_components.is_empty() || !progressed {
            break;
        }
    }

    Ok(project)
}

// =============================================================================
// 3. Pure-Rust Binary TrueType (`.ttf`) Importer
// =============================================================================

fn be_u16(b: &[u8], off: usize) -> u16 {
    if off + 2 > b.len() {
        return 0;
    }
    u16::from_be_bytes([b[off], b[off + 1]])
}

fn be_i16(b: &[u8], off: usize) -> i16 {
    be_u16(b, off) as i16
}

fn be_u32(b: &[u8], off: usize) -> u32 {
    if off + 4 > b.len() {
        return 0;
    }
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// The 258 standard Macintosh glyph names (`post` format 1 / 2 indices 0..=257).
pub(crate) const MAC_GLYPH_NAMES: [&str; 258] = [
    ".notdef", ".null", "nonmarkingreturn", "space", "exclam", "quotedbl", "numbersign", "dollar",
    "percent", "ampersand", "quotesingle", "parenleft", "parenright", "asterisk", "plus", "comma",
    "hyphen", "period", "slash", "zero", "one", "two", "three", "four", "five", "six", "seven",
    "eight", "nine", "colon", "semicolon", "less", "equal", "greater", "question", "at", "A", "B",
    "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U",
    "V", "W", "X", "Y", "Z", "bracketleft", "backslash", "bracketright", "asciicircum",
    "underscore", "grave", "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n",
    "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z", "braceleft", "bar", "braceright",
    "asciitilde", "Adieresis", "Aring", "Ccedilla", "Eacute", "Ntilde", "Odieresis", "Udieresis",
    "aacute", "agrave", "acircumflex", "adieresis", "atilde", "aring", "ccedilla", "eacute",
    "egrave", "ecircumflex", "edieresis", "iacute", "igrave", "icircumflex", "idieresis",
    "ntilde", "oacute", "ograve", "ocircumflex", "odieresis", "otilde", "uacute", "ugrave",
    "ucircumflex", "udieresis", "dagger", "degree", "cent", "sterling", "section", "bullet",
    "paragraph", "germandbls", "registered", "copyright", "trademark", "acute", "dieresis",
    "notequal", "AE", "Oslash", "infinity", "plusminus", "lessequal", "greaterequal", "yen", "mu",
    "partialdiff", "summation", "product", "pi", "integral", "ordfeminine", "ordmasculine",
    "Omega", "ae", "oslash", "questiondown", "exclamdown", "logicalnot", "radical", "florin",
    "approxequal", "Delta", "guillemotleft", "guillemotright", "ellipsis", "nonbreakingspace",
    "Agrave", "Atilde", "Otilde", "OE", "oe", "endash", "emdash", "quotedblleft", "quotedblright",
    "quoteleft", "quoteright", "divide", "lozenge", "ydieresis", "Ydieresis", "fraction",
    "currency", "guilsinglleft", "guilsinglright", "fi", "fl", "daggerdbl", "periodcentered",
    "quotesinglbase", "quotedblbase", "perthousand", "Acircumflex", "Ecircumflex", "Aacute",
    "Edieresis", "Egrave", "Iacute", "Icircumflex", "Idieresis", "Igrave", "Oacute",
    "Ocircumflex", "apple", "Ograve", "Uacute", "Ucircumflex", "Ugrave", "dotlessi", "circumflex",
    "tilde", "macron", "breve", "dotaccent", "ring", "cedilla", "hungarumlaut", "ogonek", "caron",
    "Lslash", "lslash", "Scaron", "scaron", "Zcaron", "zcaron", "brokenbar", "Eth", "eth",
    "Yacute", "yacute", "Thorn", "thorn", "minus", "multiply", "onesuperior", "twosuperior",
    "threesuperior", "onehalf", "onequarter", "threequarters", "franc", "Gbreve", "gbreve",
    "Idotaccent", "Scedilla", "scedilla", "Cacute", "cacute", "Ccaron", "ccaron", "dcroat",
];

/// Raw TrueType outline: contours of `(x, y, on_curve)` points.
type RawOutline = Vec<Vec<(f32, f32, bool)>>;

struct GlyfReader<'a> {
    data: &'a [u8],
    glyf_off: usize,
    glyf_len: usize,
    loca_off: usize,
    long_loca: bool,
    num_glyphs: usize,
}

/// The most points a glyph made of others may have: more than the format can count.
const MAX_PARTS: usize = 1 << 17;

impl GlyfReader<'_> {
    fn glyph_range(&self, gid: usize) -> Option<(usize, usize)> {
        if gid >= self.num_glyphs {
            return None;
        }
        let (a, b) = if self.long_loca {
            (
                be_u32(self.data, self.loca_off + gid * 4) as usize,
                be_u32(self.data, self.loca_off + (gid + 1) * 4) as usize,
            )
        } else {
            (
                be_u16(self.data, self.loca_off + gid * 2) as usize * 2,
                be_u16(self.data, self.loca_off + (gid + 1) * 2) as usize * 2,
            )
        };
        if b > a && b <= self.glyf_len {
            Some((self.glyf_off + a, self.glyf_off + b))
        } else {
            None
        }
    }

    /// Outline of a glyph with composite glyphs decomposed (2x2 transform + offset applied).
    fn outline(&self, gid: usize, depth: usize) -> RawOutline {
        self.outline_at(gid, depth, None).0
    }

    /// The outline at a variation location (`var` = parsed `gvar` and normalized coordinates),
    /// with the change of the advance width there.
    fn outline_at(&self, gid: usize, depth: usize, var: Option<(&crate::gvar_import::Gvar, &[f32])>) -> (RawOutline, f32) {
        let Some((goff, gend)) = self.glyph_range(gid) else {
            // An empty glyph can still vary its advance through the phantom points.
            let adv = var.map(|(gv, loc)| {
                let d = gv.deltas(gid, &[], &[], loc);
                d[1].0 - d[0].0
            });
            return (Vec::new(), adv.unwrap_or(0.0));
        };
        let data = self.data;
        let num_contours = be_i16(data, goff);
        if num_contours >= 0 {
            let mut raw = self.simple_outline(goff, gend, num_contours as usize);
            let mut adv = 0.0;
            if let Some((gv, loc)) = var {
                let pts: Vec<(f32, f32)> = raw.iter().flatten().map(|p| (p.0, p.1)).collect();
                let mut ends = Vec::with_capacity(raw.len());
                let mut n = 0usize;
                for c in &raw {
                    n += c.len();
                    ends.push(n.saturating_sub(1));
                }
                let d = gv.deltas(gid, &pts, &ends, loc);
                for (pt, dl) in raw.iter_mut().flatten().zip(d.iter()) {
                    pt.0 += dl.0;
                    pt.1 += dl.1;
                }
                adv = d[pts.len() + 1].0 - d[pts.len()].0;
            }
            return (raw, adv);
        }
        if depth > 8 {
            return (Vec::new(), 0.0);
        }
        // A composite varies through one "point" per component: its offset.
        let comp_deltas: Option<Vec<(f32, f32)>> = var.map(|(gv, loc)| {
            let mut count = 0usize;
            let mut q = goff + 10;
            loop {
                if q + 4 > gend {
                    break;
                }
                let flags = be_u16(data, q);
                count += 1;
                q += 4 + if flags & 0x0001 != 0 { 4 } else { 2 };
                q += if flags & 0x0008 != 0 { 2 } else if flags & 0x0040 != 0 { 4 } else if flags & 0x0080 != 0 { 8 } else { 0 };
                if flags & 0x0020 == 0 {
                    break;
                }
            }
            gv.deltas(gid, &vec![(0.0, 0.0); count], &[], loc)
        });
        let adv = comp_deltas.as_ref().map(|d| d[d.len() - 3].0 - d[d.len() - 4].0).unwrap_or(0.0);
        let mut comp_index = 0usize;
        let mut out: RawOutline = Vec::new();
        let mut size = 0;
        let mut p = goff + 10;
        loop {
            if p + 4 > gend {
                break;
            }
            let flags = be_u16(data, p);
            let comp_gid = be_u16(data, p + 2) as usize;
            p += 4;
            let (arg1, arg2) = if flags & 0x0001 != 0 {
                let v = (be_i16(data, p) as f32, be_i16(data, p + 2) as f32);
                p += 4;
                v
            } else {
                let v = (
                    data.get(p).copied().unwrap_or(0) as i8 as f32,
                    data.get(p + 1).copied().unwrap_or(0) as i8 as f32,
                );
                p += 2;
                v
            };
            let f2 = |off: usize| be_i16(data, off) as f32 / 16384.0;
            let (mut a, mut b, mut c, mut d) = (1.0f32, 0.0f32, 0.0f32, 1.0f32);
            if flags & 0x0008 != 0 {
                a = f2(p);
                d = a;
                p += 2;
            } else if flags & 0x0040 != 0 {
                a = f2(p);
                d = f2(p + 2);
                p += 4;
            } else if flags & 0x0080 != 0 {
                a = f2(p);
                b = f2(p + 2);
                c = f2(p + 4);
                d = f2(p + 6);
                p += 8;
            }
            // Damaged parts can hold each other many times over.
            if !spend(4) {
                break;
            }
            let mut child = self.outline_at(comp_gid, depth + 1, var).0;
            let points: usize = child.iter().map(Vec::len).sum();
            size += points;
            if size > MAX_PARTS || !spend(points) {
                note_damage();
                break;
            }
            let comp_delta = comp_deltas.as_ref().and_then(|d| d.get(comp_index).copied()).unwrap_or((0.0, 0.0));
            comp_index += 1;
            // ARGS_ARE_XY_VALUES: an offset. Otherwise the args are matching point numbers
            // (parent point arg1 is glued onto child point arg2).
            let (dx, dy) = if flags & 0x0002 != 0 {
                (arg1 + comp_delta.0, arg2 + comp_delta.1)
            } else {
                let parent_pt = out.iter().flatten().nth(arg1 as usize).copied();
                let child_pt = child.iter().flatten().nth(arg2 as usize).copied();
                match (parent_pt, child_pt) {
                    (Some(pp), Some(cp)) => {
                        (pp.0 - (a * cp.0 + c * cp.1), pp.1 - (b * cp.0 + d * cp.1))
                    }
                    _ => (0.0, 0.0),
                }
            };
            let mirrored = a * d - b * c < 0.0;
            for contour in &mut child {
                for pt in contour.iter_mut() {
                    let (x, y) = (pt.0, pt.1);
                    pt.0 = a * x + c * y + dx;
                    pt.1 = b * x + d * y + dy;
                }
                if mirrored {
                    contour.reverse();
                }
            }
            out.extend(child);
            if flags & 0x0020 == 0 {
                break;
            }
        }
        (out, adv)
    }

    /// The parts of a composite as `(glyph, offset, scale)`, or `None` for a simple glyph and for
    /// composites that need more than an offset and a positive scale.
    fn parts(&self, gid: usize, var: Option<(&crate::gvar_import::Gvar, &[f32])>) -> Option<Vec<(usize, Pt, Pt)>> {
        let (goff, gend) = self.glyph_range(gid)?;
        let data = self.data;
        if be_i16(data, goff) >= 0 {
            return None;
        }
        let mut out = Vec::new();
        let mut p = goff + 10;
        loop {
            if p + 4 > gend {
                return None;
            }
            let (flags, child) = (be_u16(data, p), be_u16(data, p + 2) as usize);
            p += 4;
            // Matching points and rotation cannot be kept as a component.
            if flags & 0x0002 == 0 || flags & 0x0080 != 0 {
                return None;
            }
            let at = if flags & 0x0001 != 0 {
                p += 4;
                Pt::new(be_i16(data, p - 4) as f32, be_i16(data, p - 2) as f32)
            } else {
                p += 2;
                let b = |o: usize| data.get(o).copied().unwrap_or(0) as i8 as f32;
                Pt::new(b(p - 2), b(p - 1))
            };
            let f2 = |off: usize| be_i16(data, off) as f32 / 16384.0;
            let scale = if flags & 0x0008 != 0 {
                p += 2;
                Pt::new(f2(p - 2), f2(p - 2))
            } else if flags & 0x0040 != 0 {
                p += 4;
                Pt::new(f2(p - 4), f2(p - 2))
            } else {
                Pt::new(1.0, 1.0)
            };
            if scale.x <= 0.0 || scale.y <= 0.0 {
                return None;
            }
            out.push((child, at, scale));
            if flags & 0x0020 == 0 {
                break;
            }
        }
        if let Some((gv, loc)) = var {
            let d = gv.deltas(gid, &vec![(0.0, 0.0); out.len()], &[], loc);
            out.iter_mut().zip(d).for_each(|(c, d)| c.1 = Pt::new(c.1.x + d.0, c.1.y + d.1));
        }
        Some(out)
    }

    /// The program of a glyph with the layout of the points it counts.
    fn instructions(&self, gid: usize, names: &[String]) -> Option<crate::tt_code::GlyphCode> {
        let data = self.data;
        let (goff, gend) = self.glyph_range(gid)?;
        let nc = be_i16(data, goff);
        if nc < 0 {
            let (mut p, mut parts, mut any) = (goff + 10, Vec::new(), 0);
            loop {
                let (flags, child) = (be_u16(data, p), be_u16(data, p + 2) as usize);
                parts.push((names.get(child).filter(|_| p + 4 <= gend)?.as_str(), flags));
                any |= flags;
                p += 4 + if flags & 1 != 0 { 4 } else { 2 } + if flags & 0x08 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 };
                if flags & 0x0020 == 0 {
                    break;
                }
            }
            let code = if any & 0x0100 != 0 { data.get(p + 2..p + 2 + be_u16(data, p) as usize).unwrap_or(&[]).to_vec() } else { Vec::new() };
            // Flags such as "use the metrics of this part" matter without a program too.
            let special = parts.iter().any(|p| p.1 & 0x0604 != 0x0004);
            return (!code.is_empty() || special).then(|| crate::tt_code::GlyphCode { code, shape: crate::tt_code::shape_of_parts(parts.into_iter().map(|(n, f)| (n, f & 0x0604))) });
        }
        let nc = nc as usize;
        let at = goff + 10 + nc * 2;
        let code = data.get(at + 2..at + 2 + be_u16(data, at) as usize).filter(|c| !c.is_empty() && nc > 0)?.to_vec();
        let points: Vec<Vec<(i16, i16, bool)>> = self.simple_outline(goff, gend, nc).iter().map(|c| c.iter().map(|p| (p.0 as i16, p.1 as i16, p.2)).collect()).collect();
        Some(crate::tt_code::GlyphCode { code, shape: crate::tt_code::shape_of(&points) })
    }

    fn simple_outline(&self, goff: usize, gend: usize, nc: usize) -> RawOutline {
        let data = self.data;
        if nc == 0 {
            return Vec::new();
        }
        let mut end_pts = Vec::with_capacity(nc);
        for c in 0..nc {
            end_pts.push(be_u16(data, goff + 10 + c * 2) as usize);
        }
        let total_pts = end_pts.last().copied().unwrap_or(0) + 1;
        let instr_len = be_u16(data, goff + 10 + nc * 2) as usize;
        let mut p = goff + 12 + nc * 2 + instr_len;

        let mut flags = Vec::with_capacity(total_pts);
        while flags.len() < total_pts && p < gend {
            let f = data[p];
            p += 1;
            flags.push(f);
            if (f & 0x08) != 0 && p < gend {
                let rep = data[p] as usize;
                p += 1;
                for _ in 0..rep {
                    if flags.len() < total_pts {
                        flags.push(f);
                    }
                }
            }
        }
        if flags.len() < total_pts {
            return Vec::new();
        }

        let mut xs = vec![0i32; total_pts];
        let mut x = 0i32;
        for (i, &f) in flags.iter().enumerate() {
            if (f & 0x02) != 0 {
                let dx = data.get(p).copied().unwrap_or(0) as i32;
                p += 1;
                x += if (f & 0x10) != 0 { dx } else { -dx };
            } else if (f & 0x10) == 0 {
                x += be_i16(data, p) as i32;
                p += 2;
            }
            xs[i] = x;
        }
        let mut ys = vec![0i32; total_pts];
        let mut y = 0i32;
        for (i, &f) in flags.iter().enumerate() {
            if (f & 0x04) != 0 {
                let dy = data.get(p).copied().unwrap_or(0) as i32;
                p += 1;
                y += if (f & 0x20) != 0 { dy } else { -dy };
            } else if (f & 0x20) == 0 {
                y += be_i16(data, p) as i32;
                p += 2;
            }
            ys[i] = y;
        }

        let mut out = Vec::with_capacity(nc);
        let mut start_pt = 0usize;
        for &end_pt in &end_pts {
            if end_pt < start_pt || end_pt >= total_pts {
                break;
            }
            out.push(
                (start_pt..=end_pt)
                    .map(|i| (xs[i] as f32, ys[i] as f32, (flags[i] & 0x01) != 0))
                    .collect(),
            );
            start_pt = end_pt + 1;
        }
        out
    }
}

fn raw_outline_to_contours(raw: RawOutline) -> Vec<Contour> {
    raw.into_iter()
        .filter(|c| !c.is_empty())
        .map(|c| {
            let nodes: Vec<Node> = c
                .into_iter()
                .map(|(x, y, on)| if on { Node::on(x, y, NodeKind::Corner) } else { Node::off_quad(x, y) })
                .collect();
            Contour::new(explicit_quad_midpoints(nodes), true)
        })
        .collect()
}

/// Decode one `name` table string (Windows/Unicode UTF-16BE or Macintosh Roman).
/// The upper half of Mac Roman.
const MAC_ROMAN: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»…\u{a0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{f8ff}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

fn read_name_table(data: &[u8], off: usize, len: usize) -> BTreeMap<u16, String> {
    let mut best: BTreeMap<u16, (u8, String)> = BTreeMap::new();
    let count = be_u16(data, off + 2) as usize;
    let storage = off + be_u16(data, off + 4) as usize;
    start_table(&data[off..off + len]);
    for i in 0..count {
        let rec = off + 6 + i * 12;
        if rec + 12 > off + len {
            break;
        }
        let platform = be_u16(data, rec);
        let language = be_u16(data, rec + 4);
        let name_id = be_u16(data, rec + 6);
        let slen = be_u16(data, rec + 8) as usize;
        let soff = storage + be_u16(data, rec + 10) as usize;
        let Some(raw) = data.get(soff..soff + slen).filter(|r| spend(r.len())) else { continue };
        let (rank, text) = match platform {
            3 | 0 => {
                let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                let rank = if platform == 3 && language == 0x0409 { 3 } else { 2 };
                (rank, String::from_utf16_lossy(&units))
            }
            1 => (1, raw.iter().map(|&b| if b < 0x80 { b as char } else { MAC_ROMAN.chars().nth(b as usize - 0x80).unwrap_or('?') }).collect()),
            _ => continue,
        };
        let better = best.get(&name_id).map(|(r, _)| rank > *r).unwrap_or(true);
        if better {
            best.insert(name_id, (rank, text));
        }
    }
    best.into_iter().map(|(k, (_, v))| (k, v)).collect()
}

/// `cmap` -> every code point of every glyph, in ascending code point order.
pub(crate) fn read_cmap(data: &[u8], cmap_off: usize, num_glyphs: usize) -> BTreeMap<usize, Vec<u32>> {
    let num_sub = be_u16(data, cmap_off + 2) as usize;
    // Prefer a full-repertoire format 12 subtable, then a BMP format 4 one.
    let mut chosen: Option<(u8, usize)> = None;
    for s in 0..num_sub {
        let rec = cmap_off + 4 + s * 8;
        let platform = be_u16(data, rec);
        if platform != 0 && platform != 3 {
            continue;
        }
        let sub_off = cmap_off + be_u32(data, rec + 4) as usize;
        let rank = match be_u16(data, sub_off) {
            12 => 2,
            4 => 1,
            _ => 0,
        };
        if rank > chosen.map(|c| c.0).unwrap_or(0) {
            chosen = Some((rank, sub_off));
        }
    }
    let mut cp_to_gid: BTreeMap<u32, usize> = BTreeMap::new();
    start_table(&data[cmap_off..]);
    if let Some((rank, sub_off)) = chosen {
        if rank == 2 {
            let mut last: Option<u32> = None;
            let n_groups = be_u32(data, sub_off + 12) as usize;
            for g in 0..n_groups {
                let rec = sub_off + 16 + g * 12;
                if rec + 12 > data.len() {
                    break;
                }
                let start = be_u32(data, rec);
                let end = be_u32(data, rec + 4);
                let start_gid = be_u32(data, rec + 8);
                // Groups are in ascending order; damaged ones would repeat the same codes for ever.
                if end < start || end > 0x10_FFFF || last.is_some_and(|l| start <= l) {
                    continue;
                }
                last = Some(end);
                for cp in start..=end.min(start.saturating_add(num_glyphs as u32)) {
                    cp_to_gid.insert(cp, start_gid as usize + (cp - start) as usize);
                }
            }
        } else {
            let seg_count = (be_u16(data, sub_off + 6) / 2) as usize;
            let end_off = sub_off + 14;
            let start_off = end_off + seg_count * 2 + 2;
            let delta_off = start_off + seg_count * 2;
            let range_off = delta_off + seg_count * 2;
            for seg in 0..seg_count {
                let end_c = be_u16(data, end_off + seg * 2);
                let start_c = be_u16(data, start_off + seg * 2);
                let id_delta = be_i16(data, delta_off + seg * 2);
                let id_range = be_u16(data, range_off + seg * 2);
                if start_c == 0xFFFF || end_c < start_c || !spend((end_c - start_c) as usize) {
                    continue;
                }
                for cp in start_c..=end_c {
                    let gid = if id_range == 0 {
                        (cp as i32 + id_delta as i32) as u16 as usize
                    } else {
                        let ro = range_off + seg * 2 + id_range as usize + ((cp - start_c) as usize) * 2;
                        let g = be_u16(data, ro);
                        if g == 0 { 0 } else { (g as i32 + id_delta as i32) as u16 as usize }
                    };
                    cp_to_gid.insert(cp as u32, gid);
                }
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for (cp, gid) in cp_to_gid {
        if gid != 0 && gid < num_glyphs {
            out.entry(gid).or_default().push(cp);
        }
    }
    out
}

/// `post` format 2.0 glyph names (empty when the table carries none).
fn read_post_names(data: &[u8], off: usize, len: usize, num_glyphs: usize) -> Vec<Option<String>> {
    let mut names = vec![None; num_glyphs];
    if len < 34 || be_u32(data, off) != 0x0002_0000 {
        return names;
    }
    let n = (be_u16(data, off + 32) as usize).min(num_glyphs);
    let mut strings: Vec<String> = Vec::new();
    let mut p = off + 34 + be_u16(data, off + 32) as usize * 2;
    while p < off + len {
        let l = data[p] as usize;
        p += 1;
        if p + l > off + len {
            break;
        }
        strings.push(String::from_utf8_lossy(&data[p..p + l]).into_owned());
        p += l;
    }
    for (gid, slot) in names.iter_mut().enumerate().take(n) {
        let idx = be_u16(data, off + 34 + gid * 2) as usize;
        *slot = if idx < 258 {
            Some(MAC_GLYPH_NAMES[idx].to_string())
        } else {
            strings.get(idx - 258).cloned()
        };
    }
    names
}

/// Turns glyph sets into kerning keys: a single glyph is its own name, a larger set
/// becomes (or reuses) a named class and is referenced as `@Class`.
struct KernKeyMaker<'a> {
    names: &'a [String],
    by_members: BTreeMap<(char, Vec<String>), String>,
}

impl KernKeyMaker<'_> {
    fn key(&mut self, side: char, gids: &[u16], project: &mut FontProject) -> Option<String> {
        let members: Vec<String> = gids
            .iter()
            .filter_map(|&g| self.names.get(g as usize).cloned())
            .collect();
        match members.len() {
            0 => None,
            1 => Some(members[0].clone()),
            _ => {
                if let Some(existing) = self.by_members.get(&(side, members.clone())) {
                    return Some(format!("@{}", existing));
                }
                let base = format!("{}_{}", side, members[0]);
                let mut name = base.clone();
                let mut n = 2;
                while project.kerning_classes.contains_key(&name) {
                    name = format!("{}_{}", base, n);
                    n += 1;
                }
                project.kerning_classes.insert(name.clone(), members.clone());
                self.by_members.insert((side, members), name.clone());
                Some(format!("@{}", name))
            }
        }
    }
}

/// Read `GPOS` PairPos format 1 (glyph pairs) and format 2 (class pairs) of the `kern`
/// feature into `kerning_pairs` / `kerning_classes`.
fn import_gpos_kerning(data: &[u8], gpos: usize, names: &[String], project: &mut FontProject, vary: Option<&crate::gvar_import::VarStore>) {
    start_table(&data[gpos..]);
    let feature_list = gpos + be_u16(data, gpos + 6) as usize;
    let lookup_list = gpos + be_u16(data, gpos + 8) as usize;
    let lookup_count = count_at(data, lookup_list, 2);

    let mut kern_lookups: Vec<usize> = Vec::new();
    let feature_count = count_at(data, feature_list, 6);
    for i in 0..feature_count {
        let rec = feature_list + 2 + i * 6;
        if data.get(rec..rec + 4) != Some(b"kern".as_slice()) {
            continue;
        }
        let feat = feature_list + be_u16(data, rec + 4) as usize;
        let n = count_at(data, feat + 2, 2);
        for k in 0..n {
            let idx = be_u16(data, feat + 4 + k * 2) as usize;
            if idx < lookup_count && !kern_lookups.contains(&idx) {
                kern_lookups.push(idx);
            }
        }
    }
    kern_lookups.sort_unstable();

    let value_size = |fmt: u16| fmt.count_ones() as usize * 2;
    // XAdvance (0x0004) sits after XPlacement (0x0001) and YPlacement (0x0002).
    // Its device offset, if any, counts from `base`.
    let x_advance = |fmt: u16, off: usize, base: usize| -> i32 {
        if fmt & 0x0004 == 0 {
            return 0;
        }
        let v = be_i16(data, off + (fmt & 0x0003).count_ones() as usize * 2) as i32;
        match vary {
            Some(store) if fmt & 0x0040 != 0 => {
                let rel = be_u16(data, off + (fmt & 0x003F).count_ones() as usize * 2) as usize;
                if rel == 0 { v } else { (v as f32 + store.device(data, base + rel)).round() as i32 }
            }
            _ => v,
        }
    };

    let mut maker = KernKeyMaker { names, by_members: BTreeMap::new() };
    for li in kern_lookups {
        // Inside one lookup the first subtable that knows a pair wins; the values of
        // separate lookups add up.
        let mut found: BTreeMap<(String, String), i32> = BTreeMap::new();
        let lookup = lookup_list + be_u16(data, lookup_list + 2 + li * 2) as usize;
        let lookup_type = be_u16(data, lookup);
        let sub_count = count_at(data, lookup + 4, 2);
        // A class subtable answers for every pair of its first glyphs, so later ones never see them.
        let mut settled: std::collections::HashSet<u16> = Default::default();
        for si in 0..sub_count {
            let mut sub = lookup + be_u16(data, lookup + 6 + si * 2) as usize;
            let mut sub_type = lookup_type;
            if sub_type == 9 {
                // Extension positioning
                sub_type = be_u16(data, sub + 2);
                sub += be_u32(data, sub + 4) as usize;
            }
            if sub_type != 2 {
                continue;
            }
            let format = be_u16(data, sub);
            let covered = coverage(data, sub + be_u16(data, sub + 2) as usize);
            let vf1 = be_u16(data, sub + 4);
            let vf2 = be_u16(data, sub + 6);
            let rec_size = value_size(vf1) + value_size(vf2);
            if format == 1 {
                let set_count = count_at(data, sub + 8, 2);
                for (ci, &first) in covered.iter().enumerate().take(set_count).filter(|(_, g)| !settled.contains(g)) {
                    let set = sub + be_u16(data, sub + 10 + ci * 2) as usize;
                    let n = Some(count_at(data, set, 2 + rec_size)).filter(|n| spend(n * 24)).unwrap_or(0);
                    for k in 0..n {
                        let rec = set + 2 + k * (2 + rec_size);
                        let second = be_u16(data, rec);
                        let val = x_advance(vf1, rec + 2, set);
                        if let (Some(l), Some(r)) =
                            (names.get(first as usize), names.get(second as usize))
                        {
                            found.entry((l.clone(), r.clone())).or_insert(val);
                        }
                    }
                }
            } else if format == 2 {
                let cd1 = class_def(data, link(data, sub, sub + 8));
                let cd2 = class_def(data, link(data, sub, sub + 10));
                let c1_count = be_u16(data, sub + 12) as usize;
                let c2_count = be_u16(data, sub + 14) as usize;
                if fit(data, c1_count * c2_count, sub + 16, rec_size) != c1_count * c2_count {
                    continue;
                }
                let mut left_sets: Vec<Vec<u16>> = vec![Vec::new(); c1_count];
                for &g in covered.iter().filter(|g| settled.insert(**g)) {
                    let c = cd1.get(&g).copied().unwrap_or(0) as usize;
                    if c < c1_count {
                        left_sets[c].push(g);
                    }
                }
                let mut right_sets: Vec<Vec<u16>> = vec![Vec::new(); c2_count];
                for (&g, &c) in &cd2 {
                    if (c as usize) < c2_count {
                        right_sets[c as usize].push(g);
                    }
                }
                let mut left_keys: Vec<Option<Option<String>>> = vec![None; c1_count];
                let mut right_keys: Vec<Option<Option<String>>> = vec![None; c2_count];
                for c1 in 0..c1_count {
                    if left_sets[c1].is_empty() {
                        continue;
                    }
                    // Class 0 on the right means "every other glyph": not representable, skipped.
                    for c2 in 1..c2_count {
                        let rec = sub + 16 + (c1 * c2_count + c2) * rec_size;
                        let val = x_advance(vf1, rec, sub);
                        if val == 0 || right_sets[c2].is_empty() {
                            continue;
                        }
                        if left_keys[c1].is_none() {
                            left_keys[c1] = Some(maker.key('L', &left_sets[c1], project));
                        }
                        if right_keys[c2].is_none() {
                            right_keys[c2] = Some(maker.key('R', &right_sets[c2], project));
                        }
                        if let (Some(Some(l)), Some(Some(r))) = (&left_keys[c1], &right_keys[c2]) {
                            found.entry((l.clone(), r.clone())).or_insert(val);
                        }
                    }
                }
            }
        }
        for (key, val) in found {
            *project.kerning_pairs.entry(key).or_insert(0) += val;
        }
    }
    // A zero counts only as an exception to a class pair.
    let mut classes: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (k, members) in &project.kerning_classes {
        members.iter().for_each(|m| classes.entry(m).or_default().push(format!("@{}", k)));
    }
    let sides = |g: &str| -> Vec<String> { classes.get(g).cloned().unwrap_or_default().into_iter().chain([g.to_string()]).collect() };
    let idle: Vec<(String, String)> = project
        .kerning_pairs
        .iter()
        .filter(|((l, r), v)| {
            let covered = || sides(l).iter().any(|a| sides(r).iter().any(|b| project.kerning_pairs.get(&(a.clone(), b.clone())).is_some_and(|v| *v != 0)));
            **v == 0 && !covered()
        })
        .map(|(k, _)| k.clone())
        .collect();
    idle.iter().for_each(|k| {
        project.kerning_pairs.remove(k);
    });
}

/// Read the legacy `kern` table (version 0, format 0 horizontal subtables).
fn import_legacy_kern(data: &[u8], off: usize, len: usize, names: &[String], project: &mut FontProject) {
    if be_u16(data, off) != 0 {
        return;
    }
    let n_tables = be_u16(data, off + 2) as usize;
    let mut p = off + 4;
    for _ in 0..n_tables {
        if p + 14 > off + len {
            break;
        }
        let sub_len = be_u16(data, p + 2) as usize;
        let coverage = be_u16(data, p + 4);
        let n_pairs = be_u16(data, p + 6) as usize;
        // format 0, horizontal, not cross-stream, not minimum
        if coverage >> 8 == 0 && coverage & 0x0001 != 0 && coverage & 0x0006 == 0 {
            for k in 0..n_pairs {
                let rec = p + 14 + k * 6;
                if rec + 6 > off + len {
                    break;
                }
                let val = be_i16(data, rec + 4) as i32;
                if val == 0 {
                    continue;
                }
                if let (Some(l), Some(r)) = (
                    names.get(be_u16(data, rec) as usize),
                    names.get(be_u16(data, rec + 2) as usize),
                ) {
                    project.kerning_pairs.entry((l.clone(), r.clone())).or_insert(val);
                }
            }
        }
        // A single huge subtable stores a wrapped 16-bit length: derive it from the pair count.
        p += sub_len.max(14 + n_pairs * 6);
    }
}

/// The masters that give exactly these regions, when the whole model does not. `at` has the
/// places of the masters of the model, in the axes of the file.
fn fewer_masters(project: &FontProject, model: &crate::ttf_compiler::VariationModel, at: &[&Vec<f32>], used: &[&crate::gvar_import::Region]) -> Option<Vec<bool>> {
    let near = |a: f32, b: f32| (a - b).abs() < 0.001;
    // The model leaves out axes on which nothing moves.
    let axes: Vec<usize> = (0..project.axes.len()).filter(|&a| model.axes.iter().any(|m| m.tag == project.axes[a].tag)).collect();
    let have: Vec<bool> = at.iter().map(|l| used.iter().any(|r| r.len() == l.len() && r.iter().zip(*l).all(|(r, v)| near(r.1, *v)))).collect();
    if axes.len() != model.axes.len() || !have.contains(&true) || !have.contains(&false) {
        return None;
    }
    let fits = |m: &crate::ttf_compiler::VariationModel| {
        let same = |r: &crate::gvar_import::Region, v: &crate::ttf_compiler::VarMaster| {
            axes.iter().zip(&v.support).all(|(&a, s)| r.get(a).is_some_and(|r| near(r.1, s.1) && (near(r.1, 0.0) || (near(r.0, s.0) && near(r.2, s.2)))))
        };
        used.iter().filter(|r| r.iter().any(|x| x.1 != 0.0)).all(|r| m.masters.iter().any(|v| same(r, v)))
    };
    (!fits(model) && fits(&model.only(&have))).then_some(have)
}

/// Masters that metrics and kerning do not use, though they would bend them, are partial ones.
fn mark_partial_masters(project: &mut FontProject, masters: &[(String, Vec<f32>)], regions: &[crate::gvar_import::Region]) {
    let Ok(model) = crate::ttf_compiler::build_variation_model(project) else { return };
    let at: Vec<&Vec<f32>> = model.masters.iter().filter_map(|m| masters.iter().find(|(n, _)| *n == m.name).map(|(_, l)| l)).collect();
    if at.len() != model.masters.len() {
        return;
    }
    let Some(have) = fewer_masters(project, &model, &at, &regions.iter().collect::<Vec<_>>()) else { return };
    for (m, _) in model.masters.iter().zip(have).filter(|(_, h)| !h) {
        crate::instances::make_partial(project, &m.name).ok();
    }
}

/// Take a glyph out of the masters it does not use, where they would bend it: a master that only
/// some glyphs have narrows the regions of the masters around it. `regions` and `parts` (of
/// composites) are by glyph index.
fn drop_unused_masters(project: &mut FontProject, names: &[String], masters: &[(String, Vec<f32>)], regions: &[Vec<crate::gvar_import::Region>], parts: &[Vec<usize>]) {
    let Ok(model) = crate::ttf_compiler::build_variation_model(project) else { return };
    let at: Vec<&Vec<f32>> = model.masters.iter().filter_map(|m| masters.iter().find(|(n, _)| *n == m.name).map(|(_, l)| l)).collect();
    if at.len() != model.masters.len() {
        return;
    }
    // Every glyph a composite is made of, itself included, once.
    let made_of = |gid: usize| {
        let (mut all, mut at) = (vec![gid], 0);
        let mut seen = std::collections::HashSet::from([gid]);
        while let Some(&g) = all.get(at) {
            all.extend(parts.get(g).into_iter().flatten().filter(|&&p| seen.insert(p)));
            at += 1;
        }
        all
    };
    let kept: Vec<Option<Vec<bool>>> = (0..names.len())
        .map(|gid| {
            let used: Vec<_> = made_of(gid).into_iter().filter_map(|g| regions.get(g)).flatten().collect();
            fewer_masters(project, &model, &at, &used)
        })
        .collect();
    let has = |gid: usize, m: usize| kept[gid].as_ref().is_none_or(|k| k[m]);
    // A composite with a master that one of its parts gives up becomes a plain outline.
    let flat: Vec<(usize, BTreeMap<String, GlyphLayer>)> = (0..names.len())
        .filter(|&g| parts.get(g).into_iter().flatten().any(|&p| p < names.len() && (0..at.len()).any(|m| has(g, m) && !has(p, m))))
        .filter_map(|g| {
            let glyph = project.glyphs.get(&names[g])?;
            Some((g, glyph.layers.iter().map(|(m, l)| (m.clone(), crate::ttf_compiler::flatten_layer_components(project, l, m))).collect()))
        })
        .collect();
    for (g, layers) in flat {
        if let Some(glyph) = project.glyphs.get_mut(&names[g]) {
            glyph.layers = layers;
        }
    }
    for (gid, name) in names.iter().enumerate() {
        if let Some(g) = project.glyphs.get_mut(name) {
            for (_, m) in model.masters.iter().enumerate().filter(|(i, _)| !has(gid, *i)) {
                g.layers.remove(&m.name);
            }
        }
    }
}

/// Variation peaks with the simplest first: one axis, then combinations. At most 128, fewer in a
/// font of very many glyphs, with the number of those left out.
fn sorted_peaks(mut peaks: Vec<Vec<f32>>, glyphs: usize) -> (Vec<Vec<f32>>, usize) {
    peaks.sort_by(|a, b| {
        let rank = |p: &Vec<f32>| p.iter().filter(|v| v.abs() > 1e-6).count();
        rank(a).cmp(&rank(b)).then_with(|| a.iter().zip(b).map(|(x, y)| x.total_cmp(y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal))
    });
    let most = (2_000_000 / glyphs.max(1)).clamp(1, 128);
    let over = peaks.len().saturating_sub(most);
    peaks.truncate(most);
    (peaks, over)
}

/// How many fonts a `.ttc` or `.otc` collection holds.
pub fn collection_len(data: &[u8]) -> usize {
    data.get(8..12).filter(|_| data.starts_with(b"ttcf")).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

/// One font of a collection as a file of its own, counted from 0.
pub fn collection_face(data: &[u8], number: usize) -> Result<Vec<u8>, String> {
    let short = || "the font collection is cut short".to_string();
    let word = |at: usize| data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(short);
    let count = collection_len(data);
    if number >= count {
        return Err(format!("the collection holds fonts 0 to {}", count.saturating_sub(1)));
    }
    let start = word(12 + 4 * number)?;
    let tables = data.get(start + 4..start + 6).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).ok_or_else(short)?;
    let mut head = data.get(start..start + 12).ok_or_else(short)?.to_vec();
    let mut body = Vec::new();
    for i in 0..tables {
        let at = start + 12 + 16 * i;
        let (from, len) = (word(at + 8)?, word(at + 12)?);
        let table = data.get(from..from.checked_add(len).ok_or_else(short)?).ok_or_else(short)?;
        head.extend_from_slice(data.get(at..at + 8).ok_or_else(short)?);
        head.extend_from_slice(&((12 + 16 * tables + body.len()) as u32).to_be_bytes());
        head.extend_from_slice(&(len as u32).to_be_bytes());
        if body.len() + len > data.len() + 4 * tables {
            return Err("the table list of the font collection is damaged".into());
        }
        body.extend_from_slice(table);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    head.extend(body);
    Ok(head)
}

/// Parse a binary TrueType (`.ttf`) or CFF-flavoured OpenType (`.otf`) font into a `FontProject`.
///
/// An `OTTO` font takes its outlines and glyph names from the `CFF ` table (cubic curves,
/// see [`crate::postscript::read_cff`]); everything else is read from the same sfnt tables.
///
/// The result has exactly one master (named after the font's style) and no design axis:
/// for a variable font (`fvar` + `gvar`) only the default instance stored in `glyf` is
/// imported. Composite glyphs are decomposed, kerning comes from `GPOS` (or legacy `kern`),
/// and vertical metrics / names / units-per-em are taken from `hhea`, `OS/2`, `name`, `head`.
pub fn import_ttf_bytes(data: &[u8]) -> Result<FontProject, String> {
    if data.len() < 12 {
        return Err("TTF file too short".into());
    }
    crate::gsub::start_reading();
    match &data[0..4] {
        b"ttcf" => return import_ttf_bytes(&collection_face(data, 0)?),
        b"wOFF" | b"wOF2" => return import_ttf_bytes(&crate::woff::decode(data)?),
        _ => {}
    }
    let num_tables = be_u16(data, 4) as usize;
    let mut tables: BTreeMap<[u8; 4], (usize, usize)> = BTreeMap::new();
    for i in 0..num_tables {
        let off = 12 + i * 16;
        if off + 16 > data.len() {
            break;
        }
        let tag = [data[off], data[off + 1], data[off + 2], data[off + 3]];
        let tbl_off = be_u32(data, off + 8) as usize;
        let tbl_len = be_u32(data, off + 12) as usize;
        if tbl_off + tbl_len <= data.len() {
            tables.insert(tag, (tbl_off, tbl_len));
        }
    }

    let &(head_off, _) = tables.get(b"head").ok_or("Missing `head` table")?;
    let &(maxp_off, _) = tables.get(b"maxp").ok_or("Missing `maxp` table")?;
    let &(hhea_off, _) = tables.get(b"hhea").ok_or("Missing `hhea` table")?;
    let &(hmtx_off, hmtx_len) = tables.get(b"hmtx").ok_or("Missing `hmtx` table")?;
    // Outlines: `CFF ` for an `OTTO` font, `glyf` + `loca` otherwise.
    let table = |tag: &[u8; 4]| tables.get(tag).and_then(|&(o, l)| data.get(o..o.checked_add(l)?));
    // Paints can vary where no outline does.
    let with_paints = |mut peaks: Vec<Vec<f32>>| {
        let more = table(b"COLR").map(crate::color_paint::colr_peaks).unwrap_or_default();
        for p in more {
            if !peaks.contains(&p) && peaks.first().is_none_or(|q| q.len() == p.len()) {
                peaks.push(p);
            }
        }
        peaks
    };
    // `CFF2`: the glyphs of every master, the default one first.
    let mut cff2_masters: Vec<Vec<Vec<Contour>>> = Vec::new();
    let mut cff2_peaks: (Vec<Vec<f32>>, usize) = Default::default();
    let mut regions: Vec<Vec<crate::gvar_import::Region>> = Vec::new();
    let mut cff = if let Some(d) = table(b"CFF ") {
        Some(crate::postscript::read_cff(d)?)
    } else if let Some(d) = table(b"CFF2") {
        let font = crate::postscript::Cff2::parse(d)?;
        cff2_peaks = sorted_peaks(with_paints(font.peaks()), font.len());
        let axes = cff2_peaks.0.first().map_or(0, Vec::len);
        let at: Vec<Vec<f32>> = std::iter::once(vec![0.0; axes]).chain(cff2_peaks.0.iter().cloned()).collect();
        (cff2_masters, regions) = font.outlines(&at)?;
        Some(crate::postscript::CffGlyphs { names: Vec::new(), outlines: cff2_masters.remove(0), hints: Vec::new(), hinting: Default::default(), cid_keyed: false })
    } else if &data[0..4] == b"OTTO" {
        return Err("Missing `CFF ` table".into());
    } else {
        None
    };
    // Bitmap-only colour fonts (`CBDT`, `sbix`) have no outlines at all.
    let bitmap_only = !tables.contains_key(b"glyf") && (tables.contains_key(b"CBDT") || tables.contains_key(b"sbix"));
    let (loca_off, loca_len, glyf_off, glyf_len) = if cff.is_some() || bitmap_only {
        (0, 0, 0, 0)
    } else {
        let &(loca_off, loca_len) = tables.get(b"loca").ok_or("Missing `loca` table")?;
        let &(glyf_off, glyf_len) = tables.get(b"glyf").ok_or("Missing `glyf` table")?;
        (loca_off, loca_len, glyf_off, glyf_len)
    };

    let upm = be_u16(data, head_off + 18).max(16) as f32;
    let long_loca = be_i16(data, head_off + 50) != 0;
    // Glyphs beyond the outlines that are there would all be empty.
    let there = match &cff {
        // `VARC` draws glyphs that `CFF2` does not have to hold; each has metrics of 2 bytes or more.
        _ if bitmap_only || tables.contains_key(b"VARC") => hmtx_len / 2,
        Some(c) => c.outlines.len(),
        None => (loca_len / if long_loca { 4 } else { 2 }).saturating_sub(1).max(1),
    };
    let num_glyphs = (be_u16(data, maxp_off + 4) as usize).min(there);
    if num_glyphs < be_u16(data, maxp_off + 4) as usize {
        note_damage();
    }
    let num_hmetrics = be_u16(data, hhea_off + 34) as usize;

    // Extract advance widths from hmtx
    let mut advances = vec![0.0f32; num_glyphs];
    let mut last_adv = 0.0f32;
    for (gid, adv) in advances.iter_mut().enumerate() {
        if gid < num_hmetrics {
            last_adv = be_u16(data, hmtx_off + gid * 4) as f32;
        }
        *adv = last_adv;
    }

    let gid_to_unis = tables
        .get(b"cmap")
        .map(|&(off, _)| read_cmap(data, off, num_glyphs))
        .unwrap_or_default();
    let post_names = tables
        .get(b"post")
        .map(|&(off, len)| read_post_names(data, off, len, num_glyphs))
        .unwrap_or_else(|| vec![None; num_glyphs]);

    // Unique glyph names: `post` name, else a Unicode-derived name, else `gidNNNN`.
    let mut names: Vec<String> = Vec::with_capacity(num_glyphs);
    let mut used: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for gid in 0..num_glyphs {
        let uni = gid_to_unis.get(&gid).and_then(|v| v.first().copied());
        let mut name = if gid == 0 {
            ".notdef".to_string()
        } else if let Some(n) = cff
            .as_ref()
            .and_then(|c| c.names.get(gid).cloned().flatten())
            .or_else(|| post_names[gid].clone())
            .filter(|n| !n.is_empty() && n != ".notdef")
        {
            n
        } else if let Some(u) = uni {
            if (0x41..=0x5A).contains(&u) || (0x61..=0x7A).contains(&u) {
                char::from_u32(u).unwrap_or('?').to_string()
            } else if u == 0x20 {
                "space".to_string()
            } else if u > 0xFFFF {
                format!("u{:05X}", u)
            } else {
                format!("uni{:04X}", u)
            }
        } else {
            format!("gid{:04}", gid)
        };
        if used.contains(&name) {
            name = format!("{}.gid{}", name, gid);
        }
        used.insert(name.clone());
        names.push(name);
    }

    // Names, style and vertical metrics
    let name_strings = tables
        .get(b"name")
        .map(|&(off, len)| read_name_table(data, off, len))
        .unwrap_or_default();
    let name_of = |ids: &[u16]| -> Option<String> {
        ids.iter()
            .find_map(|id| name_strings.get(id).filter(|s| !s.trim().is_empty()).cloned())
    };
    let family = name_of(&[16, 1]).unwrap_or_else(|| "Imported TTF".to_string());
    let style = name_of(&[17, 2]).unwrap_or_else(|| "Regular".to_string());

    let hhea_asc = be_i16(data, hhea_off + 4) as f32;
    let hhea_desc = be_i16(data, hhea_off + 6) as f32;
    let hhea_gap = be_i16(data, hhea_off + 8) as f32;
    let mut metrics = FontMetrics {
        upm,
        ascender: hhea_asc,
        descender: hhea_desc,
        cap_height: (upm * 0.7).round(),
        x_height: (upm * 0.5).round(),
        italic_angle: 0.0,
        typo_ascender: hhea_asc,
        typo_descender: hhea_desc,
        typo_line_gap: hhea_gap,
        hhea_ascender: Some(hhea_asc),
        hhea_descender: Some(hhea_desc),
        hhea_line_gap: Some(hhea_gap),
        win_ascent: None,
        win_descent: None,
    };
    let mut weight = 400.0f32;
    if let Some(&(os2, os2_len)) = tables.get(b"OS/2") {
        if os2_len >= 78 {
            weight = (be_u16(data, os2 + 4) as f32).clamp(1.0, 1000.0);
            metrics.typo_ascender = be_i16(data, os2 + 68) as f32;
            metrics.typo_descender = be_i16(data, os2 + 70) as f32;
            metrics.typo_line_gap = be_i16(data, os2 + 72) as f32;
            metrics.win_ascent = Some(be_u16(data, os2 + 74) as f32);
            metrics.win_descent = Some(be_u16(data, os2 + 76) as f32);
            metrics.ascender = metrics.typo_ascender;
            metrics.descender = metrics.typo_descender;
        }
        if be_u16(data, os2) >= 2 && os2_len >= 90 {
            metrics.x_height = be_i16(data, os2 + 86) as f32;
            metrics.cap_height = be_i16(data, os2 + 88) as f32;
        }
    }
    if let Some(&(post, post_len)) = tables.get(b"post") {
        if post_len >= 8 {
            metrics.italic_angle = be_u32(data, post + 4) as i32 as f32 / 65536.0;
        }
    }

    let mut project = FontProject::new(family);
    project.font_guides.clear();
    project.designer.clear(); // only what the file says
    project.set_single_master(&style, weight, metrics);
    if let Some(d) = name_of(&[9]) {
        project.designer = d;
    }
    if let Some(v) = name_of(&[5]) {
        project.version = crate::font_info::version_text(&v);
    }
    for f in crate::font_info::FIELDS {
        project.info.set_name(f.name_id, name_strings.get(&f.name_id).map_or("", |s| s));
    }
    if let Some(&(os2, _)) = tables.get(b"OS/2").filter(|t| t.1 >= 64) {
        project.info.weight_class = Some(be_u16(data, os2 + 4)).filter(|v| *v > 0);
        project.info.width_class = Some(be_u16(data, os2 + 6)).filter(|v| (1..=9).contains(v));
        project.info.fs_type = Some(be_u16(data, os2 + 8));
        project.info.set_vendor(&data[os2 + 58..os2 + 62].iter().map(|&b| b as char).collect::<String>());
        project.info.typo_metrics = Some(be_u16(data, os2 + 62) & 0x80 != 0);
        project.info.wws = be_u16(data, os2 + 62) & 0x100 != 0;
    }

    let reader = GlyfReader {
        data,
        glyf_off,
        glyf_len,
        loca_off,
        long_loca,
        num_glyphs: if bitmap_only { 0 } else { num_glyphs },
    };
    // Ranges that lie on top of each other would be read again and again.
    let all: usize = (0..reader.num_glyphs).filter_map(|g| reader.glyph_range(g)).map(|(a, b)| b - a).sum();
    if all > glyf_len.saturating_mul(8) + 0x10000 {
        return Err("the glyph index (`loca`) is damaged".into());
    }
    start_table(&data[glyf_off..glyf_off + glyf_len]);
    for gid in 0..num_glyphs {
        if let Some(c) = cff.as_mut() {
            // CFF outlines are stored in place: no left-side-bearing shift applies.
            let contours = c.outlines.get_mut(gid).map(std::mem::take).unwrap_or_default();
            let unis = gid_to_unis.get(&gid).cloned().unwrap_or_default();
            let mut g = Glyph::new(names[gid].clone(), unis.first().copied());
            g.extra_unicodes = unis.iter().skip(1).copied().collect();
            let mut layer = GlyphLayer::new(style.clone(), advances[gid], vec![Element::outline("CFF Outlines", contours)]);
            layer.hints = c.hints.get_mut(gid).map(std::mem::take).unwrap_or_default();
            g.layers.insert(style.clone(), layer);
            project.glyphs.insert(names[gid].clone(), g);
            continue;
        }
        let mut raw = reader.outline(gid, 0);
        // A rasterizer places the outline so that its xMin sits on the `hmtx` left side
        // bearing; when the two disagree the stored coordinates are shifted accordingly.
        if let Some((goff, _)) = reader.glyph_range(gid) {
            let lsb = if gid < num_hmetrics {
                be_i16(data, hmtx_off + gid * 4 + 2)
            } else {
                be_i16(data, hmtx_off + num_hmetrics * 4 + (gid - num_hmetrics) * 2)
            };
            let shift = f32::from(lsb) - f32::from(be_i16(data, goff + 2));
            if shift != 0.0 {
                for pt in raw.iter_mut().flatten() {
                    pt.0 += shift;
                }
            }
        }
        let contours = raw_outline_to_contours(raw);
        let unis = gid_to_unis.get(&gid).cloned().unwrap_or_default();
        let name = names[gid].clone();
        let mut g = Glyph::new(name.clone(), unis.first().copied());
        g.extra_unicodes = unis.iter().skip(1).copied().collect();
        let layer = GlyphLayer::new(
            style.clone(),
            advances[gid],
            vec![Element::outline("TTF Outlines", contours)],
        );
        g.layers.insert(style.clone(), layer);
        project.glyphs.insert(name, g);
    }
    if let Some(h) = cff.as_ref().map(|c| &c.hinting).filter(|h| !h.is_empty()) {
        project.hinting.insert(style.clone(), h.clone());
    }
    project.glyph_order = names.clone();
    project.color = crate::color_fonts::import_color(
        |tag| tables.get(tag.as_bytes()).map(|&(o, l)| &data[o..o + l]),
        &names,
    );
    if let Some(&(post, post_len)) = tables.get(b"post") {
        if post_len >= 12 {
            project.underline = Some((be_i16(data, post + 8) as f32, be_i16(data, post + 10) as f32));
        }
    }

    project.stat = tables.get(b"STAT").and_then(|&(o, l)| crate::stat::parse(data.get(o..o + l)?, |id| name_strings.get(&id).cloned()));

    // Variable font: one master per variation peak, rebuilt from `gvar`.
    let mut master_locs: Vec<(String, Vec<f32>)> = Vec::new();
    let slice = |tag: &[u8; 4]| tables.get(tag).filter(|(o, l)| o + l <= data.len()).map(|&(o, l)| &data[o..o + l]);
    let gvar = if cff.is_none() { slice(b"gvar").and_then(crate::gvar_import::Gvar::parse) } else { None };
    if let Some(fvar) = slice(b"fvar") {
        start_table(slice(b"gvar").unwrap_or(fvar));
        let (axes, instances) = crate::gvar_import::read_fvar(fvar);
        let (peaks, over) = gvar.as_ref().map(|g| g.peaks()).or(cff.is_none().then(Vec::new)).map_or(cff2_peaks, |p| sorted_peaks(with_paints(p), num_glyphs));
        if !axes.is_empty() && over > 0 {
            project.notes.push(format!("the font varies in {} places; the outlines of {} of them are left out", peaks.len() + over, over));
        }
        if !axes.is_empty() && !peaks.is_empty() {
            if peaks.iter().all(|p| p.len() == axes.len()) {
                let maps = slice(b"avar").map(|d| crate::gvar_import::read_avar(d, axes.len())).unwrap_or_else(|| vec![Vec::new(); axes.len()]);
                let axis_name = |a: &crate::gvar_import::FvarAxis| {
                    name_strings.get(&a.name_id).cloned().unwrap_or_else(|| match a.tag.as_str() {
                        "wght" => "Weight".to_string(),
                        "wdth" => "Width".to_string(),
                        "opsz" => "Optical Size".to_string(),
                        "slnt" => "Slant".to_string(),
                        "ital" => "Italic".to_string(),
                        t => t.to_string(),
                    })
                };
                project.axes = axes
                    .iter()
                    .map(|a| crate::model::DesignAxis { tag: a.tag.clone(), name: axis_name(a), min: a.min, default: a.default, max: a.max })
                    .collect();
                for (a, m) in axes.iter().zip(&maps) {
                    if !m.is_empty() {
                        project.axis_maps.insert(a.tag.clone(), m.clone());
                    }
                }
                project.avar2 = slice(b"avar").and_then(|d| crate::gvar_import::Avar2::read(d, &project.axes));
                // Normalized (after `avar`) -> the user value shown on the axis.
                let (placed, linked) = (project.axes.clone(), project.avar2.is_some());
                let to_user = |ai: usize, n: f32| -> f32 {
                    (crate::ttf_compiler::denormalize_axis(&placed[ai], &maps[ai], n, linked) * 100.0).round() / 100.0
                };
                for (id, coords) in &instances {
                    if let Some(n) = name_strings.get(id) {
                        project.instances.push((n.clone(), axes.iter().zip(coords).map(|(a, v)| (a.tag.clone(), *v)).collect()));
                    }
                }
                let default_metrics = project.masters[0].metrics.clone();
                project.masters[0].location = axes.iter().map(|a| (a.tag.clone(), a.default)).collect();
                for (at, peak) in peaks.iter().enumerate() {
                    let user: Vec<f32> = (0..axes.len()).map(|ai| to_user(ai, peak[ai])).collect();
                    // Prefer the name of a named instance that sits exactly here.
                    // With `avar` version 2 its place on the axes is not the place of the design.
                    let named = instances
                        .iter()
                        .filter(|_| project.avar2.is_none())
                        .find(|(_, c)| c.iter().zip(&user).all(|(x, y)| (x - y).abs() < 0.51))
                        .and_then(|(id, _)| name_strings.get(id).cloned());
                    let mut mname = named.unwrap_or_else(|| {
                        axes.iter()
                            .zip(&user)
                            .filter(|(a, v)| (**v - a.default).abs() > 0.01)
                            .map(|(a, v)| format!("{}{}", a.tag, v))
                            .collect::<Vec<_>>()
                            .join(" ")
                    });
                    if mname.is_empty() || project.masters.iter().any(|m| m.name == mname) {
                        mname = format!("{} {}", mname, project.masters.len()).trim().to_string();
                    }
                    master_locs.push((mname.clone(), peak.clone()));
                    let mut there = default_metrics.clone();
                    if let Some(d) = slice(b"MVAR") {
                        crate::gvar_import::apply_mvar(d, peak, &mut there);
                    }
                    project.masters.push(crate::model::MasterDef {
                        name: mname.clone(),
                        location: axes.iter().zip(&user).map(|(a, v)| (a.tag.clone(), *v)).collect(),
                        metrics: there,
                        partial: false,
                    });
                    let widths = slice(b"HVAR").and_then(|d| Some((d, crate::gvar_import::VarStore::new(d.get(be_u32(d, 4) as usize..)?, peak)?)));
                    for gid in 0..num_glyphs {
                        let Some(gv) = &gvar else {
                            if cff.is_none() {
                                if let Some(g) = project.glyphs.get_mut(&names[gid]) {
                                    let same = g.layers.get(&style).map(|l| GlyphLayer { master_name: mname.clone(), ..l.clone() });
                                    g.layers.extend(same.map(|l| (mname.clone(), l)));
                                }
                                continue;
                            }
                            let contours = cff2_masters.get_mut(at).and_then(|m| m.get_mut(gid)).map(std::mem::take).unwrap_or_default();
                            let adv = widths.as_ref().map_or(0.0, |(d, s)| crate::gvar_import::hvar_delta(d, s, gid));
                            let layer = GlyphLayer::new(mname.clone(), (advances[gid] + adv).round(), vec![Element::outline("CFF Outlines", contours)]);
                            if let Some(g) = project.glyphs.get_mut(&names[gid]) {
                                g.layers.insert(mname.clone(), layer);
                            }
                            continue;
                        };
                        let (mut raw, adv) = reader.outline_at(gid, 0, Some((gv, peak.as_slice())));
                        // Same left-side-bearing shift as the default master, so masters stay aligned.
                        if let Some((goff, _)) = reader.glyph_range(gid) {
                            let lsb = if gid < num_hmetrics {
                                be_i16(data, hmtx_off + gid * 4 + 2)
                            } else {
                                be_i16(data, hmtx_off + num_hmetrics * 4 + (gid - num_hmetrics) * 2)
                            };
                            let shift = f32::from(lsb) - f32::from(be_i16(data, goff + 2));
                            if shift != 0.0 {
                                for pt in raw.iter_mut().flatten() {
                                    pt.0 += shift;
                                }
                            }
                        }
                        let layer = GlyphLayer::new(
                            mname.clone(),
                            (advances[gid] + adv).round(),
                            vec![Element::outline("TTF Outlines", raw_outline_to_contours(raw))],
                        );
                        if let Some(g) = project.glyphs.get_mut(&names[gid]) {
                            g.layers.insert(mname.clone(), layer);
                        }
                    }
                }
            }
        }
    }

    // How far a simple glyph was moved above, because its side bearing and its outline disagreed.
    // A composite draws its parts unmoved, so its offsets take that back.
    let shift_of = |gid: usize| -> f32 {
        let Some((goff, _)) = reader.glyph_range(gid) else { return 0.0 };
        let at = if gid < num_hmetrics { gid * 4 + 2 } else { num_hmetrics * 4 + (gid - num_hmetrics) * 2 };
        f32::from(be_i16(data, hmtx_off + at)) - f32::from(be_i16(data, goff + 2))
    };

    // Composites stay components wherever that draws exactly the same outline in every master.
    if cff.is_none() {
        let gv = gvar.as_ref();
        let mut masters: Vec<(String, Option<Vec<f32>>)> = vec![(style.clone(), None)];
        masters.extend(master_locs.iter().map(|(n, l)| (n.clone(), Some(l.clone()))));
        for (gid, name) in names.iter().enumerate().take(num_glyphs) {
            let layers: Option<Vec<(String, GlyphLayer)>> = masters
                .iter()
                .map(|(m, loc)| {
                    let var = loc.as_ref().and_then(|l| Some((gv?, l.as_slice())));
                    let parts = reader.parts(gid, var)?;
                    let old = project.glyphs.get(name)?.layers.get(m)?;
                    let elements = parts
                        .into_iter()
                        .map(|(child, mut at, scale)| {
                            // A part that is itself made of parts was not moved.
                            let moved = if reader.parts(child, None).is_none() { shift_of(child) } else { 0.0 };
                            at.x += shift_of(gid) - moved * scale.x;
                            let target = names.get(child)?;
                            (target != name).then(|| Element { scale, ..Element::component(target.clone(), target.clone(), at) })
                        })
                        .collect::<Option<Vec<_>>>()?;
                    let new = GlyphLayer { elements, ..old.clone() };
                    let drawn = crate::ttf_compiler::resolved_layer_contours(&project, &new, m, 0);
                    let was: Vec<&Contour> = old.all_contours().into_iter().collect();
                    let same = drawn.len() == was.len()
                        && drawn.iter().zip(was).all(|(a, b)| {
                            a.nodes.len() == b.nodes.len()
                                && a.nodes.iter().zip(&b.nodes).all(|(p, q)| p.is_on_curve() == q.is_on_curve() && (p.pt.x - q.pt.x).abs() < 0.02 && (p.pt.y - q.pt.y).abs() < 0.02)
                        });
                    same.then_some((m.clone(), new))
                })
                .collect();
            if let (Some(layers), Some(g)) = (layers, project.glyphs.get_mut(name)) {
                g.layers.extend(layers);
            }
        }
    }

    // TrueType instructions, with the control values of every master.
    if cff.is_none() && !bitmap_only {
        let bytes = |tag: &[u8; 4]| table(tag).unwrap_or(&[]).to_vec();
        let mut any = false;
        for (gid, name) in names.iter().enumerate() {
            let code = reader.instructions(gid, &names);
            any |= code.as_ref().is_some_and(|c| !c.code.is_empty());
            if let Some(g) = project.glyphs.get_mut(name) {
                g.instructions = code.map(Box::new);
            }
        }
        let u = |at: usize| table(b"maxp").filter(|m| m.len() >= 32).map_or(0, |m| be_u16(m, at));
        let mut font = crate::tt_code::FontCode {
            fpgm: bytes(b"fpgm"),
            prep: bytes(b"prep"),
            cvt: bytes(b"cvt ").chunks_exact(2).map(|b| be_i16(b, 0)).collect(),
            masters: BTreeMap::new(),
            gasp: bytes(b"gasp"),
            limits: crate::tt_code::Limits { zones: u(14), twilight: u(16), storage: u(18), functions: u(20), defined: u(22), stack: u(24) },
            flags: be_u16(data, head_off + 16) & 0x001C,
        };
        if let Some(d) = table(b"cvar") {
            for (m, loc) in &master_locs {
                let by = crate::gvar_import::Gvar::control_values(d, loc.len(), font.cvt.len(), loc);
                if by.iter().any(|v| *v != 0.0) {
                    font.masters.insert(m.clone(), font.cvt.iter().zip(by).map(|(v, d)| (*v as f32 + d).round() as i16).collect());
                }
            }
        }
        // An unhinted font often has a `prep` that only turns gap filling on.
        if any || !font.fpgm.is_empty() {
            project.instructions = Some(font);
        } else {
            project.glyphs.values_mut().for_each(|g| g.instructions = None);
        }
    }

    if let Some(g) = &gvar {
        regions = (0..num_glyphs).map(|gid| g.regions(gid)).collect();
    }
    if !master_locs.is_empty() {
        let parts: Vec<Vec<usize>> = (0..num_glyphs)
            .map(|gid| if cff.is_none() { reader.parts(gid, None).unwrap_or_default().iter().map(|p| p.0).collect() } else { Vec::new() })
            .collect();
        drop_unused_masters(&mut project, &names, &master_locs, &regions, &parts);
    }

    if let Some(&(off, len)) = tables.get(b"GDEF") {
        if off + len <= data.len() {
            crate::gsub::import_gdef(&data[off..off + len], &names, &mut project.layout);
        }
    }
    // Deltas for positioning values: version 1.3 keeps them in `GDEF`.
    let store = tables.get(b"GDEF").and_then(|&(off, len)| data.get(off..off + len)).filter(|d| d.len() > 18 && d[3] >= 3).and_then(|d| {
        let at = be_u32(d, 14) as usize;
        if at == 0 { None } else { d.get(at..) }
    });
    if let Some(d) = tables.get(b"GDEF").and_then(|&(off, len)| data.get(off..off + len)) {
        crate::carets::read(d, store.unwrap_or(&[]), &names, &master_locs, &mut project);
    }
    if let Some(&(off, len)) = tables.get(b"GSUB") {
        if off + len <= data.len() {
            let d = &data[off..off + len];
            crate::gsub::import_gsub(d, &names, &mut project.layout);
            project.layout.set_names = crate::gsub::read_set_names(d, |id| name_strings.get(&id).cloned());
            let ends: Vec<(f32, f32)> = project.axes.iter().map(|a| (if a.min < a.default { -1.0 } else { 0.0 }, if a.max > a.default { 1.0 } else { 0.0 })).collect();
            let (swaps, unknown) = crate::gvar_import::read_swaps(d, &ends, &project.layout);
            for (from, to, ranges) in swaps {
                let user = |(axis, lo, hi): &(usize, f32, f32)| {
                    let a = &project.axes[*axis];
                    let user = |n: f32| {
                        let n = project.axis_maps.get(&a.tag).map_or(n, |m| crate::gvar_import::apply_map(m, n, true));
                        let v = if n >= 0.0 { a.default + n * (a.max - a.default) } else { a.default + n * (a.default - a.min) };
                        (v * 100.0).round() / 100.0
                    };
                    (a.tag.clone(), user(*lo), user(*hi))
                };
                let ranges: Vec<_> = ranges.iter().map(user).collect();
                crate::actions::add_swap(&mut project, &from, &ranges, &to).ok();
            }
            if unknown > 0 {
                project.notes.push(format!("{} glyph swap(s) with conditions of an unknown kind left out", unknown));
            }
        }
    }
    if let Some(&(gpos, gpos_len)) = tables.get(b"GPOS") {
        if gpos_len >= 10 {
            import_gpos_kerning(data, gpos, &names, &mut project, None);
            for (master, loc) in &master_locs {
                let Some(store) = store.and_then(|d| crate::gvar_import::VarStore::new(d, loc)) else { continue };
                let mut there = FontProject::new("");
                import_gpos_kerning(data, gpos, &names, &mut there, Some(&store));
                // Classes are named after their members, so the names agree; one that is only
                // kerned in this master comes along.
                for (k, v) in &there.kerning_classes {
                    project.kerning_classes.entry(k.clone()).or_insert_with(|| v.clone());
                }
                project.add_master_kerning(master, &there.kerning_pairs);
            }
        }
    }
    if project.kerning_pairs.is_empty() {
        if let Some(&(kern, kern_len)) = tables.get(b"kern") {
            import_legacy_kern(data, kern, kern_len, &names, &mut project);
        }
    }
    if let Some(&(off, len)) = tables.get(b"GPOS") {
        if off + len <= data.len() {
            crate::gpos::import_gpos_varied(&data[off..off + len], store.unwrap_or(&[]), if store.is_some() { &master_locs } else { &[] }, &names, &mut project.layout);
            project.layout.kern_hash = crate::gpos::kern_hash(&project);
        }
    }
    let mut wide = store.map(crate::gvar_import::store_regions).unwrap_or_default();
    if let Some(d) = slice(b"MVAR").filter(|d| d.len() > 12).and_then(|d| d.get(be_u16(d, 10) as usize..)).filter(|d| d.len() < data.len()) {
        wide.extend(crate::gvar_import::store_regions(d));
    }
    mark_partial_masters(&mut project, &master_locs, &wide);
    // Vertical metrics: `vmtx` gives the height and the room over the outline.
    if let (Some(vhea), Some(vmtx)) = (slice(b"vhea").filter(|t| t.len() >= 36), slice(b"vmtx")) {
        project.vhea = Some((be_i16(vhea, 4) as f32, be_i16(vhea, 6) as f32, be_i16(vhea, 8) as f32));
        let long = be_u16(vhea, 34) as usize;
        for (gid, name) in names.iter().enumerate().take(num_glyphs) {
            let at = gid.min(long.saturating_sub(1)) * 4;
            let top_at = if gid < long { gid * 4 + 2 } else { long * 4 + (gid - long) * 2 };
            if long == 0 || top_at + 2 > vmtx.len() || at + 2 > vmtx.len() {
                break;
            }
            let Some(g) = project.glyphs.get(name) else { continue };
            let top = g.layers.get(&style).and_then(|l| crate::ttf_compiler::flatten_layer_components(&project, l, &style).bounds()).map_or(0.0, |b| b.3.round());
            let v = (be_u16(vmtx, at) as f32, top + be_i16(vmtx, top_at) as f32);
            if let Some(g) = project.glyphs.get_mut(name) {
                g.vertical = Some(v);
            }
        }
    }
    if let Some(d) = slice(b"COLR").filter(|_| !master_locs.is_empty() && !project.color.raw.contains_key("COLR")) {
        let color = &mut project.color;
        let palettes = color.palettes.clone();
        if crate::color_paint::read_masters(&mut color.layers, d, &names, &palettes, &master_locs).is_none() {
            // A paint that is of another kind in some master is kept as it is.
            color.layers.clear();
            color.raw.insert("COLR".into(), d.to_vec());
            color.raw_order = names.clone();
        }
        crate::instances::drop_plain_paints(&mut project);
    }
    if let Some(&(o, l)) = tables.get(b"GFsn") {
        crate::font_snapshots::read(&mut project, data.get(o..o + l).unwrap_or_default(), &names);
    }
    if crate::gsub::damage() > 0 {
        project.notes.push("the font file is damaged: some of its glyphs, variations, layout rules, kerning, names or code points could not be read and are left out".into());
    }

    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer_bounds(project: &FontProject, glyph: &str) -> (f32, f32, f32, f32) {
        let g = &project.glyphs[glyph];
        g.layers.values().next().unwrap().bounds().unwrap()
    }

    #[test]
    fn json_parser_keeps_utf8_and_surrogates() {
        let v = JsonParser::new(r#"{"a": "x\n\u00e9 அ \ud83d\ude00 é"}"#).parse_val().unwrap();
        assert_eq!(v.get("a").and_then(|s| s.as_str()), Some("x\n\u{e9} அ \u{1F600} é"));
    }

    #[test]
    fn implied_quadratic_midpoints_become_explicit() {
        let nodes = vec![
            Node::off_quad(0.0, 0.0),
            Node::off_quad(100.0, 0.0),
            Node::off_quad(100.0, 100.0),
            Node::off_quad(0.0, 100.0),
        ];
        let out = explicit_quad_midpoints(nodes);
        assert_eq!(out.len(), 8);
        assert!(out[0].is_on_curve());
        for pair in out.chunks(2) {
            assert!(pair[0].is_on_curve() && !pair[1].is_on_curve());
        }
    }

    const SINGLE_MASTER_VFJ: &str = r#"{"version": 8, "font": {
      "upm": 1000, "defaultMaster": "Book",
      "info": {"tfn": "Solo", "version": "Version 2.500"},
      "masters": [{"fontMaster": {"name": "Book", "ascender": 760, "descender": -240,
        "lineGap": 90, "capsHeight": 700, "xHeight": 480, "weight": 350,
        "kerning": {"kerningClasses": [{"name": "L_T", "1st": true, "names": ["T", "box"]}],
                    "pairs": {"@L_T": {"box": "-40"}}}}}],
      "glyphs": [
        {"name": "box", "unicode": "25A1",
         "layers": [{"name": "Book", "advanceWidth": 600, "elements": [
           {"elementData": {"contours": [{"nodes": ["0 0", "0 100", "200 100", "200 0"]}]}}]}]},
        {"name": "half", "unicodes": [189, 8204],
         "layers": [{"name": "Book", "advanceWidth": 300, "elements": [
           {"component": {"glyphName": "box"},
            "transform": {"xScale": 0.5, "yScale": 2, "xOffset": 10, "yOffset": 300}}]}]},
        {"name": "nested", "unicode": "E000,E001",
         "layers": [{"name": "Book", "advanceWidth": 300, "elements": [
           {"component": {"glyphName": "half"}, "transform": {"xScale": -1, "xOffset": 500}}]}]}
      ]}}"#;

    #[test]
    fn variable_font_import_rebuilds_every_master() {
        use crate::model::{DesignAxis, FontMetrics, MasterDef};
        let mut p = FontProject::new("Two Axes");
        p.axes = vec![
            DesignAxis { tag: "wght".into(), name: "Weight".into(), min: 400.0, default: 400.0, max: 700.0 },
            DesignAxis { tag: "wdth".into(), name: "Width".into(), min: 100.0, default: 100.0, max: 150.0 },
        ];
        p.axis_maps.insert("wght".into(), vec![(-1.0, -1.0), (0.0, 0.0), (0.5, 0.25), (1.0, 1.0)]);
        p.instances.push(("Semi Wide".into(), [("wght".to_string(), 550.0), ("wdth".to_string(), 125.0)].into_iter().collect()));
        p.masters.clear();
        p.glyphs.clear();
        // The corner master is not the sum of the two axis masters (900): it needs its own delta.
        let spec = [("Regular", 400.0f32, 100.0f32, 500.0f32), ("Bold", 700.0, 100.0, 600.0), ("Wide", 400.0, 150.0, 800.0), ("Bold Wide", 700.0, 150.0, 1000.0)];
        let mut g = Glyph::new("box", Some(0x25A1));
        let mut sp = Glyph::new("space", Some(0x20));
        for (name, wght, wdth, w) in spec {
            let location = [("wght".to_string(), wght), ("wdth".to_string(), wdth)].into_iter().collect();
            p.masters.push(MasterDef { name: name.into(), location, metrics: FontMetrics::default(), partial: false });
            g.layers.insert(name.into(), GlyphLayer::new(name, w + 100.0, vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, w, 700.0)])]));
            sp.layers.insert(name.into(), GlyphLayer::new(name, w / 2.0, vec![]));
        }
        p.glyphs.insert("box".into(), g);
        p.glyphs.insert("space".into(), sp);
        let vf = crate::ttf_compiler::try_compile_variable_ttf(&p).expect("variable export");

        let q = import_ttf_bytes(&vf).expect("import");
        assert_eq!(q.axes.iter().map(|a| (a.tag.as_str(), a.min, a.default, a.max)).collect::<Vec<_>>(), [("wght", 400.0, 400.0, 700.0), ("wdth", 100.0, 100.0, 150.0)]);
        assert_eq!(q.masters.len(), 4);
        assert_eq!(q.axis_maps["wght"].len(), 4);
        assert_eq!(q.instances.len(), 1);
        assert_eq!(q.instances[0].0, "Semi Wide");
        for (_, wght, wdth, w) in spec {
            let m = q
                .masters
                .iter()
                .find(|m| (m.location["wght"] - wght).abs() < 0.5 && (m.location["wdth"] - wdth).abs() < 0.5)
                .unwrap_or_else(|| panic!("no master at {} {}", wght, wdth));
            let layer = &q.glyphs["box"].layers[&m.name];
            let right = layer.elements[0].contours.iter().flat_map(|c| c.nodes.iter()).map(|n| n.pt.x).fold(f32::MIN, f32::max);
            assert_eq!((right, layer.advance_width), (w, w + 100.0), "master {}", m.name);
            assert_eq!(q.glyphs["space"].layers[&m.name].advance_width, w / 2.0);
        }
        // And it exports again to the same variations.
        let again = crate::ttf_compiler::try_compile_variable_ttf(&q).expect("second export");
        let r = import_ttf_bytes(&again).expect("second import");
        assert_eq!(r.masters.len(), 4);
    }

    #[test]
    fn vfj_import_keeps_real_masters_metrics_unicodes_and_component_transforms() {
        let p = import_vfj_json(SINGLE_MASTER_VFJ).expect("import");
        // (b) only the master in the file, no invented axis
        assert_eq!(p.masters.len(), 1);
        assert_eq!(p.masters[0].name, "Book");
        assert!(p.axes.is_empty(), "single-master file must not get a fake axis");
        assert_eq!(p.version, "2.500");
        // (c) real vertical metrics
        let m = &p.masters[0].metrics;
        assert_eq!((m.upm, m.typo_ascender, m.typo_descender, m.typo_line_gap), (1000.0, 760.0, -240.0, 90.0));
        assert_eq!(m.hhea_values(), (760.0, -240.0, 90.0));
        // (a) scale + offset applied, also through a nested mirrored component
        assert_eq!(layer_bounds(&p, "half"), (10.0, 300.0, 110.0, 500.0));
        assert_eq!(layer_bounds(&p, "nested"), (390.0, 300.0, 490.0, 500.0));
        // (d) every code point of a glyph survives
        assert_eq!(p.glyphs["half"].all_unicodes(), vec![189, 8204]);
        assert_eq!(p.glyphs["nested"].all_unicodes(), vec![0xE000, 0xE001]);
        assert_eq!(p.kerning_pairs[&("@L_T".to_string(), "box".to_string())], -40);
        assert_eq!(p.kerning_classes["L_T"], vec!["T".to_string(), "box".to_string()]);
    }

    /// Minimal big-endian builder for a hand-made test font.
    fn sfnt(tables: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
        let mut out = vec![0, 1, 0, 0];
        out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let mut off = 12 + tables.len() * 16;
        for (tag, t) in &tables {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&(off as u32).to_be_bytes());
            out.extend_from_slice(&(t.len() as u32).to_be_bytes());
            off += (t.len() + 3) & !3;
        }
        for (_, t) in &tables {
            out.extend_from_slice(t);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        out
    }

    fn words(vals: &[i32]) -> Vec<u8> {
        vals.iter().flat_map(|&v| (v as i16).to_be_bytes()).collect()
    }

    #[test]
    fn ttf_import_reads_composites_counters_kerning_names_and_metrics() {
        // glyph 1 "ring": outer square + inner counter given only as four off-curve points
        // (all on-curve points implied). glyph 2: composite of glyph 1, scaled 0.5 and moved.
        let mut g1 = words(&[2, 0, 0, 400, 400, 3, 7, 0]);
        g1.extend_from_slice(&[1, 1, 1, 1, 0, 0, 0, 0]); // flags: 4 on-curve, 4 off-curve
        g1.extend(words(&[0, 0, 400, 0, -300, 200, 0, -200])); // x deltas
        g1.extend(words(&[0, 400, 0, -400, 100, 0, 200, 0])); // y deltas
        let mut g2 = words(&[-1, 0, 0, 0, 0]);
        g2.extend(words(&[0x0001 | 0x0002 | 0x0008, 1, 100, 50, 0x2000])); // words, xy, scale 0.5
        while g1.len() % 4 != 0 {
            g1.push(0);
        }
        let mut glyf = g1.clone();
        glyf.extend_from_slice(&g2);
        let mut loca = Vec::new();
        for off in [0u32, 0, g1.len() as u32, glyf.len() as u32] {
            loca.extend_from_slice(&off.to_be_bytes());
        }
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[50..52].copy_from_slice(&1i16.to_be_bytes());
        let mut maxp = vec![0, 1, 0, 0];
        maxp.extend_from_slice(&3u16.to_be_bytes());
        let mut hhea = vec![0u8; 36];
        hhea[4..6].copy_from_slice(&900i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-250i16).to_be_bytes());
        hhea[8..10].copy_from_slice(&33i16.to_be_bytes());
        hhea[34..36].copy_from_slice(&3u16.to_be_bytes());
        // Glyph 1 has a side bearing one unit off its outline, so it is moved when read.
        let hmtx = words(&[500, 0, 444, 1, 222, 0]);
        let mut os2 = vec![0u8; 78];
        os2[4..6].copy_from_slice(&700u16.to_be_bytes());
        os2[68..70].copy_from_slice(&800i16.to_be_bytes());
        os2[70..72].copy_from_slice(&(-200i16).to_be_bytes());
        os2[72..74].copy_from_slice(&50i16.to_be_bytes());
        os2[74..76].copy_from_slice(&950u16.to_be_bytes());
        os2[76..78].copy_from_slice(&260u16.to_be_bytes());
        // cmap format 4: U+0041 -> gid 1, U+0042 and U+0043 -> gid 2
        let mut cmap = words(&[0, 1, 3, 1]);
        cmap.extend_from_slice(&12u32.to_be_bytes());
        cmap.extend(words(&[4, 48, 0, 8, 8, 2, 0]));
        cmap.extend(words(&[0x41, 0x42, 0x43, 0xFFFF, 0, 0x41, 0x42, 0x43, 0xFFFF]));
        cmap.extend(words(&[-0x40, -0x40, -0x41, 1, 0, 0, 0, 0]));
        // name: family "Tést" (ID 1), style "Bold" (ID 2), Windows UTF-16BE
        let fam: Vec<u8> = "Tést".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        let sty: Vec<u8> = "Bold".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        let mut name = words(&[0, 2, 6 + 24]);
        name.extend(words(&[3, 1, 0x409, 1, fam.len() as i32, 0]));
        name.extend(words(&[3, 1, 0x409, 2, sty.len() as i32, fam.len() as i32]));
        name.extend_from_slice(&fam);
        name.extend_from_slice(&sty);
        // GPOS: kern feature -> lookup 0 -> PairPos format 1: (gid1, gid2) = -70
        let mut gpos = words(&[1, 0, 10, 12, 20]);
        gpos.extend(words(&[0])); // empty ScriptList
        gpos.extend(words(&[1])); // FeatureList @12
        gpos.extend_from_slice(b"kern");
        gpos.extend(words(&[8, 0, 1, 0]));
        // LookupList @24? keep offsets explicit below
        let lookup_list_off = gpos.len();
        gpos[8..10].copy_from_slice(&(lookup_list_off as u16).to_be_bytes());
        gpos.extend(words(&[1, 4])); // 1 lookup at +4
        gpos.extend(words(&[2, 0, 1, 8])); // type 2, 1 subtable at +8
        gpos.extend(words(&[1, 12, 0x0004, 0, 1, 18])); // PairPosFormat1, coverage @12, set @18
        gpos.extend(words(&[1, 1, 1])); // coverage format 1: [gid 1]
        gpos.extend(words(&[1, 2, -70])); // PairSet: second glyph 2, XAdvance -70

        let font = sfnt(vec![
            (b"GPOS", gpos),
            (b"OS/2", os2),
            (b"cmap", cmap),
            (b"glyf", glyf),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"maxp", maxp),
            (b"name", name),
        ]);
        let p = import_ttf_bytes(&font).expect("import");

        // (d) one real master, no invented axes; (e) names, upm, vertical metrics
        assert_eq!(p.family_name, "Tést");
        assert_eq!(p.masters.len(), 1);
        assert_eq!(p.masters[0].name, "Bold");
        assert_eq!(p.masters[0].location["wght"], 700.0);
        assert!(p.axes.is_empty());
        let m = &p.masters[0].metrics;
        assert_eq!(m.upm, 1000.0);
        assert_eq!(m.hhea_values(), (900.0, -250.0, 33.0));
        assert_eq!((m.typo_ascender, m.typo_descender, m.typo_line_gap), (800.0, -200.0, 50.0));
        assert_eq!(m.win_values(), (950.0, 260.0));

        // (b) the counter survives: 2 contours, the all-off-curve one gets explicit on-curve
        // points and keeps its direction opposite to the outer contour.
        let ring = &p.glyphs["A"].layers["Bold"];
        let cs = ring.all_contours();
        assert_eq!(cs.len(), 2);
        assert_eq!(cs[1].nodes.len(), 8);
        assert!(cs[1].nodes[0].is_on_curve());
        let area = |c: &Contour| -> f32 {
            let n = c.nodes.len();
            (0..n)
                .map(|i| {
                    let (a, b) = (c.nodes[i].pt, c.nodes[(i + 1) % n].pt);
                    a.x * b.y - b.x * a.y
                })
                .sum()
        };
        assert!(area(cs[0]) * area(cs[1]) < 0.0, "counter must wind against the outer contour");
        assert_eq!(ring.advance_width, 444.0);

        // (a) composite kept as a component with scale 0.5 and offset (100, 50), less the half
        // unit that the moved part brings along
        let part = &p.glyphs["B"].layers["Bold"].elements[0];
        assert_eq!((part.component_ref.as_deref(), part.scale, part.offset), (Some("A"), Pt::new(0.5, 0.5), Pt::new(99.5, 50.0)));
        let comp = crate::ttf_compiler::flatten_layer_components(&p, &p.glyphs["B"].layers["Bold"], "Bold");
        assert_eq!(comp.all_contours().len(), 2);
        assert_eq!(comp.bounds(), Some((100.0, 50.0, 300.0, 250.0)));
        assert_eq!(p.glyphs["B"].all_unicodes(), vec![0x42, 0x43]);

        // (c) GPOS pair kerning
        assert_eq!(p.kerning_pairs[&("A".to_string(), "B".to_string())], -70);
    }
}
