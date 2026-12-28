//! PostScript-outline fonts, in pure Rust.
//!
//! * [`read_cff`]: the `CFF ` table of an OpenType font (`OTTO`): name-keyed and CID-keyed
//!   CFF 1 with local and global subroutines and the full Type 2 charstring operator set.
//! * [`import_type1_bytes`]: Type 1 fonts in `.pfb` (segmented binary) and `.pfa` (ASCII hex)
//!   form: eexec and charstring decryption, `/Subrs`, `/CharStrings`, `seac` composites,
//!   flex and hint replacement through `callothersubr`.
//! * [`compile_type1`] / [`export_type1`]: one master written as an unhinted Type 1 font.
//!
//! Every reader bounds-checks its input and limits subroutine depth, operand stack and
//! charstring length, so malformed data gives an `Err`, never a panic.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::gsub::spend;
use crate::hints::HintSettings;
use crate::model::{Contour, Element, FontMetrics, FontProject, Glyph, GlyphLayer, Hint, Node, NodeKind};
use crate::otf_cff::{layer_cubic_ops, CubicOp};

/// Deepest allowed nesting of charstring subroutines (and `seac` composites).
const MAX_SUBR_DEPTH: usize = 10;
/// Operand stack limit (the CFF2 limit, which is the largest any charstring format allows).
const MAX_STACK: usize = 513;
/// Upper bound on the number of charstring bytes interpreted for one glyph.
const MAX_STEPS: usize = 1_000_000;

const EEXEC_KEY: u16 = 55665;
const CHARSTRING_KEY: u16 = 4330;

// =============================================================================
// 1. Outline builder shared by both charstring interpreters
// =============================================================================

/// Collects cubic outlines. The current point is kept in glyph space; `ox`/`oy` shift what
/// is emitted (used to place the accent of a `seac` composite).
#[derive(Default)]
struct PathBuilder {
    contours: Vec<Contour>,
    nodes: Vec<Node>,
    x: f32,
    y: f32,
    ox: f32,
    oy: f32,
    /// Keep points that fall together: they may not in another master.
    keep: bool,
    /// Stem hints met on the way.
    hints: Vec<Hint>,
}

impl PathBuilder {
    /// Stem hints given as `(distance from the last stem, width)` pairs from `origin`.
    fn stems(&mut self, vertical: bool, origin: f32, relative: bool, values: &[f32]) {
        let shift = if vertical { self.ox } else { self.oy };
        let mut at = origin + shift;
        for p in values.chunks_exact(2) {
            let start = if relative { at + p[0] } else { origin + shift + p[0] };
            at = start + p[1];
            let h = Hint::new(vertical, start, p[1]);
            if !self.hints.contains(&h) && self.hints.len() < 192 {
                self.hints.push(h);
            }
        }
    }

    /// Finish the open contour. A final point equal to the first one is dropped, because
    /// contours are cyclic.
    fn close(&mut self) {
        let mut nodes = std::mem::take(&mut self.nodes);
        if nodes.len() > 1 && !self.keep {
            let (first, last) = (nodes[0].pt, nodes[nodes.len() - 1].pt);
            if first.x == last.x && first.y == last.y {
                nodes.pop();
            }
        }
        if nodes.len() >= 2 {
            self.contours.push(Contour::new(nodes, true));
        }
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.x = x;
        self.y = y;
    }

    fn start(&mut self) {
        if self.nodes.is_empty() {
            self.nodes.push(Node::on(self.x + self.ox, self.y + self.oy, NodeKind::Corner));
        }
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.start();
        if self.keep || x != self.x || y != self.y {
            self.nodes.push(Node::on(x + self.ox, y + self.oy, NodeKind::Corner));
        }
        self.x = x;
        self.y = y;
    }

    fn curve_to(&mut self, c1: (f32, f32), c2: (f32, f32), p: (f32, f32)) {
        self.start();
        self.nodes.push(Node::off_cubic(c1.0 + self.ox, c1.1 + self.oy));
        self.nodes.push(Node::off_cubic(c2.0 + self.ox, c2.1 + self.oy));
        self.nodes.push(Node::on(p.0 + self.ox, p.1 + self.oy, NodeKind::Corner));
        self.x = p.0;
        self.y = p.1;
    }

    /// Relative curve: each point is given relative to the one before it.
    fn rcurve(&mut self, d: [f32; 6]) {
        let c1 = (self.x + d[0], self.y + d[1]);
        let c2 = (c1.0 + d[2], c1.1 + d[3]);
        self.curve_to(c1, c2, (c2.0 + d[4], c2.1 + d[5]));
    }

    fn finish(mut self) -> Vec<Contour> {
        self.close();
        self.contours
    }
}

fn push_operand(stack: &mut Vec<f32>, v: f32) -> Result<(), String> {
    if stack.len() >= MAX_STACK {
        return Err("charstring operand stack overflow".into());
    }
    stack.push(v);
    Ok(())
}

fn pop_operand(stack: &mut Vec<f32>) -> Result<f32, String> {
    stack.pop().ok_or_else(|| "charstring operand stack underflow".to_string())
}

fn need(stack: &[f32], n: usize, op: &str) -> Result<(), String> {
    if stack.len() < n {
        Err(format!("charstring operator `{}` needs {} operands, found {}", op, n, stack.len()))
    } else {
        Ok(())
    }
}

/// Glyph name -> Unicode: the built-in glyph database (which also reads `uniXXXX` and
/// `uXXXXX`), then the Adobe Glyph List.
pub fn unicode_for_ps_name(name: &str) -> Option<u32> {
    crate::glyph_db::unicode_for_name(name)
        .or_else(|| AGL_NAMES.binary_search_by(|(n, _)| (*n).cmp(name)).ok().map(|i| AGL_NAMES[i].1))
        .filter(|u| char::from_u32(*u).is_some())
}

// =============================================================================
// 2. CFF 1 reader (the `CFF ` table of an `OTTO` font)
// =============================================================================

/// A CFF INDEX: `count` byte strings addressed through an offset array.
struct CffIndex<'a> {
    data: &'a [u8],
    /// Absolute start of each item, plus the end of the last one.
    offsets: Vec<usize>,
}

impl<'a> CffIndex<'a> {
    fn empty() -> Self {
        CffIndex { data: &[], offsets: Vec::new() }
    }

    /// Parse the INDEX at `pos`; also returns the position just after it.
    fn parse(data: &'a [u8], pos: usize) -> Result<(Self, usize), String> {
        Self::parse_counted(data, pos, 2)
    }

    /// The count takes two bytes in CFF and four in CFF2.
    fn parse_counted(data: &'a [u8], pos: usize, size: usize) -> Result<(Self, usize), String> {
        let bad = || "CFF INDEX is truncated or malformed".to_string();
        let count = data.get(pos..pos.saturating_add(size)).ok_or_else(bad)?.iter().fold(0usize, |a, b| a << 8 | *b as usize);
        if count == 0 {
            return Ok((CffIndex { data, offsets: Vec::new() }, pos + size));
        }
        if count > data.len() {
            return Err(bad());
        }
        let pos = pos + size - 2;
        let off_size = *data.get(pos + 2).ok_or_else(bad)? as usize;
        if !(1..=4).contains(&off_size) {
            return Err(bad());
        }
        let table = pos + 3;
        let base = table + (count + 1) * off_size;
        if base > data.len() || base == 0 {
            return Err(bad());
        }
        let base = base - 1; // offsets are 1-based
        let mut offsets = Vec::with_capacity(count + 1);
        let mut prev = 0usize;
        for i in 0..=count {
            let p = table + i * off_size;
            let v = data[p..p + off_size].iter().fold(0usize, |a, b| (a << 8) | *b as usize);
            if v < prev.max(1) || base + v > data.len() {
                return Err(bad());
            }
            prev = v;
            offsets.push(base + v);
        }
        let end = offsets[count];
        Ok((CffIndex { data, offsets }, end))
    }

    fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    fn get(&self, i: usize) -> Option<&'a [u8]> {
        if i + 1 >= self.offsets.len() {
            return None;
        }
        self.data.get(self.offsets[i]..self.offsets[i + 1])
    }
}

/// Parse a CFF DICT into `operator -> operands` (two-byte operators are `0x0C00 | second byte`).
fn parse_cff_dict(d: &[u8]) -> BTreeMap<u16, Vec<f64>> {
    let mut out = BTreeMap::new();
    let mut operands: Vec<f64> = Vec::new();
    let mut i = 0usize;
    while i < d.len() {
        let b = d[i];
        i += 1;
        match b {
            // 22 and 24 (`vsindex`, `vstore`) are only used by CFF2.
            0..=22 | 24 => {
                let op = if b == 12 {
                    let Some(&b2) = d.get(i) else { break };
                    i += 1;
                    0x0C00 | b2 as u16
                } else {
                    b as u16
                };
                out.insert(op, std::mem::take(&mut operands));
            }
            28 => {
                if i + 2 > d.len() {
                    break;
                }
                operands.push(i16::from_be_bytes([d[i], d[i + 1]]) as f64);
                i += 2;
            }
            29 => {
                if i + 4 > d.len() {
                    break;
                }
                operands.push(i32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as f64);
                i += 4;
            }
            30 => {
                // Real number: packed nibbles, terminated by 0xF.
                let mut s = String::new();
                'real: while i < d.len() {
                    let byte = d[i];
                    i += 1;
                    for nib in [byte >> 4, byte & 15] {
                        match nib {
                            0..=9 => s.push((b'0' + nib) as char),
                            10 => s.push('.'),
                            11 => s.push('E'),
                            12 => s.push_str("E-"),
                            14 => s.push('-'),
                            15 => break 'real,
                            _ => {}
                        }
                    }
                }
                operands.push(s.parse::<f64>().unwrap_or(0.0));
            }
            32..=246 => operands.push(b as f64 - 139.0),
            247..=250 => {
                let Some(&b1) = d.get(i) else { break };
                i += 1;
                operands.push((b as f64 - 247.0) * 256.0 + b1 as f64 + 108.0);
            }
            251..=254 => {
                let Some(&b1) = d.get(i) else { break };
                i += 1;
                operands.push(-(b as f64 - 251.0) * 256.0 - b1 as f64 - 108.0);
            }
            _ => {} // reserved
        }
        if operands.len() > MAX_STACK {
            break;
        }
    }
    out
}

fn dict_usize(dict: &BTreeMap<u16, Vec<f64>>, op: u16, idx: usize) -> Option<usize> {
    let v = *dict.get(&op)?.get(idx)?;
    if v >= 0.0 && v < u32::MAX as f64 {
        Some(v as usize)
    } else {
        None
    }
}

fn subr_bias(count: usize) -> i64 {
    if count < 1240 {
        107
    } else if count < 33900 {
        1131
    } else {
        32768
    }
}

/// Type 2 charstring interpreter state for one glyph.
struct Type2<'a, 'p> {
    gsubrs: &'a CffIndex<'a>,
    lsubrs: &'a CffIndex<'a>,
    path: &'p mut PathBuilder,
    stack: Vec<f32>,
    transient: [f32; 32],
    stems: usize,
    width_seen: bool,
    steps: usize,
    done: bool,
    /// `adx ady bchar achar` of a deprecated `endchar` accented composite.
    seac: Option<[f32; 4]>,
    /// CFF2: how much each region counts here, for every data set, and the set in use.
    vary: Option<(&'a [Vec<f32>], usize)>,
}

impl<'a, 'p> Type2<'a, 'p> {
    fn new(gsubrs: &'a CffIndex<'a>, lsubrs: &'a CffIndex<'a>, path: &'p mut PathBuilder) -> Self {
        Type2 {
            gsubrs,
            lsubrs,
            path,
            stack: Vec::new(),
            transient: [0.0; 32],
            stems: 0,
            width_seen: false,
            steps: 0,
            done: false,
            seac: None,
            vary: None,
        }
    }

    /// The first stack-clearing operator may carry the glyph width as an extra first operand.
    fn take_width(&mut self, present: bool) {
        if !self.width_seen {
            self.width_seen = true;
            if present && !self.stack.is_empty() {
                self.stack.remove(0);
            }
        }
    }

    fn run(&mut self, code: &[u8], depth: usize) -> Result<(), String> {
        let trunc = || "charstring is truncated".to_string();
        let mut i = 0usize;
        while i < code.len() && !self.done {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return Err("charstring is too long".into());
            }
            let b = code[i];
            i += 1;
            match b {
                28 => {
                    if i + 2 > code.len() {
                        return Err(trunc());
                    }
                    push_operand(&mut self.stack, i16::from_be_bytes([code[i], code[i + 1]]) as f32)?;
                    i += 2;
                }
                32..=246 => push_operand(&mut self.stack, b as f32 - 139.0)?,
                247..=250 => {
                    let b1 = *code.get(i).ok_or_else(trunc)?;
                    i += 1;
                    push_operand(&mut self.stack, (b as f32 - 247.0) * 256.0 + b1 as f32 + 108.0)?;
                }
                251..=254 => {
                    let b1 = *code.get(i).ok_or_else(trunc)?;
                    i += 1;
                    push_operand(&mut self.stack, -(b as f32 - 251.0) * 256.0 - b1 as f32 - 108.0)?;
                }
                255 => {
                    if i + 4 > code.len() {
                        return Err(trunc());
                    }
                    let v = i32::from_be_bytes([code[i], code[i + 1], code[i + 2], code[i + 3]]);
                    push_operand(&mut self.stack, (v as f64 / 65536.0) as f32)?;
                    i += 4;
                }
                // hstem, vstem, hstemhm, vstemhm
                1 | 3 | 18 | 23 => {
                    self.take_width(self.stack.len() % 2 == 1);
                    self.path.stems(b == 3 || b == 23, 0.0, true, &self.stack);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                }
                // hintmask, cntrmask: implied vstem operands, then the mask bytes
                19 | 20 => {
                    self.take_width(self.stack.len() % 2 == 1);
                    self.path.stems(true, 0.0, true, &self.stack);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                    i += self.stems.div_ceil(8);
                    if i > code.len() {
                        return Err(trunc());
                    }
                }
                21 => {
                    self.take_width(self.stack.len() > 2);
                    need(&self.stack, 2, "rmoveto")?;
                    self.path.move_to(self.path.x + self.stack[0], self.path.y + self.stack[1]);
                    self.stack.clear();
                }
                22 => {
                    self.take_width(self.stack.len() > 1);
                    need(&self.stack, 1, "hmoveto")?;
                    self.path.move_to(self.path.x + self.stack[0], self.path.y);
                    self.stack.clear();
                }
                4 => {
                    self.take_width(self.stack.len() > 1);
                    need(&self.stack, 1, "vmoveto")?;
                    self.path.move_to(self.path.x, self.path.y + self.stack[0]);
                    self.stack.clear();
                }
                5 => {
                    for c in self.stack.chunks_exact(2) {
                        self.path.line_to(self.path.x + c[0], self.path.y + c[1]);
                    }
                    self.stack.clear();
                }
                6 | 7 => {
                    let mut horizontal = b == 6;
                    for &d in &self.stack {
                        if horizontal {
                            self.path.line_to(self.path.x + d, self.path.y);
                        } else {
                            self.path.line_to(self.path.x, self.path.y + d);
                        }
                        horizontal = !horizontal;
                    }
                    self.stack.clear();
                }
                8 => {
                    for c in self.stack.chunks_exact(6) {
                        self.path.rcurve([c[0], c[1], c[2], c[3], c[4], c[5]]);
                    }
                    self.stack.clear();
                }
                // rcurveline: curves, then one line
                24 => {
                    need(&self.stack, 8, "rcurveline")?;
                    let n = self.stack.len();
                    let curves = (n - 2) / 6;
                    for c in self.stack[..curves * 6].chunks_exact(6) {
                        self.path.rcurve([c[0], c[1], c[2], c[3], c[4], c[5]]);
                    }
                    self.path.line_to(self.path.x + self.stack[n - 2], self.path.y + self.stack[n - 1]);
                    self.stack.clear();
                }
                // rlinecurve: lines, then one curve
                25 => {
                    need(&self.stack, 8, "rlinecurve")?;
                    let n = self.stack.len();
                    let lines = (n - 6) / 2;
                    for c in self.stack[..lines * 2].chunks_exact(2) {
                        self.path.line_to(self.path.x + c[0], self.path.y + c[1]);
                    }
                    let c = &self.stack[n - 6..];
                    self.path.rcurve([c[0], c[1], c[2], c[3], c[4], c[5]]);
                    self.stack.clear();
                }
                // vvcurveto / hhcurveto
                26 | 27 => {
                    let mut k = 0usize;
                    let mut extra = 0.0f32;
                    if self.stack.len() % 2 == 1 {
                        extra = self.stack[0];
                        k = 1;
                    }
                    while k + 4 <= self.stack.len() {
                        let s = &self.stack[k..k + 4];
                        if b == 26 {
                            self.path.rcurve([extra, s[0], s[1], s[2], 0.0, s[3]]);
                        } else {
                            self.path.rcurve([s[0], extra, s[1], s[2], s[3], 0.0]);
                        }
                        extra = 0.0;
                        k += 4;
                    }
                    self.stack.clear();
                }
                // vhcurveto / hvcurveto: curves alternating their start tangent
                30 | 31 => {
                    let mut horizontal = b == 31;
                    let n = self.stack.len();
                    let mut k = 0usize;
                    while n - k >= 4 {
                        let last = if n - k == 5 { self.stack[k + 4] } else { 0.0 };
                        let s = &self.stack[k..k + 4];
                        if horizontal {
                            self.path.rcurve([s[0], 0.0, s[1], s[2], last, s[3]]);
                        } else {
                            self.path.rcurve([0.0, s[0], s[1], s[2], s[3], last]);
                        }
                        horizontal = !horizontal;
                        k += 4;
                    }
                    self.stack.clear();
                }
                10 | 29 => {
                    let subrs = if b == 10 { self.lsubrs } else { self.gsubrs };
                    let n = pop_operand(&mut self.stack)? as i64 + subr_bias(subrs.len());
                    if depth >= MAX_SUBR_DEPTH {
                        return Err("charstring subroutines are nested too deeply".into());
                    }
                    let sub = usize::try_from(n)
                        .ok()
                        .and_then(|n| subrs.get(n))
                        .ok_or_else(|| format!("charstring calls missing subroutine {}", n))?;
                    self.run(sub, depth + 1)?;
                }
                11 => return Ok(()),
                15 if self.vary.is_some() => {
                    let set = pop_operand(&mut self.stack)?.max(0.0) as usize;
                    self.vary = self.vary.map(|v| (v.0, set));
                    self.stack.clear();
                }
                // blend: values, then for each value its change per region
                16 if self.vary.is_some() => {
                    let scalars = self.vary.and_then(|(sets, i)| sets.get(i)).ok_or("charstring uses missing variation data")?;
                    let n = pop_operand(&mut self.stack)?.max(0.0) as usize;
                    need(&self.stack, n * (scalars.len() + 1), "blend")?;
                    let at = self.stack.len() - n * (scalars.len() + 1);
                    for k in 0..n {
                        let deltas = &self.stack[at + n + k * scalars.len()..][..scalars.len()];
                        let sum: f32 = deltas.iter().zip(scalars).map(|(d, s)| d * s).sum();
                        self.stack[at + k] += sum;
                    }
                    self.stack.truncate(at + n);
                }
                14 => {
                    self.take_width(self.stack.len() == 1 || self.stack.len() == 5);
                    if self.stack.len() >= 4 {
                        self.seac = Some([self.stack[0], self.stack[1], self.stack[2], self.stack[3]]);
                    }
                    self.stack.clear();
                    self.path.close();
                    self.done = true;
                }
                12 => {
                    let b2 = *code.get(i).ok_or_else(trunc)?;
                    i += 1;
                    self.escape(b2)?;
                }
                _ => return Err(format!("unsupported Type 2 charstring operator {}", b)),
            }
        }
        Ok(())
    }

    /// Two-byte operators: the flex family and the arithmetic / storage operators.
    fn escape(&mut self, op: u8) -> Result<(), String> {
        let st = &mut self.stack;
        match op {
            34 => {
                need(st, 7, "hflex")?;
                let y0 = self.path.y;
                self.path.rcurve([st[0], 0.0, st[1], st[2], st[3], 0.0]);
                let dy = y0 - self.path.y;
                self.path.rcurve([st[4], 0.0, st[5], dy, st[6], 0.0]);
                st.clear();
            }
            35 => {
                need(st, 12, "flex")?;
                self.path.rcurve([st[0], st[1], st[2], st[3], st[4], st[5]]);
                self.path.rcurve([st[6], st[7], st[8], st[9], st[10], st[11]]);
                st.clear();
            }
            36 => {
                need(st, 9, "hflex1")?;
                let y0 = self.path.y;
                self.path.rcurve([st[0], st[1], st[2], st[3], st[4], 0.0]);
                let c5y = self.path.y + st[7];
                self.path.rcurve([st[5], 0.0, st[6], st[7], st[8], y0 - c5y]);
                st.clear();
            }
            37 => {
                need(st, 11, "flex1")?;
                let (x0, y0) = (self.path.x, self.path.y);
                let dx: f32 = st[0] + st[2] + st[4] + st[6] + st[8];
                let dy: f32 = st[1] + st[3] + st[5] + st[7] + st[9];
                self.path.rcurve([st[0], st[1], st[2], st[3], st[4], st[5]]);
                let (c5x, c5y) = (self.path.x + st[6] + st[8], self.path.y + st[7] + st[9]);
                let (ex, ey) = if dx.abs() > dy.abs() { (c5x + st[10], y0) } else { (x0, c5y + st[10]) };
                self.path.rcurve([st[6], st[7], st[8], st[9], ex - c5x, ey - c5y]);
                st.clear();
            }
            // and, or, not
            3 | 4 => {
                let (b, a) = (pop_operand(st)?, pop_operand(st)?);
                let v = if op == 3 { a != 0.0 && b != 0.0 } else { a != 0.0 || b != 0.0 };
                st.push(if v { 1.0 } else { 0.0 });
            }
            5 => {
                let a = pop_operand(st)?;
                st.push(if a == 0.0 { 1.0 } else { 0.0 });
            }
            9 => {
                let a = pop_operand(st)?;
                st.push(a.abs());
            }
            10 | 11 | 12 | 24 | 15 => {
                let (b, a) = (pop_operand(st)?, pop_operand(st)?);
                st.push(match op {
                    10 => a + b,
                    11 => a - b,
                    12 => {
                        if b != 0.0 {
                            a / b
                        } else {
                            0.0
                        }
                    }
                    24 => a * b,
                    _ => {
                        if a == b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                });
            }
            14 => {
                let a = pop_operand(st)?;
                st.push(-a);
            }
            18 => {
                pop_operand(st)?;
            }
            20 => {
                let (i, v) = (pop_operand(st)?, pop_operand(st)?);
                if i >= 0.0 && (i as usize) < self.transient.len() {
                    self.transient[i as usize] = v;
                }
            }
            21 => {
                let i = pop_operand(st)?;
                let v = if i >= 0.0 { self.transient.get(i as usize).copied().unwrap_or(0.0) } else { 0.0 };
                st.push(v);
            }
            22 => {
                let (v2, v1, s2, s1) = (pop_operand(st)?, pop_operand(st)?, pop_operand(st)?, pop_operand(st)?);
                st.push(if v1 <= v2 { s1 } else { s2 });
            }
            23 => push_operand(st, 0.5)?, // random: any value in (0, 1]
            26 => {
                let a = pop_operand(st)?;
                st.push(a.max(0.0).sqrt());
            }
            27 => {
                let a = pop_operand(st)?;
                st.push(a);
                push_operand(st, a)?;
            }
            28 => {
                let (b, a) = (pop_operand(st)?, pop_operand(st)?);
                st.push(b);
                st.push(a);
            }
            29 => {
                let i = pop_operand(st)?.max(0.0) as usize;
                let v = *st.iter().rev().nth(i).ok_or("charstring operand stack underflow")?;
                st.push(v);
            }
            30 => {
                let (j, n) = (pop_operand(st)? as i64, pop_operand(st)?);
                let n = if n < 0.0 { 0 } else { n as usize };
                if n > st.len() {
                    return Err("charstring operand stack underflow".into());
                }
                if n > 0 {
                    let at = st.len() - n;
                    st[at..].rotate_right(j.rem_euclid(n as i64) as usize);
                }
            }
            0 => st.clear(), // dotsection (deprecated)
            _ => return Err(format!("unsupported Type 2 charstring operator 12 {}", op)),
        }
        Ok(())
    }
}

/// Outlines and glyph names read from a `CFF ` table, indexed by glyph id.
pub struct CffGlyphs {
    /// Glyph names from the charset: SID strings for a name-keyed font, `cidNNNNN` for a
    /// CID-keyed one, `None` where the charset gives nothing (predefined Expert charsets).
    pub names: Vec<Option<String>>,
    pub outlines: Vec<Vec<Contour>>,
    /// Stem hints per glyph (empty for CFF2).
    pub hints: Vec<Vec<Hint>>,
    /// Alignment zones and standard stems.
    pub hinting: HintSettings,
    pub cid_keyed: bool,
}

struct CffReader<'a> {
    gsubrs: CffIndex<'a>,
    charstrings: CffIndex<'a>,
    /// Local subroutines per font dict (one entry for a name-keyed font).
    lsubrs: Vec<CffIndex<'a>>,
    /// Font dict index per glyph (empty for a name-keyed font).
    fd_select: Vec<u8>,
    names: Vec<Option<String>>,
}

impl<'a> CffReader<'a> {
    fn local_subrs(&self, gid: usize) -> Option<&CffIndex<'a>> {
        let fd = self.fd_select.get(gid).copied().unwrap_or(0) as usize;
        self.lsubrs.get(fd)
    }

    fn glyph(&self, gid: usize, path: &mut PathBuilder, depth: usize) -> Result<(), String> {
        let code = self.charstrings.get(gid).ok_or_else(|| format!("no charstring for glyph {}", gid))?;
        let none = CffIndex::empty();
        let lsubrs = self.local_subrs(gid).unwrap_or(&none);
        let seac = {
            let mut t2 = Type2::new(&self.gsubrs, lsubrs, path);
            t2.run(code, 0)?;
            if !spend(t2.steps) {
                return Err("the outlines of the font are damaged".into());
            }
            t2.seac
        };
        path.close();
        if let Some([adx, ady, bchar, achar]) = seac {
            if depth >= 2 {
                return Err("nested accented composite".into());
            }
            let find = |code: f32| -> Option<usize> {
                let name = *STANDARD_ENCODING.get(code as usize)?;
                self.names.iter().position(|n| n.as_deref() == Some(name))
            };
            let (base, accent) = (find(bchar), find(achar));
            let (ox, oy, x, y) = (path.ox, path.oy, path.x, path.y);
            if let Some(g) = base {
                path.x = 0.0;
                path.y = 0.0;
                self.glyph(g, path, depth + 1)?;
            }
            if let Some(g) = accent {
                path.ox = ox + adx;
                path.oy = oy + ady;
                path.x = 0.0;
                path.y = 0.0;
                self.glyph(g, path, depth + 1)?;
            }
            path.ox = ox;
            path.oy = oy;
            path.x = x;
            path.y = y;
        }
        Ok(())
    }
}

fn cff_u16(d: &[u8], p: usize) -> Result<usize, String> {
    match (d.get(p), d.get(p + 1)) {
        (Some(a), Some(b)) => Ok(u16::from_be_bytes([*a, *b]) as usize),
        _ => Err("CFF table is truncated".into()),
    }
}

/// Glyph id -> SID (or CID) from the charset at `off`; `None` for a predefined Expert set.
fn read_cff_charset(d: &[u8], off: usize, n: usize) -> Result<Option<Vec<usize>>, String> {
    match off {
        0 => return Ok(Some((0..n).map(|g| if g <= 228 { g } else { usize::MAX }).collect())),
        1 | 2 => return Ok(None),
        _ => {}
    }
    let format = *d.get(off).ok_or("CFF charset is out of range")?;
    let mut ids = Vec::with_capacity(n);
    ids.push(0usize);
    let mut p = off + 1;
    match format {
        0 => {
            while ids.len() < n {
                ids.push(cff_u16(d, p)?);
                p += 2;
            }
        }
        1 | 2 => {
            while ids.len() < n {
                let first = cff_u16(d, p)?;
                let left = if format == 1 {
                    p += 3;
                    *d.get(p - 1).ok_or("CFF charset is truncated")? as usize
                } else {
                    p += 4;
                    cff_u16(d, p - 2)?
                };
                for k in 0..=left {
                    if ids.len() >= n {
                        break;
                    }
                    ids.push(first + k);
                }
            }
        }
        f => return Err(format!("unknown CFF charset format {}", f)),
    }
    Ok(Some(ids))
}

/// Glyph id -> font dict index (`FDSelect` formats 0 and 3).
fn read_cff_fdselect(d: &[u8], off: usize, n: usize) -> Result<Vec<u8>, String> {
    let trunc = "CFF FDSelect is truncated";
    match *d.get(off).ok_or(trunc)? {
        0 => Ok(d.get(off + 1..off + 1 + n).ok_or(trunc)?.to_vec()),
        3 => {
            let ranges = cff_u16(d, off + 1)?;
            let mut out = vec![0u8; n];
            let mut p = off + 3;
            let mut done = 0;
            for _ in 0..ranges {
                let first = cff_u16(d, p)?.max(done);
                let fd = *d.get(p + 2).ok_or(trunc)?;
                let next = cff_u16(d, p + 3)?;
                for slot in out.iter_mut().take(next.min(n)).skip(first) {
                    *slot = fd;
                }
                done = next.max(done);
                p += 3;
            }
            Ok(out)
        }
        4 => {
            // CFF2: like format 3 with wider numbers.
            let word = |p: usize| Ok::<usize, String>(cff_u16(d, p)? << 16 | cff_u16(d, p + 2)?);
            let mut out = vec![0u8; n];
            let mut done = 0;
            for r in 0..word(off + 1)?.min(d.len()) {
                let at = off + 5 + r * 6;
                let (from, fd, to) = (word(at)?.max(done), cff_u16(d, at + 4)?, word(at + 6)?);
                if from < to && to <= n {
                    done = to;
                    out[from..to].fill(fd.min(255) as u8);
                }
            }
            Ok(out)
        }
        f => Err(format!("unknown CFF FDSelect format {}", f)),
    }
}

/// Local subroutines of the Private DICT (`count` bytes hold the length of an INDEX) that a Top or Font DICT points to.
fn read_cff_private_subrs<'a>(d: &'a [u8], dict: &BTreeMap<u16, Vec<f64>>, count: usize) -> Result<CffIndex<'a>, String> {
    let (Some(size), Some(off)) = (dict_usize(dict, 18, 0), dict_usize(dict, 18, 1)) else {
        return Ok(CffIndex::empty());
    };
    let private = d.get(off..off.saturating_add(size)).ok_or("CFF Private DICT is out of range")?;
    match dict_usize(&parse_cff_dict(private), 19, 0) {
        Some(rel) if rel > 0 => {
            let subrs = CffIndex::parse_counted(d, off + rel, count)?.0;
            // Many damaged dicts may lead to the same large list.
            if spend(subrs.len() * 8) { Ok(subrs) } else { Err("the CFF font dicts are damaged".into()) }
        }
        _ => Ok(CffIndex::empty()),
    }
}

/// Read every glyph of a `CFF ` table (CFF version 1).
pub fn read_cff(d: &[u8]) -> Result<CffGlyphs, String> {
    if d.len() < 4 {
        return Err("CFF table is too short".into());
    }
    crate::gsub::start_table(d);
    if d[0] != 1 {
        return Err(format!("CFF version {} is not supported (only CFF 1)", d[0]));
    }
    let (_names, p) = CffIndex::parse(d, d[2] as usize)?;
    let (top_dicts, p) = CffIndex::parse(d, p)?;
    let (strings, p) = CffIndex::parse(d, p)?;
    let (gsubrs, _) = CffIndex::parse(d, p)?;
    let top = parse_cff_dict(top_dicts.get(0).ok_or("CFF table has no Top DICT")?);
    if let Some(t) = dict_usize(&top, 0x0C06, 0) {
        if t != 2 {
            return Err(format!("CFF CharstringType {} is not supported", t));
        }
    }
    let cs_off = dict_usize(&top, 17, 0).ok_or("CFF Top DICT has no CharStrings")?;
    let (charstrings, _) = CffIndex::parse(d, cs_off)?;
    let n = charstrings.len();
    let cid_keyed = top.contains_key(&0x0C1E);

    let charset = read_cff_charset(d, dict_usize(&top, 15, 0).unwrap_or(0), n)?;
    let names: Vec<Option<String>> = (0..n)
        .map(|gid| {
            if gid == 0 {
                return Some(".notdef".to_string());
            }
            let id = *charset.as_ref()?.get(gid)?;
            if cid_keyed {
                Some(format!("cid{:05}", id))
            } else if id < CFF_STANDARD_STRINGS.len() {
                Some(CFF_STANDARD_STRINGS[id].to_string())
            } else {
                // Glyph names have at most 63 letters; a damaged list gives every glyph a huge one.
                let s = strings.get(id.checked_sub(CFF_STANDARD_STRINGS.len())?).filter(|s| s.len() < 1000)?;
                Some(s.iter().map(|&b| b as char).collect())
            }
        })
        .collect();

    let (lsubrs, fd_select) = if cid_keyed {
        let fd_off = dict_usize(&top, 0x0C24, 0).ok_or("CID-keyed CFF has no FDArray")?;
        let (fd_array, _) = CffIndex::parse(d, fd_off)?;
        let mut subrs = Vec::with_capacity(fd_array.len());
        for i in 0..fd_array.len() {
            let fd = parse_cff_dict(fd_array.get(i).unwrap_or(&[]));
            subrs.push(read_cff_private_subrs(d, &fd, 2)?);
        }
        let sel_off = dict_usize(&top, 0x0C25, 0).ok_or("CID-keyed CFF has no FDSelect")?;
        (subrs, read_cff_fdselect(d, sel_off, n)?)
    } else {
        (vec![read_cff_private_subrs(d, &top, 2)?], Vec::new())
    };

    // Zones of the font; a CID-keyed one keeps them per font dict, so its first is taken.
    let fd = if cid_keyed { dict_usize(&top, 0x0C24, 0).and_then(|o| CffIndex::parse(d, o).ok()).and_then(|(i, _)| i.get(0).map(parse_cff_dict)) } else { None };
    let from = fd.as_ref().unwrap_or(&top);
    let private = dict_usize(from, 18, 0).zip(dict_usize(from, 18, 1)).and_then(|(size, off)| d.get(off..off.checked_add(size)?)).map(parse_cff_dict).unwrap_or_default();
    let list = |op: u16| {
        let deltas = private.get(&op).map(Vec::as_slice).unwrap_or(&[]).iter();
        deltas.scan(0.0f32, |at, v| { *at += *v as f32; Some(*at) }).collect::<Vec<f32>>()
    };
    let one = |op: u16| private.get(&op).and_then(|v| v.first()).map_or(0.0, |v| *v as f32);
    let hinting = HintSettings::from_postscript(&list(6), &list(7), one(10), one(11));
    let reader = CffReader { gsubrs, charstrings, lsubrs, fd_select, names };
    let mut hints = Vec::with_capacity(n);
    let mut outlines = Vec::with_capacity(n);
    for gid in 0..n {
        let mut path = PathBuilder::default();
        reader.glyph(gid, &mut path, 0).map_err(|e| format!("CFF glyph {}: {}", gid, e))?;
        hints.push(std::mem::take(&mut path.hints));
        outlines.push(path.finish());
    }
    Ok(CffGlyphs { names: reader.names, outlines, hints, hinting, cid_keyed })
}

