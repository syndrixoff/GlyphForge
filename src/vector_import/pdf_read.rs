//! The part of PDF that draws: objects, packed streams, pages, forms and path operators.
//! Objects are found by their headers, so damaged cross-reference tables do not matter.

use super::{concat, point, Gs, Page, Paint, Pen};
use crate::svg_import::{Step, M, ONE};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

/// Values inside values.
const DEEPEST: usize = 48;
/// Forms inside forms.
const MOST_NESTED: usize = 16;
const MOST_OBJECTS: usize = 200_000;
/// Unpacked bytes of all streams that are read.
const MOST_UNPACKED: usize = 64 << 20;
const MOST_OPERATORS: usize = 2_000_000;
/// Bytes taken in and given out by unpacking, counted each time a stream is used.
const MOST_READ: usize = 128 << 20;
const MOST_FORMS: usize = 20_000;
const MOST_VALUES: usize = 4_000_000;

#[derive(Debug, Clone)]
pub(super) enum Obj {
    Null,
    Num(f64),
    Name(String),
    Array(Vec<Obj>),
    Dict(BTreeMap<String, Obj>),
    Ref(u32),
    /// A keyword: an operator of a content stream.
    Word(String),
}

struct Lex<'a> {
    b: &'a [u8],
    i: usize,
    /// Values read, which bounds the memory they take.
    made: usize,
}

fn space(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}

