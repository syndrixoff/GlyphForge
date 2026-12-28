//! Runs TrueType instructions, to show a glyph the way a rasterizer sees it at one size. It
//! follows FreeType, in both of its ways: `Mode::Smooth`, where most movements along x are
//! ignored as on today's screens, and `Mode::Full`, where every instruction counts.
//!
//! All values are 26.6 fixed point, vectors are 2.14.

/// How much of what the instructions ask for is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Smooth,
    Full,
}

/// Font-wide programs and limits.
#[derive(Debug, Clone, Default)]
pub struct Font {
    pub upm: i32,
    pub cvt: Vec<i16>,
    pub fpgm: Vec<u8>,
    pub prep: Vec<u8>,
    pub gasp: Vec<u8>,
    pub twilight: usize,
    /// Axis values from -1 to 1 of a variable font.
    pub location: Option<Vec<f32>>,
}

/// One glyph in font units. Points of a composite are those of its parts.
#[derive(Debug, Clone, Default)]
pub struct Glyph {
    pub contours: Vec<Vec<(i16, i16, bool)>>,
    pub advance: i32,
    pub code: Vec<u8>,
    /// Part, offset and flags as in `glyf`.
    pub parts: Vec<(Glyph, i16, i16, u16)>,
}

/// A point after hinting, in 1/64 pixel.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub on: bool,
    /// Moved by the program, along x and along y.
    pub touched: (bool, bool),
}

/// Snapshot of the TrueType virtual machine state when a glyph program finishes
/// or stops at a breakpoint (`until`), for step-by-step debugging.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugState {
    pub rp: [usize; 3],
    pub free: (i32, i32),
    pub proj: (i32, i32),
    pub gep: [usize; 3],
    /// Non-zero storage entries as `(slot, value)`.
    pub storage: Vec<(usize, i32)>,
    /// Scaled CVT values in 26.6 fixed point.
    pub cvt: Vec<i32>,
    /// Stopped instruction pointer in the glyph program.
    pub ip: usize,
    /// Number of instructions executed before stopping.
    pub steps: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Hinted {
    pub contours: Vec<Vec<Point>>,
    pub advance: i32,
    /// What stopped a program, with the offset in the glyph's own one.
    pub error: Option<(usize, String)>,
    /// Numbers on the stack at the end, the top one last.
    pub stack: Vec<i32>,
    /// VM debugger state (RP0..2, vectors, storage, CVT, IP, step count).
    pub debug: DebugState,
}

/// The most a run used, for the limits in `maxp`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Used {
    pub stack: usize,
    pub storage: usize,
    pub functions: usize,
    pub twilight: usize,
}

const TOUCH_X: u8 = 1;
const TOUCH_Y: u8 = 2;
/// Enough for real programs, few enough to come back at once from an endless loop.
const MAX_STEPS: usize = 300_000;
const MAX_STACK: usize = 16_384;

type V = (i32, i32);

fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return 0x7FFF_FFFF;
    }
    let (p, c) = (a as i64 * b as i64, c as i64);
    let q = (p.abs() + c.abs() / 2) / c.abs();
    (if (p < 0) != (c < 0) { -q } else { q }) as i32
}

fn mul_fix(a: i32, b: i32) -> i32 {
    mul_div(a, b, 0x1_0000)
}

fn mul14(a: i32, b: i32) -> i32 {
    let p = a as i64 * b as i64;
    ((p + 0x2000 + (p >> 63)) >> 14) as i32
}

fn dot14(a: V, b: V) -> i32 {
    let p = a.0 as i64 * b.0 as i64 + a.1 as i64 * b.1 as i64;
    ((p + 0x2000 + (p >> 63)) >> 14) as i32
}

fn sub(a: V, b: V) -> V {
    (a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1))
}

fn unit(v: V) -> V {
    if v == (0, 0) {
        return v;
    }
    let (x, y) = (v.0 as f64, v.1 as f64);
    let len = x.hypot(y);
    (((x / len * 65536.0).round() as i32) / 4, ((y / len * 65536.0).round() as i32) / 4)
}

#[derive(Debug, Clone, Default)]
struct Zone {
    org: Vec<V>,
    cur: Vec<V>,
    /// Font units, or the hinted parts of a composite.
    orus: Vec<V>,
    touch: Vec<u8>,
    on: Vec<bool>,
    /// Last point of every contour.
    ends: Vec<usize>,
}

impl Zone {
    fn twilight(n: usize) -> Self {
        Zone { org: vec![(0, 0); n], cur: vec![(0, 0); n], orus: vec![(0, 0); n], touch: vec![0; n], on: vec![true; n], ends: Vec::new() }
    }
}

#[derive(Debug, Clone)]
struct State {
    proj: V,
    dual: V,
    free: V,
    rp: [usize; 3],
    gep: [usize; 3],
    looped: i32,
    min_dist: i32,
    cut_in: i32,
    single_cut: i32,
    single: i32,
    auto_flip: bool,
    delta_base: i32,
    delta_shift: i32,
    control: i32,
    round: Round,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Round {
    Grid,
    HalfGrid,
    DoubleGrid,
    Down,
    Up,
    Off,
    Super { period: i32, phase: i32, threshold: i32, diagonal: bool },
}

impl Default for State {
    fn default() -> Self {
        let x = (0x4000, 0);
        State {
            proj: x,
            dual: x,
            free: x,
            rp: [0; 3],
            gep: [1; 3],
            looped: 1,
            min_dist: 64,
            cut_in: 68,
            single_cut: 0,
            single: 0,
            auto_flip: true,
            delta_base: 9,
            delta_shift: 3,
            control: 0,
            round: Round::Grid,
        }
    }
}

impl Round {
    fn apply(self, d: i32) -> i32 {
        let up = |v: i32| match self {
            Round::Grid => v.wrapping_add(32) & -64,
            Round::HalfGrid => (v & -64) + 32,
            Round::DoubleGrid => v.wrapping_add(16) & -32,
            Round::Down => v & -64,
            Round::Up => v.wrapping_add(63) & -64,
            Round::Off => v,
            Round::Super { period, phase, threshold, diagonal } => {
                let v = v.wrapping_sub(phase).wrapping_add(threshold);
                let v = if diagonal { v / period.max(1) * period } else { v & -period };
                if v + phase < 0 { phase } else { v + phase }
            }
        };
        if d >= 0 { up(d).max(0) } else { -up(-d).max(0) }
    }

