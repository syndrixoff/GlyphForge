//! Live links: metrics formulas such as `=n+10`, and recipes such as `A+acutecomb` a glyph is
//! rebuilt from. [`Watch`] is taken before an edit and brings the followers up to date after it.
//! A link that was already out of date, as in some imported files, is left until it is asked for.

use crate::model::{Element, FontProject, GlyphLayer, Pt};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Formulas of the left side, the right side and the width.
pub type Keys = [Option<String>; 3];

pub const SIDES: [&str; 3] = ["left", "right", "width"];
const SAID: [&str; 3] = ["left side", "right side", "width"];
/// The node of a glyph's parts, after its three sides.
const PARTS: usize = 3;

/// What a glyph takes from others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Links {
    pub keys: Keys,
    /// Formulas of single masters, used instead of those above.
    pub own: BTreeMap<String, Keys>,
    /// Base and marks the glyph is built from, as `A+acutecomb`.
    pub recipe: Option<String>,
}

impl Links {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn has_metrics(&self) -> bool {
        self.texts().next().is_some()
    }

    /// The formula of a side in a master.
    pub fn key(&self, side: usize, master: &str) -> Option<&str> {
        self.own.get(master).and_then(|k| k[side].as_deref()).or(self.keys[side].as_deref())
    }

    /// Side and text of every formula.
    fn texts(&self) -> impl Iterator<Item = (usize, &String)> {
        std::iter::once(&self.keys).chain(self.own.values()).flat_map(|k| k.iter().enumerate()).filter_map(|(i, t)| Some((i, t.as_ref()?)))
    }

    fn texts_mut(&mut self) -> impl Iterator<Item = &mut String> {
        std::iter::once(&mut self.keys).chain(self.own.values_mut()).flatten().flatten()
    }

    /// One line per link: what, master (empty for all) and text, with tabs between.
    pub fn to_text(&self) -> String {
        let mut out = Vec::new();
        for (master, keys) in std::iter::once(("", &self.keys)).chain(self.own.iter().map(|(m, k)| (m.as_str(), k))) {
            out.extend(keys.iter().enumerate().filter_map(|(i, t)| Some(format!("{}\t{}\t{}", SIDES[i], master, t.as_ref()?))));
        }
        out.extend(self.recipe.iter().map(|r| format!("recipe\t\t{}", r)));
        out.join("\n")
    }

    pub fn from_text(text: &str) -> Self {
        let mut out = Self::default();
        for line in text.lines() {
            let mut cells = line.splitn(3, '\t');
            let (Some(what), Some(master), Some(value)) = (cells.next(), cells.next(), cells.next()) else { continue };
            match SIDES.iter().position(|s| *s == what) {
                Some(i) => out.set(i, master, Some(value.to_string())),
                None if what == "recipe" => out.recipe = Some(value.to_string()),
                None => {}
            }
        }
        out
    }

    /// Set or remove a formula, in one master or (with an empty name) in all.
    pub fn set(&mut self, side: usize, master: &str, text: Option<String>) {
        if master.is_empty() {
            self.keys[side] = text;
        } else {
            self.own.entry(master.to_string()).or_default()[side] = text;
            self.own.retain(|_, k| k.iter().any(Option::is_some));
        }
    }
}

// ---- Formulas ------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Num(f32, Range<usize>),
    /// A side of a glyph (or of this one), perhaps the opposite one, perhaps measured at a height.
    Side { glyph: Option<(String, Range<usize>)>, other: bool, at: Option<(f32, Range<usize>)> },
    Neg(Box<Expr>),
    Op(char, Box<Expr>, Box<Expr>),
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    has: &'a dyn Fn(&str) -> bool,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start().len();
        self.text[self.at..].chars().next()
    }

    fn take(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(c);
        self.at += if hit { c.len_utf8() } else { 0 };
        hit
    }

    fn run(&self, f: impl Fn(char) -> bool) -> Range<usize> {
        let rest = &self.text[self.at..];
        self.at..self.at + rest.find(|c| !f(c)).unwrap_or(rest.len())
    }

    fn number(&mut self) -> Result<(f32, Range<usize>), String> {
        self.peek();
        let r = self.run(|c| c.is_ascii_digit() || c == '.');
        let v = self.text[r.clone()].parse::<f32>().ok().filter(|v| v.is_finite()).ok_or("a number is missing")?;
        self.at = r.end;
        Ok((v, r))
    }

    /// A glyph name. `n-10` is `n` less 10 unless the font has a glyph of that name.
    fn name(&mut self) -> Result<Option<(String, Range<usize>)>, String> {
        self.peek();
        let mut r = self.run(|c| c.is_alphanumeric() || "._-".contains(c));
        let whole = r.clone();
        if r.is_empty() || self.text[r.clone()].starts_with('-') {
            return Ok(None);
        }
        while !(self.has)(&self.text[r.clone()]) {
            match self.text[r.clone()].rfind('-') {
                Some(cut) if cut > 0 => r.end = r.start + cut,
                _ => return Err(format!("no glyph named `{}`", self.text[whole].split('-').next().unwrap_or(""))),
            }
        }
        self.at = r.end;
        Ok(Some((self.text[r.clone()].to_string(), r)))
    }

    fn side(&mut self, other: bool) -> Result<Expr, String> {
        let glyph = self.name()?;
        let at = if self.take('@') { Some(self.number()?) } else { None };
        Ok(Expr::Side { glyph, other, at })
    }

    fn factor(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > 40 {
            return Err("the formula is too deep".into());
        }
        let digit = |s: &str| s.chars().next().is_some_and(|c| c.is_ascii_digit());
        match self.peek() {
            Some('-') => {
                self.at += 1;
                Ok(Expr::Neg(Box::new(self.factor(depth + 1)?)))
            }
            Some('(') => {
                self.at += 1;
                let e = self.sum(depth + 1)?;
                if self.take(')') { Ok(e) } else { Err("a `)` is missing".into()) }
            }
            Some('|') => {
                self.at += 1;
                self.side(true)
            }
            Some(c) if c.is_ascii_digit() || (c == '.' && digit(&self.text[self.at + 1..])) => self.number().map(|(v, r)| Expr::Num(v, r)),
            Some(c) if c.is_alphabetic() || c == '_' || c == '.' => self.side(false),
            Some(c) => Err(format!("`{}` is not expected here", c)),
            None => Err("the formula ends too early".into()),
        }
    }

    fn product(&mut self, depth: usize) -> Result<Expr, String> {
        let mut e = self.factor(depth)?;
        while let Some(c @ ('*' | '/')) = self.peek() {
            self.at += 1;
            e = Expr::Op(c, Box::new(e), Box::new(self.factor(depth)?));
        }
        Ok(e)
    }

    fn sum(&mut self, depth: usize) -> Result<Expr, String> {
        let mut e = self.product(depth)?;
        while let Some(c @ ('+' | '-')) = self.peek() {
            self.at += 1;
            e = Expr::Op(c, Box::new(e), Box::new(self.product(depth)?));
        }
        Ok(e)
    }
}

