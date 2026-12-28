//! TrueType instructions kept or written by hand: the font-wide programs, the control values of
//! every master and one program per glyph; their text form; and the actions that edit them.
//!
//! A program names points by number, so each one remembers how the points of its glyph were
//! laid out. Moving points keeps it valid; adding or removing them leaves it out at export until
//! it is accepted for the new outline.

use crate::model::FontProject;
use crate::tt_hinter::HintLimits;
use crate::tt_interp::{self, Mode, Sized};
use std::collections::BTreeMap;

/// Font-wide instructions. A project without them is hinted automatically.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FontCode {
    pub fpgm: Vec<u8>,
    pub prep: Vec<u8>,
    /// Control values of the default master, and of the masters where they differ.
    pub cvt: Vec<i16>,
    pub masters: BTreeMap<String, Vec<i16>>,
    pub gasp: Vec<u8>,
    pub limits: Limits,
    /// Bits 2 to 4 of `head.flags`: what instructions may depend on.
    pub flags: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub zones: u16,
    pub twilight: u16,
    pub storage: u16,
    pub functions: u16,
    pub defined: u16,
    pub stack: u16,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { zones: 2, twilight: 16, storage: 64, functions: 64, defined: 0, stack: 256 }
    }
}

impl From<HintLimits> for Limits {
    fn from(l: HintLimits) -> Self {
        Limits { zones: l.max_zones, twilight: l.max_twilight_points, storage: l.max_storage, functions: l.max_function_defs, defined: 0, stack: l.max_stack_elements }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GlyphCode {
    pub code: Vec<u8>,
    /// See [`shape_of`] and [`shape_of_parts`].
    pub shape: String,
}

impl FontCode {
    pub fn cvt_in(&self, master: &str) -> &[i16] {
        self.masters.get(master).unwrap_or(&self.cvt)
    }

    /// Control values of a mix of masters.
    pub fn mixed(&self, weights: &[(String, f32)]) -> Vec<i16> {
        let at = |i: usize| {
            let b = self.cvt[i] as f32;
            weights.iter().fold(b, |v, (m, k)| v + (self.cvt_in(m).get(i).map_or(b, |c| *c as f32) - b) * k).round() as i16
        };
        (0..self.cvt.len()).map(at).collect()
    }

    pub fn scale(&mut self, k: f32) {
        self.masters.values_mut().flatten().chain(&mut self.cvt).for_each(|v| *v = (*v as f32 * k).round().clamp(-32000.0, 32000.0) as i16);
    }
}

// ----------------------------------------------------------------------------
// Layout of the points
// ----------------------------------------------------------------------------

type Point = (i16, i16, bool);

fn corner(points: impl Iterator<Item = (i16, i16)>) -> usize {
    points.enumerate().min_by_key(|(_, p)| p.0 as i32 + p.1 as i32).map_or(0, |p| p.0)
}

/// On-curve (1) and off-curve (0) points of every contour, and which one is lowest and leftmost:
/// that tells when a contour starts elsewhere or runs the other way.
pub fn shape_of(contours: &[Vec<Point>]) -> String {
    let one = |c: &Vec<Point>| format!("{}:{}", c.iter().map(|p| if p.2 { '1' } else { '0' }).collect::<String>(), corner(c.iter().map(|p| (p.0, p.1))));
    contours.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// Parts of a composite with their flags.
pub fn shape_of_parts<'a>(parts: impl IntoIterator<Item = (&'a str, u16)>) -> String {
    parts.into_iter().map(|(n, f)| format!("={}:{:x}", n, f)).collect::<Vec<_>>().join(" ")
}

/// Flags of the parts when these are the parts the program was written for.
pub fn part_flags(shape: &str, parts: &[&str]) -> Option<Vec<u16>> {
    let words: Vec<(&str, &str)> = shape.split(' ').map(|w| w.strip_prefix('=')?.rsplit_once(':')).collect::<Option<_>>()?;
    let same = words.iter().map(|w| w.0).eq(parts.iter().copied());
    same.then(|| words.iter().map(|w| u16::from_str_radix(w.1, 16).unwrap_or(0) & 0x0604).collect())
}

/// Which of the fully written out points stands for each point of `shape`, contour by contour.
/// `masters` has the glyph in every master, the home one first. `None` when they do not fit.
pub fn order(shape: &str, masters: &[Vec<Vec<Point>>]) -> Option<Vec<Vec<usize>>> {
    let home = masters.first()?;
    let words: Vec<&str> = shape.split(' ').filter(|w| !w.is_empty()).collect();
    if words.len() != home.len() || shape.starts_with('=') || masters.iter().any(|m| m.len() != home.len()) {
        return None;
    }
    let mut out = Vec::new();
    for (k, w) in words.iter().enumerate() {
        let (flags, low) = w.split_once(':')?;
        let on: Vec<bool> = flags.bytes().map(|b| b == b'1').collect();
        let n = on.len();
        // Points in the order of the program, with the implied ones between two control points.
        let mut all: Vec<Option<usize>> = Vec::new();
        for i in 0..n {
            all.push(Some(i));
            if !on[i] && !on[(i + 1) % n] {
                all.push(None);
            }
        }
        let is_on = |p: &Option<usize>| p.is_none_or(|i| on[i]);
        let start = all.iter().position(is_on)?;
        all.rotate_left(start);
        // Implied points may be written out or not.
        let mut order = vec![0; n];
        let mut implied = Vec::new();
        let mut at = 0;
        for p in &all {
            match (p, home[k].get(at)) {
                (Some(i), Some(q)) if q.2 == on[*i] => order[*i] = at,
                (None, Some(q)) if q.2 => implied.push(at),
                (None, _) => continue,
                _ => return None,
            }
            at += 1;
        }
        let fits = |c: &Vec<Point>| {
            let half = |i: usize| {
                let (a, p, b) = (c[(i + c.len() - 1) % c.len()], c[i], c[(i + 1) % c.len()]);
                let mid = |a: i16, p: i16, b: i16| (2 * p as i32 - a as i32 - b as i32).abs() <= 2;
                mid(a.0, p.0, b.0) && mid(a.1, p.1, b.1)
            };
            c.len() == at && c.iter().map(|p| p.2).eq(home[k].iter().map(|p| p.2)) && implied.iter().all(|i| half(*i))
        };
        if !masters.iter().all(|m| fits(&m[k])) {
            return None;
        }
        if corner(order.iter().map(|&i| (home[k][i].0, home[k][i].1))) != low.parse().ok()? {
            return None;
        }
        out.push(order);
    }
    Some(out)
}

// ----------------------------------------------------------------------------
// Text form
// ----------------------------------------------------------------------------

/// Name, first opcode, variants, and what it does.
type Op = (&'static str, u8, &'static [&'static str], &'static str);

const NONE: &[&str] = &[""];
const AXIS: &[&str] = &["y-axis", "x-axis"];
const TURN: &[&str] = &["parallel", "orthog"];
const RND: &[&str] = &["no-rnd", "rnd"];
const REF: &[&str] = &["rp2", "rp1"];
const COLOUR: &[&str] = &["grey", "black", "white", "reserved"];

#[rustfmt::skip]
const OPS: &[Op] = &[
    ("SVTCA", 0x00, AXIS, "Measure and move along one axis from here on."),
    ("SPVTCA", 0x02, AXIS, "Measure along one axis."),
    ("SFVTCA", 0x04, AXIS, "Move along one axis."),
    ("SPVTL", 0x06, TURN, "Measure along the line through two points."),
    ("SFVTL", 0x08, TURN, "Move along the line through two points."),
    ("SPVFS", 0x0A, NONE, "Measure along a direction taken from the stack."),
    ("SFVFS", 0x0B, NONE, "Move along a direction taken from the stack."),
    ("GPV", 0x0C, NONE, "Push the direction of measuring."),
    ("GFV", 0x0D, NONE, "Push the direction of moving."),
    ("SFVTPV", 0x0E, NONE, "Move in the direction of measuring."),
    ("ISECT", 0x0F, NONE, "Put a point where two lines cross."),
    ("SRP0", 0x10, NONE, "Make a point reference point 0."),
    ("SRP1", 0x11, NONE, "Make a point reference point 1."),
    ("SRP2", 0x12, NONE, "Make a point reference point 2."),
    ("SZP0", 0x13, NONE, "Zone pointer 0: 1 for the glyph, 0 for the twilight zone."),
    ("SZP1", 0x14, NONE, "Zone pointer 1: 1 for the glyph, 0 for the twilight zone."),
    ("SZP2", 0x15, NONE, "Zone pointer 2: 1 for the glyph, 0 for the twilight zone."),
    ("SZPS", 0x16, NONE, "All zone pointers: 1 for the glyph, 0 for the twilight zone."),
    ("SLOOP", 0x17, NONE, "The next instruction repeats for that many points."),
    ("RTG", 0x18, NONE, "Round to whole pixels from here on."),
    ("RTHG", 0x19, NONE, "Round to the middle of pixels from here on."),
    ("SMD", 0x1A, NONE, "Smallest distance that is kept, in 1/64 pixel."),
    ("ELSE", 0x1B, NONE, "Otherwise."),
    ("JMPR", 0x1C, NONE, "Jump by a number of bytes."),
    ("SCVTCI", 0x1D, NONE, "How far a control value may be off before the outline wins."),
    ("SSWCI", 0x1E, NONE, "How near a distance must be to the single width to take it."),
    ("SSW", 0x1F, NONE, "Set the single width."),
    ("DUP", 0x20, NONE, "Push the top number once more."),
    ("POP", 0x21, NONE, "Drop the top number."),
    ("CLEAR", 0x22, NONE, "Empty the stack."),
    ("SWAP", 0x23, NONE, "Swap the two top numbers."),
    ("DEPTH", 0x24, NONE, "Push how many numbers are on the stack."),
    ("CINDEX", 0x25, NONE, "Copy a number from deeper in the stack."),
    ("MINDEX", 0x26, NONE, "Move a number up from deeper in the stack."),
    ("ALIGNPTS", 0x27, NONE, "Bring two points to the middle between them."),
    ("UTP", 0x29, NONE, "Forget that a point was moved."),
    ("LOOPCALL", 0x2A, NONE, "Call a function many times."),
    ("CALL", 0x2B, NONE, "Call a function of fpgm."),
    ("FDEF", 0x2C, NONE, "Start of a function."),
    ("ENDF", 0x2D, NONE, "End of a function."),
    ("MDAP", 0x2E, RND, "Touch a point, rounding it to the grid with rnd; it becomes reference point 0 and 1."),
    ("IUP", 0x30, &["y", "x"], "Let all untouched points follow the touched ones."),
    ("SHP", 0x32, REF, "Shift points as far as a reference point moved."),
    ("SHC", 0x34, REF, "Shift a contour as far as a reference point moved."),
    ("SHZ", 0x36, REF, "Shift a zone as far as a reference point moved."),
    ("SHPIX", 0x38, NONE, "Shift points by a distance in 1/64 pixel."),
    ("IP", 0x39, NONE, "Keep points in proportion between reference points 1 and 2."),
    ("MSIRP", 0x3A, &["no-rp0", "rp0"], "Put a point at a distance from reference point 0."),
    ("ALIGNRP", 0x3C, NONE, "Bring points level with reference point 0."),
    ("RTDG", 0x3D, NONE, "Round to half pixels from here on."),
    ("MIAP", 0x3E, RND, "Put a point at a control value, with rnd rounded; it becomes reference point 0 and 1."),
    ("WS", 0x42, NONE, "Write a number to storage."),
    ("RS", 0x43, NONE, "Read a number from storage."),
    ("WCVTP", 0x44, NONE, "Write a control value in 1/64 pixel."),
    ("RCVT", 0x45, NONE, "Read a control value."),
    ("GC", 0x46, &["cur", "orig"], "Push the position of a point."),
    ("SCFS", 0x48, NONE, "Put a point at a position."),
    ("MD", 0x49, &["grid", "orig"], "Push the distance between two points."),
    ("MPPEM", 0x4B, NONE, "Push the size in pixels per em."),
    ("MPS", 0x4C, NONE, "Push the size in points."),
    ("FLIPON", 0x4D, NONE, "Let control values take the sign of the distance."),
    ("FLIPOFF", 0x4E, NONE, "Control values keep their sign."),
    ("DEBUG", 0x4F, NONE, "For debuggers only."),
    ("LT", 0x50, NONE, "Is the lower number less than the top one?"),
    ("LTEQ", 0x51, NONE, "Is it less or equal?"),
    ("GT", 0x52, NONE, "Is it greater?"),
    ("GTEQ", 0x53, NONE, "Is it greater or equal?"),
    ("EQ", 0x54, NONE, "Are the two numbers equal?"),
    ("NEQ", 0x55, NONE, "Do the two numbers differ?"),
    ("ODD", 0x56, NONE, "Is the rounded number an odd number of pixels?"),
    ("EVEN", 0x57, NONE, "Is the rounded number an even number of pixels?"),
    ("IF", 0x58, NONE, "Go on only when the top number is not 0."),
    ("EIF", 0x59, NONE, "End of IF."),
    ("AND", 0x5A, NONE, "Are both not 0?"),
    ("OR", 0x5B, NONE, "Is one of them not 0?"),
    ("NOT", 0x5C, NONE, "1 for 0, and 0 for all others."),
    ("DELTAP1", 0x5D, NONE, "Move single points at single sizes, from the delta base on."),
    ("SDB", 0x5E, NONE, "Set the delta base: the first size of the deltas."),
    ("SDS", 0x5F, NONE, "Set the delta shift: one step is 1 pixel, halved that many times."),
    ("ADD", 0x60, NONE, "Add two numbers."),
    ("SUB", 0x61, NONE, "Take the top number from the one below."),
    ("DIV", 0x62, NONE, "Divide by the top number."),
    ("MUL", 0x63, NONE, "Multiply two numbers."),
    ("ABS", 0x64, NONE, "Drop the sign."),
    ("NEG", 0x65, NONE, "Change the sign."),
    ("FLOOR", 0x66, NONE, "Round down to whole pixels."),
    ("CEILING", 0x67, NONE, "Round up to whole pixels."),
    ("ROUND", 0x68, COLOUR, "Round a number the way set before."),
    ("NROUND", 0x6C, COLOUR, "Keep a number as it is."),
    ("WCVTF", 0x70, NONE, "Write a control value in font units."),
    ("DELTAP2", 0x71, NONE, "Like DELTAP1, for sizes 16 higher."),
    ("DELTAP3", 0x72, NONE, "Like DELTAP1, for sizes 32 higher."),
    ("DELTAC1", 0x73, NONE, "Change control values at single sizes, from the delta base on."),
    ("DELTAC2", 0x74, NONE, "Like DELTAC1, for sizes 16 higher."),
    ("DELTAC3", 0x75, NONE, "Like DELTAC1, for sizes 32 higher."),
    ("SROUND", 0x76, NONE, "Round in a way of your own."),
    ("S45ROUND", 0x77, NONE, "Round in a way of your own along diagonals."),
    ("JROT", 0x78, NONE, "Jump when the top number is not 0."),
    ("JROF", 0x79, NONE, "Jump when the top number is 0."),
    ("ROFF", 0x7A, NONE, "No rounding from here on."),
    ("RUTG", 0x7C, NONE, "Round up from here on."),
    ("RDTG", 0x7D, NONE, "Round down from here on."),
    ("SANGW", 0x7E, NONE, "Does nothing today."),
    ("AA", 0x7F, NONE, "Does nothing today."),
    ("FLIPPT", 0x80, NONE, "Turn on-curve points into off-curve ones and back."),
    ("FLIPRGON", 0x81, NONE, "Make a range of points on-curve."),
    ("FLIPRGOFF", 0x82, NONE, "Make a range of points off-curve."),
    ("SCANCTRL", 0x85, NONE, "When to fill gaps in thin strokes."),
    ("SDPVTL", 0x86, TURN, "Measure along a line, also in the unhinted outline."),
    ("GETINFO", 0x88, NONE, "Ask the rasterizer what it is and does."),
    ("IDEF", 0x89, NONE, "Define an instruction."),
    ("ROLL", 0x8A, NONE, "Turn the three top numbers round."),
    ("MAX", 0x8B, NONE, "The greater of two numbers."),
    ("MIN", 0x8C, NONE, "The smaller of two numbers."),
    ("SCANTYPE", 0x8D, NONE, "How to fill gaps in thin strokes."),
    ("INSTCTRL", 0x8E, NONE, "Turn instructions of glyphs off, or ClearType habits."),
    ("GETVARIATION", 0x91, NONE, "Push the place on every axis."),
    ("GETDATA", 0x92, NONE, "Push the number 17."),
];

const MDRP_HELP: &str = "Put a point at its own distance from reference point 0: min keeps a pixel, rnd rounds.";
const MIRP_HELP: &str = "Put a point at a control value's distance from reference point 0: min keeps a pixel, rnd rounds.";

/// One line of a program.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Where its bytes start.
    pub at: usize,
    pub text: String,
    /// How deep it is inside `IF` and `FDEF`.
    pub depth: usize,
}

fn op_text(op: u8) -> Option<String> {
    if op >= 0xC0 {
        let f = |bit: u8, on: &'static str, off: &'static str| if op & bit != 0 { on } else { off };
        let words = [f(16, "rp0", "no-rp0"), f(8, "min", "no-min"), f(4, "rnd", "no-rnd"), COLOUR[(op & 3) as usize]];
        return Some(format!("{}[{}]", if op < 0xE0 { "MDRP" } else { "MIRP" }, words.join(",")));
    }
    let (name, first, variants, _) = OPS.iter().find(|o| (o.1..o.1 + o.2.len() as u8).contains(&op))?;
    let v = variants[(op - first) as usize];
    Some(if v.is_empty() { name.to_string() } else { format!("{}[{}]", name, v) })
}

/// What the instruction on a line does.
pub fn help(line: &str) -> &'static str {
    let name = line.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
    match name {
        "PUSHB" | "NPUSHB" | "PUSHW" | "NPUSHW" | "PUSH" => "Put numbers on the stack; the last one is used first.",
        "MDRP" => MDRP_HELP,
        "MIRP" => MIRP_HELP,
        "BYTE" => "Bytes that are not instructions.",
        _ => OPS.iter().find(|o| o.0 == name).map_or("", |o| o.3),
    }
}