fn delimiter(c: u8) -> bool {
    space(c) || matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

impl Lex<'_> {
    fn gap(&mut self) {
        while let Some(&c) = self.b.get(self.i) {
            if space(c) {
                self.i += 1;
            } else if c == b'%' {
                while self.b.get(self.i).is_some_and(|c| *c != b'\n' && *c != b'\r') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }

    fn word(&mut self) -> String {
        let from = self.i;
        while self.b.get(self.i).is_some_and(|c| !delimiter(*c)) {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.b[from..self.i]).into_owned()
    }

    /// Pass over `(text)`; strings are not needed.
    fn string(&mut self) {
        let mut depth = 0usize;
        while let Some(&c) = self.b.get(self.i) {
            self.i += 1;
            match c {
                b'\\' => self.i += 1,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// The next value; `None` at the end. With `refs`, `12 0 R` is one value.
    fn value(&mut self, depth: usize, refs: bool) -> Result<Option<Obj>, String> {
        self.gap();
        let Some(&c) = self.b.get(self.i) else { return Ok(None) };
        self.made += 1;
        if self.made > MOST_VALUES {
            return Err("the file has too many values".into());
        }
        if depth > DEEPEST {
            return Err("the file nests values too deeply".into());
        }
        Ok(Some(match c {
            b'(' => {
                self.string();
                Obj::Null
            }
            b'<' if self.b.get(self.i + 1) == Some(&b'<') => {
                self.i += 2;
                let mut all = BTreeMap::new();
                loop {
                    self.gap();
                    if self.b[self.i.min(self.b.len())..].starts_with(b">>") {
                        self.i += 2;
                        break;
                    }
                    let Some(key) = self.value(depth + 1, refs)? else { break };
                    let Obj::Name(key) = key else { continue };
                    let Some(v) = self.value(depth + 1, refs)? else { break };
                    all.insert(key, v);
                }
                Obj::Dict(all)
            }
            b'<' => {
                while self.b.get(self.i).is_some_and(|c| *c != b'>') {
                    self.i += 1;
                }
                self.i += 1;
                Obj::Null
            }
            b'[' => {
                self.i += 1;
                let mut all = Vec::new();
                loop {
                    self.gap();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        break;
                    }
                    let Some(v) = self.value(depth + 1, refs)? else { break };
                    all.push(v);
                }
                Obj::Array(all)
            }
            b'/' => {
                self.i += 1;
                Obj::Name(self.word())
            }
            b')' | b'>' | b']' | b'{' | b'}' => {
                self.i += 1;
                Obj::Null
            }
            _ => {
                let w = self.word();
                match w.parse::<f64>() {
                    Ok(n) => {
                        let back = self.i;
                        if refs && n >= 0.0 && n.fract() == 0.0 {
                            self.gap();
                            if self.word().parse::<u32>().is_ok() {
                                self.gap();
                                if self.word() == "R" {
                                    return Ok(Some(Obj::Ref(n as u32)));
                                }
                            }
                            self.i = back;
                        }
                        Obj::Num(n)
                    }
                    Err(_) => Obj::Word(w),
                }
            }
        }))
    }
}

struct Stored {
    value: Obj,
    /// Place of the packed bytes of a stream.
    stream: Option<(usize, usize)>,
    /// Place in the file, which says what is newer.
    at: usize,
}

struct Doc<'a> {
    data: &'a [u8],
    objects: BTreeMap<u32, Stored>,
    trailer: BTreeMap<String, Obj>,
    unpacked: Cell<usize>,
    read: Cell<usize>,
}

fn find(data: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    data.get(from..)?.windows(what.len()).position(|w| w == what).map(|i| from + i)
}

impl<'a> Doc<'a> {
    fn open(data: &'a [u8]) -> Result<Doc<'a>, String> {
        let mut doc = Doc { data, objects: BTreeMap::new(), trailer: BTreeMap::new(), unpacked: Cell::new(0), read: Cell::new(0) };
        let mut lex = Lex { b: data, i: 0, made: 0 };
        // The last two numbers, which head an object.
        let mut last: [Option<f64>; 2] = [None; 2];
        loop {
            lex.gap();
            let Some(&c) = data.get(lex.i) else { break };
            if delimiter(c) {
                if c == b'(' {
                    lex.string();
                } else {
                    lex.i += 1;
                }
                last = [None; 2];
                continue;
            }
            let word = lex.word();
            if word == "obj" {
                if let [Some(number), Some(_)] = last {
                    let place = lex.i;
                    let value = lex.value(0, true)?.unwrap_or(Obj::Null);
                    let mut stream = None;
                    lex.gap();
                    if data[lex.i.min(data.len())..].starts_with(b"stream") {
                        let mut from = lex.i + 6;
                        from += usize::from(data.get(from) == Some(&b'\r'));
                        from += usize::from(data.get(from) == Some(&b'\n'));
                        let stated = match &value {
                            Obj::Dict(d) => match d.get("Length") {
                                Some(Obj::Num(n)) if *n >= 0.0 => Some(*n as usize),
                                _ => None,
                            },
                            _ => None,
                        };
                        let fits = |n: &usize| {
                            let mut after = Lex { b: data, i: from.saturating_add(*n).min(data.len()), made: 0 };
                            after.gap();
                            data[after.i..].starts_with(b"endstream")
                        };
                        let end = match stated.filter(fits) {
                            Some(n) => from + n,
                            None => {
                                let Some(e) = find(data, from, b"endstream") else { return Err("a stream in the file has no end: it is cut off or damaged".into()) };
                                e - usize::from(data.get(e.wrapping_sub(1)) == Some(&b'\n'))
                            }
                        };
                        stream = Some((from.min(end), end));
                        lex.i = end;
                    }
                    if doc.objects.len() >= MOST_OBJECTS {
                        return Err("the file has too many objects".into());
                    }
                    // Cross-reference streams hold what a trailer would.
                    if let Obj::Dict(d) = &value {
                        if matches!(d.get("Type"), Some(Obj::Name(t)) if t == "XRef") {
                            doc.trailer.extend(d.clone());
                        }
                    }
                    if number >= 0.0 {
                        doc.objects.insert(number as u32, Stored { value, stream, at: place });
                    }
                }
                last = [None; 2];
                continue;
            }
            if word == "trailer" {
                if let Some(Obj::Dict(d)) = lex.value(0, true)? {
                    doc.trailer.extend(d);
                }
            }
            last = [last[1], word.parse().ok()];
        }
        if doc.trailer.contains_key("Encrypt") {
            return Err("this PDF is encrypted: save it again without a password or restrictions".into());
        }
        doc.open_object_streams()?;
        Ok(doc)
    }

    /// Objects packed together into streams (PDF 1.5 and later).
    fn open_object_streams(&mut self) -> Result<(), String> {
        let packed: Vec<u32> = self.objects.iter().filter(|(_, o)| o.stream.is_some() && self.type_of(&o.value) == Some("ObjStm")).map(|o| *o.0).collect();
        // One budget for all of them: many entries may name the same large value.
        let mut made = 0;
        for number in packed {
            let at_file = self.objects.get(&number).map_or(0, |o| o.at);
            let number_of = |key: &str| self.num(self.dict(&Obj::Ref(number)).and_then(|d| d.get(key))).unwrap_or(0.0) as usize;
            let (count, first) = (number_of("N"), number_of("First"));
            let data = self.stream(number)?;
            let mut head = Lex { b: &data, i: 0, made };
            let mut list = Vec::new();
            for _ in 0..count.min(MOST_OBJECTS) {
                let (Some(Obj::Num(n)), Some(Obj::Num(at))) = (head.value(0, false)?, head.value(0, false)?) else { break };
                list.push((n as u32, at as usize));
            }
            made = head.made;
            for (n, at) in list {
                if self.objects.len() >= MOST_OBJECTS {
                    return Err("the file has too many objects".into());
                }
                let mut lex = Lex { b: &data, i: first.saturating_add(at).min(data.len()), made };
                let value = lex.value(0, true)?;
                made = lex.made;
                // A later update of the file wins, packed or not.
                if let Some(value) = value.filter(|_| self.objects.get(&n).is_none_or(|o| o.at < at_file)) {
                    self.objects.insert(n, Stored { value, stream: None, at: at_file });
                }
            }
        }
        Ok(())
    }

    /// Follow a reference.
    fn get<'b>(&'b self, mut o: &'b Obj) -> &'b Obj {
        for _ in 0..8 {
            let Obj::Ref(n) = o else { return o };
            o = self.objects.get(n).map_or(&Obj::Null, |s| &s.value);
        }
        &Obj::Null
    }

    fn dict<'b>(&'b self, o: &'b Obj) -> Option<&'b BTreeMap<String, Obj>> {
        match self.get(o) {
            Obj::Dict(d) => Some(d),
            _ => None,
        }
    }

    fn num(&self, o: Option<&Obj>) -> Option<f64> {
        match self.get(o?) {
            Obj::Num(n) => Some(*n),
            _ => None,
        }
    }

    fn name<'b>(&'b self, o: Option<&'b Obj>) -> Option<&'b str> {
        match self.get(o?) {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }

    fn numbers(&self, o: Option<&Obj>) -> Vec<f64> {
        match o.map(|o| self.get(o)) {
            Some(Obj::Array(a)) => a.iter().filter_map(|v| self.num(Some(v))).collect(),
            _ => Vec::new(),
        }
    }

    fn type_of<'b>(&'b self, o: &'b Obj) -> Option<&'b str> {
        self.name(self.dict(o)?.get("Type"))
    }

    /// The bytes of a stream, unpacked.
    fn stream(&self, number: u32) -> Result<Vec<u8>, String> {
        let Some(Stored { value, stream: Some((from, to)), .. }) = self.objects.get(&number) else { return Ok(Vec::new()) };
        let Some(dict) = self.dict(value) else { return Ok(self.data[*from..*to].to_vec()) };
        // A file can use one stream again and again: what goes in counts too.
        let spend = |n: usize| {
            self.read.set(self.read.get() + n);
            if self.read.get() > MOST_READ {
                Err("the page unpacks the same data too often".to_string())
            } else {
                Ok(())
            }
        };
        spend(*to - *from)?;
        if matches!(dict.get("Filter").map(|f| self.get(f)), Some(Obj::Array(a)) if a.len() > 4) {
            return Err("a stream is packed too many times".into());
        }
        let filters: Vec<String> = match dict.get("Filter").map(|f| self.get(f)) {
            Some(Obj::Name(n)) => vec![n.clone()],
            Some(Obj::Array(a)) => a.iter().filter_map(|f| self.name(Some(f)).map(String::from)).collect(),
            _ => Vec::new(),
        };
        let predicted = match dict.get("DecodeParms").map(|p| self.get(p)) {
            Some(Obj::Array(a)) => a.iter().take(4).any(|p| self.dict(p).and_then(|d| self.num(d.get("Predictor"))).is_some_and(|v| v > 1.0)),
            Some(p) => self.dict(p).and_then(|d| self.num(d.get("Predictor"))).is_some_and(|v| v > 1.0),
            None => false,
        };
        if predicted {
            return Err("a stream uses a predictor, which is not read".into());
        }
        let too_big = || "the unpacked file is larger than 64 MB".to_string();
        let mut data = self.data[*from..*to].to_vec();
        for f in filters {
            let left = MOST_UNPACKED - self.unpacked.get();
            data = match f.as_str() {
                "FlateDecode" | "Fl" => {
                    let body = if data.len() > 2 && data[0] & 0x0F == 8 && u16::from_be_bytes([data[0], data[1]]) % 31 == 0 { &data[2..] } else { &data[..] };
                    crate::trace::inflate(body, left).ok_or("a packed stream is damaged or too large")?
                }
                "ASCII85Decode" | "A85" => ascii85(&data, left).ok_or("an ASCII85 stream is damaged or too large")?,
                "ASCIIHexDecode" | "AHx" => {
                    let digits: Vec<u8> = data.iter().take_while(|c| **c != b'>').filter_map(|c| (*c as char).to_digit(16).map(|d| d as u8)).collect();
                    digits.chunks(2).map(|c| c[0] * 16 + c.get(1).copied().unwrap_or(0)).collect()
                }
                other => return Err(format!("the stream filter {} is not read: save the file again with the usual compression", other)),
            };
            if data.len() > left {
                return Err(too_big());
            }
        }
        spend(data.len())?;
        self.unpacked.set(self.unpacked.get() + data.len());
        if self.unpacked.get() > MOST_UNPACKED {
            return Err(too_big());
        }
        Ok(data)
    }

    /// Page `wanted`, counted from 1, with what it inherits.
    fn page<'b>(&'b self, wanted: usize) -> Result<BTreeMap<&'static str, &'b Obj>, String> {
        const INHERITED: [&str; 4] = ["Resources", "MediaBox", "CropBox", "Rotate"];
        let too_many = || "the file has too many pages".to_string();
        let take = |d: &'b BTreeMap<String, Obj>, own: &mut BTreeMap<&'static str, &'b Obj>, keys: &[&'static str]| {
            own.extend(keys.iter().filter_map(|k| Some((*k, d.get(*k)?))));
        };
        let root = self.trailer.get("Root").and_then(|r| self.dict(r)).or_else(|| self.objects.values().filter(|o| self.type_of(&o.value) == Some("Catalog")).find_map(|o| self.dict(&o.value)));
        let (mut found, mut count) = (None, 0);
        let mut seen = BTreeSet::new();
        let mut visit = |d, inherited| {
            let mut own: BTreeMap<&'static str, &'b Obj> = inherited;
            take(d, &mut own, &INHERITED);
            take(d, &mut own, &["Contents"]);
            count += 1;
            if count == wanted {
                found = Some(own);
            }
        };
        if let Some(top) = root.and_then(|r| r.get("Pages")) {
            let mut todo = vec![(top, BTreeMap::new())];
            let mut visited = 0;
            while let Some((node, inherited)) = todo.pop() {
                if let Obj::Ref(n) = node {
                    if !seen.insert(*n) {
                        continue;
                    }
                }
                let Some(d) = self.dict(node) else { continue };
                visited += 1;
                match d.get("Kids").map(|k| self.get(k)) {
                    Some(Obj::Array(kids)) => {
                        if visited + todo.len() + kids.len() > 20_000 {
                            return Err(too_many());
                        }
                        let mut own = inherited;
                        take(d, &mut own, &INHERITED);
                        todo.extend(kids.iter().rev().map(|k| (k, own.clone())));
                    }
                    _ => visit(d, inherited),
                }
            }
        } else {
            // PostScript files made from PDF have pages without a catalogue.
            for d in self.objects.values().filter(|o| self.type_of(&o.value) == Some("Page")).filter_map(|o| self.dict(&o.value)) {
                visit(d, BTreeMap::new());
            }
        }
        if count == 0 {
            return Err("no page found: this is not a PDF, or it is damaged".into());
        }
        found.ok_or_else(|| format!("there is no page {}: the file has {}", wanted, count))
    }

    /// Layers switched off in the drawing program are part of the page all the same.
    fn hidden_layers(&self) -> bool {
        let off = || {
            let root = self.dict(self.trailer.get("Root")?)?;
            let d = self.dict(self.dict(root.get("OCProperties")?)?.get("D")?)?;
            Some(matches!(self.get(d.get("OFF")?), Obj::Array(a) if !a.is_empty()))
        };
        off().unwrap_or(false)
    }
}

fn ascii85(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut group, mut n) = (0u64, 0);
    let data = data.strip_prefix(b"<~").unwrap_or(data);
    for &c in data {
        match c {
            b'~' => break,
            b'z' if n == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group = group * 85 + (c - b'!') as u64;
                n += 1;
                if n == 5 {
                    out.extend(u32::try_from(group).ok()?.to_be_bytes());
                    (group, n) = (0, 0);
                }
            }
            c if space(c) => {}
            _ => return None,
        }
        if out.len() > limit {
            return None;
        }
    }
    if n == 1 {
        return None;
    }
    if n > 0 {
        for _ in n..5 {
            group = group * 85 + 84;
        }
        out.extend_from_slice(&u32::try_from(group).ok()?.to_be_bytes()[..n - 1]);
    }
    Some(out)
}

/// What the numbers of `sc` mean.
#[derive(Clone, Copy, PartialEq)]
enum Space {
    Gray,
    Rgb,
    Cmyk,
    Tint,
    Lab,
    Other,
}

#[derive(Clone)]
struct State {
    gs: Gs,
    fill: Space,
    stroke: Space,
}

struct Run<'d> {
    doc: &'d Doc<'d>,
    page: Page,
    pen: Pen,
    operators: usize,
    forms: usize,
}