/// Read a formula. The leading `=` may be left out; Glyphs writes `==` for one master only.
fn parse(text: &str, has: &dyn Fn(&str) -> bool) -> Result<Expr, String> {
    let mut p = Parser { text, at: 0, has };
    let _ = p.take('=') && p.take('=');
    if p.peek() == Some('+') {
        return Err("an offset to the automatic place, such as `=+25`, is kept but not worked out".into());
    }
    let e = p.sum(0)?;
    match p.peek() {
        None => Ok(e),
        Some(c) => Err(format!("`{}` is not expected here", c)),
    }
}

impl Expr {
    fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        f(self);
        match self {
            Expr::Neg(e) => e.walk(f),
            Expr::Op(_, a, b) => {
                a.walk(f);
                b.walk(f);
            }
            _ => {}
        }
    }

    fn measures(&self) -> bool {
        let mut hit = false;
        self.walk(&mut |e| hit |= matches!(e, Expr::Side { .. }));
        hit
    }

    /// Places of the numbers that are lengths, not factors: they change with the em size.
    fn lengths(&self, out: &mut Vec<(f32, Range<usize>)>) {
        match self {
            Expr::Num(v, r) => out.push((*v, r.clone())),
            Expr::Side { at, .. } => out.extend(at.clone()),
            Expr::Neg(e) => e.lengths(out),
            Expr::Op('*', a, b) if !a.measures() && b.measures() => b.lengths(out),
            Expr::Op('*' | '/', a, _) => a.lengths(out),
            Expr::Op(_, a, b) => {
                a.lengths(out);
                b.lengths(out);
            }
        }
    }
}

/// Left side, right side and width of a glyph as drawn in a master, parts included. An empty
/// glyph only has a width.
pub fn measure(p: &FontProject, glyph: &str, master: &str) -> Option<[Option<f32>; 3]> {
    let l = crate::instances::layer_at(p, glyph, master)?;
    Some(measure_layer(p, &l, master))
}

/// The slant of an italic master: how far a line of it moves to the right for each unit up, and
/// the height where it crosses its place on the baseline grid, half the x-height.
pub fn slant(p: &FontProject, master: &str) -> Option<(f32, f32)> {
    let m = &p.master(crate::smart::home(p, master))?.metrics;
    (m.italic_angle != 0.0 && m.italic_angle.abs() <= 60.0).then(|| ((-m.italic_angle).to_radians().tan(), m.x_height * 0.5))
}

/// The outlines of a drawn layer set upright by the slant of its master.
pub fn upright(p: &FontProject, mut flat: GlyphLayer, master: &str) -> GlyphLayer {
    if let Some((k, mid)) = slant(p, master) {
        flat.elements.iter_mut().flat_map(|e| &mut e.contours).flat_map(|c| &mut c.nodes).for_each(|n| n.pt.x -= (n.pt.y - mid) * k);
    }
    flat
}

pub fn measure_layer(p: &FontProject, l: &GlyphLayer, master: &str) -> [Option<f32>; 3] {
    if slant(p, master).is_some() {
        let b = upright(p, crate::ttf_compiler::flatten_layer_components(p, l, master), master).bounds();
        return [b.map(|b| b.0), b.map(|b| l.advance_width - b.2), Some(l.advance_width)];
    }
    let b = if l.elements.iter().any(|e| e.component_ref.is_some()) { crate::ttf_compiler::flatten_layer_components(p, l, master).bounds() } else { l.bounds() };
    [b.map(|b| b.0), b.map(|b| l.advance_width - b.2), Some(l.advance_width)]
}

/// The bearing at one height, between the edge of the glyph and the first outline there.
fn measure_at(p: &FontProject, glyph: &str, master: &str, side: usize, y: f32) -> Option<f32> {
    let l = crate::instances::layer_at(p, glyph, master)?;
    let mut xs = Vec::new();
    for c in crate::ttf_compiler::resolved_layer_contours(p, &l, master, 0) {
        let pts = crate::geometry::flatten_contour(&c, 24);
        for (a, b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            if (a.y <= y) != (b.y <= y) {
                xs.push(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y));
            }
        }
    }
    let lean = slant(p, master).map_or(0.0, |(k, mid)| (y - mid) * k);
    xs.iter_mut().for_each(|x| *x -= lean);
    let (lo, hi) = (xs.iter().copied().reduce(f32::min)?, xs.iter().copied().reduce(f32::max)?);
    Some([lo, l.advance_width - hi, l.advance_width][side])
}

fn work_out(p: &FontProject, e: &Expr, glyph: &str, side: usize, master: &str) -> Result<f32, String> {
    let sub = |e: &Expr| work_out(p, e, glyph, side, master);
    let v = match e {
        Expr::Num(v, _) => *v,
        Expr::Neg(e) => -sub(e)?,
        Expr::Side { glyph: from, other, at } => {
            let from = from.as_ref().map_or(glyph, |n| &n.0);
            let s = if *other { opposite(side)? } else { side };
            match at {
                Some((y, _)) => measure_at(p, from, master, s, *y).ok_or_else(|| format!("`{}` has no outline at height {}", from, y))?,
                None => measure(p, from, master).and_then(|m| m[s]).ok_or_else(|| format!("`{}` has no outline to measure", from))?,
            }
        }
        Expr::Op(c, a, b) => {
            let (a, b) = (sub(a)?, sub(b)?);
            match c {
                '+' => a + b,
                '-' => a - b,
                '*' => a * b,
                _ if b == 0.0 => return Err("the formula divides by zero".into()),
                _ => a / b,
            }
        }
    };
    if v.is_finite() && v.abs() < 1e6 { Ok(v) } else { Err("the result is too large".into()) }
}

fn opposite(side: usize) -> Result<usize, String> {
    if side == 2 { Err("a width has no opposite side".into()) } else { Ok(1 - side) }
}

/// The value of a side by its formula, in whole units; `None` without one.
pub fn value(p: &FontProject, glyph: &str, side: usize, master: &str) -> Option<Result<f32, String>> {
    let text = p.glyphs.get(glyph)?.links.key(side, master)?;
    let has = |n: &str| p.glyphs.contains_key(n);
    Some(parse(text, &has).and_then(|e| work_out(p, &e, glyph, side, master)).map(f32::round))
}

/// Is this side where its formula puts it?
pub fn in_step(p: &FontProject, glyph: &str, side: usize, master: &str) -> bool {
    match value(p, glyph, side, master) {
        None => true,
        Some(Err(_)) => false,
        Some(Ok(v)) => measure(p, glyph, master).and_then(|m| m[side]).is_none_or(|now| (now - v).abs() <= 0.5),
    }
}