/// A program as text, one instruction a line. [`assemble`] gives the same bytes back.
pub fn disassemble(code: &[u8]) -> Vec<Line> {
    let mut out = Vec::new();
    let (mut at, mut depth) = (0usize, 0usize);
    while at < code.len() {
        let op = code[at];
        let end = at + tt_interp::length(code, at);
        let numbers = |from: usize, words: bool| -> String {
            let d = &code[from..end];
            let v: Vec<String> = if words { d.chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]]).to_string()).collect() } else { d.iter().map(|b| b.to_string()).collect() };
            v.join(" ")
        };
        let text = if end > code.len() {
            let rest: Vec<String> = code[at..].iter().map(|b| b.to_string()).collect();
            out.push(Line { at, text: format!("BYTE {}", rest.join(" ")), depth });
            break;
        } else {
            match op {
                0x40 => format!("NPUSHB {}", numbers(at + 2, false)),
                0x41 => format!("NPUSHW {}", numbers(at + 2, true)),
                0xB0..=0xB7 => format!("PUSHB {}", numbers(at + 1, false)),
                0xB8..=0xBF => format!("PUSHW {}", numbers(at + 1, true)),
                _ => op_text(op).unwrap_or_else(|| format!("BYTE {}", op)),
            }
        };
        if matches!(op, 0x59 | 0x2D | 0x1B) {
            depth = depth.saturating_sub(1);
        }
        out.push(Line { at, text: text.trim_end().to_string(), depth });
        if matches!(op, 0x58 | 0x2C | 0x89 | 0x1B) {
            depth += 1;
        }
        at = end;
    }
    out
}