/// A parsed `CFF2` table: outlines that vary along the axes of the font.
pub struct Cff2<'a> {
    reader: CffReader<'a>,
    /// The `ItemVariationStore`, empty in a font that does not vary.
    store: &'a [u8],
    /// The data set each font dict starts with.
    sets: Vec<usize>,
}

impl<'a> Cff2<'a> {
    pub fn parse(d: &'a [u8]) -> Result<Self, String> {
        if d.first() != Some(&2) {
            return Err("this is not a CFF2 table".into());
        }
        crate::gsub::start_table(d);
        let start = cff_u16(d, 1)? & 0xFF;
        let end = start + cff_u16(d, 3)?;
        let top = parse_cff_dict(d.get(start..end).ok_or("CFF2 table is too short")?);
        let (gsubrs, _) = CffIndex::parse_counted(d, end, 4)?;
        let (charstrings, _) = CffIndex::parse_counted(d, dict_usize(&top, 17, 0).ok_or("CFF2 has no CharStrings")?, 4)?;
        let (fonts, _) = CffIndex::parse_counted(d, dict_usize(&top, 0x0C24, 0).ok_or("CFF2 has no FDArray")?, 4)?;
        let (mut lsubrs, mut sets) = (Vec::new(), Vec::new());
        for i in 0..fonts.len() {
            let fd = parse_cff_dict(fonts.get(i).unwrap_or(&[]));
            lsubrs.push(read_cff_private_subrs(d, &fd, 4)?);
            let private = dict_usize(&fd, 18, 0).zip(dict_usize(&fd, 18, 1)).and_then(|(size, off)| d.get(off..off.checked_add(size)?));
            sets.push(private.and_then(|p| dict_usize(&parse_cff_dict(p), 22, 0)).unwrap_or(0));
        }
        let fd_select = match dict_usize(&top, 0x0C25, 0) {
            Some(off) => read_cff_fdselect(d, off, charstrings.len())?,
            None => Vec::new(),
        };
        let store = dict_usize(&top, 24, 0).and_then(|o| d.get(o + 2..)).unwrap_or(&[]);
        Ok(Self { reader: CffReader { gsubrs, charstrings, lsubrs, fd_select, names: Vec::new() }, store, sets })
    }

    /// How many glyphs there are.
    pub fn len(&self) -> usize {
        self.reader.charstrings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Where the design changes: the peak of every region.
    pub fn peaks(&self) -> Vec<Vec<f32>> {
        crate::gvar_import::region_peaks(self.store)
    }

    /// Every glyph at each location. The points of a glyph match between locations.
    /// With them, the regions in which each glyph changes.
    pub fn outlines(&self, locations: &[Vec<f32>]) -> Result<(Vec<Vec<Vec<Contour>>>, Vec<Vec<crate::gvar_import::Region>>), String> {
        let mut regions = Vec::new();
        let scalars: Vec<Vec<Vec<f32>>> = locations.iter().map(|l| crate::gvar_import::VarStore::new(self.store, l).map_or(vec![Vec::new()], |s| s.sets())).collect();
        let mut out: Vec<Vec<Vec<Contour>>> = vec![Vec::new(); locations.len()];
        let none = CffIndex::empty();
        for gid in 0..self.reader.charstrings.len() {
            let code = self.reader.charstrings.get(gid).unwrap_or(&[]);
            let fd = self.reader.fd_select.get(gid).copied().unwrap_or(0) as usize;
            let mut glyph = Vec::new();
            let mut used = 0;
            for (at, sets) in scalars.iter().enumerate() {
                let mut path = PathBuilder { keep: true, ..PathBuilder::default() };
                let mut t2 = Type2::new(&self.reader.gsubrs, self.reader.local_subrs(gid).unwrap_or(&none), &mut path);
                t2.width_seen = true; // CFF2 charstrings carry no width
                t2.vary = Some((sets, self.sets.get(fd).copied().unwrap_or(0)));
                t2.run(code, 0).map_err(|e| format!("CFF2 glyph {}: {}", gid, e))?;
                if at == 0 && !spend(t2.steps) {
                    return Err("the outlines of the font are damaged".into());
                }
                used = t2.vary.map_or(0, |v| v.1);
                glyph.push(path.finish());
            }
            regions.push(crate::gvar_import::set_regions(self.store, used));
            tidy_together(&mut glyph);
            out.iter_mut().zip(glyph).for_each(|(o, g)| o.push(g));
        }
        Ok((out, regions))
    }
}

/// Drop the points that fall on the one before them in every master.
fn tidy_together(masters: &mut [Vec<Contour>]) {
    let shape = |m: &Vec<Contour>| m.iter().map(|c| c.nodes.len()).collect::<Vec<_>>();
    let first = masters.first().map(shape).unwrap_or_default();
    if masters.iter().any(|m| shape(m) != first) {
        return;
    }
    for c in 0..first.len() {
        for i in (0..first[c]).rev() {
            let before = |n: usize| if i == 0 { n - 1 } else { i - 1 };
            let twin = masters.iter().all(|m| {
                let nodes = &m[c].nodes;
                let (a, b) = (&nodes[before(nodes.len())], &nodes[i]);
                nodes.len() > 1 && a.is_on_curve() && b.is_on_curve() && a.pt == b.pt
            });
            // The end of a contour repeats its start: the start stays.
            if twin && i > 0 {
                masters.iter_mut().for_each(|m| drop(m[c].nodes.remove(i)));
            } else if twin {
                masters.iter_mut().for_each(|m| drop(m[c].nodes.pop()));
            }
        }
    }
    for c in (0..first.len()).rev() {
        if masters.iter().all(|m| m[c].nodes.len() < 2) {
            masters.iter_mut().for_each(|m| drop(m.remove(c)));
        }
    }
}

// =============================================================================
// 3. Type 1 reader (`.pfb`, `.pfa`)
// =============================================================================

/// Type 1 decryption (eexec with `r = 55665`, charstrings with `r = 4330`).
pub fn type1_decrypt(cipher: &[u8], key: u16) -> Vec<u8> {
    let mut r = key;
    cipher
        .iter()
        .map(|&c| {
            let p = c ^ (r >> 8) as u8;
            r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
            p
        })
        .collect()
}

/// Type 1 encryption, the inverse of [`type1_decrypt`].
pub fn type1_encrypt(plain: &[u8], key: u16) -> Vec<u8> {
    let mut r = key;
    plain
        .iter()
        .map(|&p| {
            let c = p ^ (r >> 8) as u8;
            r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
            c
        })
        .collect()
}

fn is_ps_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0 | 0x0C)
}

fn is_ps_delim(b: u8) -> bool {
    matches!(b, b'/' | b'{' | b'}' | b'[' | b']' | b'(' | b')' | b'<' | b'>' | b'%')
}

/// Minimal PostScript tokenizer: enough to walk a Type 1 font program.
struct PsScan<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> PsScan<'a> {
    fn new(d: &'a [u8]) -> Self {
        PsScan { d, p: 0 }
    }

    fn token(&mut self) -> Option<&'a [u8]> {
        let d = self.d;
        loop {
            while self.p < d.len() && is_ps_space(d[self.p]) {
                self.p += 1;
            }
            if self.p < d.len() && d[self.p] == b'%' {
                while self.p < d.len() && d[self.p] != b'\n' && d[self.p] != b'\r' {
                    self.p += 1;
                }
            } else {
                break;
            }
        }
        if self.p >= d.len() {
            return None;
        }
        let start = self.p;
        match d[start] {
            b'(' => {
                let mut depth = 0usize;
                while self.p < d.len() {
                    match d[self.p] {
                        b'\\' => self.p += 1,
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                self.p += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    self.p += 1;
                }
                self.p = self.p.min(d.len());
            }
            b'{' | b'}' | b'[' | b']' | b')' => self.p += 1,
            b'<' | b'>' => {
                self.p += 1;
                if self.p < d.len() && d[self.p] == d[start] {
                    self.p += 1;
                }
            }
            first => {
                self.p += 1;
                if first == b'/' && self.p < d.len() && d[self.p] == b'/' {
                    self.p += 1;
                }
                while self.p < d.len() && !is_ps_space(d[self.p]) && !is_ps_delim(d[self.p]) {
                    self.p += 1;
                }
            }
        }
        Some(&d[start..self.p])
    }

    fn number(&mut self) -> Option<f32> {
        std::str::from_utf8(self.token()?).ok()?.parse::<f32>().ok()
    }

    /// Numbers of a `[...]` or `{...}` array.
    fn number_array(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        if !matches!(self.token(), Some(b"[") | Some(b"{")) {
            return out;
        }
        while let Some(t) = self.token() {
            if t == b"]" || t == b"}" || out.len() >= 64 {
                break;
            }
            if let Some(v) = std::str::from_utf8(t).ok().and_then(|s| s.parse::<f32>().ok()) {
                out.push(v);
            }
        }
        out
    }

    /// A `(string)` token without its parentheses, or a `/name` without its slash.
    fn text(&mut self) -> Option<String> {
        let t = self.token()?;
        let inner = if t.first() == Some(&b'(') {
            let end = if t.len() >= 2 && t[t.len() - 1] == b')' { t.len() - 1 } else { t.len() };
            &t[1..end]
        } else if t.first() == Some(&b'/') {
            &t[1..]
        } else {
            return None;
        };
        let mut s = String::new();
        let mut k = 0usize;
        while k < inner.len() {
            let mut b = inner[k];
            if b == b'\\' && k + 1 < inner.len() {
                k += 1;
                b = inner[k];
            }
            s.push(b as char);
            k += 1;
        }
        Some(s)
    }

    /// The binary charstring that follows `len RD`: one separator byte, then `len` bytes.
    fn binary(&mut self, len: usize) -> Option<&'a [u8]> {
        let start = self.p.checked_add(1)?;
        let bytes = self.d.get(start..start.checked_add(len)?)?;
        self.p = start + len;
        Some(bytes)
    }
}

/// A parsed Type 1 font program.
pub struct Type1Font {
    pub font_name: String,
    pub family_name: String,
    pub full_name: String,
    pub weight: String,
    pub version: String,
    pub notice: String,
    pub copyright: String,
    pub fs_type: Option<f32>,
    pub italic_angle: f32,
    pub underline_position: Option<f32>,
    pub underline_thickness: Option<f32>,
    pub font_bbox: Option<[f32; 4]>,
    pub font_matrix: [f32; 6],
    /// Character code -> glyph name (`.notdef` where unassigned).
    pub encoding: Vec<String>,
    /// Decrypted subroutines.
    subrs: Vec<Vec<u8>>,
    /// `BlueValues`, `OtherBlues`, `StdHW`, `StdVW`.
    blues: [Vec<f32>; 4],
    /// Decrypted charstrings in file order.
    charstrings: Vec<(String, Vec<u8>)>,
}

/// Split a Type 1 file into its cleartext header and the decrypted private portion.
fn split_type1(data: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut clear: Vec<u8> = Vec::new();
    let mut binary: Vec<u8> = Vec::new();
    // A PFA file starts with text; a PFB file's segments start with 0x80. Anything else with a
    // binary first byte is a damaged or non-standard PFB, and would otherwise read as text.
    if data.first() == Some(&0x81) {
        return Err("the file starts with the binary byte 0x81, not the PFB segment marker 0x80: it is a damaged or non-standard PFB".into());
    }
    if data.first() == Some(&0x80) {
        // PFB: segments of `0x80, type, little-endian length, data`.
        let mut p = 0usize;
        while p + 2 <= data.len() && data[p] == 0x80 {
            let kind = data[p + 1];
            if kind == 3 {
                break;
            }
            if p + 6 > data.len() {
                return Err("PFB segment header is truncated".into());
            }
            let len = u32::from_le_bytes([data[p + 2], data[p + 3], data[p + 4], data[p + 5]]) as usize;
            let seg = data.get(p + 6..(p + 6).saturating_add(len)).ok_or("PFB segment is truncated")?;
            match kind {
                1 if binary.is_empty() => clear.extend_from_slice(seg),
                1 => {} // trailer (zeros and `cleartomark`)
                2 => binary.extend_from_slice(seg),
                k => return Err(format!("unknown PFB segment type {}", k)),
            }
            p += 6 + len;
        }
    } else {
        clear.extend_from_slice(data);
    }
    if !binary.is_empty() {
        let plain = type1_decrypt(&binary, EEXEC_KEY);
        return Ok((clear, plain.get(4..).unwrap_or(&[]).to_vec()));
    }
    // ASCII form: everything after `eexec` is the encrypted portion, in hex or raw bytes.
    let pos = clear
        .windows(5)
        .enumerate()
        .position(|(i, w)| w == b"eexec" && clear.get(i + 5).is_some_and(|b| is_ps_space(*b)));
    let Some(pos) = pos else {
        // Not encrypted at all: the whole file is the font program.
        return Ok((clear.clone(), clear));
    };
    let mut body = pos + 5;
    while body < clear.len() && is_ps_space(clear[body]) {
        body += 1;
    }
    let rest = &clear[body..];
    let head: Vec<u8> = rest.iter().copied().filter(|b| !is_ps_space(*b)).take(4).collect();
    let cipher: Vec<u8> = if head.len() == 4 && head.iter().all(|b| b.is_ascii_hexdigit()) {
        let mut out = Vec::with_capacity(rest.len() / 2);
        let mut hi: Option<u8> = None;
        for &b in rest {
            if is_ps_space(b) {
                continue;
            }
            let Some(v) = (b as char).to_digit(16) else { break };
            match hi.take() {
                Some(h) => out.push((h << 4) | v as u8),
                None => hi = Some(v as u8),
            }
        }
        out
    } else {
        rest.to_vec()
    };
    let plain = type1_decrypt(&cipher, EEXEC_KEY);
    clear.truncate(pos);
    Ok((clear, plain.get(4..).unwrap_or(&[]).to_vec()))
}

fn token_usize(t: Option<&[u8]>) -> Option<usize> {
    std::str::from_utf8(t?).ok()?.parse::<usize>().ok()
}

/// Parse a Type 1 font (`.pfb` or `.pfa` bytes).
pub fn parse_type1(data: &[u8]) -> Result<Type1Font, String> {
    let (clear, private) = split_type1(data)?;
    let mut font = Type1Font {
        font_name: String::new(),
        family_name: String::new(),
        full_name: String::new(),
        weight: String::new(),
        version: String::new(),
        notice: String::new(),
        copyright: String::new(),
        fs_type: None,
        italic_angle: 0.0,
        underline_position: None,
        underline_thickness: None,
        font_bbox: None,
        font_matrix: [0.001, 0.0, 0.0, 0.001, 0.0, 0.0],
        encoding: STANDARD_ENCODING.iter().map(|s| s.to_string()).collect(),
        subrs: Vec::new(),
        blues: Default::default(),
        charstrings: Vec::new(),
    };

    // Cleartext header.
    let mut sc = PsScan::new(&clear);
    while let Some(t) = sc.token() {
        match t {
            b"/FontName" if font.font_name.is_empty() => font.font_name = sc.text().unwrap_or_default(),
            b"/FamilyName" if font.family_name.is_empty() => font.family_name = sc.text().unwrap_or_default(),
            b"/FullName" if font.full_name.is_empty() => font.full_name = sc.text().unwrap_or_default(),
            b"/Weight" if font.weight.is_empty() => font.weight = sc.text().unwrap_or_default(),
            b"/version" if font.version.is_empty() => font.version = sc.text().unwrap_or_default(),
            b"/Notice" if font.notice.is_empty() => font.notice = sc.text().unwrap_or_default(),
            b"/Copyright" if font.copyright.is_empty() => font.copyright = sc.text().unwrap_or_default(),
            b"/FSType" => font.fs_type = sc.number(),
            b"/ItalicAngle" => font.italic_angle = sc.number().unwrap_or(0.0),
            b"/UnderlinePosition" => font.underline_position = sc.number(),
            b"/UnderlineThickness" => font.underline_thickness = sc.number(),
            b"/FontBBox" => {
                let v = sc.number_array();
                if v.len() >= 4 {
                    font.font_bbox = Some([v[0], v[1], v[2], v[3]]);
                }
            }
            b"/FontMatrix" => {
                let v = sc.number_array();
                if v.len() >= 6 {
                    font.font_matrix = [v[0], v[1], v[2], v[3], v[4], v[5]];
                }
            }
            b"/Encoding" => {
                let save = sc.p;
                if matches!(sc.token(), Some(b"StandardEncoding")) {
                    continue;
                }
                sc.p = save;
                // `dup <code> /<name> put` entries up to the closing `def`.
                let mut enc = vec![".notdef".to_string(); 256];
                while let Some(t) = sc.token() {
                    if t == b"def" || t == b"eexec" {
                        break;
                    }
                    if t != b"dup" {
                        continue;
                    }
                    let (code, name, put) = (sc.token(), sc.token(), sc.token());
                    if let (Some(code), Some(name), Some(b"put")) = (token_usize(code), name, put) {
                        if code < 256 && name.first() == Some(&b'/') {
                            enc[code] = name[1..].iter().map(|&b| b as char).collect();
                        }
                    } else if [code, name, put].contains(&Some(b"def".as_slice())) {
                        break;
                    }
                }
                font.encoding = enc;
            }
            _ => {}
        }
    }

    // Private portion: /lenIV, /Subrs, /CharStrings.
    let mut len_iv = 4usize;
    let mut encrypted = true;
    let mut raw_subrs: Vec<(usize, &[u8])> = Vec::new();
    let mut raw_chars: Vec<(String, &[u8])> = Vec::new();
    let (mut in_subrs, mut in_chars) = (false, false);
    let mut sc = PsScan::new(&private);
    while let Some(t) = sc.token() {
        match t {
            b"/lenIV" => {
                let v = sc.number().unwrap_or(4.0);
                encrypted = v >= 0.0;
                len_iv = if encrypted { v as usize } else { 0 };
            }
            b"/BlueValues" => font.blues[0] = sc.number_array(),
            b"/OtherBlues" => font.blues[1] = sc.number_array(),
            b"/StdHW" => font.blues[2] = sc.number_array(),
            b"/StdVW" => font.blues[3] = sc.number_array(),
            b"/Subrs" => in_subrs = raw_subrs.is_empty() && raw_chars.is_empty(),
            b"/CharStrings" => {
                in_subrs = false;
                in_chars = raw_chars.is_empty();
            }
            b"dup" if in_subrs => {
                let save = sc.p;
                let (idx, len) = (token_usize(sc.token()), token_usize(sc.token()));
                let rd = sc.token();
                match (idx, len, rd) {
                    (Some(idx), Some(len), Some(_)) if idx < 65536 => {
                        let bytes = sc.binary(len).ok_or("Type 1 subroutine is truncated")?;
                        raw_subrs.push((idx, bytes));
                    }
                    _ => sc.p = save,
                }
            }
            b"end" if in_chars && !raw_chars.is_empty() => break,
            name if in_chars && name.first() == Some(&b'/') => {
                let save = sc.p;
                let len = token_usize(sc.token());
                let rd = sc.token();
                match (len, rd) {
                    (Some(len), Some(_)) => {
                        let bytes = sc.binary(len).ok_or("Type 1 charstring is truncated")?;
                        raw_chars.push((name[1..].iter().map(|&b| b as char).collect(), bytes));
                    }
                    _ => sc.p = save,
                }
            }
            _ => {}
        }
    }
    if raw_chars.is_empty() {
        return Err("Type 1 font has no /CharStrings".into());
    }
    let decode = |bytes: &[u8]| -> Vec<u8> {
        if !encrypted {
            return bytes.to_vec();
        }
        let plain = type1_decrypt(bytes, CHARSTRING_KEY);
        plain.get(len_iv..).unwrap_or(&[]).to_vec()
    };
    for (idx, bytes) in raw_subrs {
        if font.subrs.len() <= idx {
            font.subrs.resize(idx + 1, Vec::new());
        }
        font.subrs[idx] = decode(bytes);
    }
    font.charstrings = raw_chars.into_iter().map(|(n, b)| (n, decode(b))).collect();
    Ok(font)
}

/// Type 1 charstring interpreter state for one glyph.
struct Type1Interp<'a, 'p> {
    font: &'a Type1Font,
    path: &'p mut PathBuilder,
    stack: Vec<f32>,
    /// Values handed back by `callothersubr`, taken with `pop`.
    ps_stack: Vec<f32>,
    sbx: f32,
    width: f32,
    flex: bool,
    flex_points: Vec<(f32, f32)>,
    steps: usize,
    done: bool,
    /// `asb adx ady bchar achar`
    seac: Option<[f32; 5]>,
}

impl Type1Interp<'_, '_> {
    fn rmove(&mut self, dx: f32, dy: f32) {
        if self.flex {
            // Inside a flex sequence the moves only collect reference points.
            self.path.x += dx;
            self.path.y += dy;
        } else {
            self.path.move_to(self.path.x + dx, self.path.y + dy);
        }
    }

    fn run(&mut self, code: &[u8], depth: usize) -> Result<(), String> {
        let trunc = || "charstring is truncated".to_string();
        let mut i = 0usize;
        while i < code.len() && !self.done {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return Err("charstring is too long".into());
            }
            let b = code[i];
            i += 1;
            let st = &mut self.stack;
            match b {
                32..=246 => push_operand(st, b as f32 - 139.0)?,
                247..=250 => {
                    let b1 = *code.get(i).ok_or_else(trunc)?;
                    i += 1;
                    push_operand(st, (b as f32 - 247.0) * 256.0 + b1 as f32 + 108.0)?;
                }
                251..=254 => {
                    let b1 = *code.get(i).ok_or_else(trunc)?;
                    i += 1;
                    push_operand(st, -(b as f32 - 251.0) * 256.0 - b1 as f32 - 108.0)?;
                }
                255 => {
                    if i + 4 > code.len() {
                        return Err(trunc());
                    }
                    push_operand(st, i32::from_be_bytes([code[i], code[i + 1], code[i + 2], code[i + 3]]) as f32)?;
                    i += 4;
                }
                // hstem, vstem: from the side bearing point
                1 | 3 => {
                    self.path.stems(b == 3, if b == 3 { self.sbx } else { 0.0 }, false, st);
                    st.clear();
                }
                4 => {
                    need(st, 1, "vmoveto")?;
                    let dy = st[0];
                    st.clear();
                    self.rmove(0.0, dy);
                }
                5 => {
                    need(st, 2, "rlineto")?;
                    self.path.line_to(self.path.x + st[0], self.path.y + st[1]);
                    st.clear();
                }
                6 => {
                    need(st, 1, "hlineto")?;
                    self.path.line_to(self.path.x + st[0], self.path.y);
                    st.clear();
                }
                7 => {
                    need(st, 1, "vlineto")?;
                    self.path.line_to(self.path.x, self.path.y + st[0]);
                    st.clear();
                }
                8 => {
                    need(st, 6, "rrcurveto")?;
                    self.path.rcurve([st[0], st[1], st[2], st[3], st[4], st[5]]);
                    st.clear();
                }
                9 => {
                    self.path.close();
                    st.clear();
                }
                10 => {
                    let n = pop_operand(st)?;
                    if depth >= MAX_SUBR_DEPTH {
                        return Err("charstring subroutines are nested too deeply".into());
                    }
                    let font = self.font;
                    let sub = if n >= 0.0 { font.subrs.get(n as usize) } else { None };
                    let sub = sub.ok_or_else(|| format!("charstring calls missing subroutine {}", n))?;
                    self.run(sub, depth + 1)?;
                }
                11 => return Ok(()),
                13 => {
                    need(st, 2, "hsbw")?;
                    self.sbx = st[0];
                    self.width = st[1];
                    self.path.x = st[0];
                    self.path.y = 0.0;
                    st.clear();
                }
                14 => {
                    st.clear();
                    self.path.close();
                    self.done = true;
                }
                21 => {
                    need(st, 2, "rmoveto")?;
                    let (dx, dy) = (st[0], st[1]);
                    st.clear();
                    self.rmove(dx, dy);
                }
                22 => {
                    need(st, 1, "hmoveto")?;
                    let dx = st[0];
                    st.clear();
                    self.rmove(dx, 0.0);
                }
                30 => {
                    need(st, 4, "vhcurveto")?;
                    self.path.rcurve([0.0, st[0], st[1], st[2], st[3], 0.0]);
                    st.clear();
                }
                31 => {
                    need(st, 4, "hvcurveto")?;
                    self.path.rcurve([st[0], 0.0, st[1], st[2], 0.0, st[3]]);
                    st.clear();
                }
                12 => {
                    let b2 = *code.get(i).ok_or_else(trunc)?;
                    i += 1;
                    match b2 {
                        // dotsection, vstem3, hstem3
                        0..=2 => {
                            self.path.stems(b2 == 1, if b2 == 1 { self.sbx } else { 0.0 }, false, if b2 == 0 { &[] } else { st });
                            st.clear();
                        }
                        6 => {
                            need(st, 5, "seac")?;
                            self.seac = Some([st[0], st[1], st[2], st[3], st[4]]);
                            st.clear();
                            self.path.close();
                            self.done = true;
                        }
                        7 => {
                            need(st, 4, "sbw")?;
                            self.sbx = st[0];
                            self.width = st[2];
                            self.path.x = st[0];
                            self.path.y = st[1];
                            st.clear();
                        }
                        12 => {
                            let (d, n) = (pop_operand(st)?, pop_operand(st)?);
                            st.push(if d != 0.0 { n / d } else { 0.0 });
                        }
                        16 => {
                            let which = pop_operand(st)?;
                            let n = pop_operand(st)?;
                            let n = if n < 0.0 { 0 } else { n as usize };
                            if n > st.len() {
                                return Err("charstring operand stack underflow".into());
                            }
                            // In pop order: the last argument first.
                            let args: Vec<f32> = (0..n).filter_map(|_| st.pop()).collect();
                            self.ps_stack.clear();
                            match which as i32 {
                                1 => {
                                    // The curves start at the point current now.
                                    self.path.start();
                                    self.flex = true;
                                    self.flex_points.clear();
                                }
                                2 => {
                                    if self.flex && self.flex_points.len() < 16 {
                                        self.flex_points.push((self.path.x, self.path.y));
                                    }
                                }
                                0 => {
                                    // End of flex: reference point, then two curves of three points.
                                    self.flex = false;
                                    if let [_, c1, c2, p3, c4, c5, p6] = self.flex_points[..] {
                                        self.path.curve_to(c1, c2, p3);
                                        self.path.curve_to(c4, c5, p6);
                                    }
                                    self.flex_points.clear();
                                    let y = args.first().copied().unwrap_or(self.path.y);
                                    let x = args.get(1).copied().unwrap_or(self.path.x);
                                    self.ps_stack.extend([y, x]);
                                }
                                // 3 is hint replacement (hands the subroutine number back);
                                // anything else passes its arguments through.
                                _ => self.ps_stack.extend(args),
                            }
                        }
                        17 => {
                            let v = self.ps_stack.pop().unwrap_or(0.0);
                            push_operand(st, v)?;
                        }
                        33 => {
                            need(st, 2, "setcurrentpoint")?;
                            self.path.x = st[0];
                            self.path.y = st[1];
                            st.clear();
                        }
                        op => return Err(format!("unsupported Type 1 charstring operator 12 {}", op)),
                    }
                }
                op => return Err(format!("unsupported Type 1 charstring operator {}", op)),
            }
        }
        Ok(())
    }
}

impl Type1Font {
    pub fn glyph_names(&self) -> impl Iterator<Item = &str> {
        self.charstrings.iter().map(|(n, _)| n.as_str())
    }

    /// Units per em from the font matrix (`0.001` -> 1000).
    pub fn units_per_em(&self) -> f32 {
        let a = self.font_matrix[0];
        if a > 0.0 {
            (1.0 / a).round().clamp(16.0, 16384.0)
        } else {
            1000.0
        }
    }

    fn glyph_into(&self, name: &str, path: &mut PathBuilder, depth: usize) -> Result<f32, String> {
        let code = self
            .charstrings
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, c)| c.as_slice())
            .ok_or_else(|| format!("no charstring for glyph `{}`", name))?;
        let (seac, sbx, width) = {
            let mut t1 = Type1Interp {
                font: self,
                path,
                stack: Vec::new(),
                ps_stack: Vec::new(),
                sbx: 0.0,
                width: 0.0,
                flex: false,
                flex_points: Vec::new(),
                steps: 0,
                done: false,
                seac: None,
            };
            t1.run(code, 0)?;
            (t1.seac, t1.sbx, t1.width)
        };
        path.close();
        if let Some([asb, adx, ady, bchar, achar]) = seac {
            if depth >= 2 {
                return Err("nested accented composite".into());
            }
            let std_name = |code: f32| STANDARD_ENCODING.get(code as usize).copied().unwrap_or(".notdef");
            let (ox, oy) = (path.ox, path.oy);
            self.glyph_into(std_name(bchar), path, depth + 1)?;
            path.ox = ox + sbx + adx - asb;
            path.oy = oy + ady;
            self.glyph_into(std_name(achar), path, depth + 1)?;
            path.ox = ox;
            path.oy = oy;
        }
        Ok(width)
    }

    /// Outline (accented composites resolved) and advance width of one glyph.
    pub fn glyph(&self, name: &str) -> Result<(Vec<Contour>, f32, Vec<Hint>), String> {
        let mut path = PathBuilder::default();
        let width = self.glyph_into(name, &mut path, 0).map_err(|e| format!("Type 1 glyph `{}`: {}", name, e))?;
        let hints = std::mem::take(&mut path.hints);
        Ok((path.finish(), width, hints))
    }
}

/// `/Weight` string <-> the numeric weight class.
const WEIGHT_NAMES: [(&str, f32); 14] = [
    ("thin", 100.0),
    ("extralight", 200.0),
    ("ultralight", 200.0),
    ("light", 300.0),
    ("regular", 400.0),
    ("roman", 400.0),
    ("normal", 400.0),
    ("book", 400.0),
    ("medium", 500.0),
    ("semibold", 600.0),
    ("demi", 600.0),
    ("extrabold", 800.0),
    ("bold", 700.0),
    ("black", 900.0),
];

fn weight_from_name(name: &str) -> f32 {
    let key: String = name.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphabetic()).collect();
    WEIGHT_NAMES
        .iter()
        .find(|(n, _)| key == *n)
        .or_else(|| WEIGHT_NAMES.iter().find(|(n, _)| key.contains(n)))
        .map(|(_, w)| *w)
        .unwrap_or(if key.contains("heavy") { 800.0 } else { 400.0 })
}

fn weight_to_name(weight: f32) -> &'static str {
    match weight.round() as i32 {
        i32::MIN..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "Semibold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        _ => "Black",
    }
}