/// Move a side to `v`. `true` when that changed the glyph.
pub fn put(p: &mut FontProject, glyph: &str, side: usize, master: &str, v: f32) -> bool {
    let Some(mut l) = p.glyphs.get(glyph).and_then(|g| g.layers.get(master)).cloned() else { return false };
    let moved = put_in(p, &mut l, master, side, v);
    if let (true, Some(g)) = (moved, p.glyphs.get_mut(glyph)) {
        g.layers.insert(master.to_string(), l);
    }
    moved
}

/// Move a side of one layer to `v`.
pub fn put_in(p: &FontProject, l: &mut GlyphLayer, master: &str, side: usize, v: f32) -> bool {
    let Some(now) = measure_layer(p, l, master)[side] else { return false };
    let d = v - now;
    if d == 0.0 {
        return false;
    }
    if side == 0 {
        crate::actions::transform(l, [1.0, 0.0, 0.0, 1.0, d, 0.0]);
        l.elements.iter_mut().flat_map(|e| &mut e.balls).for_each(|b| b.at.x += d);
    }
    l.advance_width += d;
    true
}

// ---- Recipes -------------------------------------------------------------------------------

/// The names in a recipe.
fn parts(recipe: &str) -> Vec<&str> {
    recipe.split('+').map(str::trim).filter(|s| !s.is_empty()).collect()
}

/// The glyph as its recipe draws it in a master.
fn built(p: &FontProject, recipe: &str, master: &str) -> Option<GlyphLayer> {
    let names = parts(recipe);
    let (base, marks) = names.split_first()?;
    crate::actions::assemble(p, base, marks, master)
}

/// Does the layer look as built? Formulas may have moved it sideways and set its width.
fn looks_built(l: &GlyphLayer, b: &GlyphLayer, links: &Links) -> bool {
    let master = &l.master_name;
    let drawn: Vec<&Element> = l.elements.iter().filter(|e| e.component_ref.is_some() || !e.contours.is_empty()).collect();
    let near = |a: f32, b: f32| (a - b).abs() < 0.6;
    if drawn.len() != b.elements.len() || drawn.iter().any(|e| !e.contours.is_empty()) {
        return false;
    }
    let moved = links.key(0, master).is_some();
    let d = if moved { drawn.first().zip(b.elements.first()).map_or(0.0, |(a, b)| a.offset.x - b.offset.x) } else { 0.0 };
    let same = |a: Pt, b: Pt| near(a.x - d, b.x) && near(a.y, b.y);
    let free = moved || links.key(1, master).is_some() || links.key(2, master).is_some();
    (free || near(l.advance_width, b.advance_width))
        && drawn.iter().zip(&b.elements).all(|(a, b)| a.component_ref == b.component_ref && a.visible && a.scale == b.scale && a.location == b.location && same(a.offset, b.offset))
        && b.anchors.iter().all(|a| l.anchors.iter().any(|o| o.name == a.name && same(o.pt, a.pt)))
}

/// Give a layer the parts, width and anchors of `b`; the rest of it stays.
fn rebuild(l: &mut GlyphLayer, b: &GlyphLayer) {
    l.elements = b.elements.clone();
    l.advance_width = b.advance_width;
    for a in &b.anchors {
        match l.anchors.iter_mut().find(|o| o.name == a.name) {
            Some(o) => o.pt = a.pt,
            None => l.anchors.push(a.clone()),
        }
    }
}

// ---- Order ---------------------------------------------------------------------------------

/// A side of a glyph, or its parts.
type Node = (String, usize);

fn needs(p: &FontProject, (name, side): &Node) -> Vec<Node> {
    let Some(g) = p.glyphs.get(name) else { return Vec::new() };
    let links = &g.links;
    if *side == PARTS {
        return parts(links.recipe.as_deref().unwrap_or("")).iter().flat_map(|n| (0..3).map(|s| (n.to_string(), s))).collect();
    }
    let mut out: Vec<Node> = links.recipe.iter().map(|_| (name.clone(), PARTS)).collect();
    let has = |n: &str| p.glyphs.contains_key(n);
    for (_, text) in links.texts().filter(|t| t.0 == *side) {
        if let Ok(e) = parse(text, &has) {
            e.walk(&mut |e| {
                if let Expr::Side { glyph, other, .. } = e {
                    let s = if *other { opposite(*side).unwrap_or(*side) } else { *side };
                    out.push((glyph.as_ref().map_or(name, |n| &n.0).clone(), s));
                }
            });
        }
    }
    let ruled = |s: usize| links.texts().any(|t| t.0 == s);
    match side {
        // A part that moves takes the edges of this glyph along.
        0 => out.extend(g.layers.values().flat_map(|l| &l.elements).filter_map(|e| Some((e.component_ref.clone()?, 0)))),
        1 if !ruled(1) && ruled(2) => out.push((name.clone(), 2)),
        2 => {
            out.push((name.clone(), 0));
            if !ruled(2) {
                out.push((name.clone(), 1));
            }
        }
        _ => {}
    }
    out.sort();
    out.dedup();
    out
}

/// Every link, sources before followers, and the glyphs whose links go round in a circle.
fn order(p: &FontProject) -> (Vec<Node>, Vec<String>) {
    // 1 while its sources are visited, 2 when done, 3 when it hangs on a circle.
    fn visit(p: &FontProject, n: Node, seen: &mut HashMap<Node, u8>, out: &mut Vec<Node>, depth: usize) -> bool {
        match seen.get(&n) {
            Some(1) | Some(3) => return false,
            Some(_) => return true,
            None => {}
        }
        if depth > 500 {
            return false;
        }
        seen.insert(n.clone(), 1);
        let mut fine = true;
        for m in needs(p, &n) {
            fine &= visit(p, m, seen, out, depth + 1);
        }
        seen.insert(n.clone(), if fine { 2 } else { 3 });
        if fine {
            out.push(n);
        }
        fine
    }
    let (mut seen, mut out, mut round) = (HashMap::new(), Vec::new(), Vec::new());
    for (name, g) in p.glyphs.iter().filter(|(_, g)| !g.links.is_empty()) {
        let sides = (0..3).filter(|s| g.links.texts().any(|t| t.0 == *s)).chain(g.links.recipe.iter().map(|_| PARTS));
        let fine = sides.map(|s| visit(p, (name.clone(), s), &mut seen, &mut out, 0)).fold(true, |a, b| a & b);
        if !fine {
            round.push(name.clone());
        }
    }
    let linked = |n: &Node| p.glyphs.get(&n.0).is_some_and(|g| if n.1 == PARTS { g.links.recipe.is_some() } else { g.links.texts().any(|t| t.0 == n.1) });
    out.retain(linked);
    (out, round)
}

// ---- Watching ------------------------------------------------------------------------------

/// What following the links did.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// Glyphs that followed another one.
    pub followed: Vec<String>,
    /// Sides that were edited and went back to their formula, and recipes that ended.
    pub notes: Vec<String>,
}