pub fn text(code: &[u8]) -> String {
    disassemble(code).iter().map(|l| format!("{}{}\n", "  ".repeat(l.depth), l.text)).collect()
}

/// Bytes for text such as `PUSHB 3 5`, `MIRP[rp0,min,rnd,black]`. Also reads the style of `ttx`
/// (`MIRP[11101]`, numbers on their own line, comments), and `PUSH`, which picks the shortest
/// form. Instructions stand on lines of their own or apart by `;`.
pub fn assemble(text: &str) -> Result<Vec<u8>, String> {
    let mut clean = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("/*") {
        clean += before;
        clean.push(' ');
        rest = after.split_once("*/").ok_or("a comment does not end")?.1;
    }
    clean += rest;
    let clean: String = clean.lines().map(|l| format!("{}\n", l.split('#').next().unwrap_or(""))).collect();
    // Words, with everything in brackets as part of the name before it.
    let mut words: Vec<(String, Option<String>)> = Vec::new();
    let mut chars = clean.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() || c == ';' {
            continue;
        }
        if c == '[' {
            let inside: String = chars.by_ref().take_while(|c| *c != ']').collect();
            let last = words.last_mut().filter(|w| w.1.is_none()).ok_or("a bracket without an instruction before it")?;
            last.1 = Some(inside.replace(' ', ""));
            continue;
        }
        let mut w = String::from(c);
        while let Some(c) = chars.next_if(|c| !c.is_whitespace() && *c != ';' && *c != '[') {
            w.push(c);
        }
        words.push((w, None));
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let (word, flags) = &words[i];
        i += 1;
        let name = word.to_uppercase();
        let from = i;
        while i < words.len() && words[i].1.is_none() && words[i].0.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
            i += 1;
        }
        let numbers: Vec<i32> = words[from..i].iter().map(|w| w.0.parse().map_err(|_| format!("`{}` is not a whole number", w.0))).collect::<Result<_, _>>()?;
        if matches!(name.as_str(), "PUSH" | "PUSHB" | "NPUSHB" | "PUSHW" | "NPUSHW" | "BYTE") {
            push(&mut out, &name, &numbers)?;
            continue;
        }
        if name.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
            return Err(format!("the number {} belongs to no instruction; put PUSH before it", word));
        }
        if let Some(n) = numbers.first() {
            return Err(format!("{} takes no number: put `PUSH {}` before it", name, n));
        }
        out.push(opcode(&name, flags.as_deref())?);
    }
    Ok(out)
}

