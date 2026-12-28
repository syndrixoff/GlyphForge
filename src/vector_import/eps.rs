//! EPS as drawing programs write it: a small PostScript machine for paths, painting, transforms
//! and the short names a file defines for them. Illustrator files are read with their own names,
//! and files that wrap PDF in PostScript go to the PDF reader.

use super::{concat, near, point, Gs, Page, Paint, Pen};
use crate::svg_import::{at, Step, M, ONE, P};
use std::collections::HashMap;

const MOST_STEPS: usize = 3_000_000;
/// Values held in arrays and dictionaries.
const MOST_CELLS: usize = 1_000_000;
const MOST_STACK: usize = 20_000;
const MOST_TEXT: usize = 4 << 20;
const DEEPEST: usize = 48;

/// A value. Arrays, strings and dictionaries live in the machine and are named by number, so
/// nothing can nest or circle without bound.
#[derive(Clone, Copy, PartialEq)]
enum Obj {
    Num(f64),
    Bool(bool),
    Name(u32, bool),
    Str(u32),
    Array(u32, u32, u32, bool),
    Dict(u32),
    Op(&'static str),
    Mark,
    Null,
}

/// How a run of code ended.
enum Stop {
    Exit,
    Stop,
    Quit,
    Fail(String),
}

impl From<String> for Stop {
    fn from(e: String) -> Stop {
        Stop::Fail(e)
    }
}

impl From<&str> for Stop {
    fn from(e: &str) -> Stop {
        Stop::Fail(e.into())
    }
}

const OPERATORS: &str = "def load store exch dup pop copy index roll mark cleartomark counttomark clear count array astore aload get put getinterval putinterval length begin end dict currentdict \
userdict systemdict globaldict statusdict where known bind exec cvx cvlit xcheck if ifelse for repeat loop exit forall stop stopped quit add sub mul div idiv mod neg abs sqrt sin cos atan exp ln log floor \
ceiling round truncate cvi cvr eq ne gt ge lt le and or not xor bitshift type string cvs cvn readonly executeonly noaccess save restore gsave grestore grestoreall translate scale rotate concat matrix \
currentmatrix setmatrix concatmatrix defaultmatrix initmatrix identmatrix invertmatrix transform itransform dtransform idtransform newpath moveto lineto curveto rmoveto rlineto rcurveto closepath arc arcn currentpoint \
fill eofill stroke clip eoclip rectfill rectstroke rectclip setlinewidth setlinecap setlinejoin setmiterlimit setdash setgray setrgbcolor setcmykcolor sethsbcolor setcolor setcolorspace setflat \
setstrokeadjust setoverprint setsmoothness setpagedevice currentpagedevice showpage currentglobal setglobal setpacking currentpacking packedarray findfont scalefont makefont setfont selectfont definefont show ashow \
widthshow awidthshow xshow yshow xyshow kshow glyphshow flush = == print pstack stack pdfmark setuserparams setcachedevice initclip initgraphics currentlinewidth currentfile filter image imagemask \
colorimage shfill makepattern setpattern charpath stringwidth findresource defineresource";

/// The short names of Illustrator files.
const ILLUSTRATOR: [&str; 40] = ["m", "l", "L", "c", "C", "v", "V", "y", "Y", "f", "F", "s", "S", "b", "B", "n", "N", "h", "H", "W", "q", "Q", "w", "J", "j", "M", "d", "g", "G", "k", "K", "x", "X", "Xa", "XA", "u", "U", "*u", "*U", "D"];

struct Machine<'a> {
    src: &'a [u8],
    i: usize,
    page: Page,
    names: Vec<String>,
    ids: HashMap<String, u32>,
    arrays: Vec<Vec<Obj>>,
    strings: Vec<Vec<u8>>,
    dicts: Vec<HashMap<u32, Obj>>,
    /// The dictionaries in force: system, global, user, then those begun.
    open: Vec<u32>,
    stack: Vec<Obj>,
    gs: Gs,
    pen: Pen,
    saved: Vec<(Gs, Pen)>,
    steps: usize,
    cells: usize,
    text: usize,
    /// Bytes of the names met so far.
    named: usize,
    /// Illustrator: parts of a compound shape are painted together.
    compound: usize,
    held: (Pen, Option<(bool, bool)>),
}

const SYSTEM: u32 = 0;
const GLOBAL: u32 = 1;
const USER: u32 = 2;