impl Report {
    pub fn text(&self) -> String {
        let mut out = self.notes.iter().take(6).cloned().collect::<Vec<_>>();
        if self.notes.len() > 6 {
            out.push(format!("and {} more", self.notes.len() - 6));
        }
        if !self.followed.is_empty() {
            let more = if self.followed.len() > 8 { format!(" and {} more", self.followed.len() - 8) } else { String::new() };
            out.push(format!("updated by links: {}{}", self.followed[..self.followed.len().min(8)].join(", "), more));
        }
        out.join("; ")
    }
}

/// The state of all links, to compare with after an edit.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    /// Of all glyphs and links; the same number means nothing to do.
    mark: u64,
    /// What each formula gave, and whether the side stood there: glyph, side, master.
    sides: HashMap<(String, usize, String), (Option<f32>, bool)>,
    /// What each recipe gave, and whether the glyph looked so: glyph, master.
    built: HashMap<(String, String), (GlyphLayer, bool)>,
    /// Components that sit on anchors.
    aligned: crate::align::Aligned,
}

fn any(p: &FontProject) -> bool {
    p.glyphs.values().any(|g| !g.links.is_empty())
}

fn fingerprint(p: &FontProject) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let pt = |h: &mut std::collections::hash_map::DefaultHasher, q: Pt| (q.x.to_bits(), q.y.to_bits()).hash(h);
    p.masters.iter().for_each(|m| (&m.name, m.metrics.x_height.to_bits()).hash(&mut h));
    for (name, g) in &p.glyphs {
        (name, g.unicode, &g.links.keys, &g.links.own, &g.links.recipe).hash(&mut h);
        g.smart.axes.iter().for_each(|a| (&a.name, a.min.to_bits(), a.default.to_bits(), a.max.to_bits()).hash(&mut h));
        for (m, l) in &g.layers {
            (m, l.advance_width.to_bits(), l.elements.len()).hash(&mut h);
            for e in &l.elements {
                (&e.component_ref, e.visible, e.contours.len()).hash(&mut h);
                pt(&mut h, e.offset);
                pt(&mut h, e.scale);
                e.location.iter().for_each(|(t, v)| (t, v.to_bits()).hash(&mut h));
                e.contours.iter().flat_map(|c| &c.nodes).for_each(|n| pt(&mut h, n.pt));
            }
            for a in &l.anchors {
                a.name.hash(&mut h);
                pt(&mut h, a.pt);
            }
        }
    }
    h.finish()
}

impl Watch {
    pub fn new(p: &FontProject) -> Self {
        let mut w = Self { aligned: crate::align::Aligned::new(p), ..Self::default() };
        if any(p) {
            w.mark = fingerprint(p);
            for (name, side) in order(p).0 {
                w.note(p, &name, side);
            }
        }
        w
    }

    /// Write down how things stand now.
    fn note(&mut self, p: &FontProject, name: &str, side: usize) {
        let Some(g) = p.glyphs.get(name) else { return };
        for (master, l) in &g.layers {
            if side < PARTS {
                let v = value(p, name, side, master).and_then(Result::ok);
                self.sides.insert((name.to_string(), side, master.clone()), (v, in_step(p, name, side, master)));
            } else if let Some(b) = g.links.recipe.as_deref().and_then(|r| built(p, r, master)) {
                let same = looks_built(l, &b, &g.links);
                self.built.insert((name.to_string(), master.clone()), (b, same));
            }
        }
    }

    /// Bring followers up to date with what changed since the last look.
    pub fn settle(&mut self, p: &mut FontProject) -> Report {
        let mut aligned = std::mem::take(&mut self.aligned);
        let mut report = self.settle_links(p);
        let moved = aligned.follow(p);
        if !moved.is_empty() {
            let more = if moved.len() > 8 { format!(" and {} more", moved.len() - 8) } else { String::new() };
            report.notes.push(format!("components kept on their anchors: {}{}", moved[..moved.len().min(8)].join(", "), more));
        }
        self.aligned = aligned;
        report
    }

    fn settle_links(&mut self, p: &mut FontProject) -> Report {
        let mut report = Report { notes: crate::tt_commands::follow(p), ..Default::default() };
        if !any(p) {
            *self = Self::default();
            return report;
        }
        if self.mark == fingerprint(p) {
            return report;
        }
        let mut next = Self::default();
        for (name, side) in order(p).0 {
            let Some(g) = p.glyphs.get(&name) else { continue };
            let masters: Vec<String> = g.layers.keys().cloned().collect();
            if side == PARTS {
                self.settle_parts(p, &name, &masters, &mut report);
            } else {
                for m in &masters {
                    // A formula for the width wins over one for the right side.
                    let links = &p.glyphs[&name].links;
                    if side == 1 && links.key(2, m).is_some() {
                        continue;
                    }
                    let Some(Ok(v)) = value(p, &name, side, m) else { continue };
                    let Some((before, stood)) = self.sides.get(&(name.clone(), side, m.clone())).copied() else { continue };
                    let moved = before != Some(v);
                    if (moved || stood || report.followed.contains(&name)) && !in_step(p, &name, side, m) {
                        let text = links.key(side, m).unwrap_or("").to_string();
                        if put(p, &name, side, m, v) {
                            let note = format!("{}: the {} stays at `{}`; unlink it to set it by hand", name, SAID[side], text);
                            if moved || report.followed.contains(&name) {
                                if !report.followed.contains(&name) {
                                    report.followed.push(name.clone());
                                }
                            } else if !report.notes.contains(&note) {
                                report.notes.push(note);
                            }
                        }
                    }
                }
            }
            next.note(p, &name, side);
        }
        next.mark = fingerprint(p);
        *self = next;
        report
    }

    fn settle_parts(&self, p: &mut FontProject, name: &str, masters: &[String], report: &mut Report) {
        let links = p.glyphs[name].links.clone();
        let Some(recipe) = links.recipe.as_deref() else { return };
        let now: Vec<(&String, GlyphLayer)> = masters.iter().filter_map(|m| Some((m, built(p, recipe, m)?))).collect();
        let mut stale = Vec::new();
        for (m, b) in now {
            let Some((before, stood)) = self.built.get(&(name.to_string(), m.clone())) else { continue };
            let same = looks_built(&p.glyphs[name].layers[m], &b, &links);
            let changed = !looks_built(before, &b, &Links::default()) || !looks_built(&b, before, &Links::default());
            if *stood && !same && !changed {
                report.notes.push(format!("{}: edited by hand, so it no longer rebuilds from `{}`", name, recipe));
                if let Some(g) = p.glyphs.get_mut(name) {
                    g.links.recipe = None;
                }
                return;
            }
            if changed && !same {
                stale.push((m.clone(), b));
            }
        }
        if !stale.is_empty() {
            report.followed.push(name.to_string());
        }
        for (m, b) in stale {
            if let Some(l) = p.glyphs.get_mut(name).and_then(|g| g.layers.get_mut(&m)) {
                rebuild(l, &b);
            }
        }
    }
}