fn push(out: &mut Vec<u8>, name: &str, numbers: &[i32]) -> Result<(), String> {
    let bytes = numbers.iter().all(|v| (0..256).contains(v));
    if let Some(v) = numbers.iter().find(|v| i16::try_from(**v).is_err() || (!bytes && matches!(name, "PUSHB" | "NPUSHB" | "BYTE") && !(0..256).contains(*v))) {
        return Err(format!("{} does not fit into {}", v, name));
    }
    if name == "BYTE" {
        out.extend(numbers.iter().map(|v| *v as u8));
        return Ok(());
    }
    let wide = if name == "PUSH" { !bytes } else { name.ends_with('W') };
    let most = if name == "PUSH" || name.starts_with('N') { 255 } else { 8 };
    if numbers.len() > most && name != "PUSH" || numbers.is_empty() && !name.starts_with('N') {
        return Err(format!("{} takes 1 to {} numbers", name, most));
    }
    for part in if numbers.is_empty() { vec![numbers] } else { numbers.chunks(255).collect() } {
        if name.starts_with('N') || part.len() > 8 {
            out.extend([0x40 + wide as u8, part.len() as u8]);
        } else {
            out.push(if wide { 0xB8 } else { 0xB0 } + part.len() as u8 - 1);
        }
        for v in part {
            if wide {
                out.extend((*v as i16).to_be_bytes());
            } else {
                out.push(*v as u8);
            }
        }
    }
    Ok(())
}