    fn special(grid: i32, sel: i32, diagonal: bool) -> Self {
        let period = match sel & 0xC0 {
            0 => grid / 2,
            0x80 => grid * 2,
            _ => grid,
        };
        let phase = period * ((sel & 0x30) >> 4) / 4;
        let threshold = if sel & 0x0F == 0 { period - 1 } else { ((sel & 0x0F) - 4) * period / 8 };
        Round::Super { period: period >> 8, phase: phase >> 8, threshold: threshold >> 8, diagonal }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Range {
    Font,
    Prep,
    Glyph,
}

/// A font set up for one size: functions defined, control values scaled, `prep` done.
#[derive(Debug, Clone)]
pub struct Sized {
    font: Font,
    mode: Mode,
    ppem: i32,
    scale: i32,
    cvt: Vec<i32>,
    storage: Vec<i32>,
    functions: Vec<Option<(Range, usize)>>,
    defined: Vec<(u8, Range, usize)>,
    twilight: Zone,
    state: State,
    pub used: Used,
    /// What went wrong in `fpgm` or `prep`.
    pub error: Option<(&'static str, usize, String)>,
}

struct Run<'a> {
    s: &'a mut Sized,
    gs: State,
    glyph: Zone,
    glyph_code: &'a [u8],
    composite: bool,
    stack: Vec<i32>,
    range: Range,
    ip: usize,
    calls: Vec<(Range, usize, i32, usize)>,
    /// Movements along x do nothing.
    lean: bool,
    iup: (bool, bool),
    /// Stop in the glyph's own program when this offset is reached.
    until: usize,
    steps: usize,
}

type Res<T> = Result<T, String>;

/// Number of bytes of the instruction at `ip`.
pub fn length(code: &[u8], ip: usize) -> usize {
    match code.get(ip) {
        Some(0x40) => 2 + code.get(ip + 1).map_or(0, |n| *n as usize),
        Some(0x41) => 2 + 2 * code.get(ip + 1).map_or(0, |n| *n as usize),
        Some(b @ 0xB0..=0xB7) => 2 + (b - 0xB0) as usize,
        Some(b @ 0xB8..=0xBF) => 3 + 2 * (b - 0xB8) as usize,
        _ => 1,
    }
}

/// Whether `gasp` asks for smoothing in both directions at a size. Rasterizers do it above 20
/// pixels where the table does not tell.
fn smooth_both_ways(gasp: &[u8], ppem: i32) -> bool {
    let u = |i: usize| gasp.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let ranges = if u(0) == Some(1) { u(2).unwrap_or(0) as usize } else { 0 };
    let told = (0..ranges).filter_map(|i| Some((u(4 + 4 * i)?, u(6 + 4 * i)?))).find(|r| ppem <= r.0 as i32);
    told.map_or(ppem > 20, |r| r.1 & 8 != 0)
}

impl Sized {
    pub fn new(font: Font, ppem: i32, mode: Mode) -> Self {
        let scale = (((ppem as i64 * 64) << 16) + font.upm as i64 / 2) / font.upm.max(1) as i64;
        let scale = scale as i32;
        let cvt = font.cvt.iter().map(|v| mul_fix(*v as i32, scale)).collect();
        let twilight = Zone::twilight(font.twilight.min(20_000) + 4);
        let mut s = Sized {
            mode,
            ppem,
            scale,
            cvt,
            storage: Vec::new(),
            functions: Vec::new(),
            defined: Vec::new(),
            twilight,
            state: State::default(),
            used: Used::default(),
            error: None,
            font,
        };
        for (range, name) in [(Range::Font, "fpgm"), (Range::Prep, "prep")] {
            let mut run = Run::new(&mut s, State::default(), Zone::default(), &[], range);
            if let Err(e) = run.go() {
                let at = run.ip;
                run.s.error = Some((name, at, e));
                break;
            }
            let gs = run.gs.clone();
            if range == Range::Prep {
                // What a rasterizer does not take over from `prep`.
                let d = State::default();
                s.state = State { proj: d.proj, dual: d.dual, free: d.free, rp: d.rp, gep: d.gep, looped: d.looped, ..gs };
                if s.state.control & 2 != 0 {
                    s.state = State { control: s.state.control, ..d };
                }
            }
        }
        s
    }

    /// Hint a glyph; `until` stops its own program at an offset.
    pub fn glyph(&mut self, g: &Glyph, until: Option<usize>) -> Hinted {
        let mut error = None;
        let mut stack = Vec::new();
        let mut debug = DebugState::default();
        let (zone, pp) = self.load(g, until.unwrap_or(usize::MAX), 0, &mut error, &mut stack, &mut debug);
        let mut contours = Vec::new();
        let mut from = 0;
        for &end in &zone.ends {
            let point = |i: usize| Point { x: zone.cur[i].0 - pp.0, y: zone.cur[i].1, on: zone.on[i], touched: (zone.touch[i] & TOUCH_X != 0, zone.touch[i] & TOUCH_Y != 0) };
            contours.push((from..=end).map(point).collect());
            from = end + 1;
        }
        Hinted { contours, advance: pp.1 - pp.0, error, stack, debug }
    }

    /// The outline with its two horizontal phantom points apart.
    fn load(&mut self, g: &Glyph, until: usize, depth: u32, error: &mut Option<(usize, String)>, stack: &mut Vec<i32>, debug: &mut DebugState) -> (Zone, V) {
        let scale = self.scale;
        let scaled = |v: V| (mul_fix(v.0, scale), mul_fix(v.1, scale));
        let mut z = Zone::default();
        let mut pp = [(0, 0), scaled((g.advance, 0)), (0, 0), (0, 0)];
        let composite = !g.parts.is_empty() && depth < 8;
        if composite {
            for (part, dx, dy, flags) in &g.parts {
                let (child, adv) = self.load(part, usize::MAX, depth + 1, &mut None, &mut Vec::new(), &mut DebugState::default());
                // Offsets go to whole pixels, along x only where x is hinted.
                let (x, y) = scaled((*dx as i32, *dy as i32));
                let grid = |v: i32| v.wrapping_add(32) & -64;
                let by = match flags & 0x0004 {
                    0 => (x, y),
                    _ if self.mode == Mode::Full || self.state.control & 4 != 0 => (grid(x), grid(y)),
                    _ => (x, grid(y)),
                };
                let from = z.cur.len();
                z.cur.extend(child.cur.iter().map(|p| (p.0 + by.0, p.1 + by.1)));
                z.on.extend(&child.on);
                z.ends.extend(child.ends.iter().map(|e| e + from));
                if flags & 0x0200 != 0 {
                    (pp[0].0, pp[1].0) = adv;
                }
            }
            z.touch = vec![0; z.cur.len()];
        } else {
            for c in &g.contours {
                z.orus.extend(c.iter().map(|p| (p.0 as i32, p.1 as i32)));
                z.on.extend(c.iter().map(|p| p.2));
                z.ends.extend((!c.is_empty()).then(|| z.on.len() - 1));
            }
            z.cur = z.orus.iter().map(|p| scaled(*p)).collect();
            z.touch = vec![0; z.cur.len()];
        }
        let n = z.cur.len();
        z.cur.extend(pp);
        z.on.extend([true; 4]);
        z.touch.extend([0; 4]);
        z.org = z.cur.clone();
        if composite {
            z.orus = z.cur.clone();
        } else {
            z.orus.extend([(0, 0), (g.advance, 0), (0, 0), (0, 0)]);
        }
        for i in n..n + 4 {
            let p = &mut z.cur[i];
            *p = if i < n + 2 { (p.0.wrapping_add(32) & -64, p.1) } else { (p.0, p.1.wrapping_add(32) & -64) };
        }
        let fine = self.error.is_none() && self.state.control & 1 == 0;
        if fine && !g.code.is_empty() {
            // Control values and storage that a glyph changes are its own.
            let (cvt, storage) = (self.cvt.clone(), self.storage.clone());
            let twilight = self.twilight.clone();
            let mut run = Run::new(self, State { round: Round::Grid, ..self.state.clone() }, z, &g.code, Range::Glyph);
            run.composite = composite;
            run.until = until;
            if let Err(e) = run.go() {
                *error = Some((run.glyph_offset(), e));
            }
            let lean = run.lean;
            stack.clone_from(&run.stack);
            *debug = DebugState {
                rp: run.gs.rp,
                free: run.gs.free,
                proj: run.gs.proj,
                gep: run.gs.gep,
                storage: run.s.storage.iter().enumerate().filter(|&(_, &v)| v != 0).map(|(i, &v)| (i, v)).collect(),
                cvt: run.s.cvt.clone(),
                ip: run.glyph_offset(),
                steps: run.steps,
            };
            z = std::mem::take(&mut run.glyph);
            (self.cvt, self.storage, self.twilight) = (cvt, storage, twilight);
            if !lean {
                pp = [z.cur[n], z.cur[n + 1], z.cur[n + 2], z.cur[n + 3]];
            }
        } else if self.mode == Mode::Full {
            pp = [z.cur[n], z.cur[n + 1], z.cur[n + 2], z.cur[n + 3]];
        }
        z.cur.truncate(n);
        z.on.truncate(n);
        (z, (pp[0].0, pp[1].0))
    }
}

impl<'a> Run<'a> {
    fn new(s: &'a mut Sized, gs: State, glyph: Zone, glyph_code: &'a [u8], range: Range) -> Self {
        let lean = s.mode == Mode::Smooth && gs.control & 4 == 0;
        Run { s, gs, glyph, glyph_code, composite: false, stack: Vec::new(), range, ip: 0, calls: Vec::new(), lean, iup: (false, false), until: usize::MAX, steps: 0 }
    }

    fn code(&self, r: Range) -> &[u8] {
        match r {
            Range::Font => &self.s.font.fpgm,
            Range::Prep => &self.s.font.prep,
            Range::Glyph => self.glyph_code,
        }
    }

    /// Where the glyph's own program is, also from inside a function.
    fn glyph_offset(&self) -> usize {
        self.calls.first().map_or(self.ip, |c| c.1.saturating_sub(1))
    }

    fn pop(&mut self) -> Res<i32> {
        self.stack.pop().ok_or_else(|| "nothing left on the stack".to_string())
    }

    fn index(&mut self) -> Res<usize> {
        // A negative number is out of every range.
        Ok(self.pop()? as u32 as usize)
    }

    fn push(&mut self, v: i32) {
        self.stack.push(v);
        self.s.used.stack = self.s.used.stack.max(self.stack.len());
    }

    fn zone(&self, i: usize) -> &Zone {
        if self.gs.gep[i] == 0 { &self.s.twilight } else { &self.glyph }
    }

    fn zone_mut(&mut self, i: usize) -> &mut Zone {
        if self.gs.gep[i] == 0 { &mut self.s.twilight } else { &mut self.glyph }
    }

    /// Is there such a point? Instructions for others do nothing.
    fn has(&mut self, i: usize, p: usize) -> bool {
        if self.gs.gep[i] == 0 && p < 20_000 {
            self.s.used.twilight = self.s.used.twilight.max(p + 1);
        }
        p < self.zone(i).cur.len()
    }

    fn cur(&self, i: usize, p: usize) -> V {
        self.zone(i).cur[p]
    }

    fn org(&self, i: usize, p: usize) -> V {
        self.zone(i).org[p]
    }

    fn project(&self, v: V) -> i32 {
        dot14(v, self.gs.proj)
    }

    fn dual(&self, v: V) -> i32 {
        dot14(v, self.gs.dual)
    }

    fn free_dot_proj(&self) -> i32 {
        let (f, p) = (self.gs.free, self.gs.proj);
        let d = ((f.0 as i64 * p.0 as i64 + f.1 as i64 * p.1 as i64) >> 14) as i32;
        // Nearly at right angles a point would fly away.
        if d.abs() < 0x400 { 0x4000 } else { d }
    }

    fn y_is_done(&self) -> bool {
        self.lean && self.iup == (true, true)
    }

    fn shift(&mut self, i: usize, p: usize, d: V, touch: bool) {
        let (f, lean, done) = (self.gs.free, self.lean, self.y_is_done());
        let z = self.zone_mut(i);
        if f.0 != 0 {
            if !lean {
                z.cur[p].0 = z.cur[p].0.wrapping_add(d.0);
            }
            z.touch[p] |= if touch { TOUCH_X } else { 0 };
        }
        if f.1 != 0 {
            if !done {
                z.cur[p].1 = z.cur[p].1.wrapping_add(d.1);
            }
            z.touch[p] |= if touch { TOUCH_Y } else { 0 };
        }
    }

    /// Along the freedom vector, by a distance along the projection vector.
    fn along(&self, d: i32) -> V {
        let (f, k) = (self.gs.free, self.free_dot_proj());
        (if f.0 == 0 { 0 } else { mul_div(d, f.0, k) }, if f.1 == 0 { 0 } else { mul_div(d, f.1, k) })
    }

    fn move_point(&mut self, i: usize, p: usize, d: i32) {
        let by = self.along(d);
        self.shift(i, p, by, true);
    }

    fn vector(&mut self, a: V, b: V, turned: bool) -> V {
        let d = sub(a, b);
        if d == (0, 0) {
            return (0x4000, 0);
        }
        unit(if turned { (-d.1, d.0) } else { d })
    }

    fn cvt(&self, i: usize) -> i32 {
        self.s.cvt.get(i).copied().unwrap_or(0)
    }

    /// The points of a repeated instruction.
    fn each(&mut self, mut f: impl FnMut(&mut Self, usize)) -> Res<()> {
        for _ in 0..std::mem::replace(&mut self.gs.looped, 1) {
            let p = self.index()?;
            f(self, p);
        }
        Ok(())
    }

    fn unscaled(&self, a: usize, p: usize, b: usize, q: usize) -> i32 {
        // The points of a composite are in pixels already.
        mul_fix(self.dual(sub(self.zone(a).orus[p], self.zone(b).orus[q])), if self.composite { 0x1_0000 } else { self.s.scale })
    }

    fn go(&mut self) -> Res<()> {
        let mut steps = 0;
        loop {
            if self.range == Range::Glyph && self.calls.is_empty() && self.ip >= self.until {
                return Ok(());
            }
            let code = self.code(self.range);
            let Some(&op) = code.get(self.ip) else {
                return if self.calls.is_empty() { Ok(()) } else { Err("a function does not end".into()) };
            };
            let next = self.ip + length(code, self.ip);
            if next > code.len() {
                return Err("the program ends inside an instruction".into());
            }
            steps += 1;
            self.steps = steps;
            if steps > MAX_STEPS {
                return Err("this never ends".into());
            }
            if self.stack.len() > MAX_STACK {
                return Err("too much on the stack".into());
            }
            self.step(op, next)?;
        }
    }

    fn jump(&mut self, by: i32) -> Res<usize> {
        usize::try_from(self.ip as i64 + by as i64).ok().filter(|_| by != 0).ok_or_else(|| "a jump to nowhere".to_string())
    }

    /// Skip ahead past the first of `ends` that is not inside another `IF`.
    fn skip(&self, mut ip: usize, ends: &[u8]) -> Res<usize> {
        let code = self.code(self.range);
        let mut depth = 0;
        while let Some(&op) = code.get(ip) {
            let next = ip + length(code, ip);
            match op {
                0x58 => depth += 1,
                _ if depth == 0 && ends.contains(&op) => return Ok(next),
                0x59 => depth -= 1,
                _ => {}
            }
            ip = next;
        }
        Err("IF without EIF".into())
    }

    fn define(&mut self, next: usize) -> Res<usize> {
        let code = self.code(self.range);
        let mut ip = next;
        while let Some(&op) = code.get(ip) {
            ip += length(code, ip);
            match op {
                0x2D => return Ok(ip),
                0x2C | 0x89 => break,
                _ => {}
            }
        }
        Err("a function does not end".into())
    }

    fn call(&mut self, at: Option<(Range, usize)>, count: i32, next: usize) -> Res<usize> {
        let (range, start) = at.ok_or("no such function")?;
        if self.calls.len() >= 32 {
            return Err("functions call each other too deep".into());
        }
        if count <= 0 {
            return Ok(next);
        }
        self.calls.push((self.range, next, count, start));
        self.range = range;
        Ok(start)
    }

    fn step(&mut self, op: u8, mut next: usize) -> Res<()> {
        let odd = op & 1 != 0;
        match op {
            0x00..=0x05 => {
                let v = if odd { (0x4000, 0) } else { (0, 0x4000) };
                if op < 4 {
                    (self.gs.proj, self.gs.dual) = (v, v);
                }
                if op & 2 == 0 {
                    self.gs.free = v;
                }
            }
            0x06..=0x09 => {
                let (b, a) = (self.index()?, self.index()?);
                if self.has(1, a) && self.has(2, b) {
                    let v = self.vector(self.cur(1, a), self.cur(2, b), odd);
                    if op < 8 {
                        (self.gs.proj, self.gs.dual) = (v, v);
                    } else {
                        self.gs.free = v;
                    }
                }
            }
            0x0A | 0x0B => {
                let (y, x) = (self.pop()? as i16 as i32, self.pop()? as i16 as i32);
                let v = unit((x, y));
                if op == 0x0A {
                    (self.gs.proj, self.gs.dual) = (v, v);
                } else {
                    self.gs.free = v;
                }
            }
            0x0C | 0x0D => {
                let v = if op == 0x0C { self.gs.proj } else { self.gs.free };
                self.push(v.0);
                self.push(v.1);
            }
            0x0E => self.gs.free = self.gs.proj,
            0x0F => {
                let (b1, b0, a1, a0, p) = (self.index()?, self.index()?, self.index()?, self.index()?, self.index()?);
                if self.has(2, p) && self.has(1, a0) && self.has(1, a1) && self.has(0, b0) && self.has(0, b1) {
                    let (a0, a1, b0, b1) = (self.cur(1, a0), self.cur(1, a1), self.cur(0, b0), self.cur(0, b1));
                    let (da, db, d) = (sub(a1, a0), sub(b1, b0), sub(b0, a0));
                    let cross = |a: V| mul_div(a.0, -db.1, 0x40).wrapping_add(mul_div(a.1, db.0, 0x40));
                    let (disc, dot) = (cross(da), mul_div(da.0, db.0, 0x40).wrapping_add(mul_div(da.1, db.1, 0x40)));
                    let to = if 19 * (disc as i64).abs() > (dot as i64).abs() {
                        let v = cross(d);
                        (a0.0 + mul_div(v, da.0, disc), a0.1 + mul_div(v, da.1, disc))
                    } else {
                        ((a0.0 + a1.0 + b0.0 + b1.0) / 4, (a0.1 + a1.1 + b0.1 + b1.1) / 4)
                    };
                    let z = self.zone_mut(2);
                    z.cur[p] = to;
                    z.touch[p] |= TOUCH_X | TOUCH_Y;
                }
            }
            0x10..=0x12 => self.gs.rp[op as usize - 0x10] = self.index()?,
            0x13..=0x16 => {
                let z = self.index()?;
                if z > 1 {
                    return Err(format!("there is no zone {}", z as i32));
                }
                match op {
                    0x16 => self.gs.gep = [z; 3],
                    _ => self.gs.gep[op as usize - 0x13] = z,
                }
            }
            0x17 => {
                let n = self.pop()?;
                if n < 0 {
                    return Err("SLOOP needs a positive number".into());
                }
                self.gs.looped = n.min(0xFFFF);
            }
            0x18 => self.gs.round = Round::Grid,
            0x19 => self.gs.round = Round::HalfGrid,
            0x1A => self.gs.min_dist = self.pop()?,
            0x1B => next = self.skip(next, &[0x59])?,
            0x1C => {
                let by = self.pop()?;
                next = self.jump(by)?;
            }
            0x1D => self.gs.cut_in = self.pop()?,
            0x1E => self.gs.single_cut = self.pop()?,
            0x1F => {
                let v = self.pop()?;
                self.gs.single = mul_fix(v, self.s.scale);
            }
            0x20 => {
                let v = self.pop()?;
                self.push(v);
                self.push(v);
            }
            0x21 => drop(self.pop()?),
            0x22 => self.stack.clear(),
            0x23 => {
                let (b, a) = (self.pop()?, self.pop()?);
                self.push(b);
                self.push(a);
            }
            0x24 => self.push(self.stack.len() as i32),
            0x25 | 0x26 => {
                let k = self.index()?;
                let n = self.stack.len();
                if k == 0 || k > n {
                    return Err("the stack is not that deep".into());
                }
                let v = if op == 0x25 { self.stack[n - k] } else { self.stack.remove(n - k) };
                self.push(v);
            }
            0x27 => {
                let (b, a) = (self.index()?, self.index()?);
                if self.has(1, a) && self.has(0, b) {
                    let d = self.project(sub(self.cur(0, b), self.cur(1, a))) / 2;
                    self.move_point(1, a, d);
                    self.move_point(0, b, -d);
                }
            }
            0x29 => {
                let p = self.index()?;
                if self.has(0, p) {
                    let f = self.gs.free;
                    let off = if f.0 != 0 { TOUCH_X } else { 0 } | if f.1 != 0 { TOUCH_Y } else { 0 };
                    self.zone_mut(0).touch[p] &= !off;
                }
            }
            0x2A | 0x2B => {
                let f = self.index()?;
                let count = if op == 0x2A { self.pop()? } else { 1 };
                next = self.call(self.s.functions.get(f).copied().flatten(), count, next).map_err(|e| format!("function {}: {}", f as i32, e))?;
            }
            0x2C | 0x89 => {
                let f = self.index()?;
                if self.range == Range::Glyph {
                    return Err("functions are defined in fpgm or prep".into());
                }
                let end = self.define(next)?;
                if op == 0x89 {
                    self.s.defined.push((f as u8, self.range, next));
                } else if f < 0x1_0000 {
                    if self.s.functions.len() <= f {
                        self.s.functions.resize(f + 1, None);
                    }
                    self.s.functions[f] = Some((self.range, next));
                    self.s.used.functions = self.s.used.functions.max(f + 1);
                }
                next = end;
            }
            0x2D => {
                let (range, back, count, start) = self.calls.pop().ok_or("ENDF outside a function")?;
                if count > 1 {
                    self.calls.push((range, back, count - 1, start));
                    next = start;
                } else {
                    self.range = range;
                    next = back;
                }
            }
            0x2E | 0x2F => {
                let p = self.index()?;
                if self.has(0, p) {
                    let at = self.project(self.cur(0, p));
                    let d = if odd { self.gs.round.apply(at) - at } else { 0 };
                    self.move_point(0, p, d);
                }
                (self.gs.rp[0], self.gs.rp[1]) = (p, p);
            }
            0x30 | 0x31 => self.interpolate(odd),
            0x32..=0x37 => {
                let (zi, r) = if odd { (0, self.gs.rp[1]) } else { (1, self.gs.rp[2]) };
                let (zone, ok) = (self.gs.gep[zi], self.has(zi, r));
                let by = if ok { self.along(self.project(sub(self.cur(zi, r), self.org(zi, r)))) } else { (0, 0) };
                let same = |i: usize, g: usize| g == zone && i == r;
                if op < 0x34 {
                    self.each(|s, p| {
                        if ok && s.has(2, p) {
                            s.shift(2, p, by, true);
                        }
                    })?;
                } else {
                    let c = self.index()?;
                    let z = self.zone(2);
                    let points = if op < 0x36 {
                        let end = if self.gs.gep[2] == 0 { Some(z.cur.len()) } else { z.ends.get(c).map(|e| e + 1) };
                        let from = if c == 0 || self.gs.gep[2] == 0 { 0 } else { z.ends.get(c - 1).map_or(0, |e| e + 1) };
                        from..end.unwrap_or(from)
                    } else if self.gs.gep[2] == 0 {
                        0..z.cur.len()
                    } else {
                        0..z.ends.last().map_or(0, |e| e + 1)
                    };
                    for i in points.filter(|_| ok) {
                        if !same(i, self.gs.gep[2]) {
                            self.shift(2, i, by, op < 0x36);
                        }
                    }
                }
            }
            0x38 => {
                let d = self.pop()?;
                let by = (mul14(d, self.gs.free.0), mul14(d, self.gs.free.1));
                let twilight = self.gs.gep.contains(&0);
                self.each(|s, p| {
                    if s.has(2, p) {
                        if !s.lean {
                            s.shift(2, p, by, true);
                        } else if twilight || s.may_adjust(2, p) {
                            s.shift(2, p, (0, by.1), true);
                        }
                    }
                })?;
            }
            0x39 => self.interpolate_points()?,
            0x3A | 0x3B => {
                let (d, p) = (self.pop()?, self.index()?);
                let r = self.gs.rp[0];
                if self.has(1, p) && self.has(0, r) {
                    if self.gs.gep[1] == 0 {
                        let (o, by) = (self.org(0, r), self.along(d));
                        let z = self.zone_mut(1);
                        z.org[p] = (o.0 + by.0, o.1 + by.1);
                        z.cur[p] = z.org[p];
                    }
                    let at = self.project(sub(self.cur(1, p), self.cur(0, r)));
                    self.move_point(1, p, d - at);
                }
                (self.gs.rp[1], self.gs.rp[2]) = (r, p);
                if odd {
                    self.gs.rp[0] = p;
                }
            }
            0x3C => {
                let r = self.gs.rp[0];
                let ok = self.has(0, r);
                self.each(|s, p| {
                    if ok && s.has(1, p) {
                        let d = s.project(sub(s.cur(1, p), s.cur(0, r)));
                        s.move_point(1, p, -d);
                    }
                })?;
            }
            0x3D => self.gs.round = Round::DoubleGrid,
            0x3E | 0x3F => {
                let (c, p) = (self.index()?, self.index()?);
                if self.has(0, p) && c < self.s.cvt.len() {
                    let mut d = self.cvt(c);
                    if self.gs.gep[0] == 0 {
                        let at = (mul14(d, self.gs.free.0), mul14(d, self.gs.free.1));
                        let z = self.zone_mut(0);
                        (z.org[p], z.cur[p]) = (at, at);
                    }
                    let at = self.project(self.cur(0, p));
                    if odd {
                        if (d - at).abs() > self.gs.cut_in {
                            d = at;
                        }
                        d = self.gs.round.apply(d);
                    }
                    self.move_point(0, p, d - at);
                }
                (self.gs.rp[0], self.gs.rp[1]) = (p, p);
            }
            0x40 | 0x41 | 0xB0..=0xBF => {
                let data = self.code(self.range)[self.ip + if op < 0xB0 { 2 } else { 1 }..next].to_vec();
                if op == 0x41 || op >= 0xB8 {
                    data.chunks_exact(2).for_each(|b| self.push(i16::from_be_bytes([b[0], b[1]]) as i32));
                } else {
                    data.iter().for_each(|b| self.push(*b as i32));
                }
            }
            0x42 => {
                let (v, i) = (self.pop()?, self.index()?);
                if i < 0x1_0000 {
                    if self.s.storage.len() <= i {
                        self.s.storage.resize(i + 1, 0);
                    }
                    self.s.storage[i] = v;
                    self.s.used.storage = self.s.used.storage.max(i + 1);
                }
            }
            0x43 => {
                let i = self.index()?;
                self.push(self.s.storage.get(i).copied().unwrap_or(0));
            }
            0x44 | 0x70 => {
                let (v, i) = (self.pop()?, self.index()?);
                let v = if op == 0x70 { mul_fix(v, self.s.scale) } else { v };
                if let Some(c) = self.s.cvt.get_mut(i) {
                    *c = v;
                }
            }
            0x45 => {
                let i = self.index()?;
                self.push(self.cvt(i));
            }
            0x46 | 0x47 => {
                let p = self.index()?;
                let v = match self.has(2, p) {
                    false => 0,
                    true if odd => self.dual(self.org(2, p)),
                    true => self.project(self.cur(2, p)),
                };
                self.push(v);
            }
            0x48 => {
                let (v, p) = (self.pop()?, self.index()?);
                if self.has(2, p) {
                    let at = self.project(self.cur(2, p));
                    self.move_point(2, p, v - at);
                    if self.gs.gep[2] == 0 {
                        let z = self.zone_mut(2);
                        z.org[p] = z.cur[p];
                    }
                }
            }
            0x49 | 0x4A => {
                let (k, l) = (self.index()?, self.index()?);
                let v = if !(self.has(0, l) && self.has(1, k)) {
                    0
                } else if odd {
                    self.project(sub(self.cur(0, l), self.cur(1, k)))
                } else if self.gs.gep[0] == 0 || self.gs.gep[1] == 0 {
                    self.dual(sub(self.org(0, l), self.org(1, k)))
                } else {
                    self.unscaled(0, l, 1, k)
                };
                self.push(v);
            }
            0x4B => self.push(self.s.ppem),
            0x4C => self.push(if self.s.mode == Mode::Full { self.s.ppem } else { self.s.ppem * 64 }),
            0x4D | 0x4E => self.gs.auto_flip = odd,
            0x4F => return Err("DEBUG is not for finished fonts".into()),
            0x50..=0x55 | 0x5A | 0x5B => {
                let (b, a) = (self.pop()?, self.pop()?);
                let v = match op {
                    0x50 => a < b,
                    0x51 => a <= b,
                    0x52 => a > b,
                    0x53 => a >= b,
                    0x54 => a == b,
                    0x55 => a != b,
                    0x5A => a != 0 && b != 0,
                    _ => a != 0 || b != 0,
                };
                self.push(v as i32);
            }
            0x56 | 0x57 => {
                let v = self.pop()?;
                let odd_pixel = self.gs.round.apply(v) & 127 == 64;
                self.push((odd_pixel == (op == 0x56)) as i32);
            }
            0x58 => {
                if self.pop()? == 0 {
                    next = self.skip(next, &[0x1B, 0x59])?;
                }
            }
            0x59 => {}
            0x5C => {
                let v = self.pop()?;
                self.push((v == 0) as i32);
            }
            0x5D | 0x71 | 0x72 | 0x73..=0x75 => {
                let more = match op {
                    0x71 | 0x74 => 16,
                    0x72 | 0x75 => 32,
                    _ => 0,
                };
                for _ in 0..self.index()?.min(MAX_STACK) {
                    let (p, arg) = (self.index()?, self.pop()?);
                    if self.s.ppem != ((arg & 0xF0) >> 4) + more + self.gs.delta_base {
                        continue;
                    }
                    let k = (arg & 0xF) - 8;
                    let d = (if k >= 0 { k + 1 } else { k }) * (1 << (6 - self.gs.delta_shift.clamp(0, 6)));
                    if op >= 0x73 {
                        if let Some(c) = self.s.cvt.get_mut(p) {
                            *c += d;
                        }
                    } else if self.has(0, p) && (!self.lean || self.may_adjust(0, p)) {
                        self.move_point(0, p, d);
                    }
                }
            }
            0x5E => self.gs.delta_base = self.pop()? as u16 as i32,
            0x5F => {
                let v = self.pop()?;
                if !(0..=6).contains(&v) {
                    return Err("SDS takes 0 to 6".into());
                }
                self.gs.delta_shift = v;
            }
            0x60..=0x63 | 0x8B | 0x8C => {
                let (b, a) = (self.pop()?, self.pop()?);
                let v = match op {
                    0x60 => a.wrapping_add(b),
                    0x61 => a.wrapping_sub(b),
                    0x62 if b == 0 => return Err("division by 0".into()),
                    0x62 => (a as i64 * 64 / b as i64) as i32,
                    0x63 => mul_div(a, b, 64),
                    0x8B => a.max(b),
                    _ => a.min(b),
                };
                self.push(v);
            }
            0x64..=0x6F => {
                let v = self.pop()?;
                self.push(match op {
                    0x64 => v.wrapping_abs(),
                    0x65 => v.wrapping_neg(),
                    0x66 => v & -64,
                    0x67 => v.wrapping_add(63) & -64,
                    0x68..=0x6B => self.gs.round.apply(v),
                    _ => v,
                });
            }
            0x76 | 0x77 => {
                let v = self.pop()?;
                self.gs.round = Round::special(if op == 0x76 { 0x4000 } else { 0x2D41 }, v, op == 0x77);
            }
            0x78 | 0x79 => {
                let (test, by) = (self.pop()?, self.pop()?);
                if (test != 0) == (op == 0x78) {
                    next = self.jump(by)?;
                }
            }
            0x7A => self.gs.round = Round::Off,
            0x7C => self.gs.round = Round::Up,
            0x7D => self.gs.round = Round::Down,
            0x7E | 0x7F | 0x85 | 0x8D => drop(self.pop()?),
            0x80 => {
                let done = self.y_is_done();
                self.each(|s, p| {
                    if !done && p < s.glyph.on.len() {
                        s.glyph.on[p] = !s.glyph.on[p];
                    }
                })?;
            }
            0x81 | 0x82 => {
                let (hi, lo) = (self.index()?, self.index()?);
                if !self.y_is_done() && hi < self.glyph.on.len() {
                    (lo..=hi).for_each(|i| self.glyph.on[i] = op == 0x81);
                }
            }
            0x86 | 0x87 => {
                let (b, a) = (self.index()?, self.index()?);
                if self.has(1, a) && self.has(2, b) {
                    self.gs.dual = self.vector(self.org(1, a), self.org(2, b), odd);
                    self.gs.proj = self.vector(self.cur(1, a), self.cur(2, b), odd);
                }
            }
            0x88 => {
                let ask = self.pop()?;
                let smooth = self.s.mode == Mode::Smooth;
                let mut k = 0;
                if ask & 1 != 0 {
                    k = if smooth { 40 } else { 35 };
                }
                if ask & 8 != 0 && self.s.font.location.is_some() {
                    k |= 1 << 10;
                }
                if ask & 32 != 0 && !smooth {
                    k |= 1 << 12;
                }
                for bit in [6, 10, 11, 12] {
                    // ClearType, with positions between pixels, smooth in both directions, grey.
                    let says = smooth && (bit != 11 || smooth_both_ways(&self.s.font.gasp, self.s.ppem));
                    if ask & (1 << bit) != 0 && says {
                        k |= 1 << (bit + 7);
                    }
                }
                self.push(k);
            }
            0x8A => {
                let (c, b, a) = (self.pop()?, self.pop()?, self.pop()?);
                self.push(b);
                self.push(c);
                self.push(a);
            }
            0x8E => {
                let (which, value) = (self.pop()?, self.pop()?);
                if !(1..=3).contains(&which) {
                    return Err("INSTCTRL takes 1, 2 or 3".into());
                }
                let bit = 1 << (which - 1);
                if value == 0 || value == bit {
                    if self.range == Range::Prep {
                        self.gs.control = (self.gs.control & !bit) | value;
                    } else if self.range == Range::Glyph && which == 3 && self.s.mode == Mode::Smooth {
                        self.lean = value != 4;
                    }
                }
            }
            0xC0..=0xFF => self.relative(op)?,
            0x91 if self.s.font.location.is_some() => {
                let at: Vec<i32> = self.s.font.location.iter().flatten().map(|v| (v * 16384.0).round() as i32).collect();
                at.into_iter().for_each(|v| self.push(v));
            }
            0x92 if self.s.font.location.is_some() => self.push(17),
            _ => {
                let own = self.s.defined.iter().rev().find(|d| d.0 == op).map(|d| (d.1, d.2));
                next = self.call(own, 1, next).map_err(|_| format!("0x{:02X} is not an instruction", op))?;
            }
        }
        self.ip = next;
        Ok(())
    }

    /// In smooth mode single points move only up and down, after they were hinted, and not once
    /// the rest of the outline followed.
    fn may_adjust(&self, i: usize, p: usize) -> bool {
        !self.y_is_done() && ((self.composite && self.gs.free.1 != 0) || self.zone(i).touch[p] & TOUCH_Y != 0)
    }

    fn min_dist(&self, d: i32, org: i32) -> i32 {
        if org >= 0 { d.max(self.gs.min_dist) } else { d.min(-self.gs.min_dist) }
    }

    fn relative(&mut self, op: u8) -> Res<()> {
        let indirect = op >= 0xE0;
        let c = if indirect { self.index()? } else { 0 };
        let p = self.index()?;
        let r = self.gs.rp[0];
        let ok = self.has(1, p) && self.has(0, r) && !(indirect && c >= self.s.cvt.len() && c as u32 != u32::MAX);
        if ok {
            let twilight = self.gs.gep[0] == 0 || self.gs.gep[1] == 0;
            let (d, org, at);
            if indirect {
                let mut v = self.cvt(c);
                if (v - self.gs.single).abs() < self.gs.single_cut {
                    v = if v >= 0 { self.gs.single } else { -self.gs.single };
                }
                if self.gs.gep[1] == 0 {
                    let (o, f) = (self.org(0, r), self.gs.free);
                    let z = self.zone_mut(1);
                    z.org[p] = (o.0 + mul14(v, f.0), o.1 + mul14(v, f.1));
                    z.cur[p] = z.org[p];
                }
                org = self.dual(sub(self.org(1, p), self.org(0, r)));
                at = self.project(sub(self.cur(1, p), self.cur(0, r)));
                if self.gs.auto_flip && (org ^ v) < 0 {
                    v = -v;
                }
                if op & 4 != 0 {
                    if self.gs.gep[0] == self.gs.gep[1] && (v - org).abs() > self.gs.cut_in {
                        v = org;
                    }
                    v = self.gs.round.apply(v);
                }
                d = v;
            } else {
                let mut o = if twilight { self.dual(sub(self.org(1, p), self.org(0, r))) } else { self.unscaled(1, p, 0, r) };
                let (s, k) = (self.gs.single, self.gs.single_cut);
                if k > 0 && o < s + k && o > s - k {
                    o = if o >= 0 { s } else { -s };
                }
                org = o;
                at = self.project(sub(self.cur(1, p), self.cur(0, r)));
                d = if op & 4 != 0 { self.gs.round.apply(o) } else { o };
            }
            let d = if op & 8 != 0 { self.min_dist(d, org) } else { d };
            self.move_point(1, p, d - at);
        }
        self.gs.rp[1] = r;
        self.gs.rp[2] = p;
        if op & 16 != 0 {
            self.gs.rp[0] = p;
        }
        Ok(())
    }

    fn interpolate_points(&mut self) -> Res<()> {
        let twilight = self.gs.gep.contains(&0);
        let (r1, r2) = (self.gs.rp[1], self.gs.rp[2]);
        let ok = self.has(0, r1);
        let first = |s: &Self, i: usize, p: usize| if twilight { s.zone(i).org[p] } else { s.zone(i).orus[p] };
        let base = if ok { (first(self, 0, r1), self.cur(0, r1)) } else { Default::default() };
        let ranges = if ok && self.has(1, r2) { (self.dual(sub(first(self, 1, r2), base.0)), self.project(sub(self.cur(1, r2), base.1))) } else { (0, 0) };
        self.each(|s, p| {
            if !ok || !s.has(2, p) {
                return;
            }
            let org = s.dual(sub(first(s, 2, p), base.0));
            let at = s.project(sub(s.cur(2, p), base.1));
            let to = match (org, ranges.0) {
                (0, _) => 0,
                // Both reference points in one place: rasterizers keep the distance as it
                // stands, in font units.
                (_, 0) => org,
                _ => mul_div(org, ranges.1, ranges.0),
            };
            s.move_point(2, p, to - at);
        })
    }

    /// `IUP`: points that no instruction touched follow their neighbours.
    fn interpolate(&mut self, x: bool) {
        if self.glyph.ends.is_empty() {
            return;
        }
        if self.lean {
            if self.iup == (true, true) {
                return;
            }
            if x { self.iup.0 = true } else { self.iup.1 = true }
        }
        let bit = if x { TOUCH_X } else { TOUCH_Y };
        let get = |v: &[V]| -> Vec<i32> { v.iter().map(|p| if x { p.0 } else { p.1 }).collect() };
        let z = &mut self.glyph;
        let (org, orus, mut cur) = (get(&z.org), get(&z.orus), get(&z.cur));
        let mut from = 0;
        for &end in &z.ends {
            let touched: Vec<usize> = (from..=end).filter(|&i| z.touch[i] & bit != 0).collect();
            if let [only] = touched[..] {
                let d = cur[only] - org[only];
                (from..=end).filter(|&i| i != only).for_each(|i| cur[i] += d);
            }
            for (k, &a) in touched.iter().enumerate().filter(|_| touched.len() > 1) {
                let b = touched[(k + 1) % touched.len()];
                let between: Vec<usize> = if b > a { (a + 1..b).collect() } else { (a + 1..=end).chain(from..b).collect() };
                let (lo, hi) = if orus[a] > orus[b] { (b, a) } else { (a, b) };
                let (dlo, dhi) = (cur[lo] - org[lo], cur[hi] - org[hi]);
                let flat = cur[lo] == cur[hi] || orus[lo] == orus[hi];
                let k = if flat { 0 } else { mul_div(cur[hi] - cur[lo], 0x1_0000, orus[hi] - orus[lo]) };
                for i in between {
                    cur[i] = match org[i] {
                        v if v <= org[lo] => v + dlo,
                        v if v >= org[hi] => v + dhi,
                        _ if flat => cur[lo],
                        _ => cur[lo] + mul_fix(orus[i] - orus[lo], k),
                    };
                }
            }
            from = end + 1;
        }
        for (p, v) in z.cur.iter_mut().zip(cur) {
            if x { p.0 = v } else { p.1 = v }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font(gasp: &[u8]) -> Font {
        Font { upm: 1000, cvt: vec![0; 4], gasp: gasp.to_vec(), ..Default::default() }
    }

    fn square(code: Vec<u8>) -> Glyph {
        Glyph { contours: vec![vec![(0, 0, true), (0, 500, true), (500, 500, true), (500, 0, true)]], advance: 600, code, parts: Vec::new() }
    }

    /// The height a program gives point 1.
    fn height(f: Font, ppem: i32, g: &Glyph) -> i32 {
        let h = Sized::new(f, ppem, Mode::Smooth).glyph(g, None);
        assert!(h.error.is_none(), "{:?}", h.error);
        h.contours[0][1].y
    }

    // The numbers of both tests are those of FreeType 2.15.
    #[test]
    fn smoothing_both_ways_follows_gasp() {
        // SVTCA[y], PUSHW 1 2048, GETINFO, SCFS.
        let ask = square(vec![0x00, 0xB9, 0, 1, 8, 0, 0x88, 0x48]);
        let words = |w: &[u16]| w.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let old = words(&[0, 1, 0xFFFF, 15]);
        let new = words(&[1, 2, 10, 8, 16, 3]);
        for (table, ppem, want) in [(&[][..], 20, false), (&[], 21, true), (&old, 20, false), (&old, 21, true), (&new, 10, true), (&new, 11, false), (&new, 17, false), (&new, 21, true)] {
            assert_eq!(height(font(table), ppem, &ask), if want { 1 << 18 } else { 0 }, "{:?} {}", table, ppem);
        }
    }

    #[test]
    fn control_values_set_in_a_composite_are_in_font_units() {
        // SVTCA[y], PUSHB 1 0 0 100, WCVTF, RCVT, SCFS.
        let code = vec![0x00, 0xB3, 1, 0, 0, 100, 0x70, 0x45, 0x48];
        let whole = Glyph { advance: 600, code: code.clone(), parts: vec![(square(Vec::new()), 0, 0, 0)], ..Default::default() };
        assert_eq!((height(font(&[]), 16, &square(code)), height(font(&[]), 16, &whole)), (102, 102));
    }

    #[test]
    fn debug_state_tracks_step_by_step_stack_storage_and_rp() {
        // PUSHB[1] 0 42 (3 bytes), WS (1 byte), PUSHB[0] 1 (2 bytes), SRP0 (1 byte), SVTCA[x] (1 byte)
        let code = vec![0xB1, 0, 42, 0x42, 0xB0, 1, 0x10, 0x01];
        let font = Font { upm: 1000, cvt: vec![100], ..Default::default() };
        let g = Glyph {
            contours: vec![vec![(0, 0, true), (500, 0, true), (500, 700, true), (0, 700, true)]],
            advance: 600,
            code,
            parts: Vec::new(),
        };
        let mut s = Sized::new(font, 16, Mode::Full);

        // Stop right after PUSHB[1] 0 42 (offset 3): stack should have [0, 42], storage empty
        let h1 = s.glyph(&g, Some(3));
        assert_eq!(h1.stack, vec![0, 42]);
        assert!(h1.debug.storage.is_empty());
        assert_eq!(h1.debug.steps, 1);

        // Stop right after WS (offset 4): storage[0] == 42, stack empty
        let h2 = s.glyph(&g, Some(4));
        assert!(h2.stack.is_empty());
        assert_eq!(h2.debug.storage, vec![(0, 42)]);
        assert_eq!(h2.debug.steps, 2);

        // Run to completion: RP0 == 1, freedom vector == (16384, 0) for SVTCA[x]
        let h3 = s.glyph(&g, None);
        assert_eq!(h3.debug.rp[0], 1);
        assert_eq!(h3.debug.free, (0x4000, 0));
        assert_eq!(h3.debug.proj, (0x4000, 0));
        assert_eq!(h3.debug.storage, vec![(0, 42)]);
        assert_eq!(h3.debug.steps, 5);
    }
}