// ---- Setting and clearing ------------------------------------------------------------------

/// Work out the links of these glyphs now, also those that were out of date.
pub fn update(p: &mut FontProject, names: &[String]) -> (Vec<String>, Vec<String>) {
    let (nodes, round) = order(p);
    let wanted: std::collections::HashSet<&String> = names.iter().collect();
    let mut wrong: Vec<String> = round.iter().filter(|n| wanted.contains(n)).map(|n| format!("{}: its links go round in a circle", n)).collect();
    let mut changed: Vec<String> = Vec::new();
    for (name, side) in nodes.into_iter().filter(|n| wanted.contains(&n.0)) {
        let masters: Vec<String> = p.masters.iter().filter(|m| !m.partial || p.glyphs[&name].layers.contains_key(&m.name)).map(|m| m.name.clone()).collect();
        let mut hit = false;
        for m in &masters {
            let links = p.glyphs[&name].links.clone();
            if side == PARTS {
                let recipe = links.recipe.as_deref().unwrap_or("");
                if let Some(lost) = parts(recipe).iter().find(|n| !p.glyphs.contains_key(**n)) {
                    wrong.push(format!("{}: no glyph named `{}`", name, lost));
                    break;
                }
                let Some(b) = built(p, recipe, m) else { continue };
                let Some(g) = p.glyphs.get_mut(&name) else { continue };
                let l = g.layers.entry(m.clone()).or_insert_with(|| GlyphLayer::new(m.clone(), 0.0, Vec::new()));
                if !looks_built(l, &b, &links) {
                    rebuild(l, &b);
                    hit = true;
                }
                continue;
            }
            if side == 1 && links.key(2, m).is_some() {
                continue;
            }
            match value(p, &name, side, m) {
                Some(Ok(v)) if !in_step(p, &name, side, m) => hit |= put(p, &name, side, m, v),
                Some(Err(e)) => {
                    let line = format!("{}: {}: {}", name, SAID[side], e);
                    if !wrong.contains(&line) {
                        wrong.push(line);
                    }
                }
                _ => {}
            }
        }
        if hit && !changed.contains(&name) {
            changed.push(name);
        }
    }
    (changed, wrong)
}

/// Glyphs whose links are out of date or cannot be worked out.
pub fn stale(p: &FontProject) -> Vec<String> {
    let (_, round) = order(p);
    let off = |g: &&crate::model::Glyph| {
        g.layers.iter().any(|(m, l)| {
            let sides = (0..3).any(|s| !(s == 1 && g.links.key(2, m).is_some()) && !in_step(p, &g.name, s, m));
            sides || g.links.recipe.as_deref().is_some_and(|r| built(p, r, m).is_none_or(|b| !looks_built(l, &b, &g.links)))
        })
    };
    p.glyphs.values().filter(|g| !g.links.is_empty()).filter(|g| round.contains(&g.name) || off(g)).map(|g| g.name.clone()).collect()
}

/// Run one of the link actions on the glyphs.
pub fn run_action(p: &mut FontProject, id: &str, text: &str, glyphs: &[String]) -> Result<String, String> {
    let (text, master) = match text.split_once("in=") {
        Some((t, m)) => (t.trim(), m.trim()),
        None => (text.trim(), ""),
    };
    if !master.is_empty() && !p.masters.iter().any(|m| m.name == master) {
        return Err(format!("no master named `{}`", master));
    }
    let (what, rest) = text.split_at(text.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(text.len()));
    let rest = rest.trim();
    let side = SIDES.iter().position(|s| *s == what);
    if id == "update_links" {
        let (changed, wrong) = update(p, glyphs);
        if !wrong.is_empty() && changed.is_empty() && glyphs.len() == 1 {
            return Err(wrong.join("; "));
        }
        let more = Report { followed: Vec::new(), notes: wrong }.text();
        return Ok(format!("Links worked out: {} glyph(s) changed{}{}", changed.len(), if more.is_empty() { "" } else { "; " }, more));
    }
    if id == "unlink" {
        let mut n = 0;
        for g in glyphs.iter().filter_map(|n| p.glyphs.get(n).map(|g| g.name.clone())).collect::<Vec<_>>() {
            let Some(g) = p.glyphs.get_mut(&g) else { continue };
            let before = g.links.clone();
            match (what, side) {
                (_, Some(s)) => {
                    g.links.set(s, master, None);
                    if master.is_empty() {
                        g.links.own.keys().cloned().collect::<Vec<_>>().iter().for_each(|m| g.links.set(s, m, None));
                    }
                }
                ("" | "all", _) if master.is_empty() => g.links = Links { recipe: g.links.recipe.take(), ..Links::default() },
                ("" | "all", _) => drop(g.links.own.remove(master)),
                _ => return Err(format!("`{}` is not left, right, width or all", what)),
            }
            n += usize::from(g.links != before);
        }
        return if n == 0 { Err("needs a formula; there is none here".into()) } else { Ok(format!("Unlinked {} glyph(s); the numbers stay", n)) };
    }
    let mut done = Vec::new();
    let mut last = Err("needs a glyph".to_string());
    let mut notes = String::new();
    for name in glyphs {
        let one = if id == "recipe" { set_recipe(p, name, text) } else { side.ok_or_else(|| "start with left, right or width".to_string()).and_then(|s| set_key(p, name, s, rest, master)) };
        match one {
            Ok(said) => {
                notes = said;
                done.push(name.clone());
            }
            Err(e) => last = Err(e),
        }
    }
    match done.as_slice() {
        [] => last,
        [one] => Ok(format!("{}: {}", one, notes)),
        _ => Ok(format!("{} of {} glyphs linked", done.len(), glyphs.len())),
    }
}

/// Is the glyph free of circles and errors? If not, it gets its old state back.
fn accept(p: &mut FontProject, name: &str, old: crate::model::Glyph) -> Result<(), String> {
    let wrong = if order(p).1.contains(&old.name) { vec!["needs another source: these links would go round in a circle".to_string()] } else { update(p, &[name.to_string()]).1 };
    match wrong.into_iter().next() {
        None => Ok(()),
        Some(e) => {
            p.glyphs.insert(name.to_string(), old);
            Err(e)
        }
    }
}