fn opcode(name: &str, flags: Option<&str>) -> Result<u8, String> {
    let flags = flags.unwrap_or("");
    let bits = || Some(flags).filter(|f| !f.is_empty() && f.bytes().all(|b| matches!(b, b'0' | b'1'))).and_then(|f| u8::from_str_radix(f, 2).ok());
    let words: Vec<String> = flags.split(',').filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect();
    if name == "MDRP" || name == "MIRP" {
        let mut v = match bits() {
            Some(b) if b < 32 => return Ok(if name == "MDRP" { 0xC0 } else { 0xE0 } + b),
            _ => 0,
        };
        for w in &words {
            v |= match w.as_str() {
                "rp0" => 16,
                "min" => 8,
                "rnd" => 4,
                "no-rp0" | "no-min" | "no-rnd" => 0,
                w => COLOUR.iter().position(|c| *c == w || (w == "gray" && *c == "grey")).ok_or_else(|| format!("{} has no `{}`; use rp0, min, rnd and grey, black or white", name, w))? as u8,
            };
        }
        return Ok(if name == "MDRP" { 0xC0 } else { 0xE0 } + v);
    }
    let &(_, first, variants, _) = OPS.iter().find(|o| o.0 == name).ok_or_else(|| format!("there is no instruction `{}`", name))?;
    if let Some(b) = bits().filter(|b| (*b as usize) < variants.len()) {
        return Ok(first + b);
    }
    match &words[..] {
        [] => Ok(first),
        [w] => variants.iter().position(|v| v == w || v.strip_suffix("-axis") == Some(w)).map(|i| first + i as u8).ok_or_else(|| format!("{} takes {}", name, if variants == NONE { "nothing in brackets".to_string() } else { variants.join(" or ") })),
        _ => Err(format!("{} takes {}", name, variants.join(" or "))),
    }
}