fn paint(space: Space, v: &[f64]) -> Paint {
    match (space, v) {
        (Space::Lab, [l, ..]) => Paint::gray(l / 100.0),
        (Space::Tint, [t, ..]) => Paint::tint(*t),
        (Space::Gray, [g, ..]) => Paint::gray(*g),
        (_, [r, g, b]) => Paint::rgb(*r, *g, *b),
        (_, [c, m, y, k]) => Paint::cmyk(*c, *m, *y, *k),
        _ => Paint::black(),
    }
}

impl<'d> Run<'d> {
    fn resource(&self, resources: &'d Obj, kind: &str, name: &str) -> Option<&'d Obj> {
        let doc = self.doc;
        doc.dict(doc.dict(resources)?.get(kind)?)?.get(name)
    }

    fn space(&self, resources: &'d Obj, name: &str) -> Space {
        let of = |name: &str| match name {
            "DeviceGray" | "CalGray" | "G" => Space::Gray,
            "DeviceRGB" | "CalRGB" | "RGB" => Space::Rgb,
            "DeviceCMYK" | "CMYK" => Space::Cmyk,
            _ => Space::Other,
        };
        let Some(made) = self.resource(resources, "ColorSpace", name) else { return of(name) };
        match self.doc.get(made) {
            Obj::Name(n) => of(n),
            Obj::Array(a) => match self.doc.name(a.first()) {
                Some("ICCBased") => match a.get(1).and_then(|s| self.doc.dict(s)).and_then(|d| self.doc.num(d.get("N"))) {
                    Some(n) if n == 1.0 => Space::Gray,
                    Some(n) if n == 3.0 => Space::Rgb,
                    Some(n) if n == 4.0 => Space::Cmyk,
                    _ => Space::Other,
                },
                Some("Separation") => Space::Tint,
                Some("Lab") => Space::Lab,
                Some(n) => of(n),
                None => Space::Other,
            },
            _ => Space::Other,
        }
    }

    /// Draw a content stream. `base` takes its units to the page.
    fn content(&mut self, data: &[u8], resources: &'d Obj, start: State, depth: usize) -> Result<(), String> {
        let mut lex = Lex { b: data, i: 0, made: 0 };
        let mut now = start;
        let mut saved: Vec<State> = Vec::new();
        let mut args: Vec<Obj> = Vec::new();
        let mut clip = false;
        while let Some(v) = lex.value(0, false)? {
            let Obj::Word(op) = v else {
                if args.len() >= 64 {
                    args.remove(0);
                }
                args.push(v);
                continue;
            };
            self.operators += 1;
            if self.operators > MOST_OPERATORS {
                return Err("the page draws too much".into());
            }
            let v: Vec<f64> = args.iter().filter_map(|a| if let Obj::Num(n) = a { Some(*n) } else { None }).collect();
            let last = |n: usize| v.len().checked_sub(n).map(|i| &v[i..]).ok_or_else(|| format!("the operator `{}` has too few numbers", op));
            let name = args.iter().rev().find_map(|a| if let Obj::Name(n) = a { Some(n.as_str()) } else { None });
            let m = now.gs.m;
            match op.as_str() {
                "q" => {
                    if saved.len() >= 256 {
                        return Err("the page saves its state too many times".into());
                    }
                    saved.push(now.clone());
                }
                "Q" => now = saved.pop().unwrap_or(now),
                "cm" => {
                    let a = last(6)?;
                    now.gs.m = concat(m, [a[0], a[1], a[2], a[3], a[4], a[5]])?;
                }
                "w" => now.gs.width = last(1)?[0].abs(),
                "J" => now.gs.set_cap(last(1)?[0]),
                "j" => now.gs.set_join(last(1)?[0]),
                "M" => now.gs.miter = last(1)?[0],
                "d" => now.gs.dashed = args.iter().any(|a| matches!(a, Obj::Array(d) if !d.is_empty())),
                "gs" => {
                    if let Some(d) = name.and_then(|n| self.resource(resources, "ExtGState", n)) {
                        let none = BTreeMap::new();
                        let d = self.doc.dict(d).unwrap_or(&none);
                        now.gs.alpha = [self.doc.num(d.get("ca")).unwrap_or(now.gs.alpha[0]), self.doc.num(d.get("CA")).unwrap_or(now.gs.alpha[1])];
                        if d.get("SMask").is_some_and(|s| self.doc.name(Some(s)) != Some("None")) {
                            self.page.notes.add("soft masks, which were not applied");
                        }
                    }
                }
                "m" => {
                    let a = last(2)?;
                    self.pen.move_to(point(m, a[0], a[1])?)?;
                }
                "l" => {
                    let a = last(2)?;
                    self.pen.step(Step::Line(point(m, a[0], a[1])?))?;
                }
                "c" => {
                    let a = last(6)?;
                    self.pen.step(Step::Cubic(point(m, a[0], a[1])?, point(m, a[2], a[3])?, point(m, a[4], a[5])?))?;
                }
                "v" | "y" => {
                    let a = last(4)?;
                    let (one, end) = (point(m, a[0], a[1])?, point(m, a[2], a[3])?);
                    let from = self.pen.cur.ok_or("the file draws a curve without a starting point")?;
                    self.pen.step(if op == "v" { Step::Cubic(from, one, end) } else { Step::Cubic(one, end, end) })?;
                }
                "h" => self.pen.close(),
                "re" => {
                    let a = last(4)?;
                    let (x, y, w, h) = (a[0], a[1], a[2], a[3]);
                    self.pen.move_to(point(m, x, y)?)?;
                    for p in [(x + w, y), (x + w, y + h), (x, y + h)] {
                        self.pen.step(Step::Line(point(m, p.0, p.1)?))?;
                    }
                    self.pen.close();
                }
                "f" | "F" | "f*" | "S" | "s" | "B" | "B*" | "b" | "b*" | "n" => {
                    if matches!(op.as_str(), "s" | "b" | "b*") {
                        self.pen.close();
                    }
                    let fill = match op.as_str() {
                        "f" | "F" | "B" | "b" => Some(false),
                        "f*" | "B*" | "b*" => Some(true),
                        _ => None,
                    };
                    if clip {
                        self.page.clip(&self.pen);
                        clip = false;
                    }
                    self.page.paint(&self.pen, &now.gs, fill, matches!(op.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*"))?;
                    self.pen.clear();
                }
                "W" | "W*" => clip = true,
                "g" | "rg" | "k" | "G" | "RG" | "K" => {
                    let space = match op.to_ascii_lowercase().as_str() {
                        "g" => Space::Gray,
                        "rg" => Space::Rgb,
                        _ => Space::Cmyk,
                    };
                    let p = paint(space, &v);
                    if op.starts_with(|c: char| c.is_lowercase()) {
                        (now.fill, now.gs.fill) = (space, p);
                    } else {
                        (now.stroke, now.gs.stroke) = (space, p);
                    }
                }
                "cs" | "CS" => {
                    let space = name.map_or(Space::Other, |n| self.space(resources, n));
                    let start = if space == Space::Tint { Paint::tint(1.0) } else { Paint::black() };
                    if op == "cs" {
                        (now.fill, now.gs.fill) = (space, start);
                    } else {
                        (now.stroke, now.gs.stroke) = (space, start);
                    }
                }
                "sc" | "scn" | "SC" | "SCN" => {
                    let fill = op.starts_with('s');
                    let space = if fill { now.fill } else { now.stroke };
                    // A pattern is named, not numbered.
                    let p = if matches!(args.last(), Some(Obj::Name(_))) {
                        self.page.notes.add("patterns, which became solid");
                        Paint::black()
                    } else {
                        paint(space, &v)
                    };
                    if fill {
                        now.gs.fill = p;
                    } else {
                        now.gs.stroke = p;
                    }
                }
                "sh" => self.page.notes.add("gradients"),
                "Tj" | "TJ" | "'" | "\"" => self.page.notes.add("text, which is not read: turn it into outlines first"),
                "BI" => {
                    self.page.notes.add("pictures");
                    // Pass over the bytes of the picture.
                    let mut at = find(data, lex.i, b"ID").map_or(data.len(), |i| i + 3);
                    loop {
                        let Some(e) = find(data, at, b"EI") else {
                            at = data.len();
                            break;
                        };
                        at = e + 2;
                        if data.get(e.wrapping_sub(1)).is_some_and(|c| space(*c)) && data.get(at).is_none_or(|c| space(*c)) {
                            break;
                        }
                    }
                    lex.i = at;
                }
                "Do" => {
                    if let Some(Obj::Ref(n)) = name.and_then(|n| self.resource(resources, "XObject", n)) {
                        self.form(*n, resources, &now, depth)?;
                    }
                }
                _ => {}
            }
            args.clear();
        }
        Ok(())
    }

    fn form(&mut self, number: u32, outer: &'d Obj, state: &State, depth: usize) -> Result<(), String> {
        let doc = self.doc;
        let Some(dict) = doc.objects.get(&number).and_then(|o| doc.dict(&o.value)) else { return Ok(()) };
        if self.doc.name(dict.get("Subtype")) != Some("Form") {
            self.page.notes.add("pictures");
            return Ok(());
        }
        if depth >= MOST_NESTED {
            return Err("the page nests forms too deeply".into());
        }
        self.forms += 1;
        if self.forms > MOST_FORMS {
            return Err("the page draws forms too many times".into());
        }
        let mut inner = state.clone();
        if matches!(dict.get("Matrix").map(|m| doc.get(m)), Some(Obj::Array(a)) if a.len() == 6) {
            if let [a, b, c, d, e, f] = doc.numbers(dict.get("Matrix"))[..] {
                inner.gs.m = concat(inner.gs.m, [a, b, c, d, e, f])?;
            }
        }
        let resources = dict.get("Resources").unwrap_or(outer);
        let data = self.doc.stream(number)?;
        // A form leaves the path of its caller alone.
        let pen = std::mem::take(&mut self.pen);
        self.pen.steps = pen.steps;
        let done = self.content(&data, resources, inner, depth + 1);
        let steps = self.pen.steps;
        self.pen = pen;
        self.pen.steps = steps;
        done
    }
}

/// The shapes of page `wanted`, counted from 1.
pub(super) fn read(data: &[u8], wanted: usize) -> Result<Page, String> {
    let doc = Doc::open(data)?;
    let page = doc.page(wanted)?;
    let number = |k: &str| page.get(k).copied();
    let area = {
        let b = number("CropBox").or_else(|| number("MediaBox"));
        let b = b.filter(|b| matches!(doc.get(b), Obj::Array(a) if a.len() == 4));
        match doc.numbers(b)[..] {
            [a, b, c, d] if (c - a).abs() > 0.0 && (d - b).abs() > 0.0 && [a, b, c, d].iter().all(|v| v.abs() < 1e7) => Some([a.min(c), b.min(d), a.max(c), b.max(d)]),
            _ => None,
        }
    };
    // A page can ask to be shown turned, clockwise.
    let turned = doc.num(number("Rotate")).unwrap_or(0.0).rem_euclid(360.0);
    let m: M = match turned as u32 {
        90 => [0.0, -1.0, 1.0, 0.0, 0.0, 0.0],
        180 => [-1.0, 0.0, 0.0, -1.0, 0.0, 0.0],
        270 => [0.0, 1.0, -1.0, 0.0, 0.0, 0.0],
        _ => ONE,
    };
    let area = area.map(|a| {
        let (p, q) = (crate::svg_import::at(m, (a[0], a[1])), crate::svg_import::at(m, (a[2], a[3])));
        [p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)]
    });
    let parts = |a: &[Obj]| -> Result<Vec<u32>, String> {
        if a.len() > 10_000 {
            return Err("the page is in too many parts".into());
        }
        Ok(a.iter().filter_map(|r| if let Obj::Ref(n) = r { Some(*n) } else { None }).collect())
    };
    let contents: Vec<u32> = match number("Contents") {
        Some(Obj::Ref(n)) => match doc.objects.get(n) {
            Some(Stored { value: Obj::Array(a), .. }) => parts(a)?,
            _ => vec![*n],
        },
        Some(Obj::Array(a)) => parts(a)?,
        _ => Vec::new(),
    };
    let resources = number("Resources").unwrap_or(&Obj::Null);
    let mut run = Run { doc: &doc, page: Page { area, ..Page::default() }, pen: Pen::default(), operators: 0, forms: 0 };
    if doc.hidden_layers() {
        run.page.notes.add("layers switched off in the drawing program, which came in too");
    }
    let mut all = Vec::new();
    for n in contents {
        all.extend(doc.stream(n)?);
        all.push(b'\n');
    }
    let start = State { gs: Gs::new(m), fill: Space::Gray, stroke: Space::Gray };
    run.content(&all, resources, start, 0)?;
    if run.page.shapes.is_empty() && data.windows(14).any(|w| w == b"/AIPrivateData") {
        return Err("this .ai file holds no drawing for other programs: save it again with \"Create PDF Compatible File\"".into());
    }
    Ok(run.page)
}