fn set_key(p: &mut FontProject, name: &str, side: usize, text: &str, master: &str) -> Result<String, String> {
    if text.is_empty() {
        return Err("type a formula such as =n+10".into());
    }
    let e = parse(text, &|n| p.glyphs.contains_key(n))?;
    let mut wrong = None;
    e.walk(&mut |e| {
        if matches!(e, Expr::Side { other: true, .. }) {
            wrong = wrong.take().or(opposite(side).err());
        }
    });
    if let Some(e) = wrong {
        return Err(e);
    }
    let text = if text.starts_with('=') { text.to_string() } else { format!("={}", text) };
    let g = p.glyphs.get_mut(name).ok_or_else(|| format!("no glyph named `{}`", name))?;
    let old = g.clone();
    g.links.set(side, master, Some(text.clone()));
    // The right side and the width settle each other: the new one counts.
    let mut said = format!("{} {}", SAID[side], text);
    let rival = [None, Some(2), Some(1)][side].filter(|r| g.links.texts().any(|t| t.0 == *r));
    if let Some(r) = rival {
        g.links.set(r, "", None);
        g.links.own.keys().cloned().collect::<Vec<_>>().iter().for_each(|m| g.links.set(r, m, None));
        said += &format!("; the formula of the {} is gone", SAID[r]);
    }
    accept(p, name, old)?;
    Ok(said)
}

/// Build a glyph from `A+acutecomb` and keep that recipe. Without one, the parts it has are used.
fn set_recipe(p: &mut FontProject, name: &str, text: &str) -> Result<String, String> {
    let g = p.glyphs.get(name).ok_or_else(|| format!("no glyph named `{}`", name))?;
    let old = g.clone();
    if text == "none" {
        let g = p.glyphs.get_mut(name).ok_or("no such glyph")?;
        return g.links.recipe.take().map(|r| format!("no longer rebuilds from `{}`", r)).ok_or_else(|| "needs a recipe; there is none here".into());
    }
    let recipe = if text.is_empty() {
        let l = g.layers.get(&p.default_master_name()).or_else(|| g.layers.values().next()).ok_or("needs a drawing")?;
        if l.elements.iter().any(|e| !e.contours.is_empty()) {
            return Err("needs a glyph made of components only, or a recipe such as A+acutecomb".into());
        }
        let names: Vec<&str> = l.elements.iter().filter_map(|e| e.component_ref.as_deref()).collect();
        names.join("+")
    } else {
        parts(text).join("+")
    };
    if recipe.is_empty() {
        return Err("needs components, or a recipe such as A+acutecomb".into());
    }
    if let Some(lost) = parts(&recipe).iter().find(|n| !p.glyphs.contains_key(**n)) {
        return Err(format!("no glyph named `{}`", lost));
    }
    if let Some(empty) = parts(&recipe).iter().find(|n| p.masters.iter().filter(|m| !m.partial).any(|m| measure(p, n, &m.name).is_none_or(|v| v[0].is_none()))) {
        return Err(format!("needs an outline in `{}`", empty));
    }
    if let Some(g) = p.glyphs.get_mut(name) {
        g.links.recipe = Some(recipe.clone());
    }
    accept(p, name, old)?;
    Ok(format!("built from {}; it follows them until it is edited by hand", recipe))
}

/// The first glyph outside `gone` that needs `name` for a link.
pub fn user_of(p: &FontProject, name: &str, gone: &[String]) -> Option<String> {
    let has = |n: &str| p.glyphs.contains_key(n);
    p.glyphs.values().filter(|g| !g.links.is_empty() && !gone.contains(&g.name)).find(|g| {
        let mut hit = g.links.recipe.as_deref().is_some_and(|r| parts(r).contains(&name));
        for e in g.links.texts().filter_map(|t| parse(t.1, &has).ok()) {
            e.walk(&mut |e| hit |= matches!(e, Expr::Side { glyph: Some(n), .. } if n.0 == name));
        }
        hit
    }).map(|g| g.name.clone())
}

fn replace_all(text: &mut String, mut swaps: Vec<(Range<usize>, String)>) {
    swaps.sort_by_key(|s| std::cmp::Reverse(s.0.start));
    for (r, new) in swaps {
        text.replace_range(r, &new);
    }
}

/// Every formula with its places picked by `f` rewritten.
fn rewrite(p: &mut FontProject, f: &dyn Fn(&Expr) -> Vec<(Range<usize>, String)>) {
    let names: std::collections::HashSet<String> = p.glyphs.keys().cloned().collect();
    for text in p.glyphs.values_mut().flat_map(|g| g.links.texts_mut()) {
        if let Ok(e) = parse(text, &|n| names.contains(n)) {
            replace_all(text, f(&e));
        }
    }
}

/// Follow a rename; call it while the glyph still has its old name.
pub fn rename(p: &mut FontProject, old: &str, new: &str) {
    if !any(p) {
        return;
    }
    rewrite(p, &|e| {
        let mut out = Vec::new();
        e.walk(&mut |e| match e {
            Expr::Side { glyph: Some((n, r)), .. } if n == old => out.push((r.clone(), new.to_string())),
            _ => {}
        });
        out
    });
    for r in p.glyphs.values_mut().filter_map(|g| g.links.recipe.as_mut()) {
        *r = parts(r).iter().map(|n| if *n == old { new } else { n }).collect::<Vec<_>>().join("+");
    }
}