// ----------------------------------------------------------------------------
// Project file
// ----------------------------------------------------------------------------

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{:02x}", b)).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes().chunks_exact(2).filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect()
}

pub fn to_text(f: &Option<FontCode>) -> String {
    let Some(f) = f else { return String::new() };
    let list = |v: &[i16]| v.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
    let l = &f.limits;
    let mut out = format!("limits\t{} {} {} {} {} {} {}\n", l.zones, l.twilight, l.storage, l.functions, l.defined, l.stack, f.flags);
    for (k, v) in [("fpgm", &f.fpgm), ("prep", &f.prep), ("gasp", &f.gasp)] {
        out += &format!("{}\t{}\n", k, hex(v));
    }
    out += &format!("cvt\t{}\n", list(&f.cvt));
    f.masters.iter().for_each(|(m, v)| out += &format!("cvt\t{}\t{}\n", list(v), m));
    out
}

pub fn from_text(text: &str) -> Option<FontCode> {
    let mut f = FontCode::default();
    for l in text.lines() {
        let mut p = l.splitn(3, '\t');
        let (k, v, m) = (p.next()?, p.next().unwrap_or(""), p.next());
        let n: Vec<i32> = if k == "cvt" || k == "limits" { v.split(' ').filter_map(|v| v.parse().ok()).collect() } else { Vec::new() };
        match (k, m) {
            ("limits", _) if n.len() == 7 => {
                let u = |i: usize| n[i] as u16;
                (f.limits, f.flags) = (Limits { zones: u(0), twilight: u(1), storage: u(2), functions: u(3), defined: u(4), stack: u(5) }, u(6));
            }
            ("fpgm", _) => f.fpgm = unhex(v),
            ("prep", _) => f.prep = unhex(v),
            ("gasp", _) => f.gasp = unhex(v),
            ("cvt", None) => f.cvt = n.iter().map(|v| *v as i16).collect(),
            ("cvt", Some(m)) => drop(f.masters.insert(m.to_string(), n.iter().map(|v| *v as i16).collect())),
            _ => {}
        }
    }
    (!text.is_empty()).then_some(f)
}

pub fn glyph_to_text(g: &GlyphCode) -> String {
    format!("{}\t{}", hex(&g.code), g.shape)
}

pub fn glyph_from_text(t: &str) -> Option<GlyphCode> {
    t.split_once('\t').map(|(c, s)| GlyphCode { code: unhex(c), shape: s.to_string() })
}

// ----------------------------------------------------------------------------
// Looking at the result
// ----------------------------------------------------------------------------

/// A font ready to hint glyphs of one master at one size, and the measured values behind
/// automatic instructions.
pub struct Preview {
    sized: Sized,
    auto: Option<crate::tt_hinter::FontHints>,
    master: String,
}

impl Preview {
    pub fn new(project: &FontProject, master: &str, ppem: i32, mode: Mode) -> Self {
        let m = project.masters.iter().find(|m| m.name == master).or_else(|| project.masters.first());
        let mut font = tt_interp::Font { upm: m.map_or(1000.0, |m| m.metrics.upm).round() as i32, ..Default::default() };
        let mut auto = None;
        if let Some(f) = &project.instructions {
            (font.cvt, font.fpgm, font.prep, font.gasp, font.twilight) = (f.cvt_in(master).to_vec(), f.fpgm.clone(), f.prep.clone(), f.gasp.clone(), f.limits.twilight as usize);
        } else {
            let h = crate::hints::font_hints(project, master);
            font.cvt = crate::tt_hinter::encode_cvt(&h).chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]])).collect();
            (font.fpgm, font.prep, font.gasp, font.twilight) = (crate::tt_hinter::encode_fpgm(), crate::tt_hinter::encode_prep(&h), crate::tt_hinter::encode_gasp(), 16);
            auto = Some(h);
        }
        Preview { sized: Sized::new(font, ppem, mode), auto, master: master.to_string() }
    }

    /// What is wrong in `fpgm` or `prep`.
    pub fn error(&self) -> Option<String> {
        self.sized.error.as_ref().map(|(p, at, e)| format!("{} at byte {}: {}", p, at, e))
    }

    /// The hinted glyph and its program; `None` for a glyph that is not there.
    pub fn glyph(&mut self, project: &FontProject, name: &str, until: Option<usize>) -> Option<(tt_interp::Hinted, tt_interp::Glyph)> {
        let g = crate::ttf_compiler::hinted_piece(project, &self.master, name, self.auto.as_ref())?;
        Some((self.sized.glyph(&g, until), g))
    }
}