impl<'a> Machine<'a> {
    fn new(src: &'a [u8], illustrator: bool) -> Machine<'a> {
        let mut m = Machine {
            src,
            i: 0,
            page: Page::default(),
            names: Vec::new(),
            ids: HashMap::new(),
            arrays: Vec::new(),
            strings: Vec::new(),
            dicts: vec![HashMap::new(), HashMap::new(), HashMap::new()],
            open: vec![SYSTEM, GLOBAL, USER],
            stack: Vec::new(),
            gs: Gs::new(ONE),
            pen: Pen::default(),
            saved: Vec::new(),
            steps: 0,
            cells: 0,
            text: 0,
            named: 0,
            compound: 0,
            held: (Pen::default(), None),
        };
        for op in OPERATORS.split_whitespace().chain(ILLUSTRATOR.iter().copied().filter(|_| illustrator)) {
            let id = m.name(op);
            // Illustrator spells some of its names like nothing in PostScript.
            m.dicts[SYSTEM as usize].insert(id, Obj::Op(op));
        }
        for (name, value) in [("true", Obj::Bool(true)), ("false", Obj::Bool(false)), ("null", Obj::Null), ("languagelevel", Obj::Num(2.0))] {
            let id = m.name(name);
            m.dicts[SYSTEM as usize].insert(id, value);
        }
        for (name, dict) in [("$system", SYSTEM), ("$global", GLOBAL), ("$user", USER)] {
            let id = m.name(name);
            m.dicts[SYSTEM as usize].insert(id, Obj::Dict(dict));
        }
        m
    }

    fn name(&mut self, text: &str) -> u32 {
        if let Some(id) = self.ids.get(text) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.named += text.len() + 32;
        self.names.push(text.to_string());
        self.ids.insert(text.to_string(), id);
        id
    }

    fn names_fit(&self) -> Result<(), Stop> {
        if self.named > MOST_TEXT {
            return Err("the PostScript code makes too many names".into());
        }
        Ok(())
    }

    fn charge(&mut self, cells: usize) -> Result<(), Stop> {
        self.cells += cells;
        if self.cells > MOST_CELLS {
            return Err("the PostScript code uses too much memory".into());
        }
        Ok(())
    }

    fn array(&mut self, all: Vec<Obj>, exec: bool) -> Result<Obj, Stop> {
        self.charge(all.len() + 1)?;
        let n = all.len() as u32;
        self.arrays.push(all);
        Ok(Obj::Array(self.arrays.len() as u32 - 1, 0, n, exec))
    }

    fn string(&mut self, text: Vec<u8>) -> Result<Obj, Stop> {
        self.text += text.len() + 16;
        if self.text > MOST_TEXT {
            return Err("the PostScript code holds too much text or data".into());
        }
        self.strings.push(text);
        Ok(Obj::Str(self.strings.len() as u32 - 1))
    }

    fn new_dict(&mut self) -> Result<u32, Stop> {
        self.charge(8)?;
        self.dicts.push(HashMap::new());
        Ok(self.dicts.len() as u32 - 1)
    }

    fn items(&self, a: u32, from: u32, len: u32) -> &[Obj] {
        &self.arrays[a as usize][from as usize..(from + len) as usize]
    }

    fn key(&mut self, o: Obj) -> Result<u32, Stop> {
        Ok(match o {
            Obj::Name(n, _) => n,
            Obj::Str(s) => {
                self.steps += self.strings[s as usize].len() / 16;
                let t = String::from_utf8_lossy(&self.strings[s as usize]).into_owned();
                self.name(&t)
            }
            Obj::Num(v) => self.name(&format!("#{}", v)),
            Obj::Bool(v) => self.name(&format!("#{}", v)),
            Obj::Op(n) => self.name(n),
            _ => return Err("an unusual value is used as a dictionary key".into()),
        })
    }

    fn lookup(&self, name: u32) -> Option<(u32, Obj)> {
        self.open.iter().rev().find_map(|d| self.dicts[*d as usize].get(&name).map(|v| (*d, *v)))
    }

    fn set(&mut self, dict: u32, key: u32, value: Obj) -> Result<(), Stop> {
        if dict == SYSTEM {
            return Err("the file changes the system names".into());
        }
        if self.dicts[dict as usize].insert(key, value).is_none() {
            self.charge(2)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Reading
    // ------------------------------------------------------------------------

    /// The next value of the file; `None` at the end.
    fn token(&mut self, depth: usize) -> Result<Option<Obj>, Stop> {
        self.names_fit()?;
        loop {
            let Some(&c) = self.src.get(self.i) else { return Ok(None) };
            match c {
                0 | 4 | 9 | 10 | 12 | 13 | 32 => self.i += 1,
                b'%' => {
                    while self.src.get(self.i).is_some_and(|c| *c != b'\n' && *c != b'\r') {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        let c = self.src[self.i];
        self.i += 1;
        Ok(Some(match c {
            b'{' => {
                if depth >= DEEPEST {
                    return Err("procedures are nested too deeply".into());
                }
                let mut all = Vec::new();
                loop {
                    let Some(t) = self.token(depth + 1)? else { return Err("a procedure has no end: the file is cut off or damaged".into()) };
                    if t == Obj::Op("}") {
                        break;
                    }
                    all.push(t);
                    if all.len() > 100_000 {
                        return Err("a procedure is too long".into());
                    }
                }
                self.array(all, true)?
            }
            b'}' => {
                if depth == 0 {
                    return Err("a `}` has no `{`".into());
                }
                Obj::Op("}")
            }
            b'[' => Obj::Name(self.name("["), true),
            b']' => Obj::Name(self.name("]"), true),
            b'(' => {
                let mut out = Vec::new();
                let mut open = 1;
                while let Some(&c) = self.src.get(self.i) {
                    self.i += 1;
                    match c {
                        b'\\' => {
                            if let Some(&e) = self.src.get(self.i) {
                                out.push(e);
                                self.i += 1;
                            }
                            continue;
                        }
                        b'(' => open += 1,
                        b')' => open -= 1,
                        _ => {}
                    }
                    if open == 0 {
                        break;
                    }
                    out.push(c);
                }
                self.string(out)?
            }
            b'<' | b'>' if self.src.get(self.i) == Some(&c) => {
                self.i += 1;
                Obj::Name(self.name(if c == b'<' { "<<" } else { ">>" }), true)
            }
            b'<' => {
                while self.src.get(self.i).is_some_and(|c| *c != b'>') {
                    self.i += 1;
                }
                self.i += 1;
                self.string(Vec::new())?
            }
            b'>' | b')' => return Err("the PostScript code has a stray bracket".into()),
            _ => {
                let literal = c == b'/';
                // `//name` stands for the value of the name.
                let now = literal && self.src.get(self.i) == Some(&b'/');
                self.i += usize::from(now);
                let from = if literal { self.i } else { self.i - 1 };
                while self.src.get(self.i).is_some_and(|c| !b" \t\r\n\x0c\0()<>[]{}/%".contains(c)) {
                    self.i += 1;
                }
                let word = String::from_utf8_lossy(&self.src[from.min(self.i)..self.i]).into_owned();
                if now {
                    let id = self.name(&word);
                    self.lookup(id).ok_or_else(|| format!("`{}` is not defined", word))?.1
                } else if literal {
                    Obj::Name(self.name(&word), false)
                } else if let Some(v) = number(&word) {
                    Obj::Num(v)
                } else {
                    Obj::Name(self.name(&word), true)
                }
            }
        }))
    }

    // ------------------------------------------------------------------------
    // Running
    // ------------------------------------------------------------------------

    fn tick(&mut self) -> Result<(), Stop> {
        self.names_fit()?;
        self.steps += 1;
        if self.steps > MOST_STEPS {
            return Err("the PostScript code runs too long".into());
        }
        Ok(())
    }

    fn push(&mut self, o: Obj) -> Result<(), Stop> {
        if self.stack.len() >= MOST_STACK {
            return Err("the PostScript stack overflows".into());
        }
        self.stack.push(o);
        Ok(())
    }

    fn pop(&mut self) -> Result<Obj, Stop> {
        self.stack.pop().ok_or_else(|| "the PostScript code takes more values than it has".into())
    }

    fn num(&mut self) -> Result<f64, Stop> {
        match self.pop()? {
            Obj::Num(v) => Ok(v),
            _ => Err("a number is expected".into()),
        }
    }

    fn whole(&mut self, most: usize) -> Result<usize, Stop> {
        let v = self.num()?;
        if v >= 0.0 && v <= most as f64 {
            Ok(v as usize)
        } else {
            Err("a count is out of range".into())
        }
    }

    fn nums<const N: usize>(&mut self) -> Result<[f64; N], Stop> {
        let mut v = [0.0; N];
        for i in (0..N).rev() {
            v[i] = self.num()?;
        }
        Ok(v)
    }

    fn pushed(&mut self, all: &[f64]) -> Result<(), Stop> {
        all.iter().try_for_each(|v| self.push(Obj::Num(*v)))
    }

    fn boolean(&mut self) -> Result<bool, Stop> {
        match self.pop()? {
            Obj::Bool(v) => Ok(v),
            _ => Err("true or false is expected".into()),
        }
    }

    fn dict(&mut self) -> Result<u32, Stop> {
        match self.pop()? {
            Obj::Dict(d) => Ok(d),
            _ => Err("a dictionary is expected".into()),
        }
    }

    fn is_matrix(&self, o: Obj) -> Option<M> {
        let Obj::Array(a, from, 6, false) = o else { return None };
        let mut m = ONE;
        for (i, v) in self.items(a, from, 6).iter().enumerate() {
            if let Obj::Num(v) = v {
                m[i] = *v;
            }
        }
        Some(m)
    }

    fn matrix_operand(&mut self) -> Result<(Obj, M), Stop> {
        let o = self.pop()?;
        let m = self.is_matrix(o).ok_or("a matrix is expected")?;
        Ok((o, m))
    }

    fn fill_matrix(&mut self, o: Obj, m: M) -> Result<(), Stop> {
        let Obj::Array(a, from, 6, _) = o else { return Err("a matrix is expected".into()) };
        for (i, v) in m.iter().enumerate() {
            self.arrays[a as usize][from as usize + i] = Obj::Num(*v);
        }
        self.push(o)
    }

    /// Run a value met in a procedure or the file.
    fn meet(&mut self, o: Obj, depth: usize) -> Result<(), Stop> {
        self.tick()?;
        match o {
            Obj::Name(n, true) => self.call(n, depth),
            Obj::Op(op) => self.operator(op, depth),
            // A procedure met is only put on the stack.
            _ => self.push(o),
        }
    }

    fn call(&mut self, n: u32, depth: usize) -> Result<(), Stop> {
        let Some((_, value)) = self.lookup(n) else {
            let name = self.names[n as usize].clone();
            return match name.as_str() {
                "[" | "<<" => self.push(Obj::Mark),
                "]" | ">>" => {
                    let from = self.stack.iter().rposition(|o| *o == Obj::Mark).ok_or("a `]` has no `[`")?;
                    let all = self.stack.split_off(from + 1);
                    self.stack.pop();
                    if name == "]" {
                        let a = self.array(all, false)?;
                        return self.push(a);
                    }
                    let d = self.new_dict()?;
                    for pair in all.chunks_exact(2) {
                        let k = self.key(pair[0])?;
                        self.set(d, k, pair[1])?;
                    }
                    self.push(Obj::Dict(d))
                }
                "userdict" => self.push(Obj::Dict(USER)),
                "systemdict" => self.push(Obj::Dict(SYSTEM)),
                "globaldict" => self.push(Obj::Dict(GLOBAL)),
                _ => Err(Stop::Fail(format!("the PostScript operator `{}` is not read: save the drawing as PDF or SVG instead", name))),
            };
        };
        self.run_value(value, depth)
    }

    /// Execute a value: a procedure runs, a name is looked up, anything else is pushed.
    fn run_value(&mut self, o: Obj, depth: usize) -> Result<(), Stop> {
        match o {
            Obj::Array(a, from, len, true) => {
                if depth >= DEEPEST {
                    return Err("procedures call each other too deeply".into());
                }
                for i in 0..len {
                    let item = self.arrays[a as usize][(from + i) as usize];
                    self.meet(item, depth + 1)?;
                }
                Ok(())
            }
            Obj::Name(n, true) => {
                if depth >= DEEPEST {
                    return Err("names stand for each other too deeply".into());
                }
                self.call(n, depth + 1)
            }
            Obj::Op(op) => {
                // `exec` can be its own operand, over and over.
                if depth >= DEEPEST {
                    return Err("operators run each other too deeply".into());
                }
                self.tick()?;
                self.operator(op, depth + 1)
            }
            _ => self.push(o),
        }
    }

    /// One round of a loop; `false` after `exit`.
    fn round(&mut self, body: Obj, depth: usize) -> Result<bool, Stop> {
        self.tick()?;
        match self.run_value(body, depth) {
            Ok(()) => Ok(true),
            Err(Stop::Exit) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// The point of the pen in user units.
    fn here(&self) -> Result<P, Stop> {
        let p = self.pen.cur.ok_or("there is no current point")?;
        Ok(at(invert(self.gs.m).ok_or("the drawing is scaled to nothing")?, p))
    }

    fn move_to(&mut self, x: f64, y: f64) -> Result<(), Stop> {
        let p = point(self.gs.m, x, y)?;
        Ok(self.pen.move_to(p)?)
    }

    fn line_to(&mut self, x: f64, y: f64) -> Result<(), Stop> {
        let p = point(self.gs.m, x, y)?;
        Ok(self.pen.step(Step::Line(p))?)
    }

    fn curve_to(&mut self, v: [f64; 6]) -> Result<(), Stop> {
        let m = self.gs.m;
        let c = Step::Cubic(point(m, v[0], v[1])?, point(m, v[2], v[3])?, point(m, v[4], v[5])?);
        Ok(self.pen.step(c)?)
    }

    /// Angles in degrees, counter-clockwise; `back` runs the other way.
    fn arc(&mut self, x: f64, y: f64, r: f64, from: f64, to: f64, back: bool) -> Result<(), Stop> {
        let mut turn = near(to)? - near(from)?;
        if !back && turn < 0.0 {
            turn = turn.rem_euclid(360.0);
        } else if back && turn > 0.0 {
            turn = turn.rem_euclid(360.0) - 360.0;
        }
        turn = turn.clamp(-360.0, 360.0);
        let start = from.to_radians();
        let spot = |a: f64| (x + r * a.cos(), y + r * a.sin());
        let p = spot(start);
        if self.pen.cur.is_some() {
            self.line_to(p.0, p.1)?;
        } else {
            self.move_to(p.0, p.1)?;
        }
        let n = (turn.abs() / 90.0 - 1e-6).ceil().max(0.0) as usize;
        let part = turn.to_radians() / n.max(1) as f64;
        let k = 4.0 / 3.0 * (part / 4.0).tan() * r;
        for i in 0..n {
            let (a, b) = (start + part * i as f64, start + part * (i + 1) as f64);
            let (p, q) = (spot(a), spot(b));
            self.curve_to([p.0 - k * a.sin(), p.1 + k * a.cos(), q.0 + k * b.sin(), q.1 - k * b.cos(), q.0, q.1])?;
        }
        Ok(())
    }

    fn rectangle(&mut self, pen: &mut Pen, x: f64, y: f64, w: f64, h: f64) -> Result<(), Stop> {
        let m = self.gs.m;
        pen.move_to(point(m, x, y)?)?;
        for p in [(x + w, y), (x + w, y + h), (x, y + h)] {
            pen.step(Step::Line(point(m, p.0, p.1)?))?;
        }
        pen.close();
        Ok(())
    }

    fn paint(&mut self, fill: Option<bool>, stroke: bool) -> Result<(), Stop> {
        self.page.paint(&self.pen, &self.gs, fill, stroke)?;
        self.pen.clear();
        Ok(())
    }

    /// Illustrator paints the parts of a compound shape one by one; they are one shape.
    fn paint_part(&mut self, fill: bool, stroke: bool) -> Result<(), Stop> {
        if self.compound == 0 {
            return self.paint(fill.then_some(false), stroke);
        }
        self.held.0.subs.append(&mut self.pen.subs);
        if fill || stroke {
            self.held.1 = Some((fill, stroke));
        }
        self.pen.clear();
        Ok(())
    }

    fn save(&mut self) -> Result<(), Stop> {
        if self.saved.len() >= 64 {
            return Err("the graphics state is saved too many times".into());
        }
        self.charge(self.pen.subs.iter().map(|s| s.steps.len() + 1).sum())?;
        self.saved.push((self.gs.clone(), self.pen.clone()));
        Ok(())
    }

    fn restore(&mut self) {
        if let Some((gs, mut pen)) = self.saved.pop() {
            pen.steps = self.pen.steps;
            (self.gs, self.pen) = (gs, pen);
        }
    }

    fn set_paint(&mut self, p: Paint) {
        (self.gs.fill, self.gs.stroke) = (p.clone(), p);
    }

    fn operator(&mut self, op: &'static str, depth: usize) -> Result<(), Stop> {
        match op {
            // Names and dictionaries.
            "def" => {
                let (v, k) = (self.pop()?, self.pop()?);
                let k = self.key(k)?;
                let d = *self.open.last().unwrap_or(&USER);
                self.set(d, k, v)?;
            }
            "store" => {
                let (v, k) = (self.pop()?, self.pop()?);
                let k = self.key(k)?;
                let d = self.lookup(k).map(|f| f.0).filter(|d| *d != SYSTEM).unwrap_or(*self.open.last().unwrap_or(&USER));
                self.set(d, k, v)?;
            }
            "load" => {
                let k = self.pop()?;
                let k = self.key(k)?;
                let v = self.lookup(k).ok_or_else(|| format!("the PostScript operator `{}` is not read", self.names[k as usize]))?.1;
                self.push(v)?;
            }
            "where" => {
                let k = self.pop()?;
                let k = self.key(k)?;
                match self.lookup(k) {
                    Some((d, _)) => {
                        self.push(Obj::Dict(d))?;
                        self.push(Obj::Bool(true))?;
                    }
                    None => self.push(Obj::Bool(false))?,
                }
            }
            "known" => {
                let k = self.pop()?;
                let k = self.key(k)?;
                let d = self.dict()?;
                self.push(Obj::Bool(self.dicts[d as usize].contains_key(&k)))?;
            }
            "dict" => {
                self.num()?;
                let d = self.new_dict()?;
                self.push(Obj::Dict(d))?;
            }
            "begin" => {
                let d = self.dict()?;
                if self.open.len() >= 32 {
                    return Err("too many dictionaries are begun".into());
                }
                self.open.push(d);
            }
            "end" => {
                if self.open.len() > 3 {
                    self.open.pop();
                }
            }
            "currentdict" => self.push(Obj::Dict(*self.open.last().unwrap_or(&USER)))?,
            "userdict" => self.push(Obj::Dict(USER))?,
            "systemdict" => self.push(Obj::Dict(SYSTEM))?,
            "globaldict" => self.push(Obj::Dict(GLOBAL))?,
            "statusdict" => {
                let d = self.new_dict()?;
                self.push(Obj::Dict(d))?;
            }
            // The stack.
            "exch" => {
                let (b, a) = (self.pop()?, self.pop()?);
                self.push(b)?;
                self.push(a)?;
            }
            "dup" => {
                let a = self.pop()?;
                self.push(a)?;
                self.push(a)?;
            }
            "pop" => {
                self.pop()?;
            }
            "copy" => match self.pop()? {
                Obj::Num(n) if n >= 0.0 && n as usize <= self.stack.len() && self.stack.len() + n as usize <= MOST_STACK => {
                    let from = self.stack.len() - n as usize;
                    self.steps += n as usize;
                    self.stack.extend_from_within(from..);
                }
                _ => return Err("`copy` is only read for the stack".into()),
            },
            "index" => {
                let n = self.whole(MOST_STACK)?;
                let v = *self.stack.iter().rev().nth(n).ok_or("`index` reaches below the stack")?;
                self.push(v)?;
            }
            "roll" => {
                let by = self.num()? as i64;
                let n = self.whole(self.stack.len())?;
                self.steps += n;
                if n > 0 {
                    let from = self.stack.len().checked_sub(n).ok_or("`roll` reaches below the stack")?;
                    self.stack[from..].rotate_right(by.rem_euclid(n as i64) as usize);
                }
            }
            "mark" => self.push(Obj::Mark)?,
            "cleartomark" | "pdfmark" => {
                let from = self.stack.iter().rposition(|o| *o == Obj::Mark).ok_or("there is no mark")?;
                self.steps += (self.stack.len() - from) / 16;
                self.stack.truncate(from);
            }
            "counttomark" => {
                let from = self.stack.iter().rposition(|o| *o == Obj::Mark).ok_or("there is no mark")?;
                self.steps += (self.stack.len() - from) / 16;
                self.push(Obj::Num((self.stack.len() - from - 1) as f64))?;
            }
            "clear" => self.stack.clear(),
            "count" => self.push(Obj::Num(self.stack.len() as f64))?,
            // Arrays and strings.
            "array" => {
                let n = self.whole(100_000)?;
                let a = self.array(vec![Obj::Null; n], false)?;
                self.push(a)?;
            }
            "string" => {
                let n = self.whole(65_535)?;
                let s = self.string(vec![0; n])?;
                self.push(s)?;
            }
            "astore" => {
                let target = self.pop()?;
                let Obj::Array(a, from, len, _) = target else { return Err("an array is expected".into()) };
                for i in (0..len).rev() {
                    let v = self.pop()?;
                    self.arrays[a as usize][(from + i) as usize] = v;
                }
                self.push(target)?;
            }
            "aload" => {
                let target = self.pop()?;
                let Obj::Array(a, from, len, _) = target else { return Err("an array is expected".into()) };
                self.steps += len as usize;
                for v in self.items(a, from, len).to_vec() {
                    self.push(v)?;
                }
                self.push(target)?;
            }
            "get" => {
                let k = self.pop()?;
                let v = match (self.pop()?, k) {
                    (Obj::Array(a, from, len, _), Obj::Num(i)) if i >= 0.0 && (i as u32) < len => self.arrays[a as usize][(from + i as u32) as usize],
                    (Obj::Str(s), Obj::Num(i)) => Obj::Num(*self.strings[s as usize].get(i as usize).ok_or("`get` is out of range")? as f64),
                    (Obj::Dict(d), k) => {
                        let k = self.key(k)?;
                        *self.dicts[d as usize].get(&k).ok_or("`get` finds nothing")?
                    }
                    _ => return Err("`get` is out of range".into()),
                };
                self.push(v)?;
            }
            "put" => {
                let (v, k) = (self.pop()?, self.pop()?);
                match (self.pop()?, k) {
                    (Obj::Array(a, from, len, _), Obj::Num(i)) if i >= 0.0 && (i as u32) < len => self.arrays[a as usize][(from + i as u32) as usize] = v,
                    (Obj::Str(s), Obj::Num(i)) => {
                        let byte = if let Obj::Num(v) = v { v as u8 } else { 0 };
                        *self.strings[s as usize].get_mut(i as usize).ok_or("`put` is out of range")? = byte;
                    }
                    (Obj::Dict(d), k) => {
                        let k = self.key(k)?;
                        self.set(d, k, v)?;
                    }
                    _ => return Err("`put` is out of range".into()),
                }
            }
            "getinterval" => {
                let n = self.whole(100_000)? as u32;
                let i = self.whole(100_000)? as u32;
                match self.pop()? {
                    Obj::Array(a, from, len, x) if i + n <= len => self.push(Obj::Array(a, from + i, n, x))?,
                    _ => return Err("`getinterval` is out of range".into()),
                }
            }
            "putinterval" => {
                let source = self.pop()?;
                let i = self.whole(100_000)? as u32;
                match (self.pop()?, source) {
                    (Obj::Array(a, from, len, _), Obj::Array(b, f, n, _)) if i + n <= len => {
                        self.steps += n as usize;
                        let part = self.items(b, f, n).to_vec();
                        self.arrays[a as usize][(from + i) as usize..(from + i + n) as usize].copy_from_slice(&part);
                    }
                    _ => return Err("`putinterval` is out of range".into()),
                }
            }
            "packedarray" => {
                let n = self.whole(self.stack.len())?;
                let from = self.stack.len().checked_sub(n).ok_or("`packedarray` reaches below the stack")?;
                let all = self.stack.split_off(from);
                let a = self.array(all, false)?;
                self.push(a)?;
            }
            "length" => {
                let n = match self.pop()? {
                    Obj::Array(_, _, n, _) => n as usize,
                    Obj::Str(s) => self.strings[s as usize].len(),
                    Obj::Dict(d) => self.dicts[d as usize].len(),
                    Obj::Name(n, _) => self.names[n as usize].len(),
                    _ => return Err("`length` needs a list".into()),
                };
                self.push(Obj::Num(n as f64))?;
            }
            // Control.
            "bind" => {
                // Names are looked up when they run, which gives the same drawing.
            }
            "exec" => {
                let v = self.pop()?;
                self.run_value(v, depth)?;
            }
            "if" => {
                let body = self.pop()?;
                if self.boolean()? {
                    self.run_value(body, depth)?;
                }
            }
            "ifelse" => {
                let (no, yes) = (self.pop()?, self.pop()?);
                let pick = if self.boolean()? { yes } else { no };
                self.run_value(pick, depth)?;
            }
            "for" => {
                let body = self.pop()?;
                let [mut v, step, end] = self.nums::<3>()?;
                while if step >= 0.0 { v <= end } else { v >= end } {
                    self.push(Obj::Num(v))?;
                    if !self.round(body, depth)? {
                        break;
                    }
                    v += step;
                }
            }
            "repeat" => {
                let body = self.pop()?;
                let n = self.whole(MOST_STEPS)?;
                for _ in 0..n {
                    if !self.round(body, depth)? {
                        break;
                    }
                }
            }
            "loop" => {
                let body = self.pop()?;
                while self.round(body, depth)? {}
            }
            "forall" => {
                let body = self.pop()?;
                let all: Vec<Vec<Obj>> = match self.pop()? {
                    Obj::Array(a, from, len, _) => self.items(a, from, len).iter().map(|v| vec![*v]).collect(),
                    Obj::Str(s) => self.strings[s as usize].iter().map(|c| vec![Obj::Num(*c as f64)]).collect(),
                    Obj::Dict(d) => {
                        let mut keys: Vec<(&u32, &Obj)> = self.dicts[d as usize].iter().collect();
                        keys.sort_by_key(|k| *k.0);
                        keys.into_iter().map(|(k, v)| vec![Obj::Name(*k, false), *v]).collect()
                    }
                    _ => return Err("`forall` needs a list".into()),
                };
                self.steps += all.len();
                for each in all {
                    each.into_iter().try_for_each(|v| self.push(v))?;
                    if !self.round(body, depth)? {
                        break;
                    }
                }
            }
            "exit" => return Err(Stop::Exit),
            "stop" => return Err(Stop::Stop),
            "quit" => return Err(Stop::Quit),
            "stopped" => {
                let body = self.pop()?;
                let stopped = match self.run_value(body, depth) {
                    Ok(()) => false,
                    Err(Stop::Stop) => true,
                    Err(e) => return Err(e),
                };
                self.push(Obj::Bool(stopped))?;
            }
            // Arithmetic and tests.
            "add" | "sub" | "mul" | "div" | "idiv" | "mod" | "atan" | "exp" => {
                let [a, b] = self.nums::<2>()?;
                let v = match op {
                    "add" => a + b,
                    "sub" => a - b,
                    "mul" => a * b,
                    "div" => a / b,
                    "idiv" => (a / b).trunc(),
                    "mod" => a % b,
                    "atan" => a.atan2(b).to_degrees().rem_euclid(360.0),
                    _ => a.powf(b),
                };
                if !v.is_finite() {
                    return Err("a calculation has no result".into());
                }
                self.push(Obj::Num(v))?;
            }
            "neg" | "abs" | "sqrt" | "sin" | "cos" | "ln" | "log" | "floor" | "ceiling" | "round" | "truncate" | "cvi" | "cvr" => {
                let a = self.num()?;
                let v = match op {
                    "neg" => -a,
                    "abs" => a.abs(),
                    "sqrt" => a.sqrt(),
                    "sin" => a.to_radians().sin(),
                    "cos" => a.to_radians().cos(),
                    "ln" => a.ln(),
                    "log" => a.log10(),
                    "floor" => a.floor(),
                    "ceiling" => a.ceil(),
                    "round" => (a + 0.5).floor(),
                    "truncate" | "cvi" => a.trunc(),
                    _ => a,
                };
                if !v.is_finite() {
                    return Err("a calculation has no result".into());
                }
                self.push(Obj::Num(v))?;
            }
            "eq" | "ne" => {
                let (b, a) = (self.pop()?, self.pop()?);
                self.push(Obj::Bool((a == b) == (op == "eq")))?;
            }
            "gt" | "ge" | "lt" | "le" => {
                let [a, b] = self.nums::<2>()?;
                let v = match op {
                    "gt" => a > b,
                    "ge" => a >= b,
                    "lt" => a < b,
                    _ => a <= b,
                };
                self.push(Obj::Bool(v))?;
            }
            "and" | "or" | "xor" => {
                let v = match (self.pop()?, self.pop()?) {
                    (Obj::Bool(b), Obj::Bool(a)) => Obj::Bool(match op {
                        "and" => a & b,
                        "or" => a | b,
                        _ => a ^ b,
                    }),
                    (Obj::Num(b), Obj::Num(a)) => Obj::Num(match op {
                        "and" => (a as i64 & b as i64) as f64,
                        "or" => (a as i64 | b as i64) as f64,
                        _ => (a as i64 ^ b as i64) as f64,
                    }),
                    _ => return Err("values of one kind are expected".into()),
                };
                self.push(v)?;
            }
            "not" => {
                let v = match self.pop()? {
                    Obj::Bool(a) => Obj::Bool(!a),
                    Obj::Num(a) => Obj::Num(!(a as i64) as f64),
                    _ => return Err("true or false is expected".into()),
                };
                self.push(v)?;
            }
            "bitshift" => {
                let [a, by] = self.nums::<2>()?;
                let (a, by) = (a as i64, by.clamp(-31.0, 31.0) as i64);
                self.push(Obj::Num(if by >= 0 { a.wrapping_shl(by as u32) } else { (a as u32 >> (-by)) as i64 } as f64))?;
            }
            "type" => {
                let t = match self.pop()? {
                    Obj::Num(v) if v.fract() == 0.0 => "integertype",
                    Obj::Num(_) => "realtype",
                    Obj::Bool(_) => "booleantype",
                    Obj::Name(..) => "nametype",
                    Obj::Str(_) => "stringtype",
                    Obj::Array(..) => "arraytype",
                    Obj::Dict(_) => "dicttype",
                    Obj::Op(_) => "operatortype",
                    Obj::Mark => "marktype",
                    Obj::Null => "nulltype",
                };
                let n = self.name(t);
                self.push(Obj::Name(n, true))?;
            }
            "cvx" | "cvlit" => {
                let exec = op == "cvx";
                let v = match self.pop()? {
                    Obj::Array(a, f, n, _) => Obj::Array(a, f, n, exec),
                    Obj::Name(n, _) => Obj::Name(n, exec),
                    v => v,
                };
                self.push(v)?;
            }
            "xcheck" => {
                let v = self.pop()?;
                self.push(Obj::Bool(matches!(v, Obj::Array(.., true) | Obj::Name(_, true) | Obj::Op(_))))?;
            }
            "cvn" => {
                let v = self.pop()?;
                let n = self.key(v)?;
                self.push(Obj::Name(n, false))?;
            }
            "cvs" => {
                self.pop()?;
                let text = match self.pop()? {
                    Obj::Num(v) => format!("{}", v),
                    Obj::Bool(v) => v.to_string(),
                    Obj::Name(n, _) => self.names[n as usize].clone(),
                    Obj::Str(s) => String::from_utf8_lossy(&self.strings[s as usize]).into_owned(),
                    _ => "--nostringval--".into(),
                };
                let s = self.string(text.into_bytes())?;
                self.push(s)?;
            }
            "readonly" | "executeonly" | "noaccess" | "flush" | "setflat" | "initclip" | "stack" | "pstack" => {}
            // Graphics state.
            "save" => {
                self.save()?;
                self.push(Obj::Null)?;
            }
            "restore" => {
                self.pop()?;
                self.restore();
            }
            "gsave" | "q" => self.save()?,
            "grestore" | "Q" => self.restore(),
            "grestoreall" => {
                while !self.saved.is_empty() {
                    self.restore();
                }
            }
            "initgraphics" => self.gs = Gs::new(ONE),
            "matrix" => {
                let a = self.array(ONE.iter().map(|v| Obj::Num(*v)).collect(), false)?;
                self.push(a)?;
            }
            "identmatrix" | "defaultmatrix" => {
                let o = self.pop()?;
                self.fill_matrix(o, ONE)?;
            }
            "currentmatrix" => {
                let o = self.pop()?;
                self.fill_matrix(o, self.gs.m)?;
            }
            "setmatrix" => self.gs.m = self.matrix_operand()?.1,
            "initmatrix" => self.gs.m = ONE,
            "translate" | "scale" | "rotate" => {
                let top = *self.stack.last().ok_or("a value is missing")?;
                let target = if matches!(top, Obj::Array(..)) { Some(self.pop()?) } else { None };
                let by = if op == "rotate" {
                    let (s, c) = self.num()?.to_radians().sin_cos();
                    [c, s, -s, c, 0.0, 0.0]
                } else {
                    let [x, y] = self.nums::<2>()?;
                    if op == "scale" {
                        [x, 0.0, 0.0, y, 0.0, 0.0]
                    } else {
                        [1.0, 0.0, 0.0, 1.0, x, y]
                    }
                };
                match target {
                    Some(t) => self.fill_matrix(t, by)?,
                    None => self.gs.m = concat(self.gs.m, by)?,
                }
            }
            "concat" => {
                let by = self.matrix_operand()?.1;
                self.gs.m = concat(self.gs.m, by)?;
            }
            "concatmatrix" => {
                let target = self.pop()?;
                let (b, a) = (self.matrix_operand()?.1, self.matrix_operand()?.1);
                let m = concat(b, a)?;
                self.fill_matrix(target, m)?;
            }
            "invertmatrix" => {
                let target = self.pop()?;
                let m = invert(self.matrix_operand()?.1).ok_or("a matrix cannot be inverted")?;
                self.fill_matrix(target, m)?;
            }
            "transform" | "dtransform" | "itransform" | "idtransform" => {
                let top = *self.stack.last().ok_or("a value is missing")?;
                let mut m = if matches!(top, Obj::Array(..)) { self.matrix_operand()?.1 } else { self.gs.m };
                if op.starts_with('i') {
                    m = invert(m).ok_or("a matrix cannot be inverted")?;
                }
                if op.contains("dt") {
                    (m[4], m[5]) = (0.0, 0.0);
                }
                let [x, y] = self.nums::<2>()?;
                let p = point(m, x, y)?;
                self.pushed(&[p.0, p.1])?;
            }
            // Paths.
            "newpath" => self.pen.clear(),
            "moveto" | "m" => {
                let [x, y] = self.nums::<2>()?;
                self.move_to(x, y)?;
            }
            "lineto" | "l" | "L" => {
                let [x, y] = self.nums::<2>()?;
                self.line_to(x, y)?;
            }
            "curveto" | "c" | "C" => {
                let v = self.nums::<6>()?;
                self.curve_to(v)?;
            }
            "v" | "V" => {
                let [a, b, x, y] = self.nums::<4>()?;
                let from = self.here()?;
                self.curve_to([from.0, from.1, a, b, x, y])?;
            }
            "y" | "Y" => {
                let [a, b, x, y] = self.nums::<4>()?;
                self.curve_to([a, b, x, y, x, y])?;
            }
            "rmoveto" | "rlineto" => {
                let [x, y] = self.nums::<2>()?;
                let h = self.here()?;
                if op == "rmoveto" {
                    self.move_to(h.0 + x, h.1 + y)?;
                } else {
                    self.line_to(h.0 + x, h.1 + y)?;
                }
            }
            "rcurveto" => {
                let mut v = self.nums::<6>()?;
                let h = self.here()?;
                v.iter_mut().enumerate().for_each(|(i, v)| *v += if i % 2 == 0 { h.0 } else { h.1 });
                self.curve_to(v)?;
            }
            "closepath" | "h" => self.pen.close(),
            "arc" | "arcn" => {
                let [x, y, r, a, b] = self.nums::<5>()?;
                self.arc(x, y, r, a, b, op == "arcn")?;
            }
            "currentpoint" => {
                let h = self.here()?;
                self.pushed(&[h.0, h.1])?;
            }
            // Painting.
            "fill" => self.paint(Some(false), false)?,
            "eofill" => self.paint(Some(true), false)?,
            "stroke" => self.paint(None, true)?,
            "clip" | "eoclip" => {
                // Looking at the path takes its length.
                self.steps += self.pen.subs.iter().map(|s| s.steps.len() + 1).sum::<usize>();
                self.page.clip(&self.pen);
            }
            "rectfill" | "rectstroke" | "rectclip" => {
                let [x, y, w, h] = self.nums::<4>()?;
                let mut pen = Pen { steps: self.pen.steps, ..Pen::default() };
                self.rectangle(&mut pen, x, y, w, h)?;
                self.pen.steps = pen.steps;
                if op == "rectclip" {
                    self.page.clip(&pen);
                    self.pen.clear();
                } else {
                    self.page.paint(&pen, &self.gs, (op == "rectfill").then_some(false), op == "rectstroke")?;
                }
            }
            // Illustrator's painting: small letters close the path first.
            "f" | "F" | "s" | "S" | "b" | "B" | "n" | "N" => {
                if matches!(op, "f" | "s" | "b" | "n") {
                    self.pen.close();
                }
                let (fill, stroke) = (matches!(op, "f" | "F" | "b" | "B"), matches!(op, "s" | "S" | "b" | "B"));
                self.paint_part(fill, stroke)?;
            }
            "H" | "W" => {}
            "D" => {
                self.num()?;
            }
            "*u" => self.compound += 1,
            "*U" => {
                self.compound = self.compound.saturating_sub(1);
                if let (0, Some((fill, stroke))) = (self.compound, self.held.1.take()) {
                    let held = std::mem::take(&mut self.held.0);
                    self.page.paint(&held, &self.gs, fill.then_some(true), stroke)?;
                }
            }
            "u" | "U" => {}
            "setlinewidth" | "w" => self.gs.width = self.num()?.abs(),
            "setlinecap" | "J" => {
                let v = self.num()?;
                self.gs.set_cap(v);
            }
            "setlinejoin" | "j" => {
                let v = self.num()?;
                self.gs.set_join(v);
            }
            "setmiterlimit" | "M" => self.gs.miter = self.num()?,
            "setdash" | "d" => {
                self.num()?;
                self.gs.dashed = matches!(self.pop()?, Obj::Array(_, _, n, _) if n > 0);
            }
            "setgray" => {
                let g = self.num()?;
                self.gs.ink = false;
                self.set_paint(Paint::gray(g));
            }
            "setrgbcolor" => {
                let [r, g, b] = self.nums::<3>()?;
                self.gs.ink = false;
                self.set_paint(Paint::rgb(r, g, b));
            }
            "sethsbcolor" => {
                let [h, s, v] = self.nums::<3>()?;
                let ch = |n: f64| v - v * s * (n + h * 6.0).rem_euclid(6.0).min(4.0 - (n + h * 6.0).rem_euclid(6.0)).clamp(0.0, 1.0);
                self.set_paint(Paint::rgb(ch(5.0), ch(3.0), ch(1.0)));
            }
            "setcmykcolor" => {
                let [c, m, y, k] = self.nums::<4>()?;
                self.gs.ink = false;
                self.set_paint(Paint::cmyk(c, m, y, k));
            }
            "setcolorspace" => {
                let space = self.pop()?;
                // A spot colour counts ink: full is 1, where full gray is white.
                let family = match space {
                    Obj::Array(a, from, len, _) if len > 0 => self.items(a, from, 1)[0],
                    other => other,
                };
                self.gs.ink = matches!(family, Obj::Name(n, _) if matches!(self.names[n as usize].as_str(), "Separation" | "DeviceN"));
                self.set_paint(Paint::black());
            }
            "setcolor" => {
                let mut v = Vec::new();
                while let Some(Obj::Num(n)) = self.stack.last().copied() {
                    if v.len() == 4 {
                        break;
                    }
                    self.stack.pop();
                    v.insert(0, n);
                }
                self.set_paint(match v[..] {
                    [t] if self.gs.ink => Paint::tint(t),
                    [g] => Paint::gray(g),
                    [r, g, b] => Paint::rgb(r, g, b),
                    [c, m, y, k] => Paint::cmyk(c, m, y, k),
                    _ => Paint::black(),
                });
            }
            // Illustrator colours: gray counts up to white, small letters fill.
            "g" | "G" => {
                let p = Paint::gray(self.num()?);
                if op == "g" {
                    self.gs.fill = p;
                } else {
                    self.gs.stroke = p;
                }
            }
            "k" | "K" => {
                let [c, m, y, k] = self.nums::<4>()?;
                if op == "k" {
                    self.gs.fill = Paint::cmyk(c, m, y, k);
                } else {
                    self.gs.stroke = Paint::cmyk(c, m, y, k);
                }
            }
            // Named colours: four parts of ink, a name and a tint.
            "x" | "X" => {
                let tint = self.num()?;
                self.pop()?;
                let [c, m, y, k] = self.nums::<4>()?;
                let p = Paint::cmyk(c * (1.0 - tint), m * (1.0 - tint), y * (1.0 - tint), k * (1.0 - tint));
                if op == "x" {
                    self.gs.fill = p;
                } else {
                    self.gs.stroke = p;
                }
            }
            "Xa" | "XA" => {
                let [r, g, b] = self.nums::<3>()?;
                if op == "Xa" {
                    self.gs.fill = Paint::rgb(r, g, b);
                } else {
                    self.gs.stroke = Paint::rgb(r, g, b);
                }
            }
            "setstrokeadjust" | "setoverprint" | "setsmoothness" | "setglobal" | "setpacking" | "setpagedevice" | "setuserparams" => {
                self.pop()?;
            }
            "currentglobal" | "currentpacking" => self.push(Obj::Bool(false))?,
            "currentpagedevice" => {
                let d = self.new_dict()?;
                self.push(Obj::Dict(d))?;
            }
            "currentlinewidth" => self.push(Obj::Num(self.gs.width))?,
            "setcachedevice" => {
                self.nums::<6>()?;
            }
            "showpage" => {}
            // Text is named, not drawn.
            "findfont" => {
                self.pop()?;
                let d = self.new_dict()?;
                self.push(Obj::Dict(d))?;
            }
            "scalefont" | "makefont" => {
                self.pop()?;
            }
            "setfont" | "=" | "==" | "print" => {
                self.pop()?;
            }
            "selectfont" | "definefont" => {
                self.pop()?;
                let v = self.pop()?;
                if op == "definefont" {
                    self.push(v)?;
                }
            }
            "show" | "glyphshow" | "ashow" | "widthshow" | "awidthshow" | "xshow" | "yshow" | "xyshow" | "kshow" | "charpath" => {
                let n = match op {
                    "ashow" => 3,
                    "widthshow" => 4,
                    "awidthshow" => 6,
                    "xshow" | "yshow" | "xyshow" | "kshow" | "charpath" => 2,
                    _ => 1,
                };
                for _ in 0..n {
                    self.pop()?;
                }
                self.page.notes.add("text, which is not read: turn it into outlines first");
            }
            "stringwidth" => {
                self.pop()?;
                self.pushed(&[0.0, 0.0])?;
            }
            "image" | "imagemask" | "colorimage" | "currentfile" | "filter" => return Err("the EPS file holds a picture or packed data, which is not read: remove pictures, or save the drawing as PDF".into()),
            "shfill" | "makepattern" | "setpattern" => return Err("the EPS file paints gradients or patterns, which are not read: save it as PDF".into()),
            other => return Err(Stop::Fail(format!("the PostScript operator `{}` is not read: save the drawing as PDF or SVG instead", other))),
        }
        Ok(())
    }

    /// The whole program.
    fn run(&mut self) -> Result<(), String> {
        loop {
            let done = match self.token(0) {
                Ok(None) => return Ok(()),
                Ok(Some(t)) => self.meet(t, 0),
                Err(e) => Err(e),
            };
            match done {
                Ok(()) => {}
                Err(Stop::Quit) => return Ok(()),
                Err(Stop::Fail(e)) => return Err(e),
                Err(Stop::Exit | Stop::Stop) => return Err("the PostScript code stops itself".into()),
            }
        }
    }
}

/// A decimal number, or one such as `16#FF`.
fn number(word: &str) -> Option<f64> {
    if let Some((base, digits)) = word.split_once('#') {
        let base = base.parse::<u32>().ok().filter(|b| (2..=36).contains(b))?;
        return u32::from_str_radix(digits, base).ok().map(|v| v as f64);
    }
    word.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')).then(|| word.parse::<f64>().ok().filter(|v| v.is_finite()))?
}

fn invert(m: M) -> Option<M> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

/// The PostScript of a file that may carry a preview picture beside it.
fn body(data: &[u8]) -> Result<&[u8], String> {
    if !data.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]) {
        return Ok(data);
    }
    let word = |i: usize| data.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let part = || data.get(word(4)?..word(4)?.checked_add(word(8)?)?);
    part().filter(|p| p.starts_with(b"%!")).ok_or_else(|| "this EPS file with a preview is damaged".into())
}

/// The box of the drawing, from the comments at either end.
fn bounding_box(data: &[u8]) -> Option<[f64; 4]> {
    let ends = [&data[..data.len().min(8192)], &data[data.len().saturating_sub(8192)..]];
    for key in ["%%HiResBoundingBox:", "%%BoundingBox:"] {
        for part in ends {
            let Some(i) = find(part, key.as_bytes()) else { continue };
            let line = part[i + key.len()..].split(|c| *c == b'\n' || *c == b'\r').next()?;
            let v: Vec<f64> = String::from_utf8_lossy(line).split_whitespace().filter_map(number).collect();
            if let [a, b, c, d] = v[..] {
                if c > a && d > b && [a, b, c, d].iter().all(|v| v.abs() < 1e7) {
                    return Some([a, b, c, d]);
                }
            }
        }
    }
    None
}

/// The shapes of an EPS or an old Illustrator file.
pub(super) fn read(data: &[u8]) -> Result<Page, String> {
    let data = body(data)?;
    let head = &data[..data.len().min(8192)];
    let area = bounding_box(data);
    // Ghostscript writes PDF inside PostScript, with a reader for it in front.
    if let Some(i) = find(data, b"%%EndProlog").filter(|_| find(head, b"/EPS2Write").is_some() || find(head, b"/DSC_OPDFREAD").is_some()) {
        let mut page = super::pdf_read::read(&data[i..], 1)?;
        page.area = area.or(page.area);
        return Ok(page);
    }
    // Illustrator's own procedures are large; its drawing uses a few short names.
    let illustrator = find(head, b"%%Creator: Adobe Illustrator").is_some();
    let from = if illustrator { find(data, b"%%EndSetup").or_else(|| find(data, b"%%EndProlog")) } else { None };
    let mut end = data.len();
    if illustrator {
        end = ["%%PageTrailer", "%%Trailer"].iter().filter_map(|k| find(data, k.as_bytes())).min().unwrap_or(end);
    }
    let start = from.unwrap_or(0).min(end);
    let mut m = Machine::new(&data[start..end], illustrator);
    m.page.area = area;
    m.run()?;
    Ok(m.page)
}