/// Scale the lengths in all formulas with the em size.
pub fn scale(p: &mut FontProject, k: f32) {
    if !any(p) {
        return;
    }
    rewrite(p, &|e| {
        let mut out = Vec::new();
        e.lengths(&mut out);
        out.into_iter().map(|(v, r)| (r, format!("{}", (v * k * 100.0).round() / 100.0))).collect()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::run;
    use crate::model::{Anchor, Contour, Glyph};

    /// Boxes with these sides and widths, thicker in Black; marks with anchors.
    fn font() -> FontProject {
        let mut p = crate::model::new_blank_font("Links", &[]);
        let mut black = p.masters[0].clone();
        black.name = "Black".into();
        black.location.insert("wght".into(), 900.0);
        p.axes = vec![crate::model::DesignAxis { tag: "wght".into(), name: "Weight".into(), min: 400.0, default: 400.0, max: 900.0 }];
        p.masters[0].location.insert("wght".into(), 400.0);
        p.masters.push(black);
        for (name, x0, x1, y0, y1, width) in [("n", 50.0, 450.0, 0.0, 500.0, 520.0), ("o", 30.0, 470.0, 0.0, 500.0, 500.0), ("m", 80.0, 700.0, 0.0, 500.0, 800.0), ("e", 40.0, 440.0, 0.0, 500.0, 480.0), ("acutecomb", -60.0, 60.0, 560.0, 700.0, 0.0), ("gravecomb", -60.0, 60.0, 560.0, 700.0, 0.0)] {
            let mut g = Glyph::new(name, match name { "acutecomb" => Some(0x301), "gravecomb" => Some(0x300), _ => crate::glyph_db::unicode_for_name(name) });
            for (m, k) in [("Regular", 0.0), ("Black", 20.0)] {
                let k = if name.ends_with("comb") { 0.0 } else { k };
                let mut l = GlyphLayer::new(m, width, vec![Element::outline("o", vec![Contour::rect(x0 - k, y0, x1 + k, y1)])]);
                let at = if name.ends_with("comb") { ("_top", Pt::new(0.0, 500.0)) } else { ("top", Pt::new((x0 + x1) / 2.0, 500.0)) };
                l.anchors.push(Anchor { name: at.0.into(), pt: at.1 });
                g.layers.insert(m.into(), l);
            }
            p.glyphs.insert(name.into(), g);
        }
        p
    }

    fn at(p: &FontProject, glyph: &str, master: &str) -> [f32; 3] {
        measure(p, glyph, master).unwrap().map(|v| v.unwrap())
    }

    fn go(p: &mut FontProject, id: &str, text: &str, glyph: &str) -> Result<String, String> {
        run(p, id, text, &[glyph.to_string()])
    }

    #[test]
    fn formulas_are_worked_out_in_each_master() {
        let mut p = font();
        for (text, regular, black) in [("=n", 50.0, 30.0), ("n+10", 60.0, 40.0), ("=|n", 70.0, 50.0), ("=o*0.9", 27.0, 9.0), ("=(n+o)/2", 40.0, 20.0), ("=|", 100.0, 80.0), ("=-5 + n@250", 45.0, 25.0), ("== n - 10", 40.0, 20.0), ("=60", 60.0, 60.0)] {
            go(&mut p, "link", &format!("left {}", text), "m").unwrap_or_else(|e| panic!("{}: {}", text, e));
            assert_eq!((at(&p, "m", "Regular")[0], at(&p, "m", "Black")[0]), (regular, black), "{}", text);
            assert_eq!((at(&p, "m", "Regular")[1], at(&p, "m", "Black")[1]), (100.0, 80.0), "the right side is kept: {}", text);
        }
        for bad in ["=nope", "=n+", "=(n", "=n/0", "=n o", "=+25", "=n@9000", "="] {
            let before = p.clone();
            assert!(go(&mut p, "link", &format!("left {}", bad), "m").is_err(), "{}", bad);
            assert_eq!(p, before, "{}", bad);
        }
        assert!(go(&mut p, "link", "width =|n", "m").is_err());
        // A name with a hyphen is not a subtraction when the font has it.
        go(&mut p, "duplicate", "n-10", "o").unwrap();
        go(&mut p, "link", "left =n-10", "m").unwrap();
        assert_eq!(at(&p, "m", "Regular")[0], 30.0);
    }

    #[test]
    fn followers_follow_through_a_chain_and_edits_by_hand_give_way() {
        let mut p = font();
        go(&mut p, "link", "left =n", "m").unwrap();
        go(&mut p, "link", "right =|m+5", "o").unwrap();
        go(&mut p, "link", "width =n", "e").unwrap();
        let said = go(&mut p, "lsb", "90", "n").unwrap();
        assert!(said.contains("updated by links: e, m, o"), "{}", said);
        assert_eq!((at(&p, "m", "Regular")[0], at(&p, "o", "Black")[1], at(&p, "e", "Regular")[2]), (90.0, 95.0, 560.0));
        // The linked side stays, the other one is free.
        let said = go(&mut p, "lsb", "10", "m").unwrap();
        assert!(said.contains("left side stays at `=n`"), "{}", said);
        go(&mut p, "rsb", "33", "m").unwrap();
        assert_eq!(at(&p, "m", "Regular")[..2], [90.0, 33.0]);
        go(&mut p, "unlink", "left", "m").unwrap();
        go(&mut p, "lsb", "10", "m").unwrap();
        assert_eq!(at(&p, "m", "Regular")[0], 10.0);
        // Undo brings back the source and its followers together.
        p.push_undo();
        go(&mut p, "lsb", "20", "n").unwrap();
        let e = at(&p, "e", "Regular")[2];
        p.undo();
        assert_ne!(at(&p, "e", "Regular")[2], e);
    }

    #[test]
    fn circles_are_refused_and_found_in_files() {
        let mut p = font();
        go(&mut p, "link", "left =n", "m").unwrap();
        go(&mut p, "link", "left =m", "o").unwrap();
        let before = p.clone();
        assert!(go(&mut p, "link", "left =o", "n").unwrap_err().contains("circle"));
        assert!(go(&mut p, "link", "left =n", "n").unwrap_err().contains("circle"));
        assert!(go(&mut p, "recipe", "m+acutecomb", "acutecomb").unwrap_err().contains("circle"));
        assert_eq!(p, before);
        // Opposite sides of two glyphs are no circle.
        go(&mut p, "link", "right =|m", "n").unwrap();
        p.glyphs.get_mut("n").unwrap().links.keys[0] = Some("=o".into());
        assert_eq!(stale(&p), ["m", "n", "o"]);
        let look = p.clone();
        let mut w = Watch::new(&p);
        w.settle(&mut p);
        assert_eq!(p, look);
    }

    #[test]
    fn a_link_out_of_date_waits_until_it_is_asked_for() {
        let mut p = font();
        p.glyphs.get_mut("m").unwrap().links.keys[0] = Some("=n".into());
        go(&mut p, "lsb", "20", "o").unwrap();
        assert_eq!(at(&p, "m", "Regular")[0], 80.0);
        assert!(crate::checks::check(&p).iter().any(|l| l.contains("out of date in m:")));
        go(&mut p, "update_links", "", "m").unwrap();
        assert_eq!(at(&p, "m", "Regular")[0], 50.0);
        assert!(stale(&p).is_empty());
    }

    #[test]
    fn a_master_can_have_its_own_formula() {
        let mut p = font();
        go(&mut p, "link", "left =n", "m").unwrap();
        go(&mut p, "link", "left =o in=Black", "m").unwrap();
        assert_eq!((at(&p, "m", "Regular")[0], at(&p, "m", "Black")[0]), (50.0, 10.0));
        assert!(go(&mut p, "link", "left =o in=Bold", "m").is_err());
        go(&mut p, "remove_master", "Black", "m").unwrap();
        assert!(p.glyphs["m"].links.own.is_empty());
    }

    #[test]
    fn renaming_scaling_and_deleting_keep_formulas_right() {
        let mut p = font();
        go(&mut p, "link", "left =(n+10)*2-n@250", "m").unwrap();
        go(&mut p, "link", "width =600", "o").unwrap();
        go(&mut p, "compose", "\u{e9}", "e").unwrap();
        go(&mut p, "rename", "n.alt", "n").unwrap();
        go(&mut p, "rename", "acute.top", "acutecomb").unwrap();
        assert_eq!(p.glyphs["m"].links.keys[0].as_deref(), Some("=(n.alt+10)*2-n.alt@250"));
        assert_eq!(p.glyphs["uni00E9"].links.recipe.as_deref(), Some("e+acute.top"));
        assert!(go(&mut p, "delete_glyph", "", "n.alt").unwrap_err().contains("link"));
        let before = at(&p, "m", "Regular");
        go(&mut p, "upm", "2000", "m").unwrap();
        assert_eq!(p.glyphs["m"].links.keys[0].as_deref(), Some("=(n.alt+20)*2-n.alt@500"));
        assert_eq!(at(&p, "m", "Regular"), before.map(|v| v * 2.0));
        assert_eq!(at(&p, "o", "Regular")[2], 1200.0);
        assert!(stale(&p).is_empty(), "{:?}", stale(&p));
    }

    #[test]
    fn a_recipe_rebuilds_with_its_parts_until_it_is_edited() {
        let mut p = font();
        go(&mut p, "compose", "\u{e9}", "e").unwrap();
        assert_eq!(p.glyphs["uni00E9"].links.recipe.as_deref(), Some("e+acutecomb"));
        let mark = |p: &FontProject| p.glyphs["uni00E9"].layers["Regular"].elements[1].offset;
        assert_eq!(mark(&p), Pt::new(240.0, 0.0));
        // A new width, a moved anchor and a formula on top of the recipe.
        let said = go(&mut p, "set_anchor", "top 300 530", "e").unwrap();
        assert!(said.contains("updated by links: uni00E9"), "{}", said);
        go(&mut p, "width", "555", "e").unwrap();
        assert_eq!((mark(&p), at(&p, "uni00E9", "Regular")[2]), (Pt::new(300.0, 30.0), 555.0));
        go(&mut p, "link", "left =n", "uni00E9").unwrap();
        go(&mut p, "set_anchor", "top 310 530", "e").unwrap();
        assert_eq!((mark(&p).x, at(&p, "uni00E9", "Regular")[0]), (320.0, 50.0));
        assert!(p.glyphs["uni00E9"].links.recipe.is_some());
        // Editing it ends the recipe, with a message; its parts then leave it alone.
        let said = go(&mut p, "decompose", "", "uni00E9").unwrap();
        assert!(said.contains("no longer rebuilds from `e+acutecomb`"), "{}", said);
        let look = p.glyphs["uni00E9"].clone();
        go(&mut p, "set_anchor", "top 0 530", "e").unwrap();
        assert_eq!(p.glyphs["uni00E9"], look);
    }

    #[test]
    fn components_can_become_a_recipe() {
        let mut p = font();
        go(&mut p, "new_glyph", "egrave 100", "e").unwrap();
        assert!(go(&mut p, "recipe", "", "egrave").is_err());
        assert!(go(&mut p, "recipe", "", "e").is_err());
        go(&mut p, "recipe", "e + gravecomb", "egrave").unwrap();
        go(&mut p, "recipe", "none", "egrave").unwrap();
        assert!(p.glyphs["egrave"].links.is_empty());
        go(&mut p, "recipe", "", "egrave").unwrap();
        assert_eq!(p.glyphs["egrave"].links.recipe.as_deref(), Some("e+gravecomb"));
        assert_eq!(at(&p, "egrave", "Regular")[2], 480.0);
        assert!(p.glyphs["egrave"].layers["Black"].anchors.iter().any(|a| a.name == "top"));
    }

    #[test]
    fn links_are_kept_in_every_source_format() {
        let mut p = font();
        go(&mut p, "link", "left =n", "m").unwrap();
        go(&mut p, "link", "right =|n+5 in=Black", "m").unwrap();
        go(&mut p, "link", "width n", "o").unwrap();
        go(&mut p, "compose", "\u{e9}", "e").unwrap();
        let dir = std::env::temp_dir().join(format!("gf_links_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["a.gforge", "a.glyphs", "a.glyphspackage", "a.designspace", "a.fontra"] {
            let path = dir.join(file);
            if file.ends_with("gforge") {
                crate::project_io::save_project(&p, &path).unwrap();
            } else {
                crate::formats_io::save_source(&p, "Regular", &path).unwrap().unwrap();
            }
            let back = crate::formats_io::open_any(&path).unwrap();
            for n in ["m", "o", "uni00E9", "n"] {
                assert_eq!(back.glyphs[n].links, p.glyphs[n].links, "{} {}", file, n);
            }
            assert!(stale(&back).is_empty(), "{}: {:?}", file, stale(&back));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // The names format 2 of Glyphs uses.
        let old = crate::glyphs_io::import_glyphs_text("{fontMaster = ({id = a;});glyphs = ({glyphname = b;leftMetricsKey = \"=n\";layers = ({layerId = a;width = 500;widthMetricsKey = \"==n\";});});unitsPerEm = 1000;}").unwrap();
        let links = &old.glyphs["b"].links;
        assert_eq!((links.keys[0].as_deref(), links.own.values().next().and_then(|k| k[2].as_deref())), (Some("=n"), Some("==n")));
    }

    #[test]
    fn code_mode_follows_links_and_waits_for_proposals() {
        let mut p = font();
        let r = crate::codemode::execute_script(&mut p, "select(\"m\")\naction(\"link\", \"left =n\")\nselect(\"n\")\naction(\"lsb\", \"75\")");
        assert!(r.ok, "{:?}", r.error);
        assert!(r.logs.iter().any(|l| l == "updated by links: m"), "{:?}", r.logs);
        assert_eq!(at(&p, "m", "Black")[0], 75.0);
        let r = crate::codemode::execute_script(&mut p, "start_proposal()\nselect(\"n\")\naction(\"lsb\", \"20\")\npropose(\"tighter\")");
        assert!(r.ok, "{:?}", r.error);
        assert_eq!((at(&p, "n", "Regular")[0], at(&p, "m", "Regular")[0]), (75.0, 75.0));
        go(&mut p, "accept_proposal", "", "n").unwrap();
        assert_eq!(at(&p, "m", "Regular")[0], 20.0);
    }

    #[test]
    fn bearings_of_an_italic_follow_its_slant() {
        let mut p = crate::opentype::seed_demo_project();
        let m = p.default_master_name();
        let r = crate::codemode::execute_script(&mut p, "action(\"new_glyph\", \"i.x 300\"); action(\"new_glyph\", \"i.y 300\"); set_outline(\"i.x\", \"Regular\", \"M 100 0 L 100 700 L 200 700 L 200 0 Z\"); select(\"i.y\"); action(\"add_component\", \"i.x 0 0\"); action(\"italic_angle\", \"-10\"); action(\"x_height\", \"500\"); select(\"i.x\"); action(\"slant\", \"10\"); action(\"move\", \"-44.08 0\")");
        assert!(r.ok, "{:?}", r.error);
        let at = |p: &FontProject, g: &str| measure(p, g, &m).unwrap().map(|v| v.unwrap().round());
        // Upright it had 100 on both sides, and slanted about half the x-height it still has.
        assert_eq!((at(&p, "i.x"), at(&p, "i.y")), ([100.0, 100.0, 300.0], [100.0, 100.0, 300.0]));
        for (id, v) in [("lsb", "60"), ("rsb", "80"), ("center", "")] {
            crate::actions::run(&mut p, id, v, &["i.y".into()]).unwrap();
        }
        assert_eq!((at(&p, "i.y"), at(&p, "i.x")), ([70.0, 70.0, 240.0], [100.0, 100.0, 300.0]), "a composed glyph moves as one");
    }
}