/// The program of a glyph as text, or one of `fpgm`, `prep` and `cvt`.
pub fn program_text(project: &FontProject, what: &str, master: &str) -> Result<String, String> {
    if let "fpgm" | "prep" | "cvt" = what {
        if !project.glyphs.contains_key(what) {
            let f = match &project.instructions {
                Some(f) => f.clone(),
                None => crate::ttf_compiler::automatic_code(project).0,
            };
            return Ok(match what {
                "fpgm" => text(&f.fpgm),
                "prep" => text(&f.prep),
                _ => f.cvt_in(master).iter().enumerate().map(|(i, v)| format!("{}: {}\n", i, v)).collect(),
            });
        }
    }
    let g = project.glyphs.get(what).ok_or_else(|| format!("no glyph named `{}`", what))?;
    let by_commands = || crate::ttf_compiler::hinted_piece(project, master, what, None).map(|g| g.code).filter(|c| !c.is_empty());
    if let Some(code) = project.instructions.as_ref().filter(|_| !g.tt_commands.is_empty()).and_then(|_| by_commands()) {
        return Ok(text(&code));
    }
    if project.instructions.is_some() {
        return Ok(g.instructions.as_ref().map_or(String::new(), |c| text(&c.code)));
    }
    let h = crate::hints::font_hints(project, master);
    Ok(crate::ttf_compiler::hinted_piece(project, master, what, Some(&h)).map_or(String::new(), |g| text(&g.code)))
}

/// Glyphs whose program was written for another outline and is left out at export.
pub fn outdated(project: &FontProject) -> Vec<String> {
    let home = project.default_master_name();
    let old = |n: &&String| crate::ttf_compiler::hinted_piece(project, &home, n, None).is_some_and(|g| g.code.is_empty());
    let has = project.glyphs.iter().filter(|(_, g)| g.instructions.as_ref().is_some_and(|c| !c.code.is_empty())).map(|(n, _)| n);
    if project.instructions.is_none() { Vec::new() } else { has.filter(old).cloned().collect() }
}

// ----------------------------------------------------------------------------
// Actions
// ----------------------------------------------------------------------------

/// Write the automatic instructions into the font, so that they can be edited.
fn take_over(p: &mut FontProject) {
    if p.instructions.is_some() {
        return;
    }
    let (font, glyphs) = crate::ttf_compiler::automatic_code(p);
    p.instructions = Some(font);
    for (n, g) in &mut p.glyphs {
        g.instructions = glyphs.get(n).cloned().map(Box::new);
    }
}

/// Raise the limits to what the programs use at a few sizes, and report what goes wrong.
fn check(p: &mut FontProject, glyph: Option<&str>) -> Result<(), String> {
    let home = p.default_master_name();
    let mut wrong = None;
    for ppem in [9, 12, 17, 24, 48] {
        for mode in [Mode::Smooth, Mode::Full] {
            let mut v = Preview::new(p, &home, ppem, mode);
            wrong = wrong.or(v.error());
            if let Some((h, _)) = glyph.and_then(|g| v.glyph(p, g, None)) {
                wrong = wrong.or(h.error.map(|(at, e)| format!("byte {}: {}", at, e)));
            }
            let used = v.sized.used;
            if let Some(f) = &mut p.instructions {
                let up = |l: &mut u16, v: usize| *l = (*l).max(v.min(u16::MAX as usize) as u16);
                up(&mut f.limits.stack, used.stack + 8);
                up(&mut f.limits.storage, used.storage);
                up(&mut f.limits.functions, used.functions);
            }
        }
    }
    wrong.map_or(Ok(()), Err)
}

/// Put a program into a glyph, for the outline it has now.
pub fn set_glyph(p: &mut FontProject, name: &str, code: Vec<u8>) -> Result<(), String> {
    take_over(p);
    let shape = crate::ttf_compiler::instruction_shape(p, name).ok_or_else(|| format!("no glyph named `{}`", name))?;
    if let Some(g) = p.glyphs.get_mut(name) {
        g.instructions = (!code.is_empty()).then(|| Box::new(GlyphCode { code, shape }));
        g.tt_commands = Default::default();
    }
    check(p, Some(name))
}

/// Replace `fpgm` or `prep`.
pub fn set_program(p: &mut FontProject, which: &str, code: Vec<u8>) -> Result<(), String> {
    take_over(p);
    if let Some(f) = &mut p.instructions {
        match which {
            "fpgm" => f.fpgm = code,
            "prep" => f.prep = code,
            _ => return Err("start with fpgm or prep".into()),
        }
    }
    check(p, None)
}