/// Import a Type 1 font (`.pfb` or `.pfa` bytes) as a single-master project.
pub fn import_type1_bytes(data: &[u8]) -> Result<FontProject, String> {
    let font = parse_type1(data)?;
    let upm = font.units_per_em();

    let pick = |c: &[&String]| c.iter().find(|s| !s.trim().is_empty()).map(|s| s.trim().to_string());
    let family = pick(&[&font.family_name, &font.full_name, &font.font_name]).unwrap_or_else(|| "Imported Type 1".to_string());
    // Style: what the full name adds to the family name ("Nimbus Sans Bold" -> "Bold").
    let style = font
        .full_name
        .trim()
        .strip_prefix(family.as_str())
        .map(|s| s.trim_matches(|c: char| c == ' ' || c == '-').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Regular".to_string());

    // `.notdef` first, then the order of the file.
    let mut names: Vec<String> = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    if font.glyph_names().any(|n| n == ".notdef") {
        seen.insert(".notdef");
        names.push(".notdef".to_string());
    }
    for n in font.glyph_names() {
        if !n.is_empty() && seen.insert(n) {
            names.push(n.to_string());
        }
    }

    let mut glyphs: BTreeMap<String, Glyph> = BTreeMap::new();
    let mut used_unicodes: BTreeSet<u32> = BTreeSet::new();
    let (mut y_min, mut y_max) = (f32::MAX, f32::MIN);
    let mut height_of: BTreeMap<&str, (f32, f32)> = BTreeMap::new();
    for name in &names {
        let (contours, width, hints) = font.glyph(name)?;
        let unicode = unicode_for_ps_name(name).filter(|u| used_unicodes.insert(*u));
        let mut layer = GlyphLayer::new(style.clone(), width, vec![Element::outline("Type 1 Outlines", contours)]);
        layer.hints = hints;
        if let Some((_, y0, _, y1)) = layer.bounds() {
            y_min = y_min.min(y0);
            y_max = y_max.max(y1);
            if let Some(key) = ["H", "x", "d", "p"].into_iter().find(|k| k == name) {
                height_of.insert(key, (y0, y1));
            }
        }
        let mut g = Glyph::new(name.clone(), unicode);
        g.layers.insert(style.clone(), layer);
        glyphs.insert(name.clone(), g);
    }

    let (bbox_lo, bbox_hi) = match font.font_bbox {
        Some(b) if b[3] > b[1] => (b[1], b[3]),
        _ if y_max > y_min => (y_min, y_max),
        _ => (-0.2 * upm, 0.8 * upm),
    };
    let ascender = height_of.get("d").map(|h| h.1).unwrap_or_else(|| bbox_hi.min(0.8 * upm)).round();
    let descender = height_of.get("p").map(|h| h.0).unwrap_or_else(|| bbox_lo.max(-0.2 * upm)).round();
    let metrics = FontMetrics {
        upm,
        ascender,
        descender,
        cap_height: height_of.get("H").map(|h| h.1).unwrap_or(upm * 0.7).round(),
        x_height: height_of.get("x").map(|h| h.1).unwrap_or(upm * 0.5).round(),
        italic_angle: font.italic_angle,
        typo_ascender: ascender,
        typo_descender: descender,
        typo_line_gap: (upm * 1.2 - (ascender - descender)).max(0.0).round(),
        hhea_ascender: None,
        hhea_descender: None,
        hhea_line_gap: None,
        win_ascent: Some(bbox_hi.max(ascender).ceil()),
        win_descent: Some((-bbox_lo).max(-descender).ceil()),
    };

    let mut project = FontProject::new(family);
    project.font_guides.clear();
    project.designer.clear(); // only what the file says
    project.set_single_master(&style, weight_from_name(&font.weight), metrics);
    if !font.version.trim().is_empty() {
        project.version = crate::font_info::version_text(&font.version);
    }
    // The notice is the copyright, or the trademark beside one.
    let (copyright, trademark) = if font.copyright.is_empty() { (&font.notice, "") } else { (&font.copyright, &font.notice[..]) };
    project.info.set_name(0, copyright);
    project.info.set_name(7, trademark);
    project.info.fs_type = font.fs_type.filter(|v| (0.0..65536.0).contains(v)).map(|v| v as u16);
    let one = |i: usize| font.blues[i].first().copied().unwrap_or(0.0);
    let hinting = HintSettings::from_postscript(&font.blues[0], &font.blues[1], one(2), one(3));
    if !hinting.is_empty() {
        project.hinting.insert(style.clone(), hinting);
    }
    project.glyphs = glyphs;
    project.glyph_order = names;
    if let (Some(pos), Some(thick)) = (font.underline_position, font.underline_thickness) {
        project.underline = Some((pos, thick));
    }
    Ok(project)
}

/// Import a Type 1 font file (`.pfb` or `.pfa`).
pub fn import_type1(path: &Path) -> Result<FontProject, String> {
    import_type1_bytes(&std::fs::read(path).map_err(|e| e.to_string())?)
}

// =============================================================================
// 4. Type 1 writer
// =============================================================================

fn push_t1_int(buf: &mut Vec<u8>, v: i32) {
    if (-107..=107).contains(&v) {
        buf.push((v + 139) as u8);
    } else if (108..=1131).contains(&v) {
        let w = v - 108;
        buf.push((w / 256 + 247) as u8);
        buf.push((w % 256) as u8);
    } else if (-1131..=-108).contains(&v) {
        let w = -v - 108;
        buf.push((w / 256 + 251) as u8);
        buf.push((w % 256) as u8);
    } else {
        buf.push(255);
        buf.extend_from_slice(&v.to_be_bytes());
    }
}

/// Encode one (component-free) layer as a Type 1 charstring. Stems that overlap cannot both
/// be used here, so the first ones win.
fn encode_type1_charstring(layer: &GlyphLayer, stems: &(Vec<(i16, i16)>, Vec<(i16, i16)>)) -> Vec<u8> {
    let mut cs = Vec::new();
    let ops = layer_cubic_ops(layer);
    // Left side bearing point: the outline's xMin, or 0 for an empty glyph.
    let sbx = if ops.is_empty() { 0 } else { layer.bounds().map(|b| b.0.round() as i32).unwrap_or(0) };
    push_t1_int(&mut cs, sbx);
    push_t1_int(&mut cs, layer.advance_width.round() as i32);
    cs.push(13); // hsbw
    for (list, op, from) in [(&stems.0, 1u8, 0), (&stems.1, 3, sbx)] {
        for (s, _) in list.iter().zip(crate::hints::compatible(list, |_| true)).filter(|(_, on)| *on) {
            push_t1_int(&mut cs, s.0 as i32 - from);
            push_t1_int(&mut cs, s.1 as i32);
            cs.push(op); // hstem, vstem
        }
    }
    let mut first = true;
    for op in ops {
        match op {
            CubicOp::Move(dx, dy) => {
                // The walker starts at the origin; the charstring starts at (sbx, 0).
                let dx = if first { dx - sbx } else { dx };
                if !first {
                    cs.push(9); // closepath
                }
                first = false;
                if dy == 0 {
                    push_t1_int(&mut cs, dx);
                    cs.push(22); // hmoveto
                } else if dx == 0 {
                    push_t1_int(&mut cs, dy);
                    cs.push(4); // vmoveto
                } else {
                    push_t1_int(&mut cs, dx);
                    push_t1_int(&mut cs, dy);
                    cs.push(21); // rmoveto
                }
            }
            CubicOp::Line(dx, dy) => {
                if dy == 0 {
                    push_t1_int(&mut cs, dx);
                    cs.push(6); // hlineto
                } else if dx == 0 {
                    push_t1_int(&mut cs, dy);
                    cs.push(7); // vlineto
                } else {
                    push_t1_int(&mut cs, dx);
                    push_t1_int(&mut cs, dy);
                    cs.push(5); // rlineto
                }
            }
            CubicOp::Curve(d) => {
                for v in d {
                    push_t1_int(&mut cs, v);
                }
                cs.push(8); // rrcurveto
            }
        }
    }
    if !first {
        cs.push(9); // closepath
    }
    cs.push(14); // endchar
    cs
}

/// Number in PostScript syntax, without a trailing `.0`.
fn ps_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e9 {
        format!("{}", v as i64)
    } else {
        let s = format!("{:.12}", v);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Text inside a PostScript `(string)`.
fn ps_string(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

/// A valid PostScript name made from `s`.
fn ps_name(s: &str) -> String {
    let out: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c.is_ascii_graphic() && !is_ps_delim(c as u8) { c } else { '_' })
        .collect();
    if out.is_empty() {
        "Untitled".to_string()
    } else {
        out
    }
}

/// Compile one master as a Type 1 font: `.pfa` text when `ascii`, else `.pfb` segments.
///
/// Outlines are written as cubic charstrings with stem hints (quadratic curves are degree-elevated,
/// components are flattened). A glyph whose name does not already stand for its Unicode value
/// is written as `uniXXXX` / `uXXXXX`, since glyph names are the only place Type 1 keeps it.
pub fn compile_type1(project: &FontProject, master: &str, ascii: bool) -> Result<Vec<u8>, String> {
    let project = &*crate::glyph_meta::exported(project);
    let renamed = crate::glyph_meta::export_names(project);
    let master_def = project
        .masters
        .iter()
        .find(|m| m.name == master)
        .or_else(|| project.masters.first())
        .ok_or("the project has no master")?;
    let master = master_def.name.as_str();
    let metrics = &master_def.metrics;
    let upm = if metrics.upm > 0.0 { metrics.upm } else { 1000.0 };
    let settled = crate::outline_export::settle(project, &crate::outline_export::Target { clockwise: false, master: Some(master) }).0;
    let drawn = &*settled;

    // Glyph names and charstrings: `.notdef` first.
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut layers: Vec<(String, GlyphLayer, Vec<u32>)> = Vec::new();
    let mut bbox: Option<(f32, f32, f32, f32)> = None;
    let mut add = |name: String, unicodes: Vec<u32>, layer: GlyphLayer, layers: &mut Vec<(String, GlyphLayer, Vec<u32>)>| {
        if let Some(b) = layer.bounds() {
            bbox = Some(match bbox {
                None => b,
                Some(a) => (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)),
            });
        }
        layers.push((name, layer, unicodes));
    };
    used.insert(".notdef".to_string());
    match drawn.glyphs.get(".notdef").and_then(|g| g.layers.get(master).or_else(|| g.layers.values().next())) {
        Some(layer) => {
            let flat = crate::ttf_compiler::flatten_layer_components(drawn, layer, master);
            add(".notdef".to_string(), Vec::new(), flat, &mut layers);
        }
        None => {
            let k = upm / 1000.0;
            // PostScript direction: outer contour counter-clockwise, inner clockwise.
            let frame = vec![
                Contour::new(
                    [(60.0, 0.0), (540.0, 0.0), (540.0, 700.0), (60.0, 700.0)]
                        .iter()
                        .map(|&(x, y)| Node::on(x * k, y * k, NodeKind::Corner))
                        .collect(),
                    true,
                ),
                Contour::rect(110.0 * k, 50.0 * k, 490.0 * k, 650.0 * k),
            ];
            let layer = GlyphLayer::new(master, (600.0 * k).round(), vec![Element::outline(".notdef", frame)]);
            add(".notdef".to_string(), Vec::new(), layer, &mut layers);
        }
    }
    for (name, g) in drawn.ordered_glyphs() {
        if name == ".notdef" {
            continue;
        }
        let Some(layer) = g.layers.get(master).or_else(|| g.layers.values().next()) else {
            continue;
        };
        let mut out_name = ps_name(renamed.get(name).unwrap_or(name));
        if let Some(u) = g.unicode.filter(|_| !renamed.contains_key(name)) {
            if unicode_for_ps_name(&out_name) != Some(u) {
                let uni = if u > 0xFFFF { format!("u{:05X}", u) } else { format!("uni{:04X}", u) };
                if !used.contains(&uni) && !project.glyphs.contains_key(&uni) {
                    out_name = uni;
                }
            }
        }
        while !used.insert(out_name.clone()) {
            out_name.push_str(".alt");
        }
        let flat = crate::ttf_compiler::flatten_layer_components(drawn, layer, master);
        add(out_name, g.all_unicodes(), flat, &mut layers);
    }
    let outlines: Vec<_> = layers.iter().map(|(_, l, u)| crate::hints::outline(project, u.clone(), l, master, upm)).collect();
    let hints = crate::hints::measure(project, master, &outlines);
    let stems: Vec<_> = outlines.iter().map(|o| crate::hints::stems(o, &hints)).collect();
    let chars: Vec<(String, Vec<u8>)> = layers.iter().zip(&stems).map(|((n, l, _), s)| (n.clone(), encode_type1_charstring(l, s))).collect();

    let family = if project.family_name.trim().is_empty() { "Untitled" } else { project.family_name.trim() };
    let font_name = ps_name(&format!("{}-{}", family.replace(' ', ""), master.replace(' ', "")));
    let weight = master_def.location.get("wght").copied().unwrap_or(400.0);
    let b = bbox.unwrap_or((0.0, 0.0, 0.0, 0.0));
    let (ul_pos, ul_thick) = project.underline.unwrap_or((-0.1 * upm, 0.05 * upm));
    let version = if project.version.trim().is_empty() { "1.000" } else { project.version.trim() };

    let mut clear = String::new();
    clear.push_str(&format!("%!PS-AdobeFont-1.0: {} {}\n", font_name, ps_string(version)));
    clear.push_str("%%Creator: GlyphForge\n");
    clear.push_str("11 dict begin\n");
    clear.push_str("/FontInfo 14 dict dup begin\n");
    clear.push_str(&format!("/version ({}) readonly def\n", ps_string(version)));
    let name = |id: u16| project.info.names.get(&id);
    for (key, text) in [("Copyright", name(0)), ("Notice", name(7))] {
        if let Some(t) = text {
            clear.push_str(&format!("/{} ({}) readonly def\n", key, ps_string(t)));
        }
    }
    if let Some(v) = project.info.fs_type {
        clear.push_str(&format!("/FSType {} def\n", v));
    }
    clear.push_str(&format!("/FullName ({} {}) readonly def\n", ps_string(family), ps_string(master)));
    clear.push_str(&format!("/FamilyName ({}) readonly def\n", ps_string(family)));
    clear.push_str(&format!("/Weight ({}) readonly def\n", weight_to_name(weight)));
    clear.push_str(&format!("/ItalicAngle {} def\n", ps_number(metrics.italic_angle as f64)));
    clear.push_str("/isFixedPitch false def\n");
    clear.push_str(&format!("/UnderlinePosition {} def\n", ps_number(ul_pos.round() as f64)));
    clear.push_str(&format!("/UnderlineThickness {} def\n", ps_number(ul_thick.round() as f64)));
    clear.push_str("end readonly def\n");
    clear.push_str(&format!("/FontName /{} def\n", font_name));
    clear.push_str("/Encoding StandardEncoding def\n");
    clear.push_str("/PaintType 0 def\n");
    clear.push_str("/FontType 1 def\n");
    let scale = ps_number(1.0 / upm as f64);
    clear.push_str(&format!("/FontMatrix [{} 0 0 {} 0 0] readonly def\n", scale, scale));
    clear.push_str(&format!(
        "/FontBBox {{{} {} {} {}}} readonly def\n",
        ps_number(b.0.floor() as f64),
        ps_number(b.1.floor() as f64),
        ps_number(b.2.ceil() as f64),
        ps_number(b.3.ceil() as f64)
    ));
    clear.push_str("currentdict end\n");
    clear.push_str("currentfile eexec\n");

    // Private dictionary and charstrings, later eexec-encrypted.
    let len_iv = 4usize;
    let protect = |plain: &[u8]| -> Vec<u8> {
        let mut padded = vec![0u8; len_iv];
        padded.extend_from_slice(plain);
        type1_encrypt(&padded, CHARSTRING_KEY)
    };
    let mut private: Vec<u8> = Vec::new();
    private.extend_from_slice(
        concat!(
            "dup /Private 16 dict dup begin\n",
            "/RD {string currentfile exch readstring pop} executeonly def\n",
            "/ND {noaccess def} executeonly def\n",
            "/NP {noaccess put} executeonly def\n",
            "/MinFeature {16 16} def\n",
            "/password 5839 def\n",
            "/lenIV 4 def\n",
        )
        .as_bytes(),
    );
    let (blues, other) = hints.postscript_blues();
    let list = |v: &[i16]| v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
    private.extend_from_slice(format!("/BlueValues [{}] def\n", list(&blues)).as_bytes());
    if !other.is_empty() {
        private.extend_from_slice(format!("/OtherBlues [{}] def\n", list(&other)).as_bytes());
    }
    private.extend_from_slice(format!("/BlueScale {:.6} def\n", crate::otf_cff::blue_scale(&blues, &other, upm)).as_bytes());
    private.extend_from_slice(format!("/StdHW [{}] def\n/StdVW [{}] def\n", hints.std_stem, crate::otf_cff::std_vertical(&stems, &hints)).as_bytes());
    // The four standard subroutines (flex and hint replacement entry points), unused here
    // but expected by many interpreters.
    let subrs: [&[u8]; 4] = [
        &[142, 139, 12, 16, 12, 17, 12, 17, 12, 33, 11], // 3 0 callothersubr pop pop setcurrentpoint return
        &[139, 140, 12, 16, 11],                         // 0 1 callothersubr return
        &[139, 141, 12, 16, 11],                         // 0 2 callothersubr return
        &[11],                                           // return
    ];
    private.extend_from_slice(format!("/Subrs {} array\n", subrs.len()).as_bytes());
    for (i, s) in subrs.iter().enumerate() {
        let enc = protect(s);
        private.extend_from_slice(format!("dup {} {} RD ", i, enc.len()).as_bytes());
        private.extend_from_slice(&enc);
        private.extend_from_slice(b" NP\n");
    }
    private.extend_from_slice(b"ND\n");
    private.extend_from_slice(format!("2 index /CharStrings {} dict dup begin\n", chars.len()).as_bytes());
    for (name, cs) in &chars {
        let enc = protect(cs);
        private.extend_from_slice(format!("/{} {} RD ", name, enc.len()).as_bytes());
        private.extend_from_slice(&enc);
        private.extend_from_slice(b" ND\n");
    }
    private.extend_from_slice(b"end\nend\nreadonly put\nnoaccess put\ndup /FontName get exch definefont pop\nmark currentfile closefile\n");

    // The four lead bytes are free: pick ones whose ciphertext cannot be taken for hex or
    // start with white space, as the format requires.
    let mut cipher = Vec::new();
    for lead in 0u8..=255 {
        let mut plain = vec![lead, 0x47, 0x46, 0x31];
        plain.extend_from_slice(&private);
        cipher = type1_encrypt(&plain, EEXEC_KEY);
        if !is_ps_space(cipher[0]) && !cipher[..4].iter().all(|b| b.is_ascii_hexdigit()) {
            break;
        }
    }

    let mut trailer = String::new();
    for _ in 0..8 {
        trailer.push_str(&"0".repeat(64));
        trailer.push('\n');
    }
    trailer.push_str("cleartomark\n");

    let mut out: Vec<u8> = Vec::new();
    if ascii {
        out.extend_from_slice(clear.as_bytes());
        for line in cipher.chunks(32) {
            for b in line {
                out.extend_from_slice(format!("{:02x}", b).as_bytes());
            }
            out.push(b'\n');
        }
        out.extend_from_slice(trailer.as_bytes());
    } else {
        for (kind, seg) in [(1u8, clear.as_bytes()), (2, cipher.as_slice()), (1, trailer.as_bytes())] {
            out.extend_from_slice(&[0x80, kind]);
            out.extend_from_slice(&(seg.len() as u32).to_le_bytes());
            out.extend_from_slice(seg);
        }
        out.extend_from_slice(&[0x80, 3]);
    }
    Ok(out)
}

/// Write one master as a Type 1 font: ASCII `.pfa` when the path ends in `.pfa`, binary
/// `.pfb` otherwise. Returns the number of bytes written.
pub fn export_type1(project: &FontProject, master: &str, path: &Path) -> Result<usize, String> {
    let ascii = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pfa"));
    let bytes = compile_type1(project, master, ascii)?;
    crate::export::write_file(path, &bytes)
}

// =============================================================================
// 5. Standard tables
// =============================================================================

/// The 391 CFF standard strings (SID 0..=390).
const CFF_STANDARD_STRINGS: [&str; 391] = [
    ".notdef", "space", "exclam", "quotedbl", "numbersign", "dollar", "percent", "ampersand",
    "quoteright", "parenleft", "parenright", "asterisk", "plus", "comma", "hyphen", "period",
    "slash", "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    "colon", "semicolon", "less", "equal", "greater", "question", "at", "A", "B", "C", "D", "E",
    "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X",
    "Y", "Z", "bracketleft", "backslash", "bracketright", "asciicircum", "underscore", "quoteleft",
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z", "braceleft", "bar", "braceright", "asciitilde", "exclamdown",
    "cent", "sterling", "fraction", "yen", "florin", "section", "currency", "quotesingle",
    "quotedblleft", "guillemotleft", "guilsinglleft", "guilsinglright", "fi", "fl", "endash",
    "dagger", "daggerdbl", "periodcentered", "paragraph", "bullet", "quotesinglbase",
    "quotedblbase", "quotedblright", "guillemotright", "ellipsis", "perthousand", "questiondown",
    "grave", "acute", "circumflex", "tilde", "macron", "breve", "dotaccent", "dieresis", "ring",
    "cedilla", "hungarumlaut", "ogonek", "caron", "emdash", "AE", "ordfeminine", "Lslash", "Oslash",
    "OE", "ordmasculine", "ae", "dotlessi", "lslash", "oslash", "oe", "germandbls", "onesuperior",
    "logicalnot", "mu", "trademark", "Eth", "onehalf", "plusminus", "Thorn", "onequarter", "divide",
    "brokenbar", "degree", "thorn", "threequarters", "twosuperior", "registered", "minus", "eth",
    "multiply", "threesuperior", "copyright", "Aacute", "Acircumflex", "Adieresis", "Agrave",
    "Aring", "Atilde", "Ccedilla", "Eacute", "Ecircumflex", "Edieresis", "Egrave", "Iacute",
    "Icircumflex", "Idieresis", "Igrave", "Ntilde", "Oacute", "Ocircumflex", "Odieresis", "Ograve",
    "Otilde", "Scaron", "Uacute", "Ucircumflex", "Udieresis", "Ugrave", "Yacute", "Ydieresis",
    "Zcaron", "aacute", "acircumflex", "adieresis", "agrave", "aring", "atilde", "ccedilla",
    "eacute", "ecircumflex", "edieresis", "egrave", "iacute", "icircumflex", "idieresis", "igrave",
    "ntilde", "oacute", "ocircumflex", "odieresis", "ograve", "otilde", "scaron", "uacute",
    "ucircumflex", "udieresis", "ugrave", "yacute", "ydieresis", "zcaron", "exclamsmall",
    "Hungarumlautsmall", "dollaroldstyle", "dollarsuperior", "ampersandsmall", "Acutesmall",
    "parenleftsuperior", "parenrightsuperior", "twodotenleader", "onedotenleader", "zerooldstyle",
    "oneoldstyle", "twooldstyle", "threeoldstyle", "fouroldstyle", "fiveoldstyle", "sixoldstyle",
    "sevenoldstyle", "eightoldstyle", "nineoldstyle", "commasuperior", "threequartersemdash",
    "periodsuperior", "questionsmall", "asuperior", "bsuperior", "centsuperior", "dsuperior",
    "esuperior", "isuperior", "lsuperior", "msuperior", "nsuperior", "osuperior", "rsuperior",
    "ssuperior", "tsuperior", "ff", "ffi", "ffl", "parenleftinferior", "parenrightinferior",
    "Circumflexsmall", "hyphensuperior", "Gravesmall", "Asmall", "Bsmall", "Csmall", "Dsmall",
    "Esmall", "Fsmall", "Gsmall", "Hsmall", "Ismall", "Jsmall", "Ksmall", "Lsmall", "Msmall",
    "Nsmall", "Osmall", "Psmall", "Qsmall", "Rsmall", "Ssmall", "Tsmall", "Usmall", "Vsmall",
    "Wsmall", "Xsmall", "Ysmall", "Zsmall", "colonmonetary", "onefitted", "rupiah", "Tildesmall",
    "exclamdownsmall", "centoldstyle", "Lslashsmall", "Scaronsmall", "Zcaronsmall", "Dieresissmall",
    "Brevesmall", "Caronsmall", "Dotaccentsmall", "Macronsmall", "figuredash", "hypheninferior",
    "Ogoneksmall", "Ringsmall", "Cedillasmall", "questiondownsmall", "oneeighth", "threeeighths",
    "fiveeighths", "seveneighths", "onethird", "twothirds", "zerosuperior", "foursuperior",
    "fivesuperior", "sixsuperior", "sevensuperior", "eightsuperior", "ninesuperior", "zeroinferior",
    "oneinferior", "twoinferior", "threeinferior", "fourinferior", "fiveinferior", "sixinferior",
    "seveninferior", "eightinferior", "nineinferior", "centinferior", "dollarinferior",
    "periodinferior", "commainferior", "Agravesmall", "Aacutesmall", "Acircumflexsmall",
    "Atildesmall", "Adieresissmall", "Aringsmall", "AEsmall", "Ccedillasmall", "Egravesmall",
    "Eacutesmall", "Ecircumflexsmall", "Edieresissmall", "Igravesmall", "Iacutesmall",
    "Icircumflexsmall", "Idieresissmall", "Ethsmall", "Ntildesmall", "Ogravesmall", "Oacutesmall",
    "Ocircumflexsmall", "Otildesmall", "Odieresissmall", "OEsmall", "Oslashsmall", "Ugravesmall",
    "Uacutesmall", "Ucircumflexsmall", "Udieresissmall", "Yacutesmall", "Thornsmall",
    "Ydieresissmall", "001.000", "001.001", "001.002", "001.003", "Black", "Bold", "Book", "Light",
    "Medium", "Regular", "Roman", "Semibold",
];

/// Adobe StandardEncoding: character code -> glyph name (`.notdef` when unassigned).
pub(crate) const STANDARD_ENCODING: [&str; 256] = [
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", "space",
    "exclam", "quotedbl", "numbersign", "dollar", "percent", "ampersand", "quoteright", "parenleft",
    "parenright", "asterisk", "plus", "comma", "hyphen", "period", "slash", "zero", "one", "two",
    "three", "four", "five", "six", "seven", "eight", "nine", "colon", "semicolon", "less", "equal",
    "greater", "question", "at", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M",
    "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "bracketleft", "backslash",
    "bracketright", "asciicircum", "underscore", "quoteleft", "a", "b", "c", "d", "e", "f", "g",
    "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z",
    "braceleft", "bar", "braceright", "asciitilde", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", "exclamdown", "cent",
    "sterling", "fraction", "yen", "florin", "section", "currency", "quotesingle", "quotedblleft",
    "guillemotleft", "guilsinglleft", "guilsinglright", "fi", "fl", ".notdef", "endash", "dagger",
    "daggerdbl", "periodcentered", ".notdef", "paragraph", "bullet", "quotesinglbase",
    "quotedblbase", "quotedblright", "guillemotright", "ellipsis", "perthousand", ".notdef",
    "questiondown", ".notdef", "grave", "acute", "circumflex", "tilde", "macron", "breve",
    "dotaccent", "dieresis", ".notdef", "ring", "cedilla", ".notdef", "hungarumlaut", "ogonek",
    "caron", "emdash", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef",
    ".notdef", "AE", ".notdef", "ordfeminine", ".notdef", ".notdef", ".notdef", ".notdef", "Lslash",
    "Oslash", "OE", "ordmasculine", ".notdef", ".notdef", ".notdef", ".notdef", ".notdef", "ae",
    ".notdef", ".notdef", ".notdef", "dotlessi", ".notdef", ".notdef", "lslash", "oslash", "oe",
    "germandbls", ".notdef", ".notdef", ".notdef", ".notdef",
];


/// The Adobe Glyph List (glyph name -> Unicode, single code points only), sorted by name.
const AGL_NAMES: [(&str, u32); 4200] = [
    ("A", 0x0041), ("AE", 0x00C6), ("AEacute", 0x01FC), ("AEmacron", 0x01E2), ("AEsmall", 0xF7E6),
    ("Aacute", 0x00C1), ("Aacutesmall", 0xF7E1), ("Abreve", 0x0102), ("Abreveacute", 0x1EAE),
    ("Abrevecyrillic", 0x04D0), ("Abrevedotbelow", 0x1EB6), ("Abrevegrave", 0x1EB0),
    ("Abrevehookabove", 0x1EB2), ("Abrevetilde", 0x1EB4), ("Acaron", 0x01CD), ("Acircle", 0x24B6),
    ("Acircumflex", 0x00C2), ("Acircumflexacute", 0x1EA4), ("Acircumflexdotbelow", 0x1EAC),
    ("Acircumflexgrave", 0x1EA6), ("Acircumflexhookabove", 0x1EA8), ("Acircumflexsmall", 0xF7E2),
    ("Acircumflextilde", 0x1EAA), ("Acute", 0xF6C9), ("Acutesmall", 0xF7B4), ("Acyrillic", 0x0410),
    ("Adblgrave", 0x0200), ("Adieresis", 0x00C4), ("Adieresiscyrillic", 0x04D2),
    ("Adieresismacron", 0x01DE), ("Adieresissmall", 0xF7E4), ("Adotbelow", 0x1EA0),
    ("Adotmacron", 0x01E0), ("Agrave", 0x00C0), ("Agravesmall", 0xF7E0), ("Ahookabove", 0x1EA2),
    ("Aiecyrillic", 0x04D4), ("Ainvertedbreve", 0x0202), ("Alpha", 0x0391), ("Alphatonos", 0x0386),
    ("Amacron", 0x0100), ("Amonospace", 0xFF21), ("Aogonek", 0x0104), ("Aring", 0x00C5),
    ("Aringacute", 0x01FA), ("Aringbelow", 0x1E00), ("Aringsmall", 0xF7E5), ("Asmall", 0xF761),
    ("Atilde", 0x00C3), ("Atildesmall", 0xF7E3), ("Aybarmenian", 0x0531), ("B", 0x0042),
    ("Bcircle", 0x24B7), ("Bdotaccent", 0x1E02), ("Bdotbelow", 0x1E04), ("Becyrillic", 0x0411),
    ("Benarmenian", 0x0532), ("Beta", 0x0392), ("Bhook", 0x0181), ("Blinebelow", 0x1E06),
    ("Bmonospace", 0xFF22), ("Brevesmall", 0xF6F4), ("Bsmall", 0xF762), ("Btopbar", 0x0182),
    ("C", 0x0043), ("Caarmenian", 0x053E), ("Cacute", 0x0106), ("Caron", 0xF6CA),
    ("Caronsmall", 0xF6F5), ("Ccaron", 0x010C), ("Ccedilla", 0x00C7), ("Ccedillaacute", 0x1E08),
    ("Ccedillasmall", 0xF7E7), ("Ccircle", 0x24B8), ("Ccircumflex", 0x0108), ("Cdot", 0x010A),
    ("Cdotaccent", 0x010A), ("Cedillasmall", 0xF7B8), ("Chaarmenian", 0x0549),
    ("Cheabkhasiancyrillic", 0x04BC), ("Checyrillic", 0x0427),
    ("Chedescenderabkhasiancyrillic", 0x04BE), ("Chedescendercyrillic", 0x04B6),
    ("Chedieresiscyrillic", 0x04F4), ("Cheharmenian", 0x0543), ("Chekhakassiancyrillic", 0x04CB),
    ("Cheverticalstrokecyrillic", 0x04B8), ("Chi", 0x03A7), ("Chook", 0x0187),
    ("Circumflexsmall", 0xF6F6), ("Cmonospace", 0xFF23), ("Coarmenian", 0x0551), ("Csmall", 0xF763),
    ("D", 0x0044), ("DZ", 0x01F1), ("DZcaron", 0x01C4), ("Daarmenian", 0x0534),
    ("Dafrican", 0x0189), ("Dcaron", 0x010E), ("Dcedilla", 0x1E10), ("Dcircle", 0x24B9),
    ("Dcircumflexbelow", 0x1E12), ("Dcroat", 0x0110), ("Ddotaccent", 0x1E0A), ("Ddotbelow", 0x1E0C),
    ("Decyrillic", 0x0414), ("Deicoptic", 0x03EE), ("Delta", 0x2206), ("Deltagreek", 0x0394),
    ("Dhook", 0x018A), ("Dieresis", 0xF6CB), ("DieresisAcute", 0xF6CC), ("DieresisGrave", 0xF6CD),
    ("Dieresissmall", 0xF7A8), ("Digammagreek", 0x03DC), ("Djecyrillic", 0x0402),
    ("Dlinebelow", 0x1E0E), ("Dmonospace", 0xFF24), ("Dotaccentsmall", 0xF6F7), ("Dslash", 0x0110),
    ("Dsmall", 0xF764), ("Dtopbar", 0x018B), ("Dz", 0x01F2), ("Dzcaron", 0x01C5),
    ("Dzeabkhasiancyrillic", 0x04E0), ("Dzecyrillic", 0x0405), ("Dzhecyrillic", 0x040F),
    ("E", 0x0045), ("Eacute", 0x00C9), ("Eacutesmall", 0xF7E9), ("Ebreve", 0x0114),
    ("Ecaron", 0x011A), ("Ecedillabreve", 0x1E1C), ("Echarmenian", 0x0535), ("Ecircle", 0x24BA),
    ("Ecircumflex", 0x00CA), ("Ecircumflexacute", 0x1EBE), ("Ecircumflexbelow", 0x1E18),
    ("Ecircumflexdotbelow", 0x1EC6), ("Ecircumflexgrave", 0x1EC0), ("Ecircumflexhookabove", 0x1EC2),
    ("Ecircumflexsmall", 0xF7EA), ("Ecircumflextilde", 0x1EC4), ("Ecyrillic", 0x0404),
    ("Edblgrave", 0x0204), ("Edieresis", 0x00CB), ("Edieresissmall", 0xF7EB), ("Edot", 0x0116),
    ("Edotaccent", 0x0116), ("Edotbelow", 0x1EB8), ("Efcyrillic", 0x0424), ("Egrave", 0x00C8),
    ("Egravesmall", 0xF7E8), ("Eharmenian", 0x0537), ("Ehookabove", 0x1EBA), ("Eightroman", 0x2167),
    ("Einvertedbreve", 0x0206), ("Eiotifiedcyrillic", 0x0464), ("Elcyrillic", 0x041B),
    ("Elevenroman", 0x216A), ("Emacron", 0x0112), ("Emacronacute", 0x1E16),
    ("Emacrongrave", 0x1E14), ("Emcyrillic", 0x041C), ("Emonospace", 0xFF25),
    ("Encyrillic", 0x041D), ("Endescendercyrillic", 0x04A2), ("Eng", 0x014A),
    ("Enghecyrillic", 0x04A4), ("Enhookcyrillic", 0x04C7), ("Eogonek", 0x0118), ("Eopen", 0x0190),
    ("Epsilon", 0x0395), ("Epsilontonos", 0x0388), ("Ercyrillic", 0x0420), ("Ereversed", 0x018E),
    ("Ereversedcyrillic", 0x042D), ("Escyrillic", 0x0421), ("Esdescendercyrillic", 0x04AA),
    ("Esh", 0x01A9), ("Esmall", 0xF765), ("Eta", 0x0397), ("Etarmenian", 0x0538),
    ("Etatonos", 0x0389), ("Eth", 0x00D0), ("Ethsmall", 0xF7F0), ("Etilde", 0x1EBC),
    ("Etildebelow", 0x1E1A), ("Euro", 0x20AC), ("Ezh", 0x01B7), ("Ezhcaron", 0x01EE),
    ("Ezhreversed", 0x01B8), ("F", 0x0046), ("Fcircle", 0x24BB), ("Fdotaccent", 0x1E1E),
    ("Feharmenian", 0x0556), ("Feicoptic", 0x03E4), ("Fhook", 0x0191), ("Fitacyrillic", 0x0472),
    ("Fiveroman", 0x2164), ("Fmonospace", 0xFF26), ("Fourroman", 0x2163), ("Fsmall", 0xF766),
    ("G", 0x0047), ("GBsquare", 0x3387), ("Gacute", 0x01F4), ("Gamma", 0x0393),
    ("Gammaafrican", 0x0194), ("Gangiacoptic", 0x03EA), ("Gbreve", 0x011E), ("Gcaron", 0x01E6),
    ("Gcedilla", 0x0122), ("Gcircle", 0x24BC), ("Gcircumflex", 0x011C), ("Gcommaaccent", 0x0122),
    ("Gdot", 0x0120), ("Gdotaccent", 0x0120), ("Gecyrillic", 0x0413), ("Ghadarmenian", 0x0542),
    ("Ghemiddlehookcyrillic", 0x0494), ("Ghestrokecyrillic", 0x0492), ("Gheupturncyrillic", 0x0490),
    ("Ghook", 0x0193), ("Gimarmenian", 0x0533), ("Gjecyrillic", 0x0403), ("Gmacron", 0x1E20),
    ("Gmonospace", 0xFF27), ("Grave", 0xF6CE), ("Gravesmall", 0xF760), ("Gsmall", 0xF767),
    ("Gsmallhook", 0x029B), ("Gstroke", 0x01E4), ("H", 0x0048), ("H18533", 0x25CF),
    ("H18543", 0x25AA), ("H18551", 0x25AB), ("H22073", 0x25A1), ("HPsquare", 0x33CB),
    ("Haabkhasiancyrillic", 0x04A8), ("Hadescendercyrillic", 0x04B2), ("Hardsigncyrillic", 0x042A),
    ("Hbar", 0x0126), ("Hbrevebelow", 0x1E2A), ("Hcedilla", 0x1E28), ("Hcircle", 0x24BD),
    ("Hcircumflex", 0x0124), ("Hdieresis", 0x1E26), ("Hdotaccent", 0x1E22), ("Hdotbelow", 0x1E24),
    ("Hmonospace", 0xFF28), ("Hoarmenian", 0x0540), ("Horicoptic", 0x03E8), ("Hsmall", 0xF768),
    ("Hungarumlaut", 0xF6CF), ("Hungarumlautsmall", 0xF6F8), ("Hzsquare", 0x3390), ("I", 0x0049),
    ("IAcyrillic", 0x042F), ("IJ", 0x0132), ("IUcyrillic", 0x042E), ("Iacute", 0x00CD),
    ("Iacutesmall", 0xF7ED), ("Ibreve", 0x012C), ("Icaron", 0x01CF), ("Icircle", 0x24BE),
    ("Icircumflex", 0x00CE), ("Icircumflexsmall", 0xF7EE), ("Icyrillic", 0x0406),
    ("Idblgrave", 0x0208), ("Idieresis", 0x00CF), ("Idieresisacute", 0x1E2E),
    ("Idieresiscyrillic", 0x04E4), ("Idieresissmall", 0xF7EF), ("Idot", 0x0130),
    ("Idotaccent", 0x0130), ("Idotbelow", 0x1ECA), ("Iebrevecyrillic", 0x04D6),
    ("Iecyrillic", 0x0415), ("Ifraktur", 0x2111), ("Igrave", 0x00CC), ("Igravesmall", 0xF7EC),
    ("Ihookabove", 0x1EC8), ("Iicyrillic", 0x0418), ("Iinvertedbreve", 0x020A),
    ("Iishortcyrillic", 0x0419), ("Imacron", 0x012A), ("Imacroncyrillic", 0x04E2),
    ("Imonospace", 0xFF29), ("Iniarmenian", 0x053B), ("Iocyrillic", 0x0401), ("Iogonek", 0x012E),
    ("Iota", 0x0399), ("Iotaafrican", 0x0196), ("Iotadieresis", 0x03AA), ("Iotatonos", 0x038A),
    ("Ismall", 0xF769), ("Istroke", 0x0197), ("Itilde", 0x0128), ("Itildebelow", 0x1E2C),
    ("Izhitsacyrillic", 0x0474), ("Izhitsadblgravecyrillic", 0x0476), ("J", 0x004A),
    ("Jaarmenian", 0x0541), ("Jcircle", 0x24BF), ("Jcircumflex", 0x0134), ("Jecyrillic", 0x0408),
    ("Jheharmenian", 0x054B), ("Jmonospace", 0xFF2A), ("Jsmall", 0xF76A), ("K", 0x004B),
    ("KBsquare", 0x3385), ("KKsquare", 0x33CD), ("Kabashkircyrillic", 0x04A0), ("Kacute", 0x1E30),
    ("Kacyrillic", 0x041A), ("Kadescendercyrillic", 0x049A), ("Kahookcyrillic", 0x04C3),
    ("Kappa", 0x039A), ("Kastrokecyrillic", 0x049E), ("Kaverticalstrokecyrillic", 0x049C),
    ("Kcaron", 0x01E8), ("Kcedilla", 0x0136), ("Kcircle", 0x24C0), ("Kcommaaccent", 0x0136),
    ("Kdotbelow", 0x1E32), ("Keharmenian", 0x0554), ("Kenarmenian", 0x053F),
    ("Khacyrillic", 0x0425), ("Kheicoptic", 0x03E6), ("Khook", 0x0198), ("Kjecyrillic", 0x040C),
    ("Klinebelow", 0x1E34), ("Kmonospace", 0xFF2B), ("Koppacyrillic", 0x0480),
    ("Koppagreek", 0x03DE), ("Ksicyrillic", 0x046E), ("Ksmall", 0xF76B), ("L", 0x004C),
    ("LJ", 0x01C7), ("LL", 0xF6BF), ("Lacute", 0x0139), ("Lambda", 0x039B), ("Lcaron", 0x013D),
    ("Lcedilla", 0x013B), ("Lcircle", 0x24C1), ("Lcircumflexbelow", 0x1E3C),
    ("Lcommaaccent", 0x013B), ("Ldot", 0x013F), ("Ldotaccent", 0x013F), ("Ldotbelow", 0x1E36),
    ("Ldotbelowmacron", 0x1E38), ("Liwnarmenian", 0x053C), ("Lj", 0x01C8), ("Ljecyrillic", 0x0409),
    ("Llinebelow", 0x1E3A), ("Lmonospace", 0xFF2C), ("Lslash", 0x0141), ("Lslashsmall", 0xF6F9),
    ("Lsmall", 0xF76C), ("M", 0x004D), ("MBsquare", 0x3386), ("Macron", 0xF6D0),
    ("Macronsmall", 0xF7AF), ("Macute", 0x1E3E), ("Mcircle", 0x24C2), ("Mdotaccent", 0x1E40),
    ("Mdotbelow", 0x1E42), ("Menarmenian", 0x0544), ("Mmonospace", 0xFF2D), ("Msmall", 0xF76D),
    ("Mturned", 0x019C), ("Mu", 0x039C), ("N", 0x004E), ("NJ", 0x01CA), ("Nacute", 0x0143),
    ("Ncaron", 0x0147), ("Ncedilla", 0x0145), ("Ncircle", 0x24C3), ("Ncircumflexbelow", 0x1E4A),
    ("Ncommaaccent", 0x0145), ("Ndotaccent", 0x1E44), ("Ndotbelow", 0x1E46), ("Nhookleft", 0x019D),
    ("Nineroman", 0x2168), ("Nj", 0x01CB), ("Njecyrillic", 0x040A), ("Nlinebelow", 0x1E48),
    ("Nmonospace", 0xFF2E), ("Nowarmenian", 0x0546), ("Nsmall", 0xF76E), ("Ntilde", 0x00D1),
    ("Ntildesmall", 0xF7F1), ("Nu", 0x039D), ("O", 0x004F), ("OE", 0x0152), ("OEsmall", 0xF6FA),
    ("Oacute", 0x00D3), ("Oacutesmall", 0xF7F3), ("Obarredcyrillic", 0x04E8),
    ("Obarreddieresiscyrillic", 0x04EA), ("Obreve", 0x014E), ("Ocaron", 0x01D1),
    ("Ocenteredtilde", 0x019F), ("Ocircle", 0x24C4), ("Ocircumflex", 0x00D4),
    ("Ocircumflexacute", 0x1ED0), ("Ocircumflexdotbelow", 0x1ED8), ("Ocircumflexgrave", 0x1ED2),
    ("Ocircumflexhookabove", 0x1ED4), ("Ocircumflexsmall", 0xF7F4), ("Ocircumflextilde", 0x1ED6),
    ("Ocyrillic", 0x041E), ("Odblacute", 0x0150), ("Odblgrave", 0x020C), ("Odieresis", 0x00D6),
    ("Odieresiscyrillic", 0x04E6), ("Odieresissmall", 0xF7F6), ("Odotbelow", 0x1ECC),
    ("Ogoneksmall", 0xF6FB), ("Ograve", 0x00D2), ("Ogravesmall", 0xF7F2), ("Oharmenian", 0x0555),
    ("Ohm", 0x2126), ("Ohookabove", 0x1ECE), ("Ohorn", 0x01A0), ("Ohornacute", 0x1EDA),
    ("Ohorndotbelow", 0x1EE2), ("Ohorngrave", 0x1EDC), ("Ohornhookabove", 0x1EDE),
    ("Ohorntilde", 0x1EE0), ("Ohungarumlaut", 0x0150), ("Oi", 0x01A2), ("Oinvertedbreve", 0x020E),
    ("Omacron", 0x014C), ("Omacronacute", 0x1E52), ("Omacrongrave", 0x1E50), ("Omega", 0x2126),
    ("Omegacyrillic", 0x0460), ("Omegagreek", 0x03A9), ("Omegaroundcyrillic", 0x047A),
    ("Omegatitlocyrillic", 0x047C), ("Omegatonos", 0x038F), ("Omicron", 0x039F),
    ("Omicrontonos", 0x038C), ("Omonospace", 0xFF2F), ("Oneroman", 0x2160), ("Oogonek", 0x01EA),
    ("Oogonekmacron", 0x01EC), ("Oopen", 0x0186), ("Oslash", 0x00D8), ("Oslashacute", 0x01FE),
    ("Oslashsmall", 0xF7F8), ("Osmall", 0xF76F), ("Ostrokeacute", 0x01FE), ("Otcyrillic", 0x047E),
    ("Otilde", 0x00D5), ("Otildeacute", 0x1E4C), ("Otildedieresis", 0x1E4E),
    ("Otildesmall", 0xF7F5), ("P", 0x0050), ("Pacute", 0x1E54), ("Pcircle", 0x24C5),
    ("Pdotaccent", 0x1E56), ("Pecyrillic", 0x041F), ("Peharmenian", 0x054A),
    ("Pemiddlehookcyrillic", 0x04A6), ("Phi", 0x03A6), ("Phook", 0x01A4), ("Pi", 0x03A0),
    ("Piwrarmenian", 0x0553), ("Pmonospace", 0xFF30), ("Psi", 0x03A8), ("Psicyrillic", 0x0470),
    ("Psmall", 0xF770), ("Q", 0x0051), ("Qcircle", 0x24C6), ("Qmonospace", 0xFF31),
    ("Qsmall", 0xF771), ("R", 0x0052), ("Raarmenian", 0x054C), ("Racute", 0x0154),
    ("Rcaron", 0x0158), ("Rcedilla", 0x0156), ("Rcircle", 0x24C7), ("Rcommaaccent", 0x0156),
    ("Rdblgrave", 0x0210), ("Rdotaccent", 0x1E58), ("Rdotbelow", 0x1E5A),
    ("Rdotbelowmacron", 0x1E5C), ("Reharmenian", 0x0550), ("Rfraktur", 0x211C), ("Rho", 0x03A1),
    ("Ringsmall", 0xF6FC), ("Rinvertedbreve", 0x0212), ("Rlinebelow", 0x1E5E),
    ("Rmonospace", 0xFF32), ("Rsmall", 0xF772), ("Rsmallinverted", 0x0281),
    ("Rsmallinvertedsuperior", 0x02B6), ("S", 0x0053), ("SF010000", 0x250C), ("SF020000", 0x2514),
    ("SF030000", 0x2510), ("SF040000", 0x2518), ("SF050000", 0x253C), ("SF060000", 0x252C),
    ("SF070000", 0x2534), ("SF080000", 0x251C), ("SF090000", 0x2524), ("SF100000", 0x2500),
    ("SF110000", 0x2502), ("SF190000", 0x2561), ("SF200000", 0x2562), ("SF210000", 0x2556),
    ("SF220000", 0x2555), ("SF230000", 0x2563), ("SF240000", 0x2551), ("SF250000", 0x2557),
    ("SF260000", 0x255D), ("SF270000", 0x255C), ("SF280000", 0x255B), ("SF360000", 0x255E),
    ("SF370000", 0x255F), ("SF380000", 0x255A), ("SF390000", 0x2554), ("SF400000", 0x2569),
    ("SF410000", 0x2566), ("SF420000", 0x2560), ("SF430000", 0x2550), ("SF440000", 0x256C),
    ("SF450000", 0x2567), ("SF460000", 0x2568), ("SF470000", 0x2564), ("SF480000", 0x2565),
    ("SF490000", 0x2559), ("SF500000", 0x2558), ("SF510000", 0x2552), ("SF520000", 0x2553),
    ("SF530000", 0x256B), ("SF540000", 0x256A), ("Sacute", 0x015A), ("Sacutedotaccent", 0x1E64),
    ("Sampigreek", 0x03E0), ("Scaron", 0x0160), ("Scarondotaccent", 0x1E66),
    ("Scaronsmall", 0xF6FD), ("Scedilla", 0x015E), ("Schwa", 0x018F), ("Schwacyrillic", 0x04D8),
    ("Schwadieresiscyrillic", 0x04DA), ("Scircle", 0x24C8), ("Scircumflex", 0x015C),
    ("Scommaaccent", 0x0218), ("Sdotaccent", 0x1E60), ("Sdotbelow", 0x1E62),
    ("Sdotbelowdotaccent", 0x1E68), ("Seharmenian", 0x054D), ("Sevenroman", 0x2166),
    ("Shaarmenian", 0x0547), ("Shacyrillic", 0x0428), ("Shchacyrillic", 0x0429),
    ("Sheicoptic", 0x03E2), ("Shhacyrillic", 0x04BA), ("Shimacoptic", 0x03EC), ("Sigma", 0x03A3),
    ("Sixroman", 0x2165), ("Smonospace", 0xFF33), ("Softsigncyrillic", 0x042C), ("Ssmall", 0xF773),
    ("Stigmagreek", 0x03DA), ("T", 0x0054), ("Tau", 0x03A4), ("Tbar", 0x0166), ("Tcaron", 0x0164),
    ("Tcedilla", 0x0162), ("Tcircle", 0x24C9), ("Tcircumflexbelow", 0x1E70),
    ("Tcommaaccent", 0x0162), ("Tdotaccent", 0x1E6A), ("Tdotbelow", 0x1E6C), ("Tecyrillic", 0x0422),
    ("Tedescendercyrillic", 0x04AC), ("Tenroman", 0x2169), ("Tetsecyrillic", 0x04B4),
    ("Theta", 0x0398), ("Thook", 0x01AC), ("Thorn", 0x00DE), ("Thornsmall", 0xF7FE),
    ("Threeroman", 0x2162), ("Tildesmall", 0xF6FE), ("Tiwnarmenian", 0x054F),
    ("Tlinebelow", 0x1E6E), ("Tmonospace", 0xFF34), ("Toarmenian", 0x0539), ("Tonefive", 0x01BC),
    ("Tonesix", 0x0184), ("Tonetwo", 0x01A7), ("Tretroflexhook", 0x01AE), ("Tsecyrillic", 0x0426),
    ("Tshecyrillic", 0x040B), ("Tsmall", 0xF774), ("Twelveroman", 0x216B), ("Tworoman", 0x2161),
    ("U", 0x0055), ("Uacute", 0x00DA), ("Uacutesmall", 0xF7FA), ("Ubreve", 0x016C),
    ("Ucaron", 0x01D3), ("Ucircle", 0x24CA), ("Ucircumflex", 0x00DB), ("Ucircumflexbelow", 0x1E76),
    ("Ucircumflexsmall", 0xF7FB), ("Ucyrillic", 0x0423), ("Udblacute", 0x0170),
    ("Udblgrave", 0x0214), ("Udieresis", 0x00DC), ("Udieresisacute", 0x01D7),
    ("Udieresisbelow", 0x1E72), ("Udieresiscaron", 0x01D9), ("Udieresiscyrillic", 0x04F0),
    ("Udieresisgrave", 0x01DB), ("Udieresismacron", 0x01D5), ("Udieresissmall", 0xF7FC),
    ("Udotbelow", 0x1EE4), ("Ugrave", 0x00D9), ("Ugravesmall", 0xF7F9), ("Uhookabove", 0x1EE6),
    ("Uhorn", 0x01AF), ("Uhornacute", 0x1EE8), ("Uhorndotbelow", 0x1EF0), ("Uhorngrave", 0x1EEA),
    ("Uhornhookabove", 0x1EEC), ("Uhorntilde", 0x1EEE), ("Uhungarumlaut", 0x0170),
    ("Uhungarumlautcyrillic", 0x04F2), ("Uinvertedbreve", 0x0216), ("Ukcyrillic", 0x0478),
    ("Umacron", 0x016A), ("Umacroncyrillic", 0x04EE), ("Umacrondieresis", 0x1E7A),
    ("Umonospace", 0xFF35), ("Uogonek", 0x0172), ("Upsilon", 0x03A5), ("Upsilon1", 0x03D2),
    ("Upsilonacutehooksymbolgreek", 0x03D3), ("Upsilonafrican", 0x01B1),
    ("Upsilondieresis", 0x03AB), ("Upsilondieresishooksymbolgreek", 0x03D4),
    ("Upsilonhooksymbol", 0x03D2), ("Upsilontonos", 0x038E), ("Uring", 0x016E),
    ("Ushortcyrillic", 0x040E), ("Usmall", 0xF775), ("Ustraightcyrillic", 0x04AE),
    ("Ustraightstrokecyrillic", 0x04B0), ("Utilde", 0x0168), ("Utildeacute", 0x1E78),
    ("Utildebelow", 0x1E74), ("V", 0x0056), ("Vcircle", 0x24CB), ("Vdotbelow", 0x1E7E),
    ("Vecyrillic", 0x0412), ("Vewarmenian", 0x054E), ("Vhook", 0x01B2), ("Vmonospace", 0xFF36),
    ("Voarmenian", 0x0548), ("Vsmall", 0xF776), ("Vtilde", 0x1E7C), ("W", 0x0057),
    ("Wacute", 0x1E82), ("Wcircle", 0x24CC), ("Wcircumflex", 0x0174), ("Wdieresis", 0x1E84),
    ("Wdotaccent", 0x1E86), ("Wdotbelow", 0x1E88), ("Wgrave", 0x1E80), ("Wmonospace", 0xFF37),
    ("Wsmall", 0xF777), ("X", 0x0058), ("Xcircle", 0x24CD), ("Xdieresis", 0x1E8C),
    ("Xdotaccent", 0x1E8A), ("Xeharmenian", 0x053D), ("Xi", 0x039E), ("Xmonospace", 0xFF38),
    ("Xsmall", 0xF778), ("Y", 0x0059), ("Yacute", 0x00DD), ("Yacutesmall", 0xF7FD),
    ("Yatcyrillic", 0x0462), ("Ycircle", 0x24CE), ("Ycircumflex", 0x0176), ("Ydieresis", 0x0178),
    ("Ydieresissmall", 0xF7FF), ("Ydotaccent", 0x1E8E), ("Ydotbelow", 0x1EF4),
    ("Yericyrillic", 0x042B), ("Yerudieresiscyrillic", 0x04F8), ("Ygrave", 0x1EF2),
    ("Yhook", 0x01B3), ("Yhookabove", 0x1EF6), ("Yiarmenian", 0x0545), ("Yicyrillic", 0x0407),
    ("Yiwnarmenian", 0x0552), ("Ymonospace", 0xFF39), ("Ysmall", 0xF779), ("Ytilde", 0x1EF8),
    ("Yusbigcyrillic", 0x046A), ("Yusbigiotifiedcyrillic", 0x046C), ("Yuslittlecyrillic", 0x0466),
    ("Yuslittleiotifiedcyrillic", 0x0468), ("Z", 0x005A), ("Zaarmenian", 0x0536),
    ("Zacute", 0x0179), ("Zcaron", 0x017D), ("Zcaronsmall", 0xF6FF), ("Zcircle", 0x24CF),
    ("Zcircumflex", 0x1E90), ("Zdot", 0x017B), ("Zdotaccent", 0x017B), ("Zdotbelow", 0x1E92),
    ("Zecyrillic", 0x0417), ("Zedescendercyrillic", 0x0498), ("Zedieresiscyrillic", 0x04DE),
    ("Zeta", 0x0396), ("Zhearmenian", 0x053A), ("Zhebrevecyrillic", 0x04C1),
    ("Zhecyrillic", 0x0416), ("Zhedescendercyrillic", 0x0496), ("Zhedieresiscyrillic", 0x04DC),
    ("Zlinebelow", 0x1E94), ("Zmonospace", 0xFF3A), ("Zsmall", 0xF77A), ("Zstroke", 0x01B5),
    ("a", 0x0061), ("aabengali", 0x0986), ("aacute", 0x00E1), ("aadeva", 0x0906),
    ("aagujarati", 0x0A86), ("aagurmukhi", 0x0A06), ("aamatragurmukhi", 0x0A3E),
    ("aarusquare", 0x3303), ("aavowelsignbengali", 0x09BE), ("aavowelsigndeva", 0x093E),
    ("aavowelsigngujarati", 0x0ABE), ("abbreviationmarkarmenian", 0x055F),
    ("abbreviationsigndeva", 0x0970), ("abengali", 0x0985), ("abopomofo", 0x311A),
    ("abreve", 0x0103), ("abreveacute", 0x1EAF), ("abrevecyrillic", 0x04D1),
    ("abrevedotbelow", 0x1EB7), ("abrevegrave", 0x1EB1), ("abrevehookabove", 0x1EB3),
    ("abrevetilde", 0x1EB5), ("acaron", 0x01CE), ("acircle", 0x24D0), ("acircumflex", 0x00E2),
    ("acircumflexacute", 0x1EA5), ("acircumflexdotbelow", 0x1EAD), ("acircumflexgrave", 0x1EA7),
    ("acircumflexhookabove", 0x1EA9), ("acircumflextilde", 0x1EAB), ("acute", 0x00B4),
    ("acutebelowcmb", 0x0317), ("acutecmb", 0x0301), ("acutecomb", 0x0301), ("acutedeva", 0x0954),
    ("acutelowmod", 0x02CF), ("acutetonecmb", 0x0341), ("acyrillic", 0x0430), ("adblgrave", 0x0201),
    ("addakgurmukhi", 0x0A71), ("adeva", 0x0905), ("adieresis", 0x00E4),
    ("adieresiscyrillic", 0x04D3), ("adieresismacron", 0x01DF), ("adotbelow", 0x1EA1),
    ("adotmacron", 0x01E1), ("ae", 0x00E6), ("aeacute", 0x01FD), ("aekorean", 0x3150),
    ("aemacron", 0x01E3), ("afii00208", 0x2015), ("afii08941", 0x20A4), ("afii10017", 0x0410),
    ("afii10018", 0x0411), ("afii10019", 0x0412), ("afii10020", 0x0413), ("afii10021", 0x0414),
    ("afii10022", 0x0415), ("afii10023", 0x0401), ("afii10024", 0x0416), ("afii10025", 0x0417),
    ("afii10026", 0x0418), ("afii10027", 0x0419), ("afii10028", 0x041A), ("afii10029", 0x041B),
    ("afii10030", 0x041C), ("afii10031", 0x041D), ("afii10032", 0x041E), ("afii10033", 0x041F),
    ("afii10034", 0x0420), ("afii10035", 0x0421), ("afii10036", 0x0422), ("afii10037", 0x0423),
    ("afii10038", 0x0424), ("afii10039", 0x0425), ("afii10040", 0x0426), ("afii10041", 0x0427),
    ("afii10042", 0x0428), ("afii10043", 0x0429), ("afii10044", 0x042A), ("afii10045", 0x042B),
    ("afii10046", 0x042C), ("afii10047", 0x042D), ("afii10048", 0x042E), ("afii10049", 0x042F),
    ("afii10050", 0x0490), ("afii10051", 0x0402), ("afii10052", 0x0403), ("afii10053", 0x0404),
    ("afii10054", 0x0405), ("afii10055", 0x0406), ("afii10056", 0x0407), ("afii10057", 0x0408),
    ("afii10058", 0x0409), ("afii10059", 0x040A), ("afii10060", 0x040B), ("afii10061", 0x040C),
    ("afii10062", 0x040E), ("afii10063", 0xF6C4), ("afii10064", 0xF6C5), ("afii10065", 0x0430),
    ("afii10066", 0x0431), ("afii10067", 0x0432), ("afii10068", 0x0433), ("afii10069", 0x0434),
    ("afii10070", 0x0435), ("afii10071", 0x0451), ("afii10072", 0x0436), ("afii10073", 0x0437),
    ("afii10074", 0x0438), ("afii10075", 0x0439), ("afii10076", 0x043A), ("afii10077", 0x043B),
    ("afii10078", 0x043C), ("afii10079", 0x043D), ("afii10080", 0x043E), ("afii10081", 0x043F),
    ("afii10082", 0x0440), ("afii10083", 0x0441), ("afii10084", 0x0442), ("afii10085", 0x0443),
    ("afii10086", 0x0444), ("afii10087", 0x0445), ("afii10088", 0x0446), ("afii10089", 0x0447),
    ("afii10090", 0x0448), ("afii10091", 0x0449), ("afii10092", 0x044A), ("afii10093", 0x044B),
    ("afii10094", 0x044C), ("afii10095", 0x044D), ("afii10096", 0x044E), ("afii10097", 0x044F),
    ("afii10098", 0x0491), ("afii10099", 0x0452), ("afii10100", 0x0453), ("afii10101", 0x0454),
    ("afii10102", 0x0455), ("afii10103", 0x0456), ("afii10104", 0x0457), ("afii10105", 0x0458),
    ("afii10106", 0x0459), ("afii10107", 0x045A), ("afii10108", 0x045B), ("afii10109", 0x045C),
    ("afii10110", 0x045E), ("afii10145", 0x040F), ("afii10146", 0x0462), ("afii10147", 0x0472),
    ("afii10148", 0x0474), ("afii10192", 0xF6C6), ("afii10193", 0x045F), ("afii10194", 0x0463),
    ("afii10195", 0x0473), ("afii10196", 0x0475), ("afii10831", 0xF6C7), ("afii10832", 0xF6C8),
    ("afii10846", 0x04D9), ("afii299", 0x200E), ("afii300", 0x200F), ("afii301", 0x200D),
    ("afii57381", 0x066A), ("afii57388", 0x060C), ("afii57392", 0x0660), ("afii57393", 0x0661),
    ("afii57394", 0x0662), ("afii57395", 0x0663), ("afii57396", 0x0664), ("afii57397", 0x0665),
    ("afii57398", 0x0666), ("afii57399", 0x0667), ("afii57400", 0x0668), ("afii57401", 0x0669),
    ("afii57403", 0x061B), ("afii57407", 0x061F), ("afii57409", 0x0621), ("afii57410", 0x0622),
    ("afii57411", 0x0623), ("afii57412", 0x0624), ("afii57413", 0x0625), ("afii57414", 0x0626),
    ("afii57415", 0x0627), ("afii57416", 0x0628), ("afii57417", 0x0629), ("afii57418", 0x062A),
    ("afii57419", 0x062B), ("afii57420", 0x062C), ("afii57421", 0x062D), ("afii57422", 0x062E),
    ("afii57423", 0x062F), ("afii57424", 0x0630), ("afii57425", 0x0631), ("afii57426", 0x0632),
    ("afii57427", 0x0633), ("afii57428", 0x0634), ("afii57429", 0x0635), ("afii57430", 0x0636),
    ("afii57431", 0x0637), ("afii57432", 0x0638), ("afii57433", 0x0639), ("afii57434", 0x063A),
    ("afii57440", 0x0640), ("afii57441", 0x0641), ("afii57442", 0x0642), ("afii57443", 0x0643),
    ("afii57444", 0x0644), ("afii57445", 0x0645), ("afii57446", 0x0646), ("afii57448", 0x0648),
    ("afii57449", 0x0649), ("afii57450", 0x064A), ("afii57451", 0x064B), ("afii57452", 0x064C),
    ("afii57453", 0x064D), ("afii57454", 0x064E), ("afii57455", 0x064F), ("afii57456", 0x0650),
    ("afii57457", 0x0651), ("afii57458", 0x0652), ("afii57470", 0x0647), ("afii57505", 0x06A4),
    ("afii57506", 0x067E), ("afii57507", 0x0686), ("afii57508", 0x0698), ("afii57509", 0x06AF),
    ("afii57511", 0x0679), ("afii57512", 0x0688), ("afii57513", 0x0691), ("afii57514", 0x06BA),
    ("afii57519", 0x06D2), ("afii57534", 0x06D5), ("afii57636", 0x20AA), ("afii57645", 0x05BE),
    ("afii57658", 0x05C3), ("afii57664", 0x05D0), ("afii57665", 0x05D1), ("afii57666", 0x05D2),
    ("afii57667", 0x05D3), ("afii57668", 0x05D4), ("afii57669", 0x05D5), ("afii57670", 0x05D6),
    ("afii57671", 0x05D7), ("afii57672", 0x05D8), ("afii57673", 0x05D9), ("afii57674", 0x05DA),
    ("afii57675", 0x05DB), ("afii57676", 0x05DC), ("afii57677", 0x05DD), ("afii57678", 0x05DE),
    ("afii57679", 0x05DF), ("afii57680", 0x05E0), ("afii57681", 0x05E1), ("afii57682", 0x05E2),
    ("afii57683", 0x05E3), ("afii57684", 0x05E4), ("afii57685", 0x05E5), ("afii57686", 0x05E6),
    ("afii57687", 0x05E7), ("afii57688", 0x05E8), ("afii57689", 0x05E9), ("afii57690", 0x05EA),
    ("afii57694", 0xFB2A), ("afii57695", 0xFB2B), ("afii57700", 0xFB4B), ("afii57705", 0xFB1F),
    ("afii57716", 0x05F0), ("afii57717", 0x05F1), ("afii57718", 0x05F2), ("afii57723", 0xFB35),
    ("afii57793", 0x05B4), ("afii57794", 0x05B5), ("afii57795", 0x05B6), ("afii57796", 0x05BB),
    ("afii57797", 0x05B8), ("afii57798", 0x05B7), ("afii57799", 0x05B0), ("afii57800", 0x05B2),
    ("afii57801", 0x05B1), ("afii57802", 0x05B3), ("afii57803", 0x05C2), ("afii57804", 0x05C1),
    ("afii57806", 0x05B9), ("afii57807", 0x05BC), ("afii57839", 0x05BD), ("afii57841", 0x05BF),
    ("afii57842", 0x05C0), ("afii57929", 0x02BC), ("afii61248", 0x2105), ("afii61289", 0x2113),
    ("afii61352", 0x2116), ("afii61573", 0x202C), ("afii61574", 0x202D), ("afii61575", 0x202E),
    ("afii61664", 0x200C), ("afii63167", 0x066D), ("afii64937", 0x02BD), ("agrave", 0x00E0),
    ("agujarati", 0x0A85), ("agurmukhi", 0x0A05), ("ahiragana", 0x3042), ("ahookabove", 0x1EA3),
    ("aibengali", 0x0990), ("aibopomofo", 0x311E), ("aideva", 0x0910), ("aiecyrillic", 0x04D5),
    ("aigujarati", 0x0A90), ("aigurmukhi", 0x0A10), ("aimatragurmukhi", 0x0A48),
    ("ainarabic", 0x0639), ("ainfinalarabic", 0xFECA), ("aininitialarabic", 0xFECB),
    ("ainmedialarabic", 0xFECC), ("ainvertedbreve", 0x0203), ("aivowelsignbengali", 0x09C8),
    ("aivowelsigndeva", 0x0948), ("aivowelsigngujarati", 0x0AC8), ("akatakana", 0x30A2),
    ("akatakanahalfwidth", 0xFF71), ("akorean", 0x314F), ("alef", 0x05D0), ("alefarabic", 0x0627),
    ("alefdageshhebrew", 0xFB30), ("aleffinalarabic", 0xFE8E), ("alefhamzaabovearabic", 0x0623),
    ("alefhamzaabovefinalarabic", 0xFE84), ("alefhamzabelowarabic", 0x0625),
    ("alefhamzabelowfinalarabic", 0xFE88), ("alefhebrew", 0x05D0), ("aleflamedhebrew", 0xFB4F),
    ("alefmaddaabovearabic", 0x0622), ("alefmaddaabovefinalarabic", 0xFE82),
    ("alefmaksuraarabic", 0x0649), ("alefmaksurafinalarabic", 0xFEF0),
    ("alefmaksurainitialarabic", 0xFEF3), ("alefmaksuramedialarabic", 0xFEF4),
    ("alefpatahhebrew", 0xFB2E), ("alefqamatshebrew", 0xFB2F), ("aleph", 0x2135),
    ("allequal", 0x224C), ("alpha", 0x03B1), ("alphatonos", 0x03AC), ("amacron", 0x0101),
    ("amonospace", 0xFF41), ("ampersand", 0x0026), ("ampersandmonospace", 0xFF06),
    ("ampersandsmall", 0xF726), ("amsquare", 0x33C2), ("anbopomofo", 0x3122),
    ("angbopomofo", 0x3124), ("angkhankhuthai", 0x0E5A), ("angle", 0x2220),
    ("anglebracketleft", 0x3008), ("anglebracketleftvertical", 0xFE3F),
    ("anglebracketright", 0x3009), ("anglebracketrightvertical", 0xFE40), ("angleleft", 0x2329),
    ("angleright", 0x232A), ("angstrom", 0x212B), ("anoteleia", 0x0387), ("anudattadeva", 0x0952),
    ("anusvarabengali", 0x0982), ("anusvaradeva", 0x0902), ("anusvaragujarati", 0x0A82),
    ("aogonek", 0x0105), ("apaatosquare", 0x3300), ("aparen", 0x249C),
    ("apostrophearmenian", 0x055A), ("apostrophemod", 0x02BC), ("apple", 0xF8FF),
    ("approaches", 0x2250), ("approxequal", 0x2248), ("approxequalorimage", 0x2252),
    ("approximatelyequal", 0x2245), ("araeaekorean", 0x318E), ("araeakorean", 0x318D),
    ("arc", 0x2312), ("arighthalfring", 0x1E9A), ("aring", 0x00E5), ("aringacute", 0x01FB),
    ("aringbelow", 0x1E01), ("arrowboth", 0x2194), ("arrowdashdown", 0x21E3),
    ("arrowdashleft", 0x21E0), ("arrowdashright", 0x21E2), ("arrowdashup", 0x21E1),
    ("arrowdblboth", 0x21D4), ("arrowdbldown", 0x21D3), ("arrowdblleft", 0x21D0),
    ("arrowdblright", 0x21D2), ("arrowdblup", 0x21D1), ("arrowdown", 0x2193),
    ("arrowdownleft", 0x2199), ("arrowdownright", 0x2198), ("arrowdownwhite", 0x21E9),
    ("arrowheaddownmod", 0x02C5), ("arrowheadleftmod", 0x02C2), ("arrowheadrightmod", 0x02C3),
    ("arrowheadupmod", 0x02C4), ("arrowhorizex", 0xF8E7), ("arrowleft", 0x2190),
    ("arrowleftdbl", 0x21D0), ("arrowleftdblstroke", 0x21CD), ("arrowleftoverright", 0x21C6),
    ("arrowleftwhite", 0x21E6), ("arrowright", 0x2192), ("arrowrightdblstroke", 0x21CF),
    ("arrowrightheavy", 0x279E), ("arrowrightoverleft", 0x21C4), ("arrowrightwhite", 0x21E8),
    ("arrowtableft", 0x21E4), ("arrowtabright", 0x21E5), ("arrowup", 0x2191), ("arrowupdn", 0x2195),
    ("arrowupdnbse", 0x21A8), ("arrowupdownbase", 0x21A8), ("arrowupleft", 0x2196),
    ("arrowupleftofdown", 0x21C5), ("arrowupright", 0x2197), ("arrowupwhite", 0x21E7),
    ("arrowvertex", 0xF8E6), ("asciicircum", 0x005E), ("asciicircummonospace", 0xFF3E),
    ("asciitilde", 0x007E), ("asciitildemonospace", 0xFF5E), ("ascript", 0x0251),
    ("ascriptturned", 0x0252), ("asmallhiragana", 0x3041), ("asmallkatakana", 0x30A1),
    ("asmallkatakanahalfwidth", 0xFF67), ("asterisk", 0x002A), ("asteriskaltonearabic", 0x066D),
    ("asteriskarabic", 0x066D), ("asteriskmath", 0x2217), ("asteriskmonospace", 0xFF0A),
    ("asterisksmall", 0xFE61), ("asterism", 0x2042), ("asuperior", 0xF6E9),
    ("asymptoticallyequal", 0x2243), ("at", 0x0040), ("atilde", 0x00E3), ("atmonospace", 0xFF20),
    ("atsmall", 0xFE6B), ("aturned", 0x0250), ("aubengali", 0x0994), ("aubopomofo", 0x3120),
    ("audeva", 0x0914), ("augujarati", 0x0A94), ("augurmukhi", 0x0A14),
    ("aulengthmarkbengali", 0x09D7), ("aumatragurmukhi", 0x0A4C), ("auvowelsignbengali", 0x09CC),
    ("auvowelsigndeva", 0x094C), ("auvowelsigngujarati", 0x0ACC), ("avagrahadeva", 0x093D),
    ("aybarmenian", 0x0561), ("ayin", 0x05E2), ("ayinaltonehebrew", 0xFB20), ("ayinhebrew", 0x05E2),
    ("b", 0x0062), ("babengali", 0x09AC), ("backslash", 0x005C), ("backslashmonospace", 0xFF3C),
    ("badeva", 0x092C), ("bagujarati", 0x0AAC), ("bagurmukhi", 0x0A2C), ("bahiragana", 0x3070),
    ("bahtthai", 0x0E3F), ("bakatakana", 0x30D0), ("bar", 0x007C), ("barmonospace", 0xFF5C),
    ("bbopomofo", 0x3105), ("bcircle", 0x24D1), ("bdotaccent", 0x1E03), ("bdotbelow", 0x1E05),
    ("beamedsixteenthnotes", 0x266C), ("because", 0x2235), ("becyrillic", 0x0431),
    ("beharabic", 0x0628), ("behfinalarabic", 0xFE90), ("behinitialarabic", 0xFE91),
    ("behiragana", 0x3079), ("behmedialarabic", 0xFE92), ("behmeeminitialarabic", 0xFC9F),
    ("behmeemisolatedarabic", 0xFC08), ("behnoonfinalarabic", 0xFC6D), ("bekatakana", 0x30D9),
    ("benarmenian", 0x0562), ("bet", 0x05D1), ("beta", 0x03B2), ("betasymbolgreek", 0x03D0),
    ("betdagesh", 0xFB31), ("betdageshhebrew", 0xFB31), ("bethebrew", 0x05D1),
    ("betrafehebrew", 0xFB4C), ("bhabengali", 0x09AD), ("bhadeva", 0x092D), ("bhagujarati", 0x0AAD),
    ("bhagurmukhi", 0x0A2D), ("bhook", 0x0253), ("bihiragana", 0x3073), ("bikatakana", 0x30D3),
    ("bilabialclick", 0x0298), ("bindigurmukhi", 0x0A02), ("birusquare", 0x3331),
    ("blackcircle", 0x25CF), ("blackdiamond", 0x25C6), ("blackdownpointingtriangle", 0x25BC),
    ("blackleftpointingpointer", 0x25C4), ("blackleftpointingtriangle", 0x25C0),
    ("blacklenticularbracketleft", 0x3010), ("blacklenticularbracketleftvertical", 0xFE3B),
    ("blacklenticularbracketright", 0x3011), ("blacklenticularbracketrightvertical", 0xFE3C),
    ("blacklowerlefttriangle", 0x25E3), ("blacklowerrighttriangle", 0x25E2),
    ("blackrectangle", 0x25AC), ("blackrightpointingpointer", 0x25BA),
    ("blackrightpointingtriangle", 0x25B6), ("blacksmallsquare", 0x25AA),
    ("blacksmilingface", 0x263B), ("blacksquare", 0x25A0), ("blackstar", 0x2605),
    ("blackupperlefttriangle", 0x25E4), ("blackupperrighttriangle", 0x25E5),
    ("blackuppointingsmalltriangle", 0x25B4), ("blackuppointingtriangle", 0x25B2),
    ("blank", 0x2423), ("blinebelow", 0x1E07), ("block", 0x2588), ("bmonospace", 0xFF42),
    ("bobaimaithai", 0x0E1A), ("bohiragana", 0x307C), ("bokatakana", 0x30DC), ("bparen", 0x249D),
    ("bqsquare", 0x33C3), ("braceex", 0xF8F4), ("braceleft", 0x007B), ("braceleftbt", 0xF8F3),
    ("braceleftmid", 0xF8F2), ("braceleftmonospace", 0xFF5B), ("braceleftsmall", 0xFE5B),
    ("bracelefttp", 0xF8F1), ("braceleftvertical", 0xFE37), ("braceright", 0x007D),
    ("bracerightbt", 0xF8FE), ("bracerightmid", 0xF8FD), ("bracerightmonospace", 0xFF5D),
    ("bracerightsmall", 0xFE5C), ("bracerighttp", 0xF8FC), ("bracerightvertical", 0xFE38),
    ("bracketleft", 0x005B), ("bracketleftbt", 0xF8F0), ("bracketleftex", 0xF8EF),
    ("bracketleftmonospace", 0xFF3B), ("bracketlefttp", 0xF8EE), ("bracketright", 0x005D),
    ("bracketrightbt", 0xF8FB), ("bracketrightex", 0xF8FA), ("bracketrightmonospace", 0xFF3D),
    ("bracketrighttp", 0xF8F9), ("breve", 0x02D8), ("brevebelowcmb", 0x032E), ("brevecmb", 0x0306),
    ("breveinvertedbelowcmb", 0x032F), ("breveinvertedcmb", 0x0311),
    ("breveinverteddoublecmb", 0x0361), ("bridgebelowcmb", 0x032A),
    ("bridgeinvertedbelowcmb", 0x033A), ("brokenbar", 0x00A6), ("bstroke", 0x0180),
    ("bsuperior", 0xF6EA), ("btopbar", 0x0183), ("buhiragana", 0x3076), ("bukatakana", 0x30D6),
    ("bullet", 0x2022), ("bulletinverse", 0x25D8), ("bulletoperator", 0x2219), ("bullseye", 0x25CE),
    ("c", 0x0063), ("caarmenian", 0x056E), ("cabengali", 0x099A), ("cacute", 0x0107),
    ("cadeva", 0x091A), ("cagujarati", 0x0A9A), ("cagurmukhi", 0x0A1A), ("calsquare", 0x3388),
    ("candrabindubengali", 0x0981), ("candrabinducmb", 0x0310), ("candrabindudeva", 0x0901),
    ("candrabindugujarati", 0x0A81), ("capslock", 0x21EA), ("careof", 0x2105), ("caron", 0x02C7),
    ("caronbelowcmb", 0x032C), ("caroncmb", 0x030C), ("carriagereturn", 0x21B5),
    ("cbopomofo", 0x3118), ("ccaron", 0x010D), ("ccedilla", 0x00E7), ("ccedillaacute", 0x1E09),
    ("ccircle", 0x24D2), ("ccircumflex", 0x0109), ("ccurl", 0x0255), ("cdot", 0x010B),
    ("cdotaccent", 0x010B), ("cdsquare", 0x33C5), ("cedilla", 0x00B8), ("cedillacmb", 0x0327),
    ("cent", 0x00A2), ("centigrade", 0x2103), ("centinferior", 0xF6DF), ("centmonospace", 0xFFE0),
    ("centoldstyle", 0xF7A2), ("centsuperior", 0xF6E0), ("chaarmenian", 0x0579),
    ("chabengali", 0x099B), ("chadeva", 0x091B), ("chagujarati", 0x0A9B), ("chagurmukhi", 0x0A1B),
    ("chbopomofo", 0x3114), ("cheabkhasiancyrillic", 0x04BD), ("checkmark", 0x2713),
    ("checyrillic", 0x0447), ("chedescenderabkhasiancyrillic", 0x04BF),
    ("chedescendercyrillic", 0x04B7), ("chedieresiscyrillic", 0x04F5), ("cheharmenian", 0x0573),
    ("chekhakassiancyrillic", 0x04CC), ("cheverticalstrokecyrillic", 0x04B9), ("chi", 0x03C7),
    ("chieuchacirclekorean", 0x3277), ("chieuchaparenkorean", 0x3217),
    ("chieuchcirclekorean", 0x3269), ("chieuchkorean", 0x314A), ("chieuchparenkorean", 0x3209),
    ("chochangthai", 0x0E0A), ("chochanthai", 0x0E08), ("chochingthai", 0x0E09),
    ("chochoethai", 0x0E0C), ("chook", 0x0188), ("cieucacirclekorean", 0x3276),
    ("cieucaparenkorean", 0x3216), ("cieuccirclekorean", 0x3268), ("cieuckorean", 0x3148),
    ("cieucparenkorean", 0x3208), ("cieucuparenkorean", 0x321C), ("circle", 0x25CB),
    ("circlemultiply", 0x2297), ("circleot", 0x2299), ("circleplus", 0x2295),
    ("circlepostalmark", 0x3036), ("circlewithlefthalfblack", 0x25D0),
    ("circlewithrighthalfblack", 0x25D1), ("circumflex", 0x02C6), ("circumflexbelowcmb", 0x032D),
    ("circumflexcmb", 0x0302), ("clear", 0x2327), ("clickalveolar", 0x01C2),
    ("clickdental", 0x01C0), ("clicklateral", 0x01C1), ("clickretroflex", 0x01C3), ("club", 0x2663),
    ("clubsuitblack", 0x2663), ("clubsuitwhite", 0x2667), ("cmcubedsquare", 0x33A4),
    ("cmonospace", 0xFF43), ("cmsquaredsquare", 0x33A0), ("coarmenian", 0x0581), ("colon", 0x003A),
    ("colonmonetary", 0x20A1), ("colonmonospace", 0xFF1A), ("colonsign", 0x20A1),
    ("colonsmall", 0xFE55), ("colontriangularhalfmod", 0x02D1), ("colontriangularmod", 0x02D0),
    ("comma", 0x002C), ("commaabovecmb", 0x0313), ("commaaboverightcmb", 0x0315),
    ("commaaccent", 0xF6C3), ("commaarabic", 0x060C), ("commaarmenian", 0x055D),
    ("commainferior", 0xF6E1), ("commamonospace", 0xFF0C), ("commareversedabovecmb", 0x0314),
    ("commareversedmod", 0x02BD), ("commasmall", 0xFE50), ("commasuperior", 0xF6E2),
    ("commaturnedabovecmb", 0x0312), ("commaturnedmod", 0x02BB), ("compass", 0x263C),
    ("congruent", 0x2245), ("contourintegral", 0x222E), ("control", 0x2303), ("controlACK", 0x0006),
    ("controlBEL", 0x0007), ("controlBS", 0x0008), ("controlCAN", 0x0018), ("controlCR", 0x000D),
    ("controlDC1", 0x0011), ("controlDC2", 0x0012), ("controlDC3", 0x0013), ("controlDC4", 0x0014),
    ("controlDEL", 0x007F), ("controlDLE", 0x0010), ("controlEM", 0x0019), ("controlENQ", 0x0005),
    ("controlEOT", 0x0004), ("controlESC", 0x001B), ("controlETB", 0x0017), ("controlETX", 0x0003),
    ("controlFF", 0x000C), ("controlFS", 0x001C), ("controlGS", 0x001D), ("controlHT", 0x0009),
    ("controlLF", 0x000A), ("controlNAK", 0x0015), ("controlRS", 0x001E), ("controlSI", 0x000F),
    ("controlSO", 0x000E), ("controlSOT", 0x0002), ("controlSTX", 0x0001), ("controlSUB", 0x001A),
    ("controlSYN", 0x0016), ("controlUS", 0x001F), ("controlVT", 0x000B), ("copyright", 0x00A9),
    ("copyrightsans", 0xF8E9), ("copyrightserif", 0xF6D9), ("cornerbracketleft", 0x300C),
    ("cornerbracketlefthalfwidth", 0xFF62), ("cornerbracketleftvertical", 0xFE41),
    ("cornerbracketright", 0x300D), ("cornerbracketrighthalfwidth", 0xFF63),
    ("cornerbracketrightvertical", 0xFE42), ("corporationsquare", 0x337F), ("cosquare", 0x33C7),
    ("coverkgsquare", 0x33C6), ("cparen", 0x249E), ("cruzeiro", 0x20A2), ("cstretched", 0x0297),
    ("curlyand", 0x22CF), ("curlyor", 0x22CE), ("currency", 0x00A4), ("cyrBreve", 0xF6D1),
    ("cyrFlex", 0xF6D2), ("cyrbreve", 0xF6D4), ("cyrflex", 0xF6D5), ("d", 0x0064),
    ("daarmenian", 0x0564), ("dabengali", 0x09A6), ("dadarabic", 0x0636), ("dadeva", 0x0926),
    ("dadfinalarabic", 0xFEBE), ("dadinitialarabic", 0xFEBF), ("dadmedialarabic", 0xFEC0),
    ("dagesh", 0x05BC), ("dageshhebrew", 0x05BC), ("dagger", 0x2020), ("daggerdbl", 0x2021),
    ("dagujarati", 0x0AA6), ("dagurmukhi", 0x0A26), ("dahiragana", 0x3060), ("dakatakana", 0x30C0),
    ("dalarabic", 0x062F), ("dalet", 0x05D3), ("daletdagesh", 0xFB33),
    ("daletdageshhebrew", 0xFB33), ("dalethebrew", 0x05D3), ("dalfinalarabic", 0xFEAA),
    ("dammaarabic", 0x064F), ("dammalowarabic", 0x064F), ("dammatanaltonearabic", 0x064C),
    ("dammatanarabic", 0x064C), ("danda", 0x0964), ("dargahebrew", 0x05A7),
    ("dargalefthebrew", 0x05A7), ("dasiapneumatacyrilliccmb", 0x0485), ("dblGrave", 0xF6D3),
    ("dblanglebracketleft", 0x300A), ("dblanglebracketleftvertical", 0xFE3D),
    ("dblanglebracketright", 0x300B), ("dblanglebracketrightvertical", 0xFE3E),
    ("dblarchinvertedbelowcmb", 0x032B), ("dblarrowleft", 0x21D4), ("dblarrowright", 0x21D2),
    ("dbldanda", 0x0965), ("dblgrave", 0xF6D6), ("dblgravecmb", 0x030F), ("dblintegral", 0x222C),
    ("dbllowline", 0x2017), ("dbllowlinecmb", 0x0333), ("dbloverlinecmb", 0x033F),
    ("dblprimemod", 0x02BA), ("dblverticalbar", 0x2016), ("dblverticallineabovecmb", 0x030E),
    ("dbopomofo", 0x3109), ("dbsquare", 0x33C8), ("dcaron", 0x010F), ("dcedilla", 0x1E11),
    ("dcircle", 0x24D3), ("dcircumflexbelow", 0x1E13), ("dcroat", 0x0111), ("ddabengali", 0x09A1),
    ("ddadeva", 0x0921), ("ddagujarati", 0x0AA1), ("ddagurmukhi", 0x0A21), ("ddalarabic", 0x0688),
    ("ddalfinalarabic", 0xFB89), ("dddhadeva", 0x095C), ("ddhabengali", 0x09A2),
    ("ddhadeva", 0x0922), ("ddhagujarati", 0x0AA2), ("ddhagurmukhi", 0x0A22),
    ("ddotaccent", 0x1E0B), ("ddotbelow", 0x1E0D), ("decimalseparatorarabic", 0x066B),
    ("decimalseparatorpersian", 0x066B), ("decyrillic", 0x0434), ("degree", 0x00B0),
    ("dehihebrew", 0x05AD), ("dehiragana", 0x3067), ("deicoptic", 0x03EF), ("dekatakana", 0x30C7),
    ("deleteleft", 0x232B), ("deleteright", 0x2326), ("delta", 0x03B4), ("deltaturned", 0x018D),
    ("denominatorminusonenumeratorbengali", 0x09F8), ("dezh", 0x02A4), ("dhabengali", 0x09A7),
    ("dhadeva", 0x0927), ("dhagujarati", 0x0AA7), ("dhagurmukhi", 0x0A27), ("dhook", 0x0257),
    ("dialytikatonos", 0x0385), ("dialytikatonoscmb", 0x0344), ("diamond", 0x2666),
    ("diamondsuitwhite", 0x2662), ("dieresis", 0x00A8), ("dieresisacute", 0xF6D7),
    ("dieresisbelowcmb", 0x0324), ("dieresiscmb", 0x0308), ("dieresisgrave", 0xF6D8),
    ("dieresistonos", 0x0385), ("dihiragana", 0x3062), ("dikatakana", 0x30C2),
    ("dittomark", 0x3003), ("divide", 0x00F7), ("divides", 0x2223), ("divisionslash", 0x2215),
    ("djecyrillic", 0x0452), ("dkshade", 0x2593), ("dlinebelow", 0x1E0F), ("dlsquare", 0x3397),
    ("dmacron", 0x0111), ("dmonospace", 0xFF44), ("dnblock", 0x2584), ("dochadathai", 0x0E0E),
    ("dodekthai", 0x0E14), ("dohiragana", 0x3069), ("dokatakana", 0x30C9), ("dollar", 0x0024),
    ("dollarinferior", 0xF6E3), ("dollarmonospace", 0xFF04), ("dollaroldstyle", 0xF724),
    ("dollarsmall", 0xFE69), ("dollarsuperior", 0xF6E4), ("dong", 0x20AB), ("dorusquare", 0x3326),
    ("dotaccent", 0x02D9), ("dotaccentcmb", 0x0307), ("dotbelowcmb", 0x0323),
    ("dotbelowcomb", 0x0323), ("dotkatakana", 0x30FB), ("dotlessi", 0x0131), ("dotlessj", 0xF6BE),
    ("dotlessjstrokehook", 0x0284), ("dotmath", 0x22C5), ("dottedcircle", 0x25CC),
    ("doubleyodpatah", 0xFB1F), ("doubleyodpatahhebrew", 0xFB1F), ("downtackbelowcmb", 0x031E),
    ("downtackmod", 0x02D5), ("dparen", 0x249F), ("dsuperior", 0xF6EB), ("dtail", 0x0256),
    ("dtopbar", 0x018C), ("duhiragana", 0x3065), ("dukatakana", 0x30C5), ("dz", 0x01F3),
    ("dzaltone", 0x02A3), ("dzcaron", 0x01C6), ("dzcurl", 0x02A5), ("dzeabkhasiancyrillic", 0x04E1),
    ("dzecyrillic", 0x0455), ("dzhecyrillic", 0x045F), ("e", 0x0065), ("eacute", 0x00E9),
    ("earth", 0x2641), ("ebengali", 0x098F), ("ebopomofo", 0x311C), ("ebreve", 0x0115),
    ("ecandradeva", 0x090D), ("ecandragujarati", 0x0A8D), ("ecandravowelsigndeva", 0x0945),
    ("ecandravowelsigngujarati", 0x0AC5), ("ecaron", 0x011B), ("ecedillabreve", 0x1E1D),
    ("echarmenian", 0x0565), ("echyiwnarmenian", 0x0587), ("ecircle", 0x24D4),
    ("ecircumflex", 0x00EA), ("ecircumflexacute", 0x1EBF), ("ecircumflexbelow", 0x1E19),
    ("ecircumflexdotbelow", 0x1EC7), ("ecircumflexgrave", 0x1EC1), ("ecircumflexhookabove", 0x1EC3),
    ("ecircumflextilde", 0x1EC5), ("ecyrillic", 0x0454), ("edblgrave", 0x0205), ("edeva", 0x090F),
    ("edieresis", 0x00EB), ("edot", 0x0117), ("edotaccent", 0x0117), ("edotbelow", 0x1EB9),
    ("eegurmukhi", 0x0A0F), ("eematragurmukhi", 0x0A47), ("efcyrillic", 0x0444), ("egrave", 0x00E8),
    ("egujarati", 0x0A8F), ("eharmenian", 0x0567), ("ehbopomofo", 0x311D), ("ehiragana", 0x3048),
    ("ehookabove", 0x1EBB), ("eibopomofo", 0x311F), ("eight", 0x0038), ("eightarabic", 0x0668),
    ("eightbengali", 0x09EE), ("eightcircle", 0x2467), ("eightcircleinversesansserif", 0x2791),
    ("eightdeva", 0x096E), ("eighteencircle", 0x2471), ("eighteenparen", 0x2485),
    ("eighteenperiod", 0x2499), ("eightgujarati", 0x0AEE), ("eightgurmukhi", 0x0A6E),
    ("eighthackarabic", 0x0668), ("eighthangzhou", 0x3028), ("eighthnotebeamed", 0x266B),
    ("eightideographicparen", 0x3227), ("eightinferior", 0x2088), ("eightmonospace", 0xFF18),
    ("eightoldstyle", 0xF738), ("eightparen", 0x247B), ("eightperiod", 0x248F),
    ("eightpersian", 0x06F8), ("eightroman", 0x2177), ("eightsuperior", 0x2078),
    ("eightthai", 0x0E58), ("einvertedbreve", 0x0207), ("eiotifiedcyrillic", 0x0465),
    ("ekatakana", 0x30A8), ("ekatakanahalfwidth", 0xFF74), ("ekonkargurmukhi", 0x0A74),
    ("ekorean", 0x3154), ("elcyrillic", 0x043B), ("element", 0x2208), ("elevencircle", 0x246A),
    ("elevenparen", 0x247E), ("elevenperiod", 0x2492), ("elevenroman", 0x217A),
    ("ellipsis", 0x2026), ("ellipsisvertical", 0x22EE), ("emacron", 0x0113),
    ("emacronacute", 0x1E17), ("emacrongrave", 0x1E15), ("emcyrillic", 0x043C), ("emdash", 0x2014),
    ("emdashvertical", 0xFE31), ("emonospace", 0xFF45), ("emphasismarkarmenian", 0x055B),
    ("emptyset", 0x2205), ("enbopomofo", 0x3123), ("encyrillic", 0x043D), ("endash", 0x2013),
    ("endashvertical", 0xFE32), ("endescendercyrillic", 0x04A3), ("eng", 0x014B),
    ("engbopomofo", 0x3125), ("enghecyrillic", 0x04A5), ("enhookcyrillic", 0x04C8),
    ("enspace", 0x2002), ("eogonek", 0x0119), ("eokorean", 0x3153), ("eopen", 0x025B),
    ("eopenclosed", 0x029A), ("eopenreversed", 0x025C), ("eopenreversedclosed", 0x025E),
    ("eopenreversedhook", 0x025D), ("eparen", 0x24A0), ("epsilon", 0x03B5),
    ("epsilontonos", 0x03AD), ("equal", 0x003D), ("equalmonospace", 0xFF1D), ("equalsmall", 0xFE66),
    ("equalsuperior", 0x207C), ("equivalence", 0x2261), ("erbopomofo", 0x3126),
    ("ercyrillic", 0x0440), ("ereversed", 0x0258), ("ereversedcyrillic", 0x044D),
    ("escyrillic", 0x0441), ("esdescendercyrillic", 0x04AB), ("esh", 0x0283), ("eshcurl", 0x0286),
    ("eshortdeva", 0x090E), ("eshortvowelsigndeva", 0x0946), ("eshreversedloop", 0x01AA),
    ("eshsquatreversed", 0x0285), ("esmallhiragana", 0x3047), ("esmallkatakana", 0x30A7),
    ("esmallkatakanahalfwidth", 0xFF6A), ("estimated", 0x212E), ("esuperior", 0xF6EC),
    ("eta", 0x03B7), ("etarmenian", 0x0568), ("etatonos", 0x03AE), ("eth", 0x00F0),
    ("etilde", 0x1EBD), ("etildebelow", 0x1E1B), ("etnahtafoukhhebrew", 0x0591),
    ("etnahtafoukhlefthebrew", 0x0591), ("etnahtahebrew", 0x0591), ("etnahtalefthebrew", 0x0591),
    ("eturned", 0x01DD), ("eukorean", 0x3161), ("euro", 0x20AC), ("evowelsignbengali", 0x09C7),
    ("evowelsigndeva", 0x0947), ("evowelsigngujarati", 0x0AC7), ("exclam", 0x0021),
    ("exclamarmenian", 0x055C), ("exclamdbl", 0x203C), ("exclamdown", 0x00A1),
    ("exclamdownsmall", 0xF7A1), ("exclammonospace", 0xFF01), ("exclamsmall", 0xF721),
    ("existential", 0x2203), ("ezh", 0x0292), ("ezhcaron", 0x01EF), ("ezhcurl", 0x0293),
    ("ezhreversed", 0x01B9), ("ezhtail", 0x01BA), ("f", 0x0066), ("fadeva", 0x095E),
    ("fagurmukhi", 0x0A5E), ("fahrenheit", 0x2109), ("fathaarabic", 0x064E),
    ("fathalowarabic", 0x064E), ("fathatanarabic", 0x064B), ("fbopomofo", 0x3108),
    ("fcircle", 0x24D5), ("fdotaccent", 0x1E1F), ("feharabic", 0x0641), ("feharmenian", 0x0586),
    ("fehfinalarabic", 0xFED2), ("fehinitialarabic", 0xFED3), ("fehmedialarabic", 0xFED4),
    ("feicoptic", 0x03E5), ("female", 0x2640), ("ff", 0xFB00), ("ffi", 0xFB03), ("ffl", 0xFB04),
    ("fi", 0xFB01), ("fifteencircle", 0x246E), ("fifteenparen", 0x2482), ("fifteenperiod", 0x2496),
    ("figuredash", 0x2012), ("filledbox", 0x25A0), ("filledrect", 0x25AC), ("finalkaf", 0x05DA),
    ("finalkafdagesh", 0xFB3A), ("finalkafdageshhebrew", 0xFB3A), ("finalkafhebrew", 0x05DA),
    ("finalmem", 0x05DD), ("finalmemhebrew", 0x05DD), ("finalnun", 0x05DF),
    ("finalnunhebrew", 0x05DF), ("finalpe", 0x05E3), ("finalpehebrew", 0x05E3),
    ("finaltsadi", 0x05E5), ("finaltsadihebrew", 0x05E5), ("firsttonechinese", 0x02C9),
    ("fisheye", 0x25C9), ("fitacyrillic", 0x0473), ("five", 0x0035), ("fivearabic", 0x0665),
    ("fivebengali", 0x09EB), ("fivecircle", 0x2464), ("fivecircleinversesansserif", 0x278E),
    ("fivedeva", 0x096B), ("fiveeighths", 0x215D), ("fivegujarati", 0x0AEB),
    ("fivegurmukhi", 0x0A6B), ("fivehackarabic", 0x0665), ("fivehangzhou", 0x3025),
    ("fiveideographicparen", 0x3224), ("fiveinferior", 0x2085), ("fivemonospace", 0xFF15),
    ("fiveoldstyle", 0xF735), ("fiveparen", 0x2478), ("fiveperiod", 0x248C),
    ("fivepersian", 0x06F5), ("fiveroman", 0x2174), ("fivesuperior", 0x2075), ("fivethai", 0x0E55),
    ("fl", 0xFB02), ("florin", 0x0192), ("fmonospace", 0xFF46), ("fmsquare", 0x3399),
    ("fofanthai", 0x0E1F), ("fofathai", 0x0E1D), ("fongmanthai", 0x0E4F), ("forall", 0x2200),
    ("four", 0x0034), ("fourarabic", 0x0664), ("fourbengali", 0x09EA), ("fourcircle", 0x2463),
    ("fourcircleinversesansserif", 0x278D), ("fourdeva", 0x096A), ("fourgujarati", 0x0AEA),
    ("fourgurmukhi", 0x0A6A), ("fourhackarabic", 0x0664), ("fourhangzhou", 0x3024),
    ("fourideographicparen", 0x3223), ("fourinferior", 0x2084), ("fourmonospace", 0xFF14),
    ("fournumeratorbengali", 0x09F7), ("fouroldstyle", 0xF734), ("fourparen", 0x2477),
    ("fourperiod", 0x248B), ("fourpersian", 0x06F4), ("fourroman", 0x2173),
    ("foursuperior", 0x2074), ("fourteencircle", 0x246D), ("fourteenparen", 0x2481),
    ("fourteenperiod", 0x2495), ("fourthai", 0x0E54), ("fourthtonechinese", 0x02CB),
    ("fparen", 0x24A1), ("fraction", 0x2044), ("franc", 0x20A3), ("g", 0x0067),
    ("gabengali", 0x0997), ("gacute", 0x01F5), ("gadeva", 0x0917), ("gafarabic", 0x06AF),
    ("gaffinalarabic", 0xFB93), ("gafinitialarabic", 0xFB94), ("gafmedialarabic", 0xFB95),
    ("gagujarati", 0x0A97), ("gagurmukhi", 0x0A17), ("gahiragana", 0x304C), ("gakatakana", 0x30AC),
    ("gamma", 0x03B3), ("gammalatinsmall", 0x0263), ("gammasuperior", 0x02E0),
    ("gangiacoptic", 0x03EB), ("gbopomofo", 0x310D), ("gbreve", 0x011F), ("gcaron", 0x01E7),
    ("gcedilla", 0x0123), ("gcircle", 0x24D6), ("gcircumflex", 0x011D), ("gcommaaccent", 0x0123),
    ("gdot", 0x0121), ("gdotaccent", 0x0121), ("gecyrillic", 0x0433), ("gehiragana", 0x3052),
    ("gekatakana", 0x30B2), ("geometricallyequal", 0x2251), ("gereshaccenthebrew", 0x059C),
    ("gereshhebrew", 0x05F3), ("gereshmuqdamhebrew", 0x059D), ("germandbls", 0x00DF),
    ("gershayimaccenthebrew", 0x059E), ("gershayimhebrew", 0x05F4), ("getamark", 0x3013),
    ("ghabengali", 0x0998), ("ghadarmenian", 0x0572), ("ghadeva", 0x0918), ("ghagujarati", 0x0A98),
    ("ghagurmukhi", 0x0A18), ("ghainarabic", 0x063A), ("ghainfinalarabic", 0xFECE),
    ("ghaininitialarabic", 0xFECF), ("ghainmedialarabic", 0xFED0),
    ("ghemiddlehookcyrillic", 0x0495), ("ghestrokecyrillic", 0x0493), ("gheupturncyrillic", 0x0491),
    ("ghhadeva", 0x095A), ("ghhagurmukhi", 0x0A5A), ("ghook", 0x0260), ("ghzsquare", 0x3393),
    ("gihiragana", 0x304E), ("gikatakana", 0x30AE), ("gimarmenian", 0x0563), ("gimel", 0x05D2),
    ("gimeldagesh", 0xFB32), ("gimeldageshhebrew", 0xFB32), ("gimelhebrew", 0x05D2),
    ("gjecyrillic", 0x0453), ("glottalinvertedstroke", 0x01BE), ("glottalstop", 0x0294),
    ("glottalstopinverted", 0x0296), ("glottalstopmod", 0x02C0), ("glottalstopreversed", 0x0295),
    ("glottalstopreversedmod", 0x02C1), ("glottalstopreversedsuperior", 0x02E4),
    ("glottalstopstroke", 0x02A1), ("glottalstopstrokereversed", 0x02A2), ("gmacron", 0x1E21),
    ("gmonospace", 0xFF47), ("gohiragana", 0x3054), ("gokatakana", 0x30B4), ("gparen", 0x24A2),
    ("gpasquare", 0x33AC), ("gradient", 0x2207), ("grave", 0x0060), ("gravebelowcmb", 0x0316),
    ("gravecmb", 0x0300), ("gravecomb", 0x0300), ("gravedeva", 0x0953), ("gravelowmod", 0x02CE),
    ("gravemonospace", 0xFF40), ("gravetonecmb", 0x0340), ("greater", 0x003E),
    ("greaterequal", 0x2265), ("greaterequalorless", 0x22DB), ("greatermonospace", 0xFF1E),
    ("greaterorequivalent", 0x2273), ("greaterorless", 0x2277), ("greateroverequal", 0x2267),
    ("greatersmall", 0xFE65), ("gscript", 0x0261), ("gstroke", 0x01E5), ("guhiragana", 0x3050),
    ("guillemotleft", 0x00AB), ("guillemotright", 0x00BB), ("guilsinglleft", 0x2039),
    ("guilsinglright", 0x203A), ("gukatakana", 0x30B0), ("guramusquare", 0x3318),
    ("gysquare", 0x33C9), ("h", 0x0068), ("haabkhasiancyrillic", 0x04A9),
    ("haaltonearabic", 0x06C1), ("habengali", 0x09B9), ("hadescendercyrillic", 0x04B3),
    ("hadeva", 0x0939), ("hagujarati", 0x0AB9), ("hagurmukhi", 0x0A39), ("haharabic", 0x062D),
    ("hahfinalarabic", 0xFEA2), ("hahinitialarabic", 0xFEA3), ("hahiragana", 0x306F),
    ("hahmedialarabic", 0xFEA4), ("haitusquare", 0x332A), ("hakatakana", 0x30CF),
    ("hakatakanahalfwidth", 0xFF8A), ("halantgurmukhi", 0x0A4D), ("hamzaarabic", 0x0621),
    ("hamzalowarabic", 0x0621), ("hangulfiller", 0x3164), ("hardsigncyrillic", 0x044A),
    ("harpoonleftbarbup", 0x21BC), ("harpoonrightbarbup", 0x21C0), ("hasquare", 0x33CA),
    ("hatafpatah", 0x05B2), ("hatafpatah16", 0x05B2), ("hatafpatah23", 0x05B2),
    ("hatafpatah2f", 0x05B2), ("hatafpatahhebrew", 0x05B2), ("hatafpatahnarrowhebrew", 0x05B2),
    ("hatafpatahquarterhebrew", 0x05B2), ("hatafpatahwidehebrew", 0x05B2), ("hatafqamats", 0x05B3),
    ("hatafqamats1b", 0x05B3), ("hatafqamats28", 0x05B3), ("hatafqamats34", 0x05B3),
    ("hatafqamatshebrew", 0x05B3), ("hatafqamatsnarrowhebrew", 0x05B3),
    ("hatafqamatsquarterhebrew", 0x05B3), ("hatafqamatswidehebrew", 0x05B3), ("hatafsegol", 0x05B1),
    ("hatafsegol17", 0x05B1), ("hatafsegol24", 0x05B1), ("hatafsegol30", 0x05B1),
    ("hatafsegolhebrew", 0x05B1), ("hatafsegolnarrowhebrew", 0x05B1),
    ("hatafsegolquarterhebrew", 0x05B1), ("hatafsegolwidehebrew", 0x05B1), ("hbar", 0x0127),
    ("hbopomofo", 0x310F), ("hbrevebelow", 0x1E2B), ("hcedilla", 0x1E29), ("hcircle", 0x24D7),
    ("hcircumflex", 0x0125), ("hdieresis", 0x1E27), ("hdotaccent", 0x1E23), ("hdotbelow", 0x1E25),
    ("he", 0x05D4), ("heart", 0x2665), ("heartsuitblack", 0x2665), ("heartsuitwhite", 0x2661),
    ("hedagesh", 0xFB34), ("hedageshhebrew", 0xFB34), ("hehaltonearabic", 0x06C1),
    ("heharabic", 0x0647), ("hehebrew", 0x05D4), ("hehfinalaltonearabic", 0xFBA7),
    ("hehfinalalttwoarabic", 0xFEEA), ("hehfinalarabic", 0xFEEA),
    ("hehhamzaabovefinalarabic", 0xFBA5), ("hehhamzaaboveisolatedarabic", 0xFBA4),
    ("hehinitialaltonearabic", 0xFBA8), ("hehinitialarabic", 0xFEEB), ("hehiragana", 0x3078),
    ("hehmedialaltonearabic", 0xFBA9), ("hehmedialarabic", 0xFEEC), ("heiseierasquare", 0x337B),
    ("hekatakana", 0x30D8), ("hekatakanahalfwidth", 0xFF8D), ("hekutaarusquare", 0x3336),
    ("henghook", 0x0267), ("herutusquare", 0x3339), ("het", 0x05D7), ("hethebrew", 0x05D7),
    ("hhook", 0x0266), ("hhooksuperior", 0x02B1), ("hieuhacirclekorean", 0x327B),
    ("hieuhaparenkorean", 0x321B), ("hieuhcirclekorean", 0x326D), ("hieuhkorean", 0x314E),
    ("hieuhparenkorean", 0x320D), ("hihiragana", 0x3072), ("hikatakana", 0x30D2),
    ("hikatakanahalfwidth", 0xFF8B), ("hiriq", 0x05B4), ("hiriq14", 0x05B4), ("hiriq21", 0x05B4),
    ("hiriq2d", 0x05B4), ("hiriqhebrew", 0x05B4), ("hiriqnarrowhebrew", 0x05B4),
    ("hiriqquarterhebrew", 0x05B4), ("hiriqwidehebrew", 0x05B4), ("hlinebelow", 0x1E96),
    ("hmonospace", 0xFF48), ("hoarmenian", 0x0570), ("hohipthai", 0x0E2B), ("hohiragana", 0x307B),
    ("hokatakana", 0x30DB), ("hokatakanahalfwidth", 0xFF8E), ("holam", 0x05B9), ("holam19", 0x05B9),
    ("holam26", 0x05B9), ("holam32", 0x05B9), ("holamhebrew", 0x05B9),
    ("holamnarrowhebrew", 0x05B9), ("holamquarterhebrew", 0x05B9), ("holamwidehebrew", 0x05B9),
    ("honokhukthai", 0x0E2E), ("hookabovecomb", 0x0309), ("hookcmb", 0x0309),
    ("hookpalatalizedbelowcmb", 0x0321), ("hookretroflexbelowcmb", 0x0322), ("hoonsquare", 0x3342),
    ("horicoptic", 0x03E9), ("horizontalbar", 0x2015), ("horncmb", 0x031B), ("hotsprings", 0x2668),
    ("house", 0x2302), ("hparen", 0x24A3), ("hsuperior", 0x02B0), ("hturned", 0x0265),
    ("huhiragana", 0x3075), ("huiitosquare", 0x3333), ("hukatakana", 0x30D5),
    ("hukatakanahalfwidth", 0xFF8C), ("hungarumlaut", 0x02DD), ("hungarumlautcmb", 0x030B),
    ("hv", 0x0195), ("hyphen", 0x002D), ("hypheninferior", 0xF6E5), ("hyphenmonospace", 0xFF0D),
    ("hyphensmall", 0xFE63), ("hyphensuperior", 0xF6E6), ("hyphentwo", 0x2010), ("i", 0x0069),
    ("iacute", 0x00ED), ("iacyrillic", 0x044F), ("ibengali", 0x0987), ("ibopomofo", 0x3127),
    ("ibreve", 0x012D), ("icaron", 0x01D0), ("icircle", 0x24D8), ("icircumflex", 0x00EE),
    ("icyrillic", 0x0456), ("idblgrave", 0x0209), ("ideographearthcircle", 0x328F),
    ("ideographfirecircle", 0x328B), ("ideographicallianceparen", 0x323F),
    ("ideographiccallparen", 0x323A), ("ideographiccentrecircle", 0x32A5),
    ("ideographicclose", 0x3006), ("ideographiccomma", 0x3001), ("ideographiccommaleft", 0xFF64),
    ("ideographiccongratulationparen", 0x3237), ("ideographiccorrectcircle", 0x32A3),
    ("ideographicearthparen", 0x322F), ("ideographicenterpriseparen", 0x323D),
    ("ideographicexcellentcircle", 0x329D), ("ideographicfestivalparen", 0x3240),
    ("ideographicfinancialcircle", 0x3296), ("ideographicfinancialparen", 0x3236),
    ("ideographicfireparen", 0x322B), ("ideographichaveparen", 0x3232),
    ("ideographichighcircle", 0x32A4), ("ideographiciterationmark", 0x3005),
    ("ideographiclaborcircle", 0x3298), ("ideographiclaborparen", 0x3238),
    ("ideographicleftcircle", 0x32A7), ("ideographiclowcircle", 0x32A6),
    ("ideographicmedicinecircle", 0x32A9), ("ideographicmetalparen", 0x322E),
    ("ideographicmoonparen", 0x322A), ("ideographicnameparen", 0x3234),
    ("ideographicperiod", 0x3002), ("ideographicprintcircle", 0x329E),
    ("ideographicreachparen", 0x3243), ("ideographicrepresentparen", 0x3239),
    ("ideographicresourceparen", 0x323E), ("ideographicrightcircle", 0x32A8),
    ("ideographicsecretcircle", 0x3299), ("ideographicselfparen", 0x3242),
    ("ideographicsocietyparen", 0x3233), ("ideographicspace", 0x3000),
    ("ideographicspecialparen", 0x3235), ("ideographicstockparen", 0x3231),
    ("ideographicstudyparen", 0x323B), ("ideographicsunparen", 0x3230),
    ("ideographicsuperviseparen", 0x323C), ("ideographicwaterparen", 0x322C),
    ("ideographicwoodparen", 0x322D), ("ideographiczero", 0x3007), ("ideographmetalcircle", 0x328E),
    ("ideographmooncircle", 0x328A), ("ideographnamecircle", 0x3294),
    ("ideographsuncircle", 0x3290), ("ideographwatercircle", 0x328C),
    ("ideographwoodcircle", 0x328D), ("ideva", 0x0907), ("idieresis", 0x00EF),
    ("idieresisacute", 0x1E2F), ("idieresiscyrillic", 0x04E5), ("idotbelow", 0x1ECB),
    ("iebrevecyrillic", 0x04D7), ("iecyrillic", 0x0435), ("ieungacirclekorean", 0x3275),
    ("ieungaparenkorean", 0x3215), ("ieungcirclekorean", 0x3267), ("ieungkorean", 0x3147),
    ("ieungparenkorean", 0x3207), ("igrave", 0x00EC), ("igujarati", 0x0A87), ("igurmukhi", 0x0A07),
    ("ihiragana", 0x3044), ("ihookabove", 0x1EC9), ("iibengali", 0x0988), ("iicyrillic", 0x0438),
    ("iideva", 0x0908), ("iigujarati", 0x0A88), ("iigurmukhi", 0x0A08), ("iimatragurmukhi", 0x0A40),
    ("iinvertedbreve", 0x020B), ("iishortcyrillic", 0x0439), ("iivowelsignbengali", 0x09C0),
    ("iivowelsigndeva", 0x0940), ("iivowelsigngujarati", 0x0AC0), ("ij", 0x0133),
    ("ikatakana", 0x30A4), ("ikatakanahalfwidth", 0xFF72), ("ikorean", 0x3163), ("ilde", 0x02DC),
    ("iluyhebrew", 0x05AC), ("imacron", 0x012B), ("imacroncyrillic", 0x04E3),
    ("imageorapproximatelyequal", 0x2253), ("imatragurmukhi", 0x0A3F), ("imonospace", 0xFF49),
    ("increment", 0x2206), ("infinity", 0x221E), ("iniarmenian", 0x056B), ("integral", 0x222B),
    ("integralbottom", 0x2321), ("integralbt", 0x2321), ("integralex", 0xF8F5),
    ("integraltop", 0x2320), ("integraltp", 0x2320), ("intersection", 0x2229),
    ("intisquare", 0x3305), ("invbullet", 0x25D8), ("invcircle", 0x25D9), ("invsmileface", 0x263B),
    ("iocyrillic", 0x0451), ("iogonek", 0x012F), ("iota", 0x03B9), ("iotadieresis", 0x03CA),
    ("iotadieresistonos", 0x0390), ("iotalatin", 0x0269), ("iotatonos", 0x03AF), ("iparen", 0x24A4),
    ("irigurmukhi", 0x0A72), ("ismallhiragana", 0x3043), ("ismallkatakana", 0x30A3),
    ("ismallkatakanahalfwidth", 0xFF68), ("issharbengali", 0x09FA), ("istroke", 0x0268),
    ("isuperior", 0xF6ED), ("iterationhiragana", 0x309D), ("iterationkatakana", 0x30FD),
    ("itilde", 0x0129), ("itildebelow", 0x1E2D), ("iubopomofo", 0x3129), ("iucyrillic", 0x044E),
    ("ivowelsignbengali", 0x09BF), ("ivowelsigndeva", 0x093F), ("ivowelsigngujarati", 0x0ABF),
    ("izhitsacyrillic", 0x0475), ("izhitsadblgravecyrillic", 0x0477), ("j", 0x006A),
    ("jaarmenian", 0x0571), ("jabengali", 0x099C), ("jadeva", 0x091C), ("jagujarati", 0x0A9C),
    ("jagurmukhi", 0x0A1C), ("jbopomofo", 0x3110), ("jcaron", 0x01F0), ("jcircle", 0x24D9),
    ("jcircumflex", 0x0135), ("jcrossedtail", 0x029D), ("jdotlessstroke", 0x025F),
    ("jecyrillic", 0x0458), ("jeemarabic", 0x062C), ("jeemfinalarabic", 0xFE9E),
    ("jeeminitialarabic", 0xFE9F), ("jeemmedialarabic", 0xFEA0), ("jeharabic", 0x0698),
    ("jehfinalarabic", 0xFB8B), ("jhabengali", 0x099D), ("jhadeva", 0x091D),
    ("jhagujarati", 0x0A9D), ("jhagurmukhi", 0x0A1D), ("jheharmenian", 0x057B), ("jis", 0x3004),
    ("jmonospace", 0xFF4A), ("jparen", 0x24A5), ("jsuperior", 0x02B2), ("k", 0x006B),
    ("kabashkircyrillic", 0x04A1), ("kabengali", 0x0995), ("kacute", 0x1E31),
    ("kacyrillic", 0x043A), ("kadescendercyrillic", 0x049B), ("kadeva", 0x0915), ("kaf", 0x05DB),
    ("kafarabic", 0x0643), ("kafdagesh", 0xFB3B), ("kafdageshhebrew", 0xFB3B),
    ("kaffinalarabic", 0xFEDA), ("kafhebrew", 0x05DB), ("kafinitialarabic", 0xFEDB),
    ("kafmedialarabic", 0xFEDC), ("kafrafehebrew", 0xFB4D), ("kagujarati", 0x0A95),
    ("kagurmukhi", 0x0A15), ("kahiragana", 0x304B), ("kahookcyrillic", 0x04C4),
    ("kakatakana", 0x30AB), ("kakatakanahalfwidth", 0xFF76), ("kappa", 0x03BA),
    ("kappasymbolgreek", 0x03F0), ("kapyeounmieumkorean", 0x3171),
    ("kapyeounphieuphkorean", 0x3184), ("kapyeounpieupkorean", 0x3178),
    ("kapyeounssangpieupkorean", 0x3179), ("karoriisquare", 0x330D), ("kashidaautoarabic", 0x0640),
    ("kashidaautonosidebearingarabic", 0x0640), ("kasmallkatakana", 0x30F5), ("kasquare", 0x3384),
    ("kasraarabic", 0x0650), ("kasratanarabic", 0x064D), ("kastrokecyrillic", 0x049F),
    ("katahiraprolongmarkhalfwidth", 0xFF70), ("kaverticalstrokecyrillic", 0x049D),
    ("kbopomofo", 0x310E), ("kcalsquare", 0x3389), ("kcaron", 0x01E9), ("kcedilla", 0x0137),
    ("kcircle", 0x24DA), ("kcommaaccent", 0x0137), ("kdotbelow", 0x1E33), ("keharmenian", 0x0584),
    ("kehiragana", 0x3051), ("kekatakana", 0x30B1), ("kekatakanahalfwidth", 0xFF79),
    ("kenarmenian", 0x056F), ("kesmallkatakana", 0x30F6), ("kgreenlandic", 0x0138),
    ("khabengali", 0x0996), ("khacyrillic", 0x0445), ("khadeva", 0x0916), ("khagujarati", 0x0A96),
    ("khagurmukhi", 0x0A16), ("khaharabic", 0x062E), ("khahfinalarabic", 0xFEA6),
    ("khahinitialarabic", 0xFEA7), ("khahmedialarabic", 0xFEA8), ("kheicoptic", 0x03E7),
    ("khhadeva", 0x0959), ("khhagurmukhi", 0x0A59), ("khieukhacirclekorean", 0x3278),
    ("khieukhaparenkorean", 0x3218), ("khieukhcirclekorean", 0x326A), ("khieukhkorean", 0x314B),
    ("khieukhparenkorean", 0x320A), ("khokhaithai", 0x0E02), ("khokhonthai", 0x0E05),
    ("khokhuatthai", 0x0E03), ("khokhwaithai", 0x0E04), ("khomutthai", 0x0E5B), ("khook", 0x0199),
    ("khorakhangthai", 0x0E06), ("khzsquare", 0x3391), ("kihiragana", 0x304D),
    ("kikatakana", 0x30AD), ("kikatakanahalfwidth", 0xFF77), ("kiroguramusquare", 0x3315),
    ("kiromeetorusquare", 0x3316), ("kirosquare", 0x3314), ("kiyeokacirclekorean", 0x326E),
    ("kiyeokaparenkorean", 0x320E), ("kiyeokcirclekorean", 0x3260), ("kiyeokkorean", 0x3131),
    ("kiyeokparenkorean", 0x3200), ("kiyeoksioskorean", 0x3133), ("kjecyrillic", 0x045C),
    ("klinebelow", 0x1E35), ("klsquare", 0x3398), ("kmcubedsquare", 0x33A6), ("kmonospace", 0xFF4B),
    ("kmsquaredsquare", 0x33A2), ("kohiragana", 0x3053), ("kohmsquare", 0x33C0),
    ("kokaithai", 0x0E01), ("kokatakana", 0x30B3), ("kokatakanahalfwidth", 0xFF7A),
    ("kooposquare", 0x331E), ("koppacyrillic", 0x0481), ("koreanstandardsymbol", 0x327F),
    ("koroniscmb", 0x0343), ("kparen", 0x24A6), ("kpasquare", 0x33AA), ("ksicyrillic", 0x046F),
    ("ktsquare", 0x33CF), ("kturned", 0x029E), ("kuhiragana", 0x304F), ("kukatakana", 0x30AF),
    ("kukatakanahalfwidth", 0xFF78), ("kvsquare", 0x33B8), ("kwsquare", 0x33BE), ("l", 0x006C),
    ("labengali", 0x09B2), ("lacute", 0x013A), ("ladeva", 0x0932), ("lagujarati", 0x0AB2),
    ("lagurmukhi", 0x0A32), ("lakkhangyaothai", 0x0E45), ("lamaleffinalarabic", 0xFEFC),
    ("lamalefhamzaabovefinalarabic", 0xFEF8), ("lamalefhamzaaboveisolatedarabic", 0xFEF7),
    ("lamalefhamzabelowfinalarabic", 0xFEFA), ("lamalefhamzabelowisolatedarabic", 0xFEF9),
    ("lamalefisolatedarabic", 0xFEFB), ("lamalefmaddaabovefinalarabic", 0xFEF6),
    ("lamalefmaddaaboveisolatedarabic", 0xFEF5), ("lamarabic", 0x0644), ("lambda", 0x03BB),
    ("lambdastroke", 0x019B), ("lamed", 0x05DC), ("lameddagesh", 0xFB3C),
    ("lameddageshhebrew", 0xFB3C), ("lamedhebrew", 0x05DC), ("lamfinalarabic", 0xFEDE),
    ("lamhahinitialarabic", 0xFCCA), ("laminitialarabic", 0xFEDF), ("lamjeeminitialarabic", 0xFCC9),
    ("lamkhahinitialarabic", 0xFCCB), ("lamlamhehisolatedarabic", 0xFDF2),
    ("lammedialarabic", 0xFEE0), ("lammeemhahinitialarabic", 0xFD88),
    ("lammeeminitialarabic", 0xFCCC), ("largecircle", 0x25EF), ("lbar", 0x019A), ("lbelt", 0x026C),
    ("lbopomofo", 0x310C), ("lcaron", 0x013E), ("lcedilla", 0x013C), ("lcircle", 0x24DB),
    ("lcircumflexbelow", 0x1E3D), ("lcommaaccent", 0x013C), ("ldot", 0x0140),
    ("ldotaccent", 0x0140), ("ldotbelow", 0x1E37), ("ldotbelowmacron", 0x1E39),
    ("leftangleabovecmb", 0x031A), ("lefttackbelowcmb", 0x0318), ("less", 0x003C),
    ("lessequal", 0x2264), ("lessequalorgreater", 0x22DA), ("lessmonospace", 0xFF1C),
    ("lessorequivalent", 0x2272), ("lessorgreater", 0x2276), ("lessoverequal", 0x2266),
    ("lesssmall", 0xFE64), ("lezh", 0x026E), ("lfblock", 0x258C), ("lhookretroflex", 0x026D),
    ("lira", 0x20A4), ("liwnarmenian", 0x056C), ("lj", 0x01C9), ("ljecyrillic", 0x0459),
    ("ll", 0xF6C0), ("lladeva", 0x0933), ("llagujarati", 0x0AB3), ("llinebelow", 0x1E3B),
    ("llladeva", 0x0934), ("llvocalicbengali", 0x09E1), ("llvocalicdeva", 0x0961),
    ("llvocalicvowelsignbengali", 0x09E3), ("llvocalicvowelsigndeva", 0x0963),
    ("lmiddletilde", 0x026B), ("lmonospace", 0xFF4C), ("lmsquare", 0x33D0), ("lochulathai", 0x0E2C),
    ("logicaland", 0x2227), ("logicalnot", 0x00AC), ("logicalnotreversed", 0x2310),
    ("logicalor", 0x2228), ("lolingthai", 0x0E25), ("longs", 0x017F), ("lowlinecenterline", 0xFE4E),
    ("lowlinecmb", 0x0332), ("lowlinedashed", 0xFE4D), ("lozenge", 0x25CA), ("lparen", 0x24A7),
    ("lslash", 0x0142), ("lsquare", 0x2113), ("lsuperior", 0xF6EE), ("ltshade", 0x2591),
    ("luthai", 0x0E26), ("lvocalicbengali", 0x098C), ("lvocalicdeva", 0x090C),
    ("lvocalicvowelsignbengali", 0x09E2), ("lvocalicvowelsigndeva", 0x0962), ("lxsquare", 0x33D3),
    ("m", 0x006D), ("mabengali", 0x09AE), ("macron", 0x00AF), ("macronbelowcmb", 0x0331),
    ("macroncmb", 0x0304), ("macronlowmod", 0x02CD), ("macronmonospace", 0xFFE3),
    ("macute", 0x1E3F), ("madeva", 0x092E), ("magujarati", 0x0AAE), ("magurmukhi", 0x0A2E),
    ("mahapakhhebrew", 0x05A4), ("mahapakhlefthebrew", 0x05A4), ("mahiragana", 0x307E),
    ("maichattawalowleftthai", 0xF895), ("maichattawalowrightthai", 0xF894),
    ("maichattawathai", 0x0E4B), ("maichattawaupperleftthai", 0xF893), ("maieklowleftthai", 0xF88C),
    ("maieklowrightthai", 0xF88B), ("maiekthai", 0x0E48), ("maiekupperleftthai", 0xF88A),
    ("maihanakatleftthai", 0xF884), ("maihanakatthai", 0x0E31), ("maitaikhuleftthai", 0xF889),
    ("maitaikhuthai", 0x0E47), ("maitholowleftthai", 0xF88F), ("maitholowrightthai", 0xF88E),
    ("maithothai", 0x0E49), ("maithoupperleftthai", 0xF88D), ("maitrilowleftthai", 0xF892),
    ("maitrilowrightthai", 0xF891), ("maitrithai", 0x0E4A), ("maitriupperleftthai", 0xF890),
    ("maiyamokthai", 0x0E46), ("makatakana", 0x30DE), ("makatakanahalfwidth", 0xFF8F),
    ("male", 0x2642), ("mansyonsquare", 0x3347), ("maqafhebrew", 0x05BE), ("mars", 0x2642),
    ("masoracirclehebrew", 0x05AF), ("masquare", 0x3383), ("mbopomofo", 0x3107),
    ("mbsquare", 0x33D4), ("mcircle", 0x24DC), ("mcubedsquare", 0x33A5), ("mdotaccent", 0x1E41),
    ("mdotbelow", 0x1E43), ("meemarabic", 0x0645), ("meemfinalarabic", 0xFEE2),
    ("meeminitialarabic", 0xFEE3), ("meemmedialarabic", 0xFEE4), ("meemmeeminitialarabic", 0xFCD1),
    ("meemmeemisolatedarabic", 0xFC48), ("meetorusquare", 0x334D), ("mehiragana", 0x3081),
    ("meizierasquare", 0x337E), ("mekatakana", 0x30E1), ("mekatakanahalfwidth", 0xFF92),
    ("mem", 0x05DE), ("memdagesh", 0xFB3E), ("memdageshhebrew", 0xFB3E), ("memhebrew", 0x05DE),
    ("menarmenian", 0x0574), ("merkhahebrew", 0x05A5), ("merkhakefulahebrew", 0x05A6),
    ("merkhakefulalefthebrew", 0x05A6), ("merkhalefthebrew", 0x05A5), ("mhook", 0x0271),
    ("mhzsquare", 0x3392), ("middledotkatakanahalfwidth", 0xFF65), ("middot", 0x00B7),
    ("mieumacirclekorean", 0x3272), ("mieumaparenkorean", 0x3212), ("mieumcirclekorean", 0x3264),
    ("mieumkorean", 0x3141), ("mieumpansioskorean", 0x3170), ("mieumparenkorean", 0x3204),
    ("mieumpieupkorean", 0x316E), ("mieumsioskorean", 0x316F), ("mihiragana", 0x307F),
    ("mikatakana", 0x30DF), ("mikatakanahalfwidth", 0xFF90), ("minus", 0x2212),
    ("minusbelowcmb", 0x0320), ("minuscircle", 0x2296), ("minusmod", 0x02D7), ("minusplus", 0x2213),
    ("minute", 0x2032), ("miribaarusquare", 0x334A), ("mirisquare", 0x3349),
    ("mlonglegturned", 0x0270), ("mlsquare", 0x3396), ("mmcubedsquare", 0x33A3),
    ("mmonospace", 0xFF4D), ("mmsquaredsquare", 0x339F), ("mohiragana", 0x3082),
    ("mohmsquare", 0x33C1), ("mokatakana", 0x30E2), ("mokatakanahalfwidth", 0xFF93),
    ("molsquare", 0x33D6), ("momathai", 0x0E21), ("moverssquare", 0x33A7),
    ("moverssquaredsquare", 0x33A8), ("mparen", 0x24A8), ("mpasquare", 0x33AB),
    ("mssquare", 0x33B3), ("msuperior", 0xF6EF), ("mturned", 0x026F), ("mu", 0x00B5),
    ("mu1", 0x00B5), ("muasquare", 0x3382), ("muchgreater", 0x226B), ("muchless", 0x226A),
    ("mufsquare", 0x338C), ("mugreek", 0x03BC), ("mugsquare", 0x338D), ("muhiragana", 0x3080),
    ("mukatakana", 0x30E0), ("mukatakanahalfwidth", 0xFF91), ("mulsquare", 0x3395),
    ("multiply", 0x00D7), ("mumsquare", 0x339B), ("munahhebrew", 0x05A3),
    ("munahlefthebrew", 0x05A3), ("musicalnote", 0x266A), ("musicalnotedbl", 0x266B),
    ("musicflatsign", 0x266D), ("musicsharpsign", 0x266F), ("mussquare", 0x33B2),
    ("muvsquare", 0x33B6), ("muwsquare", 0x33BC), ("mvmegasquare", 0x33B9), ("mvsquare", 0x33B7),
    ("mwmegasquare", 0x33BF), ("mwsquare", 0x33BD), ("n", 0x006E), ("nabengali", 0x09A8),
    ("nabla", 0x2207), ("nacute", 0x0144), ("nadeva", 0x0928), ("nagujarati", 0x0AA8),
    ("nagurmukhi", 0x0A28), ("nahiragana", 0x306A), ("nakatakana", 0x30CA),
    ("nakatakanahalfwidth", 0xFF85), ("napostrophe", 0x0149), ("nasquare", 0x3381),
    ("nbopomofo", 0x310B), ("nbspace", 0x00A0), ("ncaron", 0x0148), ("ncedilla", 0x0146),
    ("ncircle", 0x24DD), ("ncircumflexbelow", 0x1E4B), ("ncommaaccent", 0x0146),
    ("ndotaccent", 0x1E45), ("ndotbelow", 0x1E47), ("nehiragana", 0x306D), ("nekatakana", 0x30CD),
    ("nekatakanahalfwidth", 0xFF88), ("newsheqelsign", 0x20AA), ("nfsquare", 0x338B),
    ("ngabengali", 0x0999), ("ngadeva", 0x0919), ("ngagujarati", 0x0A99), ("ngagurmukhi", 0x0A19),
    ("ngonguthai", 0x0E07), ("nhiragana", 0x3093), ("nhookleft", 0x0272),
    ("nhookretroflex", 0x0273), ("nieunacirclekorean", 0x326F), ("nieunaparenkorean", 0x320F),
    ("nieuncieuckorean", 0x3135), ("nieuncirclekorean", 0x3261), ("nieunhieuhkorean", 0x3136),
    ("nieunkorean", 0x3134), ("nieunpansioskorean", 0x3168), ("nieunparenkorean", 0x3201),
    ("nieunsioskorean", 0x3167), ("nieuntikeutkorean", 0x3166), ("nihiragana", 0x306B),
    ("nikatakana", 0x30CB), ("nikatakanahalfwidth", 0xFF86), ("nikhahitleftthai", 0xF899),
    ("nikhahitthai", 0x0E4D), ("nine", 0x0039), ("ninearabic", 0x0669), ("ninebengali", 0x09EF),
    ("ninecircle", 0x2468), ("ninecircleinversesansserif", 0x2792), ("ninedeva", 0x096F),
    ("ninegujarati", 0x0AEF), ("ninegurmukhi", 0x0A6F), ("ninehackarabic", 0x0669),
    ("ninehangzhou", 0x3029), ("nineideographicparen", 0x3228), ("nineinferior", 0x2089),
    ("ninemonospace", 0xFF19), ("nineoldstyle", 0xF739), ("nineparen", 0x247C),
    ("nineperiod", 0x2490), ("ninepersian", 0x06F9), ("nineroman", 0x2178),
    ("ninesuperior", 0x2079), ("nineteencircle", 0x2472), ("nineteenparen", 0x2486),
    ("nineteenperiod", 0x249A), ("ninethai", 0x0E59), ("nj", 0x01CC), ("njecyrillic", 0x045A),
    ("nkatakana", 0x30F3), ("nkatakanahalfwidth", 0xFF9D), ("nlegrightlong", 0x019E),
    ("nlinebelow", 0x1E49), ("nmonospace", 0xFF4E), ("nmsquare", 0x339A), ("nnabengali", 0x09A3),
    ("nnadeva", 0x0923), ("nnagujarati", 0x0AA3), ("nnagurmukhi", 0x0A23), ("nnnadeva", 0x0929),
    ("nohiragana", 0x306E), ("nokatakana", 0x30CE), ("nokatakanahalfwidth", 0xFF89),
    ("nonbreakingspace", 0x00A0), ("nonenthai", 0x0E13), ("nonuthai", 0x0E19),
    ("noonarabic", 0x0646), ("noonfinalarabic", 0xFEE6), ("noonghunnaarabic", 0x06BA),
    ("noonghunnafinalarabic", 0xFB9F), ("nooninitialarabic", 0xFEE7),
    ("noonjeeminitialarabic", 0xFCD2), ("noonjeemisolatedarabic", 0xFC4B),
    ("noonmedialarabic", 0xFEE8), ("noonmeeminitialarabic", 0xFCD5),
    ("noonmeemisolatedarabic", 0xFC4E), ("noonnoonfinalarabic", 0xFC8D), ("notcontains", 0x220C),
    ("notelement", 0x2209), ("notelementof", 0x2209), ("notequal", 0x2260), ("notgreater", 0x226F),
    ("notgreaternorequal", 0x2271), ("notgreaternorless", 0x2279), ("notidentical", 0x2262),
    ("notless", 0x226E), ("notlessnorequal", 0x2270), ("notparallel", 0x2226),
    ("notprecedes", 0x2280), ("notsubset", 0x2284), ("notsucceeds", 0x2281),
    ("notsuperset", 0x2285), ("nowarmenian", 0x0576), ("nparen", 0x24A9), ("nssquare", 0x33B1),
    ("nsuperior", 0x207F), ("ntilde", 0x00F1), ("nu", 0x03BD), ("nuhiragana", 0x306C),
    ("nukatakana", 0x30CC), ("nukatakanahalfwidth", 0xFF87), ("nuktabengali", 0x09BC),
    ("nuktadeva", 0x093C), ("nuktagujarati", 0x0ABC), ("nuktagurmukhi", 0x0A3C),
    ("numbersign", 0x0023), ("numbersignmonospace", 0xFF03), ("numbersignsmall", 0xFE5F),
    ("numeralsigngreek", 0x0374), ("numeralsignlowergreek", 0x0375), ("numero", 0x2116),
    ("nun", 0x05E0), ("nundagesh", 0xFB40), ("nundageshhebrew", 0xFB40), ("nunhebrew", 0x05E0),
    ("nvsquare", 0x33B5), ("nwsquare", 0x33BB), ("nyabengali", 0x099E), ("nyadeva", 0x091E),
    ("nyagujarati", 0x0A9E), ("nyagurmukhi", 0x0A1E), ("o", 0x006F), ("oacute", 0x00F3),
    ("oangthai", 0x0E2D), ("obarred", 0x0275), ("obarredcyrillic", 0x04E9),
    ("obarreddieresiscyrillic", 0x04EB), ("obengali", 0x0993), ("obopomofo", 0x311B),
    ("obreve", 0x014F), ("ocandradeva", 0x0911), ("ocandragujarati", 0x0A91),
    ("ocandravowelsigndeva", 0x0949), ("ocandravowelsigngujarati", 0x0AC9), ("ocaron", 0x01D2),
    ("ocircle", 0x24DE), ("ocircumflex", 0x00F4), ("ocircumflexacute", 0x1ED1),
    ("ocircumflexdotbelow", 0x1ED9), ("ocircumflexgrave", 0x1ED3), ("ocircumflexhookabove", 0x1ED5),
    ("ocircumflextilde", 0x1ED7), ("ocyrillic", 0x043E), ("odblacute", 0x0151),
    ("odblgrave", 0x020D), ("odeva", 0x0913), ("odieresis", 0x00F6), ("odieresiscyrillic", 0x04E7),
    ("odotbelow", 0x1ECD), ("oe", 0x0153), ("oekorean", 0x315A), ("ogonek", 0x02DB),
    ("ogonekcmb", 0x0328), ("ograve", 0x00F2), ("ogujarati", 0x0A93), ("oharmenian", 0x0585),
    ("ohiragana", 0x304A), ("ohookabove", 0x1ECF), ("ohorn", 0x01A1), ("ohornacute", 0x1EDB),
    ("ohorndotbelow", 0x1EE3), ("ohorngrave", 0x1EDD), ("ohornhookabove", 0x1EDF),
    ("ohorntilde", 0x1EE1), ("ohungarumlaut", 0x0151), ("oi", 0x01A3), ("oinvertedbreve", 0x020F),
    ("okatakana", 0x30AA), ("okatakanahalfwidth", 0xFF75), ("okorean", 0x3157),
    ("olehebrew", 0x05AB), ("omacron", 0x014D), ("omacronacute", 0x1E53), ("omacrongrave", 0x1E51),
    ("omdeva", 0x0950), ("omega", 0x03C9), ("omega1", 0x03D6), ("omegacyrillic", 0x0461),
    ("omegalatinclosed", 0x0277), ("omegaroundcyrillic", 0x047B), ("omegatitlocyrillic", 0x047D),
    ("omegatonos", 0x03CE), ("omgujarati", 0x0AD0), ("omicron", 0x03BF), ("omicrontonos", 0x03CC),
    ("omonospace", 0xFF4F), ("one", 0x0031), ("onearabic", 0x0661), ("onebengali", 0x09E7),
    ("onecircle", 0x2460), ("onecircleinversesansserif", 0x278A), ("onedeva", 0x0967),
    ("onedotenleader", 0x2024), ("oneeighth", 0x215B), ("onefitted", 0xF6DC),
    ("onegujarati", 0x0AE7), ("onegurmukhi", 0x0A67), ("onehackarabic", 0x0661),
    ("onehalf", 0x00BD), ("onehangzhou", 0x3021), ("oneideographicparen", 0x3220),
    ("oneinferior", 0x2081), ("onemonospace", 0xFF11), ("onenumeratorbengali", 0x09F4),
    ("oneoldstyle", 0xF731), ("oneparen", 0x2474), ("oneperiod", 0x2488), ("onepersian", 0x06F1),
    ("onequarter", 0x00BC), ("oneroman", 0x2170), ("onesuperior", 0x00B9), ("onethai", 0x0E51),
    ("onethird", 0x2153), ("oogonek", 0x01EB), ("oogonekmacron", 0x01ED), ("oogurmukhi", 0x0A13),
    ("oomatragurmukhi", 0x0A4B), ("oopen", 0x0254), ("oparen", 0x24AA), ("openbullet", 0x25E6),
    ("option", 0x2325), ("ordfeminine", 0x00AA), ("ordmasculine", 0x00BA), ("orthogonal", 0x221F),
    ("oshortdeva", 0x0912), ("oshortvowelsigndeva", 0x094A), ("oslash", 0x00F8),
    ("oslashacute", 0x01FF), ("osmallhiragana", 0x3049), ("osmallkatakana", 0x30A9),
    ("osmallkatakanahalfwidth", 0xFF6B), ("ostrokeacute", 0x01FF), ("osuperior", 0xF6F0),
    ("otcyrillic", 0x047F), ("otilde", 0x00F5), ("otildeacute", 0x1E4D), ("otildedieresis", 0x1E4F),
    ("oubopomofo", 0x3121), ("overline", 0x203E), ("overlinecenterline", 0xFE4A),
    ("overlinecmb", 0x0305), ("overlinedashed", 0xFE49), ("overlinedblwavy", 0xFE4C),
    ("overlinewavy", 0xFE4B), ("overscore", 0x00AF), ("ovowelsignbengali", 0x09CB),
    ("ovowelsigndeva", 0x094B), ("ovowelsigngujarati", 0x0ACB), ("p", 0x0070),
    ("paampssquare", 0x3380), ("paasentosquare", 0x332B), ("pabengali", 0x09AA), ("pacute", 0x1E55),
    ("padeva", 0x092A), ("pagedown", 0x21DF), ("pageup", 0x21DE), ("pagujarati", 0x0AAA),
    ("pagurmukhi", 0x0A2A), ("pahiragana", 0x3071), ("paiyannoithai", 0x0E2F),
    ("pakatakana", 0x30D1), ("palatalizationcyrilliccmb", 0x0484), ("palochkacyrillic", 0x04C0),
    ("pansioskorean", 0x317F), ("paragraph", 0x00B6), ("parallel", 0x2225), ("parenleft", 0x0028),
    ("parenleftaltonearabic", 0xFD3E), ("parenleftbt", 0xF8ED), ("parenleftex", 0xF8EC),
    ("parenleftinferior", 0x208D), ("parenleftmonospace", 0xFF08), ("parenleftsmall", 0xFE59),
    ("parenleftsuperior", 0x207D), ("parenlefttp", 0xF8EB), ("parenleftvertical", 0xFE35),
    ("parenright", 0x0029), ("parenrightaltonearabic", 0xFD3F), ("parenrightbt", 0xF8F8),
    ("parenrightex", 0xF8F7), ("parenrightinferior", 0x208E), ("parenrightmonospace", 0xFF09),
    ("parenrightsmall", 0xFE5A), ("parenrightsuperior", 0x207E), ("parenrighttp", 0xF8F6),
    ("parenrightvertical", 0xFE36), ("partialdiff", 0x2202), ("paseqhebrew", 0x05C0),
    ("pashtahebrew", 0x0599), ("pasquare", 0x33A9), ("patah", 0x05B7), ("patah11", 0x05B7),
    ("patah1d", 0x05B7), ("patah2a", 0x05B7), ("patahhebrew", 0x05B7),
    ("patahnarrowhebrew", 0x05B7), ("patahquarterhebrew", 0x05B7), ("patahwidehebrew", 0x05B7),
    ("pazerhebrew", 0x05A1), ("pbopomofo", 0x3106), ("pcircle", 0x24DF), ("pdotaccent", 0x1E57),
    ("pe", 0x05E4), ("pecyrillic", 0x043F), ("pedagesh", 0xFB44), ("pedageshhebrew", 0xFB44),
    ("peezisquare", 0x333B), ("pefinaldageshhebrew", 0xFB43), ("peharabic", 0x067E),
    ("peharmenian", 0x057A), ("pehebrew", 0x05E4), ("pehfinalarabic", 0xFB57),
    ("pehinitialarabic", 0xFB58), ("pehiragana", 0x307A), ("pehmedialarabic", 0xFB59),
    ("pekatakana", 0x30DA), ("pemiddlehookcyrillic", 0x04A7), ("perafehebrew", 0xFB4E),
    ("percent", 0x0025), ("percentarabic", 0x066A), ("percentmonospace", 0xFF05),
    ("percentsmall", 0xFE6A), ("period", 0x002E), ("periodarmenian", 0x0589),
    ("periodcentered", 0x00B7), ("periodhalfwidth", 0xFF61), ("periodinferior", 0xF6E7),
    ("periodmonospace", 0xFF0E), ("periodsmall", 0xFE52), ("periodsuperior", 0xF6E8),
    ("perispomenigreekcmb", 0x0342), ("perpendicular", 0x22A5), ("perthousand", 0x2030),
    ("peseta", 0x20A7), ("pfsquare", 0x338A), ("phabengali", 0x09AB), ("phadeva", 0x092B),
    ("phagujarati", 0x0AAB), ("phagurmukhi", 0x0A2B), ("phi", 0x03C6), ("phi1", 0x03D5),
    ("phieuphacirclekorean", 0x327A), ("phieuphaparenkorean", 0x321A),
    ("phieuphcirclekorean", 0x326C), ("phieuphkorean", 0x314D), ("phieuphparenkorean", 0x320C),
    ("philatin", 0x0278), ("phinthuthai", 0x0E3A), ("phisymbolgreek", 0x03D5), ("phook", 0x01A5),
    ("phophanthai", 0x0E1E), ("phophungthai", 0x0E1C), ("phosamphaothai", 0x0E20), ("pi", 0x03C0),
    ("pieupacirclekorean", 0x3273), ("pieupaparenkorean", 0x3213), ("pieupcieuckorean", 0x3176),
    ("pieupcirclekorean", 0x3265), ("pieupkiyeokkorean", 0x3172), ("pieupkorean", 0x3142),
    ("pieupparenkorean", 0x3205), ("pieupsioskiyeokkorean", 0x3174), ("pieupsioskorean", 0x3144),
    ("pieupsiostikeutkorean", 0x3175), ("pieupthieuthkorean", 0x3177),
    ("pieuptikeutkorean", 0x3173), ("pihiragana", 0x3074), ("pikatakana", 0x30D4),
    ("pisymbolgreek", 0x03D6), ("piwrarmenian", 0x0583), ("plus", 0x002B), ("plusbelowcmb", 0x031F),
    ("pluscircle", 0x2295), ("plusminus", 0x00B1), ("plusmod", 0x02D6), ("plusmonospace", 0xFF0B),
    ("plussmall", 0xFE62), ("plussuperior", 0x207A), ("pmonospace", 0xFF50), ("pmsquare", 0x33D8),
    ("pohiragana", 0x307D), ("pointingindexdownwhite", 0x261F), ("pointingindexleftwhite", 0x261C),
    ("pointingindexrightwhite", 0x261E), ("pointingindexupwhite", 0x261D), ("pokatakana", 0x30DD),
    ("poplathai", 0x0E1B), ("postalmark", 0x3012), ("postalmarkface", 0x3020), ("pparen", 0x24AB),
    ("precedes", 0x227A), ("prescription", 0x211E), ("primemod", 0x02B9), ("primereversed", 0x2035),
    ("product", 0x220F), ("projective", 0x2305), ("prolongedkana", 0x30FC), ("propellor", 0x2318),
    ("propersubset", 0x2282), ("propersuperset", 0x2283), ("proportion", 0x2237),
    ("proportional", 0x221D), ("psi", 0x03C8), ("psicyrillic", 0x0471),
    ("psilipneumatacyrilliccmb", 0x0486), ("pssquare", 0x33B0), ("puhiragana", 0x3077),
    ("pukatakana", 0x30D7), ("pvsquare", 0x33B4), ("pwsquare", 0x33BA), ("q", 0x0071),
    ("qadeva", 0x0958), ("qadmahebrew", 0x05A8), ("qafarabic", 0x0642), ("qaffinalarabic", 0xFED6),
    ("qafinitialarabic", 0xFED7), ("qafmedialarabic", 0xFED8), ("qamats", 0x05B8),
    ("qamats10", 0x05B8), ("qamats1a", 0x05B8), ("qamats1c", 0x05B8), ("qamats27", 0x05B8),
    ("qamats29", 0x05B8), ("qamats33", 0x05B8), ("qamatsde", 0x05B8), ("qamatshebrew", 0x05B8),
    ("qamatsnarrowhebrew", 0x05B8), ("qamatsqatanhebrew", 0x05B8),
    ("qamatsqatannarrowhebrew", 0x05B8), ("qamatsqatanquarterhebrew", 0x05B8),
    ("qamatsqatanwidehebrew", 0x05B8), ("qamatsquarterhebrew", 0x05B8),
    ("qamatswidehebrew", 0x05B8), ("qarneyparahebrew", 0x059F), ("qbopomofo", 0x3111),
    ("qcircle", 0x24E0), ("qhook", 0x02A0), ("qmonospace", 0xFF51), ("qof", 0x05E7),
    ("qofdagesh", 0xFB47), ("qofdageshhebrew", 0xFB47), ("qofhebrew", 0x05E7), ("qparen", 0x24AC),
    ("quarternote", 0x2669), ("qubuts", 0x05BB), ("qubuts18", 0x05BB), ("qubuts25", 0x05BB),
    ("qubuts31", 0x05BB), ("qubutshebrew", 0x05BB), ("qubutsnarrowhebrew", 0x05BB),
    ("qubutsquarterhebrew", 0x05BB), ("qubutswidehebrew", 0x05BB), ("question", 0x003F),
    ("questionarabic", 0x061F), ("questionarmenian", 0x055E), ("questiondown", 0x00BF),
    ("questiondownsmall", 0xF7BF), ("questiongreek", 0x037E), ("questionmonospace", 0xFF1F),
    ("questionsmall", 0xF73F), ("quotedbl", 0x0022), ("quotedblbase", 0x201E),
    ("quotedblleft", 0x201C), ("quotedblmonospace", 0xFF02), ("quotedblprime", 0x301E),
    ("quotedblprimereversed", 0x301D), ("quotedblright", 0x201D), ("quoteleft", 0x2018),
    ("quoteleftreversed", 0x201B), ("quotereversed", 0x201B), ("quoteright", 0x2019),
    ("quoterightn", 0x0149), ("quotesinglbase", 0x201A), ("quotesingle", 0x0027),
    ("quotesinglemonospace", 0xFF07), ("r", 0x0072), ("raarmenian", 0x057C), ("rabengali", 0x09B0),
    ("racute", 0x0155), ("radeva", 0x0930), ("radical", 0x221A), ("radicalex", 0xF8E5),
    ("radoverssquare", 0x33AE), ("radoverssquaredsquare", 0x33AF), ("radsquare", 0x33AD),
    ("rafe", 0x05BF), ("rafehebrew", 0x05BF), ("ragujarati", 0x0AB0), ("ragurmukhi", 0x0A30),
    ("rahiragana", 0x3089), ("rakatakana", 0x30E9), ("rakatakanahalfwidth", 0xFF97),
    ("ralowerdiagonalbengali", 0x09F1), ("ramiddlediagonalbengali", 0x09F0), ("ramshorn", 0x0264),
    ("ratio", 0x2236), ("rbopomofo", 0x3116), ("rcaron", 0x0159), ("rcedilla", 0x0157),
    ("rcircle", 0x24E1), ("rcommaaccent", 0x0157), ("rdblgrave", 0x0211), ("rdotaccent", 0x1E59),
    ("rdotbelow", 0x1E5B), ("rdotbelowmacron", 0x1E5D), ("referencemark", 0x203B),
    ("reflexsubset", 0x2286), ("reflexsuperset", 0x2287), ("registered", 0x00AE),
    ("registersans", 0xF8E8), ("registerserif", 0xF6DA), ("reharabic", 0x0631),
    ("reharmenian", 0x0580), ("rehfinalarabic", 0xFEAE), ("rehiragana", 0x308C),
    ("rekatakana", 0x30EC), ("rekatakanahalfwidth", 0xFF9A), ("resh", 0x05E8),
    ("reshdageshhebrew", 0xFB48), ("reshhebrew", 0x05E8), ("reversedtilde", 0x223D),
    ("reviahebrew", 0x0597), ("reviamugrashhebrew", 0x0597), ("revlogicalnot", 0x2310),
    ("rfishhook", 0x027E), ("rfishhookreversed", 0x027F), ("rhabengali", 0x09DD),
    ("rhadeva", 0x095D), ("rho", 0x03C1), ("rhook", 0x027D), ("rhookturned", 0x027B),
    ("rhookturnedsuperior", 0x02B5), ("rhosymbolgreek", 0x03F1), ("rhotichookmod", 0x02DE),
    ("rieulacirclekorean", 0x3271), ("rieulaparenkorean", 0x3211), ("rieulcirclekorean", 0x3263),
    ("rieulhieuhkorean", 0x3140), ("rieulkiyeokkorean", 0x313A), ("rieulkiyeoksioskorean", 0x3169),
    ("rieulkorean", 0x3139), ("rieulmieumkorean", 0x313B), ("rieulpansioskorean", 0x316C),
    ("rieulparenkorean", 0x3203), ("rieulphieuphkorean", 0x313F), ("rieulpieupkorean", 0x313C),
    ("rieulpieupsioskorean", 0x316B), ("rieulsioskorean", 0x313D), ("rieulthieuthkorean", 0x313E),
    ("rieultikeutkorean", 0x316A), ("rieulyeorinhieuhkorean", 0x316D), ("rightangle", 0x221F),
    ("righttackbelowcmb", 0x0319), ("righttriangle", 0x22BF), ("rihiragana", 0x308A),
    ("rikatakana", 0x30EA), ("rikatakanahalfwidth", 0xFF98), ("ring", 0x02DA),
    ("ringbelowcmb", 0x0325), ("ringcmb", 0x030A), ("ringhalfleft", 0x02BF),
    ("ringhalfleftarmenian", 0x0559), ("ringhalfleftbelowcmb", 0x031C),
    ("ringhalfleftcentered", 0x02D3), ("ringhalfright", 0x02BE), ("ringhalfrightbelowcmb", 0x0339),
    ("ringhalfrightcentered", 0x02D2), ("rinvertedbreve", 0x0213), ("rittorusquare", 0x3351),
    ("rlinebelow", 0x1E5F), ("rlongleg", 0x027C), ("rlonglegturned", 0x027A),
    ("rmonospace", 0xFF52), ("rohiragana", 0x308D), ("rokatakana", 0x30ED),
    ("rokatakanahalfwidth", 0xFF9B), ("roruathai", 0x0E23), ("rparen", 0x24AD),
    ("rrabengali", 0x09DC), ("rradeva", 0x0931), ("rragurmukhi", 0x0A5C), ("rreharabic", 0x0691),
    ("rrehfinalarabic", 0xFB8D), ("rrvocalicbengali", 0x09E0), ("rrvocalicdeva", 0x0960),
    ("rrvocalicgujarati", 0x0AE0), ("rrvocalicvowelsignbengali", 0x09C4),
    ("rrvocalicvowelsigndeva", 0x0944), ("rrvocalicvowelsigngujarati", 0x0AC4),
    ("rsuperior", 0xF6F1), ("rtblock", 0x2590), ("rturned", 0x0279), ("rturnedsuperior", 0x02B4),
    ("ruhiragana", 0x308B), ("rukatakana", 0x30EB), ("rukatakanahalfwidth", 0xFF99),
    ("rupeemarkbengali", 0x09F2), ("rupeesignbengali", 0x09F3), ("rupiah", 0xF6DD),
    ("ruthai", 0x0E24), ("rvocalicbengali", 0x098B), ("rvocalicdeva", 0x090B),
    ("rvocalicgujarati", 0x0A8B), ("rvocalicvowelsignbengali", 0x09C3),
    ("rvocalicvowelsigndeva", 0x0943), ("rvocalicvowelsigngujarati", 0x0AC3), ("s", 0x0073),
    ("sabengali", 0x09B8), ("sacute", 0x015B), ("sacutedotaccent", 0x1E65), ("sadarabic", 0x0635),
    ("sadeva", 0x0938), ("sadfinalarabic", 0xFEBA), ("sadinitialarabic", 0xFEBB),
    ("sadmedialarabic", 0xFEBC), ("sagujarati", 0x0AB8), ("sagurmukhi", 0x0A38),
    ("sahiragana", 0x3055), ("sakatakana", 0x30B5), ("sakatakanahalfwidth", 0xFF7B),
    ("sallallahoualayhewasallamarabic", 0xFDFA), ("samekh", 0x05E1), ("samekhdagesh", 0xFB41),
    ("samekhdageshhebrew", 0xFB41), ("samekhhebrew", 0x05E1), ("saraaathai", 0x0E32),
    ("saraaethai", 0x0E41), ("saraaimaimalaithai", 0x0E44), ("saraaimaimuanthai", 0x0E43),
    ("saraamthai", 0x0E33), ("saraathai", 0x0E30), ("saraethai", 0x0E40),
    ("saraiileftthai", 0xF886), ("saraiithai", 0x0E35), ("saraileftthai", 0xF885),
    ("saraithai", 0x0E34), ("saraothai", 0x0E42), ("saraueeleftthai", 0xF888),
    ("saraueethai", 0x0E37), ("saraueleftthai", 0xF887), ("sarauethai", 0x0E36),
    ("sarauthai", 0x0E38), ("sarauuthai", 0x0E39), ("sbopomofo", 0x3119), ("scaron", 0x0161),
    ("scarondotaccent", 0x1E67), ("scedilla", 0x015F), ("schwa", 0x0259), ("schwacyrillic", 0x04D9),
    ("schwadieresiscyrillic", 0x04DB), ("schwahook", 0x025A), ("scircle", 0x24E2),
    ("scircumflex", 0x015D), ("scommaaccent", 0x0219), ("sdotaccent", 0x1E61),
    ("sdotbelow", 0x1E63), ("sdotbelowdotaccent", 0x1E69), ("seagullbelowcmb", 0x033C),
    ("second", 0x2033), ("secondtonechinese", 0x02CA), ("section", 0x00A7), ("seenarabic", 0x0633),
    ("seenfinalarabic", 0xFEB2), ("seeninitialarabic", 0xFEB3), ("seenmedialarabic", 0xFEB4),
    ("segol", 0x05B6), ("segol13", 0x05B6), ("segol1f", 0x05B6), ("segol2c", 0x05B6),
    ("segolhebrew", 0x05B6), ("segolnarrowhebrew", 0x05B6), ("segolquarterhebrew", 0x05B6),
    ("segoltahebrew", 0x0592), ("segolwidehebrew", 0x05B6), ("seharmenian", 0x057D),
    ("sehiragana", 0x305B), ("sekatakana", 0x30BB), ("sekatakanahalfwidth", 0xFF7E),
    ("semicolon", 0x003B), ("semicolonarabic", 0x061B), ("semicolonmonospace", 0xFF1B),
    ("semicolonsmall", 0xFE54), ("semivoicedmarkkana", 0x309C),
    ("semivoicedmarkkanahalfwidth", 0xFF9F), ("sentisquare", 0x3322), ("sentosquare", 0x3323),
    ("seven", 0x0037), ("sevenarabic", 0x0667), ("sevenbengali", 0x09ED), ("sevencircle", 0x2466),
    ("sevencircleinversesansserif", 0x2790), ("sevendeva", 0x096D), ("seveneighths", 0x215E),
    ("sevengujarati", 0x0AED), ("sevengurmukhi", 0x0A6D), ("sevenhackarabic", 0x0667),
    ("sevenhangzhou", 0x3027), ("sevenideographicparen", 0x3226), ("seveninferior", 0x2087),
    ("sevenmonospace", 0xFF17), ("sevenoldstyle", 0xF737), ("sevenparen", 0x247A),
    ("sevenperiod", 0x248E), ("sevenpersian", 0x06F7), ("sevenroman", 0x2176),
    ("sevensuperior", 0x2077), ("seventeencircle", 0x2470), ("seventeenparen", 0x2484),
    ("seventeenperiod", 0x2498), ("seventhai", 0x0E57), ("sfthyphen", 0x00AD),
    ("shaarmenian", 0x0577), ("shabengali", 0x09B6), ("shacyrillic", 0x0448),
    ("shaddaarabic", 0x0651), ("shaddadammaarabic", 0xFC61), ("shaddadammatanarabic", 0xFC5E),
    ("shaddafathaarabic", 0xFC60), ("shaddakasraarabic", 0xFC62), ("shaddakasratanarabic", 0xFC5F),
    ("shade", 0x2592), ("shadedark", 0x2593), ("shadelight", 0x2591), ("shademedium", 0x2592),
    ("shadeva", 0x0936), ("shagujarati", 0x0AB6), ("shagurmukhi", 0x0A36),
    ("shalshelethebrew", 0x0593), ("shbopomofo", 0x3115), ("shchacyrillic", 0x0449),
    ("sheenarabic", 0x0634), ("sheenfinalarabic", 0xFEB6), ("sheeninitialarabic", 0xFEB7),
    ("sheenmedialarabic", 0xFEB8), ("sheicoptic", 0x03E3), ("sheqel", 0x20AA),
    ("sheqelhebrew", 0x20AA), ("sheva", 0x05B0), ("sheva115", 0x05B0), ("sheva15", 0x05B0),
    ("sheva22", 0x05B0), ("sheva2e", 0x05B0), ("shevahebrew", 0x05B0),
    ("shevanarrowhebrew", 0x05B0), ("shevaquarterhebrew", 0x05B0), ("shevawidehebrew", 0x05B0),
    ("shhacyrillic", 0x04BB), ("shimacoptic", 0x03ED), ("shin", 0x05E9), ("shindagesh", 0xFB49),
    ("shindageshhebrew", 0xFB49), ("shindageshshindot", 0xFB2C),
    ("shindageshshindothebrew", 0xFB2C), ("shindageshsindot", 0xFB2D),
    ("shindageshsindothebrew", 0xFB2D), ("shindothebrew", 0x05C1), ("shinhebrew", 0x05E9),
    ("shinshindot", 0xFB2A), ("shinshindothebrew", 0xFB2A), ("shinsindot", 0xFB2B),
    ("shinsindothebrew", 0xFB2B), ("shook", 0x0282), ("sigma", 0x03C3), ("sigma1", 0x03C2),
    ("sigmafinal", 0x03C2), ("sigmalunatesymbolgreek", 0x03F2), ("sihiragana", 0x3057),
    ("sikatakana", 0x30B7), ("sikatakanahalfwidth", 0xFF7C), ("siluqhebrew", 0x05BD),
    ("siluqlefthebrew", 0x05BD), ("similar", 0x223C), ("sindothebrew", 0x05C2),
    ("siosacirclekorean", 0x3274), ("siosaparenkorean", 0x3214), ("sioscieuckorean", 0x317E),
    ("sioscirclekorean", 0x3266), ("sioskiyeokkorean", 0x317A), ("sioskorean", 0x3145),
    ("siosnieunkorean", 0x317B), ("siosparenkorean", 0x3206), ("siospieupkorean", 0x317D),
    ("siostikeutkorean", 0x317C), ("six", 0x0036), ("sixarabic", 0x0666), ("sixbengali", 0x09EC),
    ("sixcircle", 0x2465), ("sixcircleinversesansserif", 0x278F), ("sixdeva", 0x096C),
    ("sixgujarati", 0x0AEC), ("sixgurmukhi", 0x0A6C), ("sixhackarabic", 0x0666),
    ("sixhangzhou", 0x3026), ("sixideographicparen", 0x3225), ("sixinferior", 0x2086),
    ("sixmonospace", 0xFF16), ("sixoldstyle", 0xF736), ("sixparen", 0x2479), ("sixperiod", 0x248D),
    ("sixpersian", 0x06F6), ("sixroman", 0x2175), ("sixsuperior", 0x2076),
    ("sixteencircle", 0x246F), ("sixteencurrencydenominatorbengali", 0x09F9),
    ("sixteenparen", 0x2483), ("sixteenperiod", 0x2497), ("sixthai", 0x0E56), ("slash", 0x002F),
    ("slashmonospace", 0xFF0F), ("slong", 0x017F), ("slongdotaccent", 0x1E9B),
    ("smileface", 0x263A), ("smonospace", 0xFF53), ("sofpasuqhebrew", 0x05C3),
    ("softhyphen", 0x00AD), ("softsigncyrillic", 0x044C), ("sohiragana", 0x305D),
    ("sokatakana", 0x30BD), ("sokatakanahalfwidth", 0xFF7F), ("soliduslongoverlaycmb", 0x0338),
    ("solidusshortoverlaycmb", 0x0337), ("sorusithai", 0x0E29), ("sosalathai", 0x0E28),
    ("sosothai", 0x0E0B), ("sosuathai", 0x0E2A), ("space", 0x0020), ("spacehackarabic", 0x0020),
    ("spade", 0x2660), ("spadesuitblack", 0x2660), ("spadesuitwhite", 0x2664), ("sparen", 0x24AE),
    ("squarebelowcmb", 0x033B), ("squarecc", 0x33C4), ("squarecm", 0x339D),
    ("squarediagonalcrosshatchfill", 0x25A9), ("squarehorizontalfill", 0x25A4),
    ("squarekg", 0x338F), ("squarekm", 0x339E), ("squarekmcapital", 0x33CE), ("squareln", 0x33D1),
    ("squarelog", 0x33D2), ("squaremg", 0x338E), ("squaremil", 0x33D5), ("squaremm", 0x339C),
    ("squaremsquared", 0x33A1), ("squareorthogonalcrosshatchfill", 0x25A6),
    ("squareupperlefttolowerrightfill", 0x25A7), ("squareupperrighttolowerleftfill", 0x25A8),
    ("squareverticalfill", 0x25A5), ("squarewhitewithsmallblack", 0x25A3), ("srsquare", 0x33DB),
    ("ssabengali", 0x09B7), ("ssadeva", 0x0937), ("ssagujarati", 0x0AB7),
    ("ssangcieuckorean", 0x3149), ("ssanghieuhkorean", 0x3185), ("ssangieungkorean", 0x3180),
    ("ssangkiyeokkorean", 0x3132), ("ssangnieunkorean", 0x3165), ("ssangpieupkorean", 0x3143),
    ("ssangsioskorean", 0x3146), ("ssangtikeutkorean", 0x3138), ("ssuperior", 0xF6F2),
    ("sterling", 0x00A3), ("sterlingmonospace", 0xFFE1), ("strokelongoverlaycmb", 0x0336),
    ("strokeshortoverlaycmb", 0x0335), ("subset", 0x2282), ("subsetnotequal", 0x228A),
    ("subsetorequal", 0x2286), ("succeeds", 0x227B), ("suchthat", 0x220B), ("suhiragana", 0x3059),
    ("sukatakana", 0x30B9), ("sukatakanahalfwidth", 0xFF7D), ("sukunarabic", 0x0652),
    ("summation", 0x2211), ("sun", 0x263C), ("superset", 0x2283), ("supersetnotequal", 0x228B),
    ("supersetorequal", 0x2287), ("svsquare", 0x33DC), ("syouwaerasquare", 0x337C), ("t", 0x0074),
    ("tabengali", 0x09A4), ("tackdown", 0x22A4), ("tackleft", 0x22A3), ("tadeva", 0x0924),
    ("tagujarati", 0x0AA4), ("tagurmukhi", 0x0A24), ("taharabic", 0x0637),
    ("tahfinalarabic", 0xFEC2), ("tahinitialarabic", 0xFEC3), ("tahiragana", 0x305F),
    ("tahmedialarabic", 0xFEC4), ("taisyouerasquare", 0x337D), ("takatakana", 0x30BF),
    ("takatakanahalfwidth", 0xFF80), ("tatweelarabic", 0x0640), ("tau", 0x03C4), ("tav", 0x05EA),
    ("tavdages", 0xFB4A), ("tavdagesh", 0xFB4A), ("tavdageshhebrew", 0xFB4A), ("tavhebrew", 0x05EA),
    ("tbar", 0x0167), ("tbopomofo", 0x310A), ("tcaron", 0x0165), ("tccurl", 0x02A8),
    ("tcedilla", 0x0163), ("tcheharabic", 0x0686), ("tchehfinalarabic", 0xFB7B),
    ("tchehinitialarabic", 0xFB7C), ("tchehmedialarabic", 0xFB7D), ("tcircle", 0x24E3),
    ("tcircumflexbelow", 0x1E71), ("tcommaaccent", 0x0163), ("tdieresis", 0x1E97),
    ("tdotaccent", 0x1E6B), ("tdotbelow", 0x1E6D), ("tecyrillic", 0x0442),
    ("tedescendercyrillic", 0x04AD), ("teharabic", 0x062A), ("tehfinalarabic", 0xFE96),
    ("tehhahinitialarabic", 0xFCA2), ("tehhahisolatedarabic", 0xFC0C), ("tehinitialarabic", 0xFE97),
    ("tehiragana", 0x3066), ("tehjeeminitialarabic", 0xFCA1), ("tehjeemisolatedarabic", 0xFC0B),
    ("tehmarbutaarabic", 0x0629), ("tehmarbutafinalarabic", 0xFE94), ("tehmedialarabic", 0xFE98),
    ("tehmeeminitialarabic", 0xFCA4), ("tehmeemisolatedarabic", 0xFC0E),
    ("tehnoonfinalarabic", 0xFC73), ("tekatakana", 0x30C6), ("tekatakanahalfwidth", 0xFF83),
    ("telephone", 0x2121), ("telephoneblack", 0x260E), ("telishagedolahebrew", 0x05A0),
    ("telishaqetanahebrew", 0x05A9), ("tencircle", 0x2469), ("tenideographicparen", 0x3229),
    ("tenparen", 0x247D), ("tenperiod", 0x2491), ("tenroman", 0x2179), ("tesh", 0x02A7),
    ("tet", 0x05D8), ("tetdagesh", 0xFB38), ("tetdageshhebrew", 0xFB38), ("tethebrew", 0x05D8),
    ("tetsecyrillic", 0x04B5), ("tevirhebrew", 0x059B), ("tevirlefthebrew", 0x059B),
    ("thabengali", 0x09A5), ("thadeva", 0x0925), ("thagujarati", 0x0AA5), ("thagurmukhi", 0x0A25),
    ("thalarabic", 0x0630), ("thalfinalarabic", 0xFEAC), ("thanthakhatlowleftthai", 0xF898),
    ("thanthakhatlowrightthai", 0xF897), ("thanthakhatthai", 0x0E4C),
    ("thanthakhatupperleftthai", 0xF896), ("theharabic", 0x062B), ("thehfinalarabic", 0xFE9A),
    ("thehinitialarabic", 0xFE9B), ("thehmedialarabic", 0xFE9C), ("thereexists", 0x2203),
    ("therefore", 0x2234), ("theta", 0x03B8), ("theta1", 0x03D1), ("thetasymbolgreek", 0x03D1),
    ("thieuthacirclekorean", 0x3279), ("thieuthaparenkorean", 0x3219),
    ("thieuthcirclekorean", 0x326B), ("thieuthkorean", 0x314C), ("thieuthparenkorean", 0x320B),
    ("thirteencircle", 0x246C), ("thirteenparen", 0x2480), ("thirteenperiod", 0x2494),
    ("thonangmonthothai", 0x0E11), ("thook", 0x01AD), ("thophuthaothai", 0x0E12), ("thorn", 0x00FE),
    ("thothahanthai", 0x0E17), ("thothanthai", 0x0E10), ("thothongthai", 0x0E18),
    ("thothungthai", 0x0E16), ("thousandcyrillic", 0x0482), ("thousandsseparatorarabic", 0x066C),
    ("thousandsseparatorpersian", 0x066C), ("three", 0x0033), ("threearabic", 0x0663),
    ("threebengali", 0x09E9), ("threecircle", 0x2462), ("threecircleinversesansserif", 0x278C),
    ("threedeva", 0x0969), ("threeeighths", 0x215C), ("threegujarati", 0x0AE9),
    ("threegurmukhi", 0x0A69), ("threehackarabic", 0x0663), ("threehangzhou", 0x3023),
    ("threeideographicparen", 0x3222), ("threeinferior", 0x2083), ("threemonospace", 0xFF13),
    ("threenumeratorbengali", 0x09F6), ("threeoldstyle", 0xF733), ("threeparen", 0x2476),
    ("threeperiod", 0x248A), ("threepersian", 0x06F3), ("threequarters", 0x00BE),
    ("threequartersemdash", 0xF6DE), ("threeroman", 0x2172), ("threesuperior", 0x00B3),
    ("threethai", 0x0E53), ("thzsquare", 0x3394), ("tihiragana", 0x3061), ("tikatakana", 0x30C1),
    ("tikatakanahalfwidth", 0xFF81), ("tikeutacirclekorean", 0x3270),
    ("tikeutaparenkorean", 0x3210), ("tikeutcirclekorean", 0x3262), ("tikeutkorean", 0x3137),
    ("tikeutparenkorean", 0x3202), ("tilde", 0x02DC), ("tildebelowcmb", 0x0330),
    ("tildecmb", 0x0303), ("tildecomb", 0x0303), ("tildedoublecmb", 0x0360),
    ("tildeoperator", 0x223C), ("tildeoverlaycmb", 0x0334), ("tildeverticalcmb", 0x033E),
    ("timescircle", 0x2297), ("tipehahebrew", 0x0596), ("tipehalefthebrew", 0x0596),
    ("tippigurmukhi", 0x0A70), ("titlocyrilliccmb", 0x0483), ("tiwnarmenian", 0x057F),
    ("tlinebelow", 0x1E6F), ("tmonospace", 0xFF54), ("toarmenian", 0x0569), ("tohiragana", 0x3068),
    ("tokatakana", 0x30C8), ("tokatakanahalfwidth", 0xFF84), ("tonebarextrahighmod", 0x02E5),
    ("tonebarextralowmod", 0x02E9), ("tonebarhighmod", 0x02E6), ("tonebarlowmod", 0x02E8),
    ("tonebarmidmod", 0x02E7), ("tonefive", 0x01BD), ("tonesix", 0x0185), ("tonetwo", 0x01A8),
    ("tonos", 0x0384), ("tonsquare", 0x3327), ("topatakthai", 0x0E0F),
    ("tortoiseshellbracketleft", 0x3014), ("tortoiseshellbracketleftsmall", 0xFE5D),
    ("tortoiseshellbracketleftvertical", 0xFE39), ("tortoiseshellbracketright", 0x3015),
    ("tortoiseshellbracketrightsmall", 0xFE5E), ("tortoiseshellbracketrightvertical", 0xFE3A),
    ("totaothai", 0x0E15), ("tpalatalhook", 0x01AB), ("tparen", 0x24AF), ("trademark", 0x2122),
    ("trademarksans", 0xF8EA), ("trademarkserif", 0xF6DB), ("tretroflexhook", 0x0288),
    ("triagdn", 0x25BC), ("triaglf", 0x25C4), ("triagrt", 0x25BA), ("triagup", 0x25B2),
    ("ts", 0x02A6), ("tsadi", 0x05E6), ("tsadidagesh", 0xFB46), ("tsadidageshhebrew", 0xFB46),
    ("tsadihebrew", 0x05E6), ("tsecyrillic", 0x0446), ("tsere", 0x05B5), ("tsere12", 0x05B5),
    ("tsere1e", 0x05B5), ("tsere2b", 0x05B5), ("tserehebrew", 0x05B5),
    ("tserenarrowhebrew", 0x05B5), ("tserequarterhebrew", 0x05B5), ("tserewidehebrew", 0x05B5),
    ("tshecyrillic", 0x045B), ("tsuperior", 0xF6F3), ("ttabengali", 0x099F), ("ttadeva", 0x091F),
    ("ttagujarati", 0x0A9F), ("ttagurmukhi", 0x0A1F), ("tteharabic", 0x0679),
    ("ttehfinalarabic", 0xFB67), ("ttehinitialarabic", 0xFB68), ("ttehmedialarabic", 0xFB69),
    ("tthabengali", 0x09A0), ("tthadeva", 0x0920), ("tthagujarati", 0x0AA0),
    ("tthagurmukhi", 0x0A20), ("tturned", 0x0287), ("tuhiragana", 0x3064), ("tukatakana", 0x30C4),
    ("tukatakanahalfwidth", 0xFF82), ("tusmallhiragana", 0x3063), ("tusmallkatakana", 0x30C3),
    ("tusmallkatakanahalfwidth", 0xFF6F), ("twelvecircle", 0x246B), ("twelveparen", 0x247F),
    ("twelveperiod", 0x2493), ("twelveroman", 0x217B), ("twentycircle", 0x2473),
    ("twentyhangzhou", 0x5344), ("twentyparen", 0x2487), ("twentyperiod", 0x249B), ("two", 0x0032),
    ("twoarabic", 0x0662), ("twobengali", 0x09E8), ("twocircle", 0x2461),
    ("twocircleinversesansserif", 0x278B), ("twodeva", 0x0968), ("twodotenleader", 0x2025),
    ("twodotleader", 0x2025), ("twodotleadervertical", 0xFE30), ("twogujarati", 0x0AE8),
    ("twogurmukhi", 0x0A68), ("twohackarabic", 0x0662), ("twohangzhou", 0x3022),
    ("twoideographicparen", 0x3221), ("twoinferior", 0x2082), ("twomonospace", 0xFF12),
    ("twonumeratorbengali", 0x09F5), ("twooldstyle", 0xF732), ("twoparen", 0x2475),
    ("twoperiod", 0x2489), ("twopersian", 0x06F2), ("tworoman", 0x2171), ("twostroke", 0x01BB),
    ("twosuperior", 0x00B2), ("twothai", 0x0E52), ("twothirds", 0x2154), ("u", 0x0075),
    ("uacute", 0x00FA), ("ubar", 0x0289), ("ubengali", 0x0989), ("ubopomofo", 0x3128),
    ("ubreve", 0x016D), ("ucaron", 0x01D4), ("ucircle", 0x24E4), ("ucircumflex", 0x00FB),
    ("ucircumflexbelow", 0x1E77), ("ucyrillic", 0x0443), ("udattadeva", 0x0951),
    ("udblacute", 0x0171), ("udblgrave", 0x0215), ("udeva", 0x0909), ("udieresis", 0x00FC),
    ("udieresisacute", 0x01D8), ("udieresisbelow", 0x1E73), ("udieresiscaron", 0x01DA),
    ("udieresiscyrillic", 0x04F1), ("udieresisgrave", 0x01DC), ("udieresismacron", 0x01D6),
    ("udotbelow", 0x1EE5), ("ugrave", 0x00F9), ("ugujarati", 0x0A89), ("ugurmukhi", 0x0A09),
    ("uhiragana", 0x3046), ("uhookabove", 0x1EE7), ("uhorn", 0x01B0), ("uhornacute", 0x1EE9),
    ("uhorndotbelow", 0x1EF1), ("uhorngrave", 0x1EEB), ("uhornhookabove", 0x1EED),
    ("uhorntilde", 0x1EEF), ("uhungarumlaut", 0x0171), ("uhungarumlautcyrillic", 0x04F3),
    ("uinvertedbreve", 0x0217), ("ukatakana", 0x30A6), ("ukatakanahalfwidth", 0xFF73),
    ("ukcyrillic", 0x0479), ("ukorean", 0x315C), ("umacron", 0x016B), ("umacroncyrillic", 0x04EF),
    ("umacrondieresis", 0x1E7B), ("umatragurmukhi", 0x0A41), ("umonospace", 0xFF55),
    ("underscore", 0x005F), ("underscoredbl", 0x2017), ("underscoremonospace", 0xFF3F),
    ("underscorevertical", 0xFE33), ("underscorewavy", 0xFE4F), ("union", 0x222A),
    ("universal", 0x2200), ("uogonek", 0x0173), ("uparen", 0x24B0), ("upblock", 0x2580),
    ("upperdothebrew", 0x05C4), ("upsilon", 0x03C5), ("upsilondieresis", 0x03CB),
    ("upsilondieresistonos", 0x03B0), ("upsilonlatin", 0x028A), ("upsilontonos", 0x03CD),
    ("uptackbelowcmb", 0x031D), ("uptackmod", 0x02D4), ("uragurmukhi", 0x0A73), ("uring", 0x016F),
    ("ushortcyrillic", 0x045E), ("usmallhiragana", 0x3045), ("usmallkatakana", 0x30A5),
    ("usmallkatakanahalfwidth", 0xFF69), ("ustraightcyrillic", 0x04AF),
    ("ustraightstrokecyrillic", 0x04B1), ("utilde", 0x0169), ("utildeacute", 0x1E79),
    ("utildebelow", 0x1E75), ("uubengali", 0x098A), ("uudeva", 0x090A), ("uugujarati", 0x0A8A),
    ("uugurmukhi", 0x0A0A), ("uumatragurmukhi", 0x0A42), ("uuvowelsignbengali", 0x09C2),
    ("uuvowelsigndeva", 0x0942), ("uuvowelsigngujarati", 0x0AC2), ("uvowelsignbengali", 0x09C1),
    ("uvowelsigndeva", 0x0941), ("uvowelsigngujarati", 0x0AC1), ("v", 0x0076), ("vadeva", 0x0935),
    ("vagujarati", 0x0AB5), ("vagurmukhi", 0x0A35), ("vakatakana", 0x30F7), ("vav", 0x05D5),
    ("vavdagesh", 0xFB35), ("vavdagesh65", 0xFB35), ("vavdageshhebrew", 0xFB35),
    ("vavhebrew", 0x05D5), ("vavholam", 0xFB4B), ("vavholamhebrew", 0xFB4B),
    ("vavvavhebrew", 0x05F0), ("vavyodhebrew", 0x05F1), ("vcircle", 0x24E5), ("vdotbelow", 0x1E7F),
    ("vecyrillic", 0x0432), ("veharabic", 0x06A4), ("vehfinalarabic", 0xFB6B),
    ("vehinitialarabic", 0xFB6C), ("vehmedialarabic", 0xFB6D), ("vekatakana", 0x30F9),
    ("venus", 0x2640), ("verticalbar", 0x007C), ("verticallineabovecmb", 0x030D),
    ("verticallinebelowcmb", 0x0329), ("verticallinelowmod", 0x02CC), ("verticallinemod", 0x02C8),
    ("vewarmenian", 0x057E), ("vhook", 0x028B), ("vikatakana", 0x30F8), ("viramabengali", 0x09CD),
    ("viramadeva", 0x094D), ("viramagujarati", 0x0ACD), ("visargabengali", 0x0983),
    ("visargadeva", 0x0903), ("visargagujarati", 0x0A83), ("vmonospace", 0xFF56),
    ("voarmenian", 0x0578), ("voicediterationhiragana", 0x309E),
    ("voicediterationkatakana", 0x30FE), ("voicedmarkkana", 0x309B),
    ("voicedmarkkanahalfwidth", 0xFF9E), ("vokatakana", 0x30FA), ("vparen", 0x24B1),
    ("vtilde", 0x1E7D), ("vturned", 0x028C), ("vuhiragana", 0x3094), ("vukatakana", 0x30F4),
    ("w", 0x0077), ("wacute", 0x1E83), ("waekorean", 0x3159), ("wahiragana", 0x308F),
    ("wakatakana", 0x30EF), ("wakatakanahalfwidth", 0xFF9C), ("wakorean", 0x3158),
    ("wasmallhiragana", 0x308E), ("wasmallkatakana", 0x30EE), ("wattosquare", 0x3357),
    ("wavedash", 0x301C), ("wavyunderscorevertical", 0xFE34), ("wawarabic", 0x0648),
    ("wawfinalarabic", 0xFEEE), ("wawhamzaabovearabic", 0x0624),
    ("wawhamzaabovefinalarabic", 0xFE86), ("wbsquare", 0x33DD), ("wcircle", 0x24E6),
    ("wcircumflex", 0x0175), ("wdieresis", 0x1E85), ("wdotaccent", 0x1E87), ("wdotbelow", 0x1E89),
    ("wehiragana", 0x3091), ("weierstrass", 0x2118), ("wekatakana", 0x30F1), ("wekorean", 0x315E),
    ("weokorean", 0x315D), ("wgrave", 0x1E81), ("whitebullet", 0x25E6), ("whitecircle", 0x25CB),
    ("whitecircleinverse", 0x25D9), ("whitecornerbracketleft", 0x300E),
    ("whitecornerbracketleftvertical", 0xFE43), ("whitecornerbracketright", 0x300F),
    ("whitecornerbracketrightvertical", 0xFE44), ("whitediamond", 0x25C7),
    ("whitediamondcontainingblacksmalldiamond", 0x25C8), ("whitedownpointingsmalltriangle", 0x25BF),
    ("whitedownpointingtriangle", 0x25BD), ("whiteleftpointingsmalltriangle", 0x25C3),
    ("whiteleftpointingtriangle", 0x25C1), ("whitelenticularbracketleft", 0x3016),
    ("whitelenticularbracketright", 0x3017), ("whiterightpointingsmalltriangle", 0x25B9),
    ("whiterightpointingtriangle", 0x25B7), ("whitesmallsquare", 0x25AB),
    ("whitesmilingface", 0x263A), ("whitesquare", 0x25A1), ("whitestar", 0x2606),
    ("whitetelephone", 0x260F), ("whitetortoiseshellbracketleft", 0x3018),
    ("whitetortoiseshellbracketright", 0x3019), ("whiteuppointingsmalltriangle", 0x25B5),
    ("whiteuppointingtriangle", 0x25B3), ("wihiragana", 0x3090), ("wikatakana", 0x30F0),
    ("wikorean", 0x315F), ("wmonospace", 0xFF57), ("wohiragana", 0x3092), ("wokatakana", 0x30F2),
    ("wokatakanahalfwidth", 0xFF66), ("won", 0x20A9), ("wonmonospace", 0xFFE6),
    ("wowaenthai", 0x0E27), ("wparen", 0x24B2), ("wring", 0x1E98), ("wsuperior", 0x02B7),
    ("wturned", 0x028D), ("wynn", 0x01BF), ("x", 0x0078), ("xabovecmb", 0x033D),
    ("xbopomofo", 0x3112), ("xcircle", 0x24E7), ("xdieresis", 0x1E8D), ("xdotaccent", 0x1E8B),
    ("xeharmenian", 0x056D), ("xi", 0x03BE), ("xmonospace", 0xFF58), ("xparen", 0x24B3),
    ("xsuperior", 0x02E3), ("y", 0x0079), ("yaadosquare", 0x334E), ("yabengali", 0x09AF),
    ("yacute", 0x00FD), ("yadeva", 0x092F), ("yaekorean", 0x3152), ("yagujarati", 0x0AAF),
    ("yagurmukhi", 0x0A2F), ("yahiragana", 0x3084), ("yakatakana", 0x30E4),
    ("yakatakanahalfwidth", 0xFF94), ("yakorean", 0x3151), ("yamakkanthai", 0x0E4E),
    ("yasmallhiragana", 0x3083), ("yasmallkatakana", 0x30E3), ("yasmallkatakanahalfwidth", 0xFF6C),
    ("yatcyrillic", 0x0463), ("ycircle", 0x24E8), ("ycircumflex", 0x0177), ("ydieresis", 0x00FF),
    ("ydotaccent", 0x1E8F), ("ydotbelow", 0x1EF5), ("yeharabic", 0x064A),
    ("yehbarreearabic", 0x06D2), ("yehbarreefinalarabic", 0xFBAF), ("yehfinalarabic", 0xFEF2),
    ("yehhamzaabovearabic", 0x0626), ("yehhamzaabovefinalarabic", 0xFE8A),
    ("yehhamzaaboveinitialarabic", 0xFE8B), ("yehhamzaabovemedialarabic", 0xFE8C),
    ("yehinitialarabic", 0xFEF3), ("yehmedialarabic", 0xFEF4), ("yehmeeminitialarabic", 0xFCDD),
    ("yehmeemisolatedarabic", 0xFC58), ("yehnoonfinalarabic", 0xFC94),
    ("yehthreedotsbelowarabic", 0x06D1), ("yekorean", 0x3156), ("yen", 0x00A5),
    ("yenmonospace", 0xFFE5), ("yeokorean", 0x3155), ("yeorinhieuhkorean", 0x3186),
    ("yerahbenyomohebrew", 0x05AA), ("yerahbenyomolefthebrew", 0x05AA), ("yericyrillic", 0x044B),
    ("yerudieresiscyrillic", 0x04F9), ("yesieungkorean", 0x3181), ("yesieungpansioskorean", 0x3183),
    ("yesieungsioskorean", 0x3182), ("yetivhebrew", 0x059A), ("ygrave", 0x1EF3), ("yhook", 0x01B4),
    ("yhookabove", 0x1EF7), ("yiarmenian", 0x0575), ("yicyrillic", 0x0457), ("yikorean", 0x3162),
    ("yinyang", 0x262F), ("yiwnarmenian", 0x0582), ("ymonospace", 0xFF59), ("yod", 0x05D9),
    ("yoddagesh", 0xFB39), ("yoddageshhebrew", 0xFB39), ("yodhebrew", 0x05D9),
    ("yodyodhebrew", 0x05F2), ("yodyodpatahhebrew", 0xFB1F), ("yohiragana", 0x3088),
    ("yoikorean", 0x3189), ("yokatakana", 0x30E8), ("yokatakanahalfwidth", 0xFF96),
    ("yokorean", 0x315B), ("yosmallhiragana", 0x3087), ("yosmallkatakana", 0x30E7),
    ("yosmallkatakanahalfwidth", 0xFF6E), ("yotgreek", 0x03F3), ("yoyaekorean", 0x3188),
    ("yoyakorean", 0x3187), ("yoyakthai", 0x0E22), ("yoyingthai", 0x0E0D), ("yparen", 0x24B4),
    ("ypogegrammeni", 0x037A), ("ypogegrammenigreekcmb", 0x0345), ("yr", 0x01A6), ("yring", 0x1E99),
    ("ysuperior", 0x02B8), ("ytilde", 0x1EF9), ("yturned", 0x028E), ("yuhiragana", 0x3086),
    ("yuikorean", 0x318C), ("yukatakana", 0x30E6), ("yukatakanahalfwidth", 0xFF95),
    ("yukorean", 0x3160), ("yusbigcyrillic", 0x046B), ("yusbigiotifiedcyrillic", 0x046D),
    ("yuslittlecyrillic", 0x0467), ("yuslittleiotifiedcyrillic", 0x0469),
    ("yusmallhiragana", 0x3085), ("yusmallkatakana", 0x30E5), ("yusmallkatakanahalfwidth", 0xFF6D),
    ("yuyekorean", 0x318B), ("yuyeokorean", 0x318A), ("yyabengali", 0x09DF), ("yyadeva", 0x095F),
    ("z", 0x007A), ("zaarmenian", 0x0566), ("zacute", 0x017A), ("zadeva", 0x095B),
    ("zagurmukhi", 0x0A5B), ("zaharabic", 0x0638), ("zahfinalarabic", 0xFEC6),
    ("zahinitialarabic", 0xFEC7), ("zahiragana", 0x3056), ("zahmedialarabic", 0xFEC8),
    ("zainarabic", 0x0632), ("zainfinalarabic", 0xFEB0), ("zakatakana", 0x30B6),
    ("zaqefgadolhebrew", 0x0595), ("zaqefqatanhebrew", 0x0594), ("zarqahebrew", 0x0598),
    ("zayin", 0x05D6), ("zayindagesh", 0xFB36), ("zayindageshhebrew", 0xFB36),
    ("zayinhebrew", 0x05D6), ("zbopomofo", 0x3117), ("zcaron", 0x017E), ("zcircle", 0x24E9),
    ("zcircumflex", 0x1E91), ("zcurl", 0x0291), ("zdot", 0x017C), ("zdotaccent", 0x017C),
    ("zdotbelow", 0x1E93), ("zecyrillic", 0x0437), ("zedescendercyrillic", 0x0499),
    ("zedieresiscyrillic", 0x04DF), ("zehiragana", 0x305C), ("zekatakana", 0x30BC),
    ("zero", 0x0030), ("zeroarabic", 0x0660), ("zerobengali", 0x09E6), ("zerodeva", 0x0966),
    ("zerogujarati", 0x0AE6), ("zerogurmukhi", 0x0A66), ("zerohackarabic", 0x0660),
    ("zeroinferior", 0x2080), ("zeromonospace", 0xFF10), ("zerooldstyle", 0xF730),
    ("zeropersian", 0x06F0), ("zerosuperior", 0x2070), ("zerothai", 0x0E50),
    ("zerowidthjoiner", 0xFEFF), ("zerowidthnonjoiner", 0x200C), ("zerowidthspace", 0x200B),
    ("zeta", 0x03B6), ("zhbopomofo", 0x3113), ("zhearmenian", 0x056A), ("zhebrevecyrillic", 0x04C2),
    ("zhecyrillic", 0x0436), ("zhedescendercyrillic", 0x0497), ("zhedieresiscyrillic", 0x04DD),
    ("zihiragana", 0x3058), ("zikatakana", 0x30B8), ("zinorhebrew", 0x05AE), ("zlinebelow", 0x1E95),
    ("zmonospace", 0xFF5A), ("zohiragana", 0x305E), ("zokatakana", 0x30BE), ("zparen", 0x24B5),
    ("zretroflexhook", 0x0290), ("zstroke", 0x01B6), ("zuhiragana", 0x305A), ("zukatakana", 0x30BA),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(c: &Contour) -> Vec<(f32, f32, bool)> {
        c.nodes.iter().map(|n| (n.pt.x, n.pt.y, n.is_on_curve())).collect()
    }

    /// Wrap named plain charstrings (and subroutines) into a minimal `.pfa`.
    fn build_pfa(subrs: &[&[u8]], chars: &[(&str, &[u8])]) -> Vec<u8> {
        let protect = |plain: &[u8]| {
            let mut p = vec![0u8; 4];
            p.extend_from_slice(plain);
            type1_encrypt(&p, CHARSTRING_KEY)
        };
        let mut private: Vec<u8> = b"XXXXdup /Private 4 dict dup begin\n/lenIV 4 def\n".to_vec();
        private.extend_from_slice(format!("/Subrs {} array\n", subrs.len()).as_bytes());
        for (i, s) in subrs.iter().enumerate() {
            let e = protect(s);
            private.extend_from_slice(format!("dup {} {} RD ", i, e.len()).as_bytes());
            private.extend_from_slice(&e);
            private.extend_from_slice(b" NP\n");
        }
        private.extend_from_slice(format!("ND\n2 index /CharStrings {} dict dup begin\n", chars.len()).as_bytes());
        for (name, cs) in chars {
            let e = protect(cs);
            private.extend_from_slice(format!("/{} {} -| ", name, e.len()).as_bytes());
            private.extend_from_slice(&e);
            private.extend_from_slice(b" |-\n");
        }
        private.extend_from_slice(b"end\nend\n");
        let mut out = b"%!PS-AdobeFont-1.0: Test 1.0\n/FontName /Test-Bold def\n/FullName (Test Bold) def\n/FamilyName (Test) def\n/Weight (Bold) def\n/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\ndup 65 /A put\nreadonly def\ncurrentfile eexec\n".to_vec();
        for b in type1_encrypt(&private, EEXEC_KEY) {
            out.extend_from_slice(format!("{:02X}", b).as_bytes());
        }
        out.extend_from_slice(b"\n0000000000000000\ncleartomark\n");
        out
    }

    fn cs(items: &[i32]) -> Vec<u8> {
        // Positive values >= 1000 are operators (1000 + op, or 1200 + escaped op).
        let mut out = Vec::new();
        for &v in items {
            if v >= 1200 {
                out.extend_from_slice(&[12, (v - 1200) as u8]);
            } else if v >= 1000 {
                out.push((v - 1000) as u8);
            } else {
                push_t1_int(&mut out, v);
            }
        }
        out
    }

    #[test]
    fn eexec_and_charstring_encryption_round_trip() {
        let plain: Vec<u8> = (0..=255u8).chain([0, 255, 13, 10, 32]).collect();
        for key in [EEXEC_KEY, CHARSTRING_KEY] {
            let cipher = type1_encrypt(&plain, key);
            assert_ne!(cipher, plain);
            assert_eq!(type1_decrypt(&cipher, key), plain);
        }
        // Known vector: the first eexec byte of plaintext 0 is 0xD9 (55665 >> 8).
        assert_eq!(type1_encrypt(&[0], EEXEC_KEY), vec![0xD9]);
    }

    #[test]
    fn type1_charstring_with_subr_flex_and_seac() {
        const HSBW: i32 = 1013;
        const RMOVETO: i32 = 1021;
        const RLINETO: i32 = 1005;
        const HLINETO: i32 = 1006;
        const VLINETO: i32 = 1007;
        const CLOSEPATH: i32 = 1009;
        const CALLSUBR: i32 = 1010;
        const ENDCHAR: i32 = 1014;
        const DIV: i32 = 1212;
        const SEAC: i32 = 1206;
        let subrs: Vec<Vec<u8>> = vec![
            cs(&[3, 0, 1216, 1217, 1217, 1233, 1011]),
            cs(&[0, 1, 1216, 1011]),
            cs(&[0, 2, 1216, 1011]),
            cs(&[1011]),
            // subr 4: a 100 x 50 box drawn from the current point, using div for one operand
            cs(&[200, 2, DIV, HLINETO, 50, VLINETO, -100, HLINETO, CLOSEPATH, 1011]),
        ];
        // `a`: a box through subr 4. `acute`: a small triangle. `aacute`: seac of both.
        let a = cs(&[10, 400, HSBW, 0, 0, RMOVETO, 4, CALLSUBR, ENDCHAR]);
        let acute = cs(&[20, 300, HSBW, 0, 500, RMOVETO, 60, 0, RLINETO, -30, 80, RLINETO, CLOSEPATH, ENDCHAR]);
        let aacute = cs(&[10, 400, HSBW, 20, 30, 200, 97, 194, SEAC]);
        // `flexy`: a flex between (0,0) and (100,0) with a 10 unit bump, then a closing triangle.
        let flexy = cs(&[
            0, 500, HSBW, 0, 0, RMOVETO, 1, CALLSUBR, 50, 0, RMOVETO, 2, CALLSUBR, -30, 0, RMOVETO, 2, CALLSUBR, 15, 10,
            RMOVETO, 2, CALLSUBR, 15, 0, RMOVETO, 2, CALLSUBR, 15, 0, RMOVETO, 2, CALLSUBR, 15, -10, RMOVETO, 2,
            CALLSUBR, 20, 0, RMOVETO, 2, CALLSUBR, 50, 100, 0, 0, CALLSUBR, 0, 200, RLINETO, CLOSEPATH, ENDCHAR,
        ]);
        let subr_refs: Vec<&[u8]> = subrs.iter().map(|s| s.as_slice()).collect();
        let pfa = build_pfa(
            &subr_refs,
            &[(".notdef", &cs(&[0, 250, HSBW, ENDCHAR])), ("a", &a), ("acute", &acute), ("aacute", &aacute), ("flexy", &flexy)],
        );
        let font = parse_type1(&pfa).expect("parse");
        assert_eq!(font.font_name, "Test-Bold");
        assert_eq!(font.encoding[65], "A");
        assert_eq!(font.units_per_em(), 1000.0);

        let (box_a, w, _) = font.glyph("a").unwrap();
        assert_eq!(w, 400.0);
        assert_eq!(pts(&box_a[0]), vec![(10.0, 0.0, true), (110.0, 0.0, true), (110.0, 50.0, true), (10.0, 50.0, true)]);

        // seac: the base as is, the accent shifted by (sbx + adx - asb, ady) = (10 + 30 - 20, 200).
        let (comp, w, _) = font.glyph("aacute").unwrap();
        assert_eq!(w, 400.0);
        assert_eq!(comp.len(), 2);
        assert_eq!(pts(&comp[0]), pts(&box_a[0]));
        assert_eq!(pts(&comp[1]), vec![(40.0, 700.0, true), (100.0, 700.0, true), (70.0, 780.0, true)]);

        // flex: two curves, (0,0) -> (50,10) -> (100,0).
        let (flex, ..) = font.glyph("flexy").unwrap();
        assert_eq!(flex.len(), 1);
        assert_eq!(
            pts(&flex[0]),
            vec![
                (0.0, 0.0, true),
                (20.0, 0.0, false),
                (35.0, 10.0, false),
                (50.0, 10.0, true),
                (65.0, 10.0, false),
                (80.0, 0.0, false),
                (100.0, 0.0, true),
                (100.0, 200.0, true),
            ]
        );

        let project = import_type1_bytes(&pfa).expect("import");
        assert_eq!(project.family_name, "Test");
        assert_eq!(project.masters[0].name, "Bold");
        assert_eq!(project.masters[0].location["wght"], 700.0);
        assert_eq!(project.glyph_order[0], ".notdef");
        assert_eq!(project.glyphs["aacute"].unicode, Some(0xE1));
        assert_eq!(project.glyphs["a"].layers["Bold"].advance_width, 400.0);
    }

    fn curve_project() -> FontProject {
        let mut project = FontProject::new("Round Trip");
        project.glyphs.clear();
        project.kerning_pairs.clear();
        project.kerning_classes.clear();
        project.opentype_fea.clear();
        let metrics = project.masters[0].metrics.clone();
        project.set_single_master("Regular", 400.0, metrics);
        // `O`: a cubic lens; `Q`: the same with quadratic curves; `uni0B95`: a square.
        let cubic = Contour::new(
            vec![
                Node::on(50.0, 0.0, NodeKind::Corner),
                Node::off_cubic(200.0, -90.0),
                Node::off_cubic(400.0, -90.0),
                Node::on(550.0, 0.0, NodeKind::Corner),
                Node::off_cubic(400.0, 300.0),
                Node::off_cubic(200.0, 300.0),
            ],
            true,
        );
        let quad = Contour::new(
            vec![
                Node::on(60.0, 0.0, NodeKind::Corner),
                Node::off_quad(300.0, -150.0),
                Node::on(540.0, 0.0, NodeKind::Corner),
                Node::off_quad(300.0, 450.0),
            ],
            true,
        );
        for (name, uni, adv, contour) in [
            ("O", 0x4F, 600.0, cubic),
            ("Q", 0x51, 610.0, quad),
            ("ka-tamil", 0x0B95, 700.0, Contour::rect(100.0, 0.0, 500.0, 400.0)),
        ] {
            let mut g = Glyph::new(name, Some(uni));
            g.layers.insert("Regular".into(), GlyphLayer::new("Regular", adv, vec![Element::outline("o", vec![contour])]));
            project.glyphs.insert(name.into(), g);
        }
        project.glyph_order = vec!["O".into(), "Q".into(), "ka-tamil".into()];
        project.underline = Some((-120.0, 40.0));
        project
    }

    #[test]
    fn type1_export_import_round_trip() {
        let project = curve_project();
        for ascii in [false, true] {
            let bytes = compile_type1(&project, "Regular", ascii).expect("compile");
            assert_eq!(bytes[0] == 0x80, !ascii);
            if ascii {
                assert!(bytes.starts_with(b"%!PS-AdobeFont-1.0"));
                assert!(bytes.iter().all(|b| b.is_ascii()));
            }
            let back = import_type1_bytes(&bytes).expect("import");
            assert_eq!(back.family_name, "Round Trip");
            assert_eq!(back.masters[0].name, "Regular");
            assert_eq!(back.masters[0].metrics.upm, project.masters[0].metrics.upm);
            assert_eq!(back.underline, Some((-120.0, 40.0)));
            assert_eq!(back.glyph_order, [".notdef", "O", "Q", "uni0B95"]);
            assert_eq!(back.glyphs["uni0B95"].unicode, Some(0x0B95));
            assert_eq!(back.glyphs["O"].unicode, Some(0x4F));

            let o = &back.glyphs["O"].layers["Regular"];
            assert_eq!(o.advance_width, 600.0);
            let src = &project.glyphs["O"].layers["Regular"].elements[0].contours[0];
            assert_eq!(pts(&o.elements[0].contours[0]), pts(src));

            // The quadratic contour comes back as its exact cubic (rounded to the grid).
            let q = &back.glyphs["Q"].layers["Regular"];
            assert_eq!(q.advance_width, 610.0);
            assert_eq!(
                pts(&q.elements[0].contours[0]),
                vec![
                    (60.0, 0.0, true),
                    (220.0, -100.0, false),
                    (380.0, -100.0, false),
                    (540.0, 0.0, true),
                    (380.0, 300.0, false),
                    (220.0, 300.0, false),
                ]
            );
            assert_eq!(back.glyphs[".notdef"].layers["Regular"].elements[0].contours.len(), 2);
        }
    }

    #[test]
    fn cff_import_of_exported_otf() {
        let project = curve_project();
        let otf = crate::otf_cff::compile_static_otf(&project, "Regular");
        let back = crate::importers::import_ttf_bytes(&otf).expect("import otf");
        assert_eq!(back.masters[0].name, "Regular");
        // A font cannot hold the hyphen, so that name is made from the code point.
        for (name, held) in [("O", "O"), ("Q", "Q"), ("ka-tamil", "uni0B95")] {
            assert!(back.glyphs.contains_key(held), "missing {}", held);
            assert_eq!(back.glyphs[held].unicode, project.glyphs[name].unicode);
            assert_eq!(
                back.glyphs[held].layers["Regular"].advance_width,
                project.glyphs[name].layers["Regular"].advance_width
            );
        }
        let o = &back.glyphs["O"].layers["Regular"].elements[0].contours[0];
        assert_eq!(pts(o), pts(&project.glyphs["O"].layers["Regular"].elements[0].contours[0]));
        assert!(o.nodes.iter().any(|n| n.kind == NodeKind::OffCurveCubic));
        let q = &back.glyphs["Q"].layers["Regular"].elements[0].contours[0];
        assert_eq!((q.nodes[1].pt.x, q.nodes[1].pt.y), (220.0, -100.0));
        assert_eq!(back.glyph_order[0], ".notdef");
    }

    #[test]
    fn blended_values_follow_the_weights_and_points_stay_matched() {
        let none = CffIndex::empty();
        // 100 +50 per unit of region 0, -20 of region 1, then a line that has no length by default.
        let n = |v: i32| (v + 139) as u8;
        let code = [n(100), n(0), n(50), n(-20), n(0), n(0), n(2), 16, 21, n(0), n(30), n(0), n(1), 16, n(0), 5, n(40), n(60), 5];
        let run = |w: [f32; 2]| {
            let sets = vec![w.to_vec()];
            let mut path = PathBuilder { keep: true, ..PathBuilder::default() };
            let mut t2 = Type2::new(&none, &none, &mut path);
            t2.width_seen = true;
            t2.vary = Some((&sets, 0));
            t2.run(&code, 0).unwrap();
            path.finish()
        };
        let mut masters = vec![run([0.0, 0.0]), run([1.0, 0.5])];
        tidy_together(&mut masters);
        assert_eq!(pts(&masters[0][0]), [(100.0, 0.0, true), (100.0, 0.0, true), (140.0, 60.0, true)]);
        assert_eq!(pts(&masters[1][0]), [(140.0, 0.0, true), (170.0, 0.0, true), (210.0, 60.0, true)]);
        let mut alike = vec![masters[0].clone(), masters[0].clone()];
        tidy_together(&mut alike);
        assert_eq!(alike[0][0].nodes.len(), 2);
        assert!(Cff2::parse(&[2, 0, 5, 0, 0]).is_err());
    }

    #[test]
    fn type2_operators_and_malformed_input() {
        // hstemhm + hintmask (one mask byte), then curves in several operator forms.
        let none = CffIndex::empty();
        let mut code: Vec<u8> = Vec::new();
        let mut put = |vals: &[i32], op: &[u8]| {
            for &v in vals {
                code.extend_from_slice(&[28, (v >> 8) as u8, v as u8]);
            }
            code.extend_from_slice(op);
        };
        put(&[500, 0, 10, 20, 10], &[18]); // width 500 + two hstems
        put(&[0, 10], &[19, 0xC0]); // implied vstem + hintmask
        put(&[100, 100], &[21]); // rmoveto
        put(&[100, 50, 50, 100], &[31]); // hvcurveto -> (250,250)
        put(&[-50, 0], &[5]); // rlineto -> (200,250)
        put(&[10, 20, 30, -10, 30, -20, -5], &[12, 34]); // hflex -> (220,280) -> (225,250)
        put(&[], &[14]);
        let mut path = PathBuilder::default();
        let mut t2 = Type2::new(&none, &none, &mut path);
        t2.run(&code, 0).expect("run");
        let contours = path.finish();
        assert_eq!(contours.len(), 1);
        let p = pts(&contours[0]);
        assert_eq!(p[0], (100.0, 100.0, true));
        assert_eq!(p[3], (250.0, 250.0, true));
        assert_eq!(p[4], (200.0, 250.0, true));
        assert_eq!(p[7], (220.0, 280.0, true));
        assert_eq!(p[10], (225.0, 250.0, true));

        // Malformed input gives errors, not panics.
        assert!(read_cff(&[]).is_err());
        assert!(read_cff(&[2, 0, 5, 0, 0]).is_err());
        assert!(read_cff(&[1, 0, 4, 1, 0, 9, 9, 9]).is_err());
        assert!(parse_type1(b"%!PS-AdobeFont-1.0\ncurrentfile eexec\nzz").is_err());
        assert!(parse_type1(&[0x80, 1, 255, 255, 255, 255]).is_err());
        let mut path = PathBuilder::default();
        let mut t2 = Type2::new(&none, &none, &mut path);
        assert!(t2.run(&[139, 10], 0).is_err()); // call of a missing subroutine
        let otf = crate::otf_cff::compile_static_otf(&curve_project(), "Regular");
        for cut in (0..otf.len()).step_by(37) {
            let _ = crate::importers::import_ttf_bytes(&otf[..cut]);
        }
        let pfb = compile_type1(&curve_project(), "Regular", false).unwrap();
        for cut in (0..pfb.len()).step_by(23) {
            let _ = import_type1_bytes(&pfb[..cut]);
        }
    }
}