/// Run one of the "Instructions" actions of [`crate::actions`].
pub fn run_action(p: &mut FontProject, id: &str, input: &str, glyphs: &[String]) -> Result<String, String> {
    let done = |r: Result<(), String>, ok: String| match r {
        Ok(()) => Ok(ok),
        Err(e) => Ok(format!("{}, but it stops: {}", ok, e)),
    };
    match id {
        "tt_auto" => {
            let ours = p.instructions.as_ref().is_some_and(|f| f.fpgm == crate::tt_hinter::encode_fpgm());
            if p.instructions.is_none() {
                take_over(p);
                return Ok(format!("Instructions written for {} glyphs", p.glyphs.values().filter(|g| g.instructions.is_some()).count()));
            }
            if !ours {
                return Err("this font has instructions of its own; `tt_clear_all` goes back to automatic ones first".into());
            }
            let (_, all) = crate::ttf_compiler::automatic_code(p);
            for n in glyphs {
                if let Some(g) = p.glyphs.get_mut(n) {
                    g.instructions = all.get(n).cloned().map(Box::new);
                }
            }
            Ok(format!("Instructions written for {} glyphs", glyphs.len()))
        }
        "tt_glyph" => {
            let [name] = glyphs else { return Err("choose one glyph".into()) };
            let code = assemble(input)?;
            let n = code.len();
            let had = p.glyphs.get(name).map_or(0, |g| g.tt_commands.list.len());
            let r = set_glyph(p, name, code);
            let instead = if had > 0 { format!(", in place of {} hint command(s)", had) } else { String::new() };
            done(r, format!("Instructions of {}: {} bytes{}", name, n, instead))
        }
        "tt_program" => {
            let (which, code) = input.trim().split_once(char::is_whitespace).unwrap_or((input.trim(), ""));
            let code = assemble(code)?;
            let n = code.len();
            let r = set_program(p, which, code);
            r.as_ref().err().filter(|e| e.starts_with("start with")).map_or(Ok(()), |e| Err(e.clone()))?;
            done(r, format!("{}: {} bytes", which, n))
        }
        "tt_cvt" => {
            let words: Vec<&str> = input.split_whitespace().collect();
            let n = |i: usize| words.get(i).and_then(|w| w.parse::<i32>().ok()).ok_or("give a number and its value, such as: 5 120");
            let (i, v, master) = (n(0)?, n(1)?, words.get(2..).unwrap_or(&[]).join(" "));
            let v = i16::try_from(v).map_err(|_| "the value is too large")?;
            if !master.is_empty() && !p.masters.iter().any(|m| m.name == master) {
                return Err(format!("no master named `{}`", master));
            }
            take_over(p);
            let home = p.default_master_name();
            let Some(f) = &mut p.instructions else { return Err("no control values".into()) };
            let i = usize::try_from(i).ok().filter(|i| *i <= f.cvt.len()).ok_or_else(|| format!("the next free number is {}", f.cvt.len()))?;
            if i == f.cvt.len() {
                f.masters.values_mut().chain([&mut f.cvt]).for_each(|c| c.push(v));
            }
            if master.is_empty() || master == home {
                f.cvt[i] = v;
            } else {
                let base = f.cvt.clone();
                f.masters.entry(master.clone()).or_insert(base)[i] = v;
            }
            Ok(format!("Control value {}: {}{}", i, v, if master.is_empty() { String::new() } else { format!(" in {}", master) }))
        }
        "tt_accept" => {
            let mut n = 0;
            for name in glyphs {
                let Some(shape) = crate::ttf_compiler::instruction_shape(p, name) else { continue };
                if let Some(c) = p.glyphs.get_mut(name).and_then(|g| g.instructions.as_mut()) {
                    n += (c.shape != shape) as usize;
                    c.shape = shape;
                }
            }
            Ok(format!("Instructions of {} glyphs taken over for their present outlines", n))
        }
        "tt_clear" => {
            take_over(p);
            let mut n = 0;
            for g in glyphs.iter().filter_map(|n| p.glyphs.get(n).map(|_| n)).cloned().collect::<Vec<_>>() {
                let Some(g) = p.glyphs.get_mut(&g) else { continue };
                let commands = std::mem::take(&mut g.tt_commands);
                n += (g.instructions.take().is_some() || !commands.is_empty()) as usize;
            }
            Ok(format!("Removed the instructions and hint commands of {} glyphs", n))
        }
        _ => {
            p.instructions = None;
            p.glyphs.values_mut().for_each(|g| g.instructions = None);
            let n = p.glyphs.values().filter(|g| !g.tt_commands.is_empty()).count();
            let kept = if n > 0 { format!("; the hint commands of {} glyph(s) stay until `tt_unhint all`", n) } else { String::new() };
            Ok(format!("The font is hinted automatically again{}", kept))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_bytes_round_trip() {
        let p = crate::opentype::seed_demo_project();
        let (font, glyphs) = crate::ttf_compiler::automatic_code(&p);
        for code in [&font.fpgm, &font.prep].into_iter().chain(glyphs.values().map(|g| &g.code)) {
            let t = text(code);
            assert_eq!(&assemble(&t).expect("assemble"), code, "{}", t);
        }
        assert!(assemble("NOT_AN_INSTRUCTION[]").is_err());
    }

    #[test]
    fn a_program_is_kept_until_the_outline_changes() {
        let mut p = crate::opentype::seed_demo_project();
        let code = assemble("SVTCA[y-axis]").unwrap();
        set_glyph(&mut p, "A", code.clone()).expect("set");
        assert_eq!(program_text(&p, "A", "Regular").unwrap(), text(&code));
        assert!(outdated(&p).is_empty());
        let home = p.default_master_name();
        let layer = p.glyphs.get_mut("A").unwrap().layers.get_mut(&home).unwrap();
        layer.elements.clear();
        assert_eq!(outdated(&p), ["A"]);
    }
}
