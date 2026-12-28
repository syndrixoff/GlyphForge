//! OpenType feature code (`.fea`): a compiler from text to [`LayoutModel`] and a writer back.
//!
//! Read: glyph and mark classes, ranges, language systems, features, named lookups, lookup
//! flags, `script`/`language` (with `exclude_dflt` and `required`), all substitution and
//! positioning rules including contextual ones with inline or named lookups, `ignore`, `aalt`,
//! named anchors and value records, `GlyphClassDef`. `include` is filled in when the code is read
//! from a file, see [`Source`]. Skipped with a warning: tables other than `GDEF`, feature names and parameters, variable values.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use crate::gpos::{kern_hash, Anchor, PosLookup, PosSubtable, Val};
use crate::gsub::{ChainRule, LangSys, LayoutModel, Lookup, Subtable};
use crate::model::FontProject;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Class(String),
    Num(i32),
    Text(String),
    Sym(char),
}

/// `\00e9` in a name string is a character by its code.
fn unescape(s: &str) -> String {
    let mut units: Vec<u16> = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let code = rest.strip_prefix('\\').and_then(|r| r.get(..4)).and_then(|h| u16::from_str_radix(h, 16).ok());
        if let Some(u) = code {
            units.push(u);
            rest = &rest[5..];
        } else {
            units.extend(c.encode_utf16(&mut [0; 2]).iter());
            rest = &rest[c.len_utf8()..];
        }
    }
    String::from_utf16_lossy(&units)
}

fn escape(s: &str) -> String {
    s.encode_utf16().map(|u| if (32..127).contains(&u) && u != 34 && u != 92 { (u as u8 as char).to_string() } else { format!("\\{:04x}", u) }).collect()
}

fn lex(src: &str) -> Vec<(Tok, u32)> {
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut line) = (0, 1u32);
    let mut out = Vec::new();
    let word = |ch: char| ch.is_alphanumeric() || "._+*:~^!-/|".contains(ch);
    while i < c.len() {
        let ch = c[i];
        if ch == '\n' {
            line += 1;
        }
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '#' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '"' {
            i += 1;
            let from = i;
            while i < c.len() && c[i] != '"' {
                line += u32::from(c[i] == '\n');
                i += 1;
            }
            out.push((Tok::Text(c[from..i.min(c.len())].iter().collect()), line));
            i += 1;
        } else if ch == '-' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit()) || ch.is_ascii_digit() {
            let s = i;
            i += 1;
            while i < c.len() && word(c[i]) && !(c[i] == '-' || c[i] == ':') {
                i += 1;
            }
            let w: String = c[s..i].iter().collect();
            match w.parse::<f64>() {
                Ok(v) => out.push((Tok::Num(v.round() as i32), line)),
                Err(_) => out.push((Tok::Name(w), line)),
            }
        } else if ch == '@' || ch == '\\' || word(ch) && ch != '-' {
            let s = i + usize::from(ch == '@' || ch == '\\');
            i += 1;
            while i < c.len() && word(c[i]) {
                i += 1;
            }
            let w: String = c[s..i].iter().collect();
            out.push((
                match ch {
                    '@' => Tok::Class(w),
                    // `\123` is a CID, `\name` a glyph that looks like a keyword.
                    '\\' if w.chars().all(|d| d.is_ascii_digit()) => Tok::Name(format!("cid{:0>5}", w)),
                    '\\' => Tok::Name(format!("\\{}", w)),
                    _ => Tok::Name(w),
                },
                line,
            ));
        } else {
            out.push((Tok::Sym(ch), line));
            i += 1;
        }
    }
    out
}

/// Feature code with its `include` statements filled in, and the file and line each line is from.
#[derive(Default)]
pub struct Source {
    pub text: String,
    files: Vec<String>,
    /// Per line of `text`: which of `files`, and the line in it.
    lines: Vec<(usize, u32)>,
    /// Includes that could not be read. Their statements stay in the text.
    pub problems: Vec<String>,
}

/// More than any font needs, to stop files that include each other many times over.
const MAX_CODE: usize = 32 << 20;

impl Source {
    /// Fill in the includes of `text`, the content of `name`. A path is looked up from each of
    /// `bases`, then from the folder of the file that includes it. Nothing outside `root` is read.
    pub fn read(text: &str, name: &str, bases: &[PathBuf], root: &Path) -> Source {
        let mut s = Source { files: vec![name.to_string()], lines: vec![(0, 1)], ..Default::default() };
        s.add(text, 0, bases, &fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()), &mut Vec::new());
        s
    }

    /// A feature file, whose folder is also the limit for its includes.
    pub fn open(path: &Path) -> Result<Source, String> {
        let file = fs::canonicalize(path).map_err(|e| format!("{}: {}", path.display(), e))?;
        let text = read_code(&file).map_err(|e| format!("{}: {}", path.display(), e))?;
        let dir = file.parent().unwrap_or(&file).to_path_buf();
        let mut s = Source { files: vec![file.strip_prefix(&dir).unwrap_or(&file).display().to_string()], lines: vec![(0, 1)], ..Default::default() };
        s.add(&text, 0, &[dir.clone()], &dir, &mut vec![file]);
        Ok(s)
    }

    /// The file and line that line `n` of the text, counted from 1, is from.
    fn place(&self, n: u32) -> String {
        match self.lines.get((n as usize).saturating_sub(1)).or(self.lines.last()) {
            Some(&(f, line)) => format!("{}, line {}", self.files[f], line),
            None => format!("feature code, line {}", n),
        }
    }

    fn new_line(&mut self, file: usize, line: u32) {
        self.text.push('\n');
        self.lines.push((file, line));
    }

    fn add(&mut self, text: &str, file: usize, bases: &[PathBuf], root: &Path, open: &mut Vec<PathBuf>) {
        let (mut rest, mut line, mut before) = (text, 1u32, ' ');
        while let Some(ch) = rest.chars().next() {
            // Comments and strings go through whole.
            let whole = match ch {
                '#' => rest.find('\n').unwrap_or(rest.len()),
                '"' => rest[1..].find('"').map_or(rest.len(), |i| i + 2),
                _ => 0,
            };
            let statement = if ch == 'i' && !(before.is_alphanumeric() || "\\@._-".contains(before)) { include_path(rest) } else { None };
            if let Some((path, len)) = statement {
                match self.find(path, bases, root, open) {
                    Ok((found, code)) => {
                        self.files.push(found.strip_prefix(root).unwrap_or(&found).display().to_string());
                        let n = self.files.len() - 1;
                        if !self.text.is_empty() && !self.text.ends_with('\n') {
                            self.new_line(file, line);
                        }
                        self.text.push_str(&format!("# Included from {}", self.files[n].replace('\n', " ")));
                        self.new_line(n, 1);
                        open.push(found);
                        self.add(&code, n, bases, root, open);
                        open.pop();
                        line += rest[..len].matches('\n').count() as u32;
                        self.new_line(file, line);
                        (rest, before) = (&rest[len..], ' ');
                        continue;
                    }
                    Err(e) => self.problems.push(format!("{}, line {}: include({}): {}", self.files[file], line, path, e)),
                }
            }
            for c in rest[..whole.max(ch.len_utf8())].chars() {
                if c == '\n' {
                    line += 1;
                    self.new_line(file, line);
                } else {
                    self.text.push(c);
                }
            }
            rest = &rest[whole.max(ch.len_utf8())..];
            before = ch;
        }
    }

    fn find(&self, path: &str, bases: &[PathBuf], root: &Path, open: &[PathBuf]) -> Result<(PathBuf, String), String> {
        let own = open.last().and_then(|f| f.parent()).map(Path::to_path_buf);
        let found: Vec<PathBuf> = bases.iter().chain(&own).filter_map(|b| fs::canonicalize(b.join(path)).ok()).collect();
        // Links are followed before the check, so they cannot lead out either.
        let Some(file) = found.iter().find(|f| f.starts_with(root)) else {
            return Err(if found.is_empty() { "no such file".into() } else { format!("the file is outside the font's folder {}; copy it there", root.display()) });
        };
        if open.contains(file) {
            return Err("the file includes itself".into());
        }
        if open.len() >= 50 {
            return Err("files include each other too deeply".into());
        }
        let code = read_code(file)?;
        if self.text.len() + code.len() > MAX_CODE {
            return Err("the feature code gets too long".into());
        }
        Ok((file.clone(), code))
    }
}

fn read_code(file: &Path) -> Result<String, String> {
    let about = fs::metadata(file).map_err(|e| e.to_string())?;
    if !about.is_file() {
        return Err("not a file".into());
    }
    if about.len() > MAX_CODE as u64 {
        return Err("the feature code gets too long".into());
    }
    let text = String::from_utf8(fs::read(file).map_err(|e| e.to_string())?).map_err(|_| "not UTF-8 text")?;
    Ok(text.strip_prefix('\u{feff}').map_or(text.clone(), str::to_string))
}

/// The path of an `include(path);` that `s` starts with, and the length of the statement.
fn include_path(s: &str) -> Option<(&str, usize)> {
    let (path, after) = s.strip_prefix("include")?.trim_start().strip_prefix('(')?.split_once(')')?;
    let end = after.trim_start().strip_prefix(';').unwrap_or(after);
    let path = path.trim();
    (!path.is_empty() && !path.contains('\n')).then_some((path, s.len() - end.len()))
}

type Glyphs = Vec<String>;
type Key = (bool, String, String, String); // positioning?, script, language, feature

/// One position of a rule.
#[derive(Default, Clone)]
struct Slot {
    glyphs: Glyphs,
    /// Written as a class (`[...]` or `@name`), not as a single glyph.
    is_class: bool,
    marked: bool,
    value: Option<Val>,
    lookups: Vec<String>,
}

#[derive(Default)]
struct MarkBuild {
    classes: Vec<String>,
    /// Glyph -> per component, class -> anchor.
    bases: Vec<(String, Vec<BTreeMap<usize, (i16, i16)>>)>,
}

struct Compiler<'a> {
    project: &'a FontProject,
    source: &'a Source,
    t: Vec<(Tok, u32)>,
    i: usize,
    m: LayoutModel,
    warnings: Vec<String>,
    /// Warnings given, without their place: each is given once.
    warned: BTreeSet<String>,
    set_ids: HashMap<Vec<String>, u32>,
    classes: HashMap<String, Glyphs>,
    mark_classes: HashMap<String, Vec<(String, (i16, i16))>>,
    anchors: HashMap<String, (i16, i16)>,
    values: HashMap<String, Val>,
    systems: Vec<(String, String)>,
    named: HashMap<String, (bool, u16)>,
    marks: BTreeMap<u16, MarkBuild>,
    /// Lookups made for inline contextual rules: (owner, index, positioning).
    inline: Vec<(u16, u16, bool)>,
    feats: BTreeMap<Key, Vec<u16>>,
    required: BTreeSet<Key>,
    aalt: Vec<String>,
    /// Rules written inside `aalt` itself.
    aalt_rules: Vec<(String, Vec<String>)>,
    gdef: Option<BTreeMap<String, u16>>,
    // Where we are.
    feature: Option<String>,
    block: Option<String>,
    script: String,
    language: String,
    langs: Vec<(String, String)>,
    flag: u16,
    mark_set: Option<u16>,
    cur: Option<(bool, u16)>,
    new_subtable: bool,
}

impl<'a> Compiler<'a> {
    fn place(&self) -> String {
        self.source.place(self.t.get(self.i.min(self.t.len().saturating_sub(1))).map_or(0, |t| t.1))
    }

    fn err<T>(&self, msg: impl AsRef<str>) -> Result<T, String> {
        Err(format!("{}: {}", self.place(), msg.as_ref()))
    }

    fn warn(&mut self, msg: String) {
        if self.warnings.len() < 50 && self.warned.insert(msg.clone()) {
            // Code from a file says where; code typed in is in view.
            self.warnings.push(if self.source.files.is_empty() { msg } else { format!("{}: {}", self.place(), msg) });
        }
    }

    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i).map(|t| &t.0)
    }

    fn is_sym(&self, c: char) -> bool {
        self.peek() == Some(&Tok::Sym(c))
    }

    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Some(Tok::Name(n)) if n == w)
    }

    fn eat(&mut self, c: char) -> bool {
        let hit = self.is_sym(c);
        self.i += usize::from(hit);
        hit
    }

    fn eat_word(&mut self, w: &str) -> bool {
        let hit = self.is_word(w);
        self.i += usize::from(hit);
        hit
    }

    fn need(&mut self, c: char) -> Result<(), String> {
        if self.eat(c) { Ok(()) } else { self.err(format!("expected `{}`", c)) }
    }

    fn name(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(Tok::Name(n)) => {
                let n = n.clone();
                self.i += 1;
                Ok(n)
            }
            Some(Tok::Num(n)) => {
                let n = n.to_string();
                self.i += 1;
                Ok(n)
            }
            _ => self.err("expected a name"),
        }
    }

    fn tag(&mut self) -> Result<String, String> {
        Ok(format!("{:<4}", self.name()?))
    }

    fn num(&mut self) -> Result<i16, String> {
        match self.peek() {
            Some(Tok::Num(n)) => {
                let n = (*n).clamp(-32768, 32767) as i16;
                self.i += 1;
                Ok(n)
            }
            Some(Tok::Sym('(')) => self.err("variable values are not supported yet"),
            _ => self.err("expected a number"),
        }
    }

    /// Skip to the end of the statement, including any `{ ... }` in it.
    fn skip_statement(&mut self) {
        let mut depth = 0;
        while let Some(t) = self.peek() {
            let t = t.clone();
            self.i += 1;
            match t {
                Tok::Sym('{') => depth += 1,
                Tok::Sym('}') => depth -= 1,
                Tok::Sym(';') if depth <= 0 => return,
                _ => {}
            }
        }
    }

    fn glyph(&mut self, raw: &str) -> Option<String> {
        let n = raw.trim_start_matches('\\');
        if self.project.glyphs.contains_key(n) {
            return Some(n.to_string());
        }
        self.warn(format!("no glyph named `{}`", n));
        None
    }

    /// `a - z`, `a.sc - z.sc`, `cid00001 - cid00009`.
    fn range(&mut self, a: &str, b: &str) -> Glyphs {
        let (a, b) = (a.trim_start_matches('\\'), b.trim_start_matches('\\'));
        let p = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
        let s = a.chars().rev().zip(b.chars().rev()).take_while(|(x, y)| x == y).count().min(a.len().min(b.len()).saturating_sub(p));
        let (Some(ma), Some(mb)) = (a.get(p..a.len() - s), b.get(p..b.len() - s)) else { return Vec::new() };
        let (pre, post) = (&a[..p], &a[a.len() - s..]);
        let mut out = Vec::new();
        if let (Ok(x), Ok(y)) = (ma.parse::<u32>(), mb.parse::<u32>()) {
            for k in x..=y.min(x + 0xFFFF) {
                out.push(format!("{}{:0w$}{}", pre, k, post, w = ma.len()));
            }
        } else if let ([x], [y]) = (ma.as_bytes(), mb.as_bytes()) {
            out.extend((*x..=*y).map(|k| format!("{}{}{}", pre, k as char, post)));
        } else {
            self.warn(format!("`{} - {}` is not a glyph range", a, b));
        }
        out.into_iter().filter_map(|n| self.glyph(&n)).collect()
    }

    fn class_ref(&mut self, name: &str) -> Result<Glyphs, String> {
        if let Some(g) = self.classes.get(name) {
            return Ok(g.clone());
        }
        if let Some(m) = self.mark_classes.get(name) {
            return Ok(m.iter().map(|r| r.0.clone()).collect());
        }
        if let Some(m) = self.project.kerning_classes.get(name).or_else(|| self.project.kerning_classes.get(&format!("@{}", name))) {
            return Ok(m.clone());
        }
        self.err(format!("unknown class @{}", name))
    }

    fn at_glyphs(&self) -> bool {
        matches!(self.peek(), Some(Tok::Class(_) | Tok::Sym('[')))
            || matches!(self.peek(), Some(Tok::Name(n)) if !matches!(n.as_str(), "by" | "from" | "lookup" | "mark" | "ligComponent"))
    }

    /// A glyph, `@class` or `[ ... ]`. The flag tells whether it was written as a class.
    fn glyphs(&mut self) -> Result<(Glyphs, bool), String> {
        match self.peek().cloned() {
            Some(Tok::Class(n)) => {
                self.i += 1;
                Ok((self.class_ref(&n)?, true))
            }
            Some(Tok::Sym('[')) => {
                self.i += 1;
                let mut out = Vec::new();
                while !self.eat(']') {
                    match self.peek().cloned() {
                        Some(Tok::Class(n)) => {
                            self.i += 1;
                            out.extend(self.class_ref(&n)?);
                        }
                        Some(Tok::Name(n)) => {
                            self.i += 1;
                            if self.eat('-') {
                                let b = self.name()?;
                                out.extend(self.range(&n, &b));
                            } else if self.project.glyphs.contains_key(n.trim_start_matches('\\')) {
                                out.push(n.trim_start_matches('\\').to_string());
                            } else if let Some((a, b)) = n.split_once('-').filter(|(a, b)| !a.is_empty() && !b.is_empty()) {
                                out.extend(self.range(a, b));
                            } else {
                                out.extend(self.glyph(&n));
                            }
                        }
                        Some(Tok::Sym(',')) => self.i += 1,
                        _ => return self.err("expected a glyph or `]`"),
                    }
                }
                Ok((out, true))
            }
            _ => {
                let n = self.name()?;
                Ok((self.glyph(&n).into_iter().collect(), false))
            }
        }
    }

    fn value(&mut self) -> Result<Val, String> {
        if !self.eat('<') {
            let v = self.num()?;
            let vertical = matches!(self.feature.as_deref(), Some("vkrn" | "vpal" | "vhal" | "valt"));
            return Ok(if vertical { [0, 0, 0, v] } else { [0, 0, v, 0] });
        }
        if let Some(Tok::Name(n)) = self.peek().cloned() {
            self.i += 1;
            self.need('>')?;
            return match self.values.get(&n) {
                _ if n == "NULL" => Ok([0; 4]),
                Some(v) => Ok(*v),
                None => self.err(format!("unknown value record `{}`", n)),
            };
        }
        let mut v = [0; 4];
        for k in 0..4 {
            v[k] = self.num()?;
            if k == 0 && self.eat('>') {
                return Ok([0, 0, v[0], 0]);
            }
        }
        // Device tables follow; they only matter on low-resolution screens.
        while !self.eat('>') {
            if self.eat('<') {
                while !self.eat('>') {
                    self.i += 1;
                    if self.peek().is_none() {
                        return self.err("expected `>`");
                    }
                }
            } else if self.peek().is_none() {
                return self.err("expected `>`");
            } else {
                self.i += 1;
            }
        }
        Ok(v)
    }

    fn anchor(&mut self) -> Result<Anchor, String> {
        self.need('<')?;
        if !self.eat_word("anchor") {
            return self.err("expected `anchor`");
        }
        let a = match self.peek().cloned() {
            Some(Tok::Name(n)) => {
                self.i += 1;
                match self.anchors.get(&n) {
                    _ if n == "NULL" => None,
                    Some(a) => Some(*a),
                    None => return self.err(format!("unknown anchor `{}`", n)),
                }
            }
            _ => Some((self.num()?, self.num()?)),
        };
        let mut depth = 1;
        while depth > 0 {
            depth += match self.peek() {
                Some(Tok::Sym('<')) => 1,
                Some(Tok::Sym('>')) => -1,
                None => return self.err("expected `>`"),
                _ => 0,
            };
            self.i += 1;
        }
        Ok(a)
    }

    fn set(&mut self, g: &[String]) -> u32 {
        let mut k: Vec<String> = g.to_vec();
        k.sort();
        k.dedup();
        if let Some(&id) = self.set_ids.get(&k) {
            return id;
        }
        let id = self.m.sets.len() as u32;
        self.m.sets.push(k.clone());
        self.set_ids.insert(k, id);
        id
    }

    fn push_lookup(&mut self, pos: bool, kind: u16) -> u16 {
        let (flag, mark_set) = (self.flag, self.mark_set);
        if pos {
            self.m.pos_lookups.push(PosLookup { kind, flag, mark_set, kern: false, subtables: Vec::new() });
            self.m.pos_lookups.len() as u16 - 1
        } else {
            self.m.lookups.push(Lookup { kind, flag, mark_set, subtables: Vec::new() });
            self.m.lookups.len() as u16 - 1
        }
    }

    /// The lookup new rules of this kind go into.
    fn lookup(&mut self, pos: bool, kind: u16) -> Result<u16, String> {
        if let Some((p, i)) = self.cur {
            let (k, f, s) = if p {
                let l = &self.m.pos_lookups[i as usize];
                (l.kind, l.flag, l.mark_set)
            } else {
                let l = &self.m.lookups[i as usize];
                (l.kind, l.flag, l.mark_set)
            };
            if p == pos && f == self.flag && s == self.mark_set {
                if k == kind {
                    return Ok(i);
                }
                // A single rule fits among one-to-many rules and among ligatures.
                if !pos && matches!((k, kind), (2, 1) | (4, 1)) {
                    return Ok(i);
                }
                if !pos && matches!((k, kind), (1, 2) | (1, 4)) {
                    let l = &mut self.m.lookups[i as usize];
                    l.kind = kind;
                    for st in &mut l.subtables {
                        if let Subtable::Single(v) = st {
                            let v = std::mem::take(v).into_iter();
                            *st = if kind == 4 { Subtable::Ligature(v.map(|(a, b)| (vec![a], b)).collect()) } else { Subtable::Multiple(v.map(|(a, b)| (a, vec![b])).collect()) };
                        }
                    }
                    return Ok(i);
                }
            }
            if self.block.is_some() {
                return self.err("a lookup can only hold rules of one kind and one lookupflag");
            }
        }
        let i = self.push_lookup(pos, kind);
        self.cur = Some((pos, i));
        self.new_subtable = false;
        if let Some(b) = &self.block {
            self.named.insert(b.clone(), (pos, i));
        }
        self.use_lookup(pos, i);
        Ok(i)
    }

    /// Register a lookup with the current feature and language systems.
    fn use_lookup(&mut self, pos: bool, i: u16) {
        let Some(f) = self.feature.clone() else { return };
        for (s, l) in self.langs.clone() {
            let list = self.feats.entry((pos, s, l, f.clone())).or_default();
            if !list.contains(&i) {
                list.push(i);
            }
        }
    }

    // ---- Substitution ---------------------------------------------------------

    fn add_sub(&mut self, li: u16, rule: Subtable) {
        let kind = self.m.lookups[li as usize].kind;
        let subs = &mut self.m.lookups[li as usize].subtables;
        let rule = match rule {
            Subtable::Single(v) if kind == 2 => Subtable::Multiple(v.into_iter().map(|(a, b)| (a, vec![b])).collect()),
            Subtable::Single(v) if kind == 4 => Subtable::Ligature(v.into_iter().map(|(a, b)| (vec![a], b)).collect()),
            r => r,
        };
        fn merge<T>(v: &mut Vec<(String, T)>, n: Vec<(String, T)>) {
            for r in n {
                if !v.iter().any(|o| o.0 == r.0) {
                    v.push(r);
                }
            }
        }
        match (subs.first_mut(), rule) {
            (Some(Subtable::Single(v)), Subtable::Single(n)) => merge(v, n),
            (Some(Subtable::Multiple(v)), Subtable::Multiple(n)) | (Some(Subtable::Alternate(v)), Subtable::Alternate(n)) => merge(v, n),
            (Some(Subtable::Ligature(v)), Subtable::Ligature(n)) => {
                for r in n {
                    if !v.iter().any(|o| o.0 == r.0) {
                        v.push(r);
                    }
                }
            }
            (_, r) => subs.push(r),
        }
    }

    /// An inline lookup of chain lookup `owner` that can take these rules without a clash.
    fn inline_lookup(&mut self, owner: u16, pos: bool, kind: u16, clash: impl Fn(&Self, u16) -> bool) -> u16 {
        let fits = |s: &Self, i: u16| (if pos { s.m.pos_lookups[i as usize].kind } else { s.m.lookups[i as usize].kind }) == kind;
        if let Some(r) = self.inline.iter().find(|r| r.0 == owner && r.2 == pos && fits(self, r.1) && !clash(self, r.1)) {
            return r.1;
        }
        let i = self.push_lookup(pos, kind);
        self.inline.push((owner, i, pos));
        i
    }

    fn pattern(&mut self, values: bool) -> Result<Vec<Slot>, String> {
        let mut out: Vec<Slot> = Vec::new();
        while self.at_glyphs() {
            let (glyphs, is_class) = self.glyphs()?;
            let mut s = Slot { glyphs, is_class, marked: self.eat('\''), ..Default::default() };
            while self.eat_word("lookup") {
                s.lookups.push(self.name()?);
            }
            if values && (matches!(self.peek(), Some(Tok::Num(_))) || self.is_sym('<') || self.is_sym('(')) {
                s.value = Some(self.value()?);
            }
            out.push(s);
        }
        Ok(out)
    }

    /// Split a pattern into the sets before, at and after the marked glyphs.
    fn chain(&mut self, p: &[Slot]) -> Result<(ChainRule, usize), String> {
        let (from, to) = match (p.iter().position(|s| s.marked), p.iter().rposition(|s| s.marked)) {
            (Some(a), Some(b)) => (a, b + 1),
            _ => (0, 1.min(p.len())),
        };
        if p[from..to].iter().any(|s| !s.marked) && p.iter().any(|s| s.marked) {
            return self.err("the marked glyphs of a rule must be next to each other");
        }
        let ids: Vec<u32> = p.iter().map(|s| self.set(&s.glyphs)).collect();
        let mut back = ids[..from].to_vec();
        back.reverse();
        Ok((ChainRule { back, input: ids[from..to].to_vec(), look: ids[to..].to_vec(), actions: Vec::new() }, from))
    }

    fn named_actions(&mut self, p: &[Slot], from: usize, pos: bool, rule: &mut ChainRule) -> Result<(), String> {
        for (k, s) in p.iter().enumerate() {
            for n in &s.lookups {
                match self.named.get(n) {
                    Some(&(w, i)) if w == pos => rule.actions.push(((k - from) as u16, i)),
                    Some(_) => return self.err(format!("lookup `{}` is of the wrong kind here", n)),
                    None => return self.err(format!("unknown lookup `{}`", n)),
                }
            }
        }
        Ok(())
    }

    fn add_chain(&mut self, pos: bool, li: u16, rule: ChainRule) {
        // A rule with an empty class can never match.
        if rule.back.iter().chain(&rule.input).chain(&rule.look).any(|&s| self.m.sets[s as usize].is_empty()) {
            return;
        }
        if pos {
            self.m.pos_lookups[li as usize].subtables.push(PosSubtable::Chain(rule));
        } else {
            self.m.lookups[li as usize].subtables.push(Subtable::Chain(rule));
        }
    }

    fn substitute(&mut self, reverse: bool) -> Result<(), String> {
        let p = self.pattern(false)?;
        if p.is_empty() {
            return self.err("a rule needs glyphs");
        }
        let context = p.iter().any(|s| s.marked);
        let mut to: Vec<(Glyphs, bool)> = Vec::new();
        let (mut by, mut from) = (false, false);
        if self.eat_word("by") {
            by = true;
            if !self.eat_word("NULL") {
                while self.at_glyphs() {
                    to.push(self.glyphs()?);
                }
            }
        } else if self.eat_word("from") {
            from = true;
            to.push(self.glyphs()?);
        }
        self.need(';')?;
        if !by && !from && !context {
            return self.err("expected `by` or `from`");
        }
        let old: Vec<&Slot> = if context { p.iter().filter(|s| s.marked).collect() } else { p.iter().collect() };
        if old.iter().any(|s| s.glyphs.is_empty()) || to.iter().any(|t| t.0.is_empty()) {
            return Ok(()); // its glyphs are missing: already reported
        }

        if reverse {
            let (rule, at) = self.chain(&p)?;
            let map = self.pairs(&p[at].glyphs, &to.first().cloned().unwrap_or_default().0)?;
            let li = self.lookup(false, 8)?;
            self.m.lookups[li as usize].subtables.push(Subtable::Reverse { back: rule.back, look: rule.look, map });
            return Ok(());
        }
        let rule = if from {
            let [one] = old.as_slice() else { return self.err("alternates replace one glyph") };
            Some((3, Subtable::Alternate(one.glyphs.iter().map(|g| (g.clone(), to[0].0.clone())).collect())))
        } else if !by {
            None
        } else if let ([one], [t]) = (old.as_slice(), to.as_slice()) {
            Some((1, Subtable::Single(self.pairs(&one.glyphs, &t.0)?)))
        } else if let [one] = old.as_slice() {
            let v = one
                .glyphs
                .iter()
                .enumerate()
                .map(|(k, g)| (g.clone(), to.iter().map(|t| t.0[if t.0.len() == one.glyphs.len() { k } else { 0 }].clone()).collect()))
                .collect();
            Some((2, Subtable::Multiple(v)))
        } else if let [t] = to.as_slice() {
            let mut seqs: Vec<Vec<String>> = vec![Vec::new()];
            for s in &old {
                seqs = seqs.iter().flat_map(|q| s.glyphs.iter().map(move |g| q.iter().cloned().chain([g.clone()]).collect())).collect();
                if seqs.len() > 60_000 {
                    return self.err("this ligature rule expands to too many combinations");
                }
            }
            Some((4, Subtable::Ligature(seqs.into_iter().map(|q| (q, t.0[0].clone())).collect())))
        } else {
            return self.err("many glyphs cannot be replaced by many");
        };
        if !context {
            let Some((kind, sub)) = rule else { return Ok(()) };
            if self.feature.as_deref() == Some("aalt") {
                match sub {
                    Subtable::Single(v) => self.aalt_rules.extend(v.into_iter().map(|(a, b)| (a, vec![b]))),
                    Subtable::Alternate(v) => self.aalt_rules.extend(v),
                    _ => return self.err("aalt replaces one glyph by one glyph"),
                }
                return Ok(());
            }
            let li = self.lookup(false, kind)?;
            self.add_sub(li, sub);
            return Ok(());
        }
        let li = self.lookup(false, 6)?;
        let (mut chain, at) = self.chain(&p)?;
        self.named_actions(&p, at, false, &mut chain)?;
        if let Some((kind, sub)) = rule {
            let keys = |s: &Subtable| -> Vec<(Vec<String>, Vec<String>)> {
                match s {
                    Subtable::Single(v) => v.iter().map(|r| (vec![r.0.clone()], vec![r.1.clone()])).collect(),
                    Subtable::Multiple(v) | Subtable::Alternate(v) => v.iter().map(|r| (vec![r.0.clone()], r.1.clone())).collect(),
                    Subtable::Ligature(v) => v.iter().map(|r| (r.0.clone(), vec![r.1.clone()])).collect(),
                    _ => Vec::new(),
                }
            };
            let new = keys(&sub);
            let i = self.inline_lookup(li, false, kind, |s, i| {
                s.m.lookups[i as usize].subtables.iter().flat_map(keys).any(|(k, v)| new.iter().any(|(a, b)| *a == k && *b != v))
            });
            self.add_sub(i, sub);
            chain.actions.push((0, i));
        }
        self.add_chain(false, li, chain);
        Ok(())
    }

    fn pairs(&mut self, a: &[String], b: &[String]) -> Result<Vec<(String, String)>, String> {
        if b.len() != 1 && a.len() != b.len() {
            return self.err(format!("the classes have different sizes ({} and {})", a.len(), b.len()));
        }
        Ok(a.iter().enumerate().map(|(k, g)| (g.clone(), b[if b.len() == 1 { 0 } else { k }].clone())).collect())
    }

    // ---- Positioning ------------------------------------------------------------

    fn mark_refs(&mut self, li: u16, comp: &mut BTreeMap<usize, (i16, i16)>) -> Result<(), String> {
        while self.is_sym('<') {
            let a = self.anchor()?;
            if !self.eat_word("mark") {
                continue; // `<anchor NULL>` of a ligature component without marks
            }
            let Some(Tok::Class(c)) = self.peek().cloned() else { return self.err("expected a mark class") };
            self.i += 1;
            if !self.mark_classes.contains_key(&c) {
                return self.err(format!("unknown mark class @{}", c));
            }
            let b = self.marks.entry(li).or_default();
            let k = b.classes.iter().position(|x| *x == c).unwrap_or_else(|| {
                b.classes.push(c);
                b.classes.len() - 1
            });
            if let Some(a) = a {
                comp.entry(k).or_insert(a);
            }
        }
        Ok(())
    }

    fn position(&mut self, enumerate: bool) -> Result<(), String> {
        if self.eat_word("cursive") {
            let (g, _) = self.glyphs()?;
            let (a, b) = (self.anchor()?, self.anchor()?);
            self.need(';')?;
            let li = self.lookup(true, 3)?;
            let subs = &mut self.m.pos_lookups[li as usize].subtables;
            if subs.is_empty() {
                subs.push(PosSubtable::Cursive(Vec::new()));
            }
            if let Some(PosSubtable::Cursive(v)) = subs.first_mut() {
                v.extend(g.into_iter().map(|n| (n, a, b)));
            }
            return Ok(());
        }
        for (word, kind) in [("base", 4), ("ligature", 5), ("mark", 6)] {
            // `base` could also be a glyph name.
            let next_is_glyphs = matches!(self.t.get(self.i + 1).map(|t| &t.0), Some(Tok::Name(_) | Tok::Class(_) | Tok::Sym('[')));
            if !(self.is_word(word) && next_is_glyphs) {
                continue;
            }
            self.i += 1;
            let (g, _) = self.glyphs()?;
            let li = self.lookup(true, kind)?;
            let mut comps = vec![BTreeMap::new()];
            loop {
                let last = comps.len() - 1;
                let mut c = std::mem::take(&mut comps[last]);
                self.mark_refs(li, &mut c)?;
                comps[last] = c;
                if !self.eat_word("ligComponent") {
                    break;
                }
                comps.push(BTreeMap::new());
            }
            self.need(';')?;
            let b = self.marks.entry(li).or_default();
            for n in g {
                match b.bases.iter_mut().find(|x| x.0 == n) {
                    Some(x) => {
                        for (have, new) in x.1.iter_mut().zip(&comps) {
                            for (k, a) in new {
                                have.entry(*k).or_insert(*a);
                            }
                        }
                    }
                    None => b.bases.push((n, comps.clone())),
                }
            }
            return Ok(());
        }

        let mut p = self.pattern(true)?;
        self.need(';')?;
        if p.is_empty() {
            return self.err("a rule needs glyphs");
        }
        if p.iter().any(|s| s.marked) {
            // A value at the very end belongs to the last marked glyph.
            let last = p.len() - 1;
            if !p[last].marked && p.iter().filter(|s| s.marked).all(|s| s.value.is_none()) {
                let v = p[last].value.take();
                if let Some(k) = p.iter().rposition(|s| s.marked) {
                    p[k].value = v;
                }
            }
            if p.iter().any(|s| s.glyphs.is_empty()) {
                return Ok(());
            }
            let li = self.lookup(true, 8)?;
            let (mut chain, at) = self.chain(&p)?;
            self.named_actions(&p, at, true, &mut chain)?;
            for (k, s) in p.iter().enumerate().filter(|(_, s)| s.marked) {
                let Some(v) = s.value else { continue };
                let new: Vec<(String, Val)> = s.glyphs.iter().map(|g| (g.clone(), v)).collect();
                let i = self.inline_lookup(li, true, 1, |c, i| {
                    c.m.pos_lookups[i as usize].subtables.iter().any(|st| matches!(st, PosSubtable::Single(o) if o.iter().any(|a| new.iter().any(|b| a.0 == b.0 && a.1 != b.1))))
                });
                self.add_single_pos(i, new);
                chain.actions.push(((k - at) as u16, i));
            }
            chain.actions.sort();
            self.add_chain(true, li, chain);
            return Ok(());
        }
        if p.iter().any(|s| s.glyphs.is_empty()) {
            return Ok(());
        }
        match p.as_slice() {
            [one] => {
                let v = one.value.unwrap_or([0; 4]);
                let li = self.lookup(true, 1)?;
                self.add_single_pos(li, one.glyphs.iter().map(|g| (g.clone(), v)).collect());
            }
            [a, b] => {
                // `A V -60` puts the value on the first glyph, `A -60 V -10` one on each.
                let (v1, v2) = match (a.value, b.value) {
                    (Some(x), y) => (x, y.unwrap_or([0; 4])),
                    (None, Some(y)) => (y, [0; 4]),
                    _ => return self.err("a pair needs a value"),
                };
                let li = self.lookup(true, 2)?;
                if enumerate || (!a.is_class && !b.is_class) {
                    let rules: Vec<_> = a.glyphs.iter().flat_map(|x| b.glyphs.iter().map(move |y| (x.clone(), y.clone(), v1, v2))).collect();
                    let subs = &mut self.m.pos_lookups[li as usize].subtables;
                    if !matches!(subs.first(), Some(PosSubtable::Pair(_))) {
                        subs.insert(0, PosSubtable::Pair(Vec::new()));
                    }
                    if let Some(PosSubtable::Pair(v)) = subs.first_mut() {
                        for r in rules {
                            if !v.iter().any(|o| o.0 == r.0 && o.1 == r.1) {
                                v.push(r);
                            }
                        }
                    }
                } else {
                    self.add_class_pair(li, &a.glyphs, &b.glyphs, v1, v2);
                }
            }
            _ => return self.err("position at most two glyphs, or mark the glyphs with '"),
        }
        Ok(())
    }

    fn add_single_pos(&mut self, li: u16, new: Vec<(String, Val)>) {
        let subs = &mut self.m.pos_lookups[li as usize].subtables;
        if subs.is_empty() {
            subs.push(PosSubtable::Single(Vec::new()));
        }
        if let Some(PosSubtable::Single(v)) = subs.first_mut() {
            for r in new {
                if !v.iter().any(|o| o.0 == r.0) {
                    v.push(r);
                }
            }
        }
    }

    /// Class pairs share a subtable while their classes are equal or do not touch.
    fn add_class_pair(&mut self, li: u16, a: &[String], b: &[String], v1: Val, v2: Val) {
        let (ia, ib) = (self.set(a), self.set(b));
        let fits = |sets: &[Vec<String>], list: &[u32], id: u32| {
            list.contains(&id) || list.iter().all(|&o| sets[o as usize].iter().all(|g| sets[id as usize].binary_search(g).is_err()))
        };
        let fresh = std::mem::take(&mut self.new_subtable);
        let sets = &self.m.sets;
        let subs = &mut self.m.pos_lookups[li as usize].subtables;
        let ok = !fresh && matches!(subs.last(), Some(PosSubtable::PairClass { first, second, .. }) if fits(sets, first, ia) && fits(sets, second, ib));
        if !ok {
            subs.push(PosSubtable::PairClass { first: Vec::new(), second: Vec::new(), values: Vec::new() });
        }
        let Some(PosSubtable::PairClass { first, second, values }) = subs.last_mut() else { return };
        let zero = ([0; 4], [0; 4]);
        if !second.contains(&ib) {
            // One more column at the end of every row.
            let w = second.len() + 1;
            for r in (1..=first.len()).rev() {
                values.insert(r * w, zero);
            }
            second.push(ib);
        }
        let w = second.len() + 1;
        if !first.contains(&ia) {
            first.push(ia);
            values.resize(first.len() * w, zero);
        }
        if let (Some(r), Some(c)) = (first.iter().position(|&x| x == ia), second.iter().position(|&x| x == ib)) {
            let cell = &mut values[r * w + c + 1];
            if *cell == zero {
                *cell = (v1, v2);
            }
        }
    }

    // ---- Statements -------------------------------------------------------------

    fn lookupflag(&mut self) -> Result<(), String> {
        (self.flag, self.mark_set) = (0, None);
        if let Some(Tok::Num(n)) = self.peek() {
            self.flag = *n as u16;
            self.i += 1;
            return self.need(';');
        }
        while !self.eat(';') {
            match self.name()?.as_str() {
                "RightToLeft" => self.flag |= 1,
                "IgnoreBaseGlyphs" => self.flag |= 2,
                "IgnoreLigatures" => self.flag |= 4,
                "IgnoreMarks" => self.flag |= 8,
                "MarkAttachmentType" => {
                    let (g, _) = self.glyphs()?;
                    let found = g.first().and_then(|n| self.m.mark_attach.get(n)).copied();
                    let id = found.unwrap_or_else(|| self.m.mark_attach.values().max().map_or(1, |m| m + 1));
                    for n in g {
                        self.m.mark_attach.entry(n).or_insert(id);
                    }
                    self.flag |= id << 8;
                }
                "UseMarkFilteringSet" => {
                    let (mut g, _) = self.glyphs()?;
                    g.sort();
                    g.dedup();
                    let id = self.m.mark_sets.iter().position(|s| *s == g).unwrap_or_else(|| {
                        self.m.mark_sets.push(g);
                        self.m.mark_sets.len() - 1
                    });
                    self.flag |= 0x10;
                    self.mark_set = Some(id as u16);
                }
                other => return self.err(format!("unknown lookupflag `{}`", other)),
            }
        }
        Ok(())
    }

    /// Statements may repeat: they add or remove the script's default lookups and keep the rest.
    fn set_language(&mut self, lang: String, include: bool, required: bool) {
        self.cur = None;
        self.language = lang.clone();
        let Some(f) = self.feature.clone() else { return };
        for pos in [false, true] {
            let default = self.feats.get(&(pos, self.script.clone(), "dflt".into(), f.clone())).cloned().unwrap_or_default();
            let key = (pos, self.script.clone(), lang.clone(), f.clone());
            if required {
                self.required.insert(key.clone());
            }
            let list = self.feats.entry(key).or_default();
            list.retain(|i| !default.contains(i));
            if lang == "dflt" || include {
                list.extend(default);
            }
        }
        self.langs = vec![(self.script.clone(), lang)];
    }

    /// Statements up to the closing brace (or the end of the text at top level).
    fn statements(&mut self) -> Result<(), String> {
        while let Some(t) = self.peek().cloned() {
            match t {
                Tok::Sym('}') => return Ok(()),
                Tok::Sym(';') => self.i += 1,
                Tok::Class(n) => {
                    self.i += 1;
                    self.need('=')?;
                    let g = self.glyphs()?.0;
                    self.need(';')?;
                    self.classes.insert(n, g);
                }
                Tok::Name(w) => self.statement(&w)?,
                _ => return self.err("expected a statement"),
            }
        }
        Ok(())
    }

    fn end_block(&mut self, name: &str) -> Result<(), String> {
        self.need('}')?;
        let end = self.name()?;
        if end.trim() != name.trim() {
            return self.err(format!("expected `}} {};`", name.trim()));
        }
        self.need(';')
    }

    fn statement(&mut self, word: &str) -> Result<(), String> {
        self.i += 1;
        match word {
            "languagesystem" => {
                let s = (self.tag()?, self.tag()?);
                self.need(';')?;
                if !self.systems.contains(&s) {
                    self.systems.push(s);
                }
            }
            "feature" => {
                let tag = self.tag()?;
                if self.feature.is_some() {
                    self.aalt.push(tag); // `feature liga;` inside aalt
                    return self.need(';');
                }
                self.eat_word("useExtension");
                self.need('{')?;
                self.feature = Some(tag.clone());
                self.langs = if self.systems.is_empty() { vec![("DFLT".into(), "dflt".into())] } else { self.systems.clone() };
                (self.script, self.language) = self.langs.iter().min().cloned().unwrap_or_default();
                (self.flag, self.mark_set, self.cur) = (0, None, None);
                // Repeated blocks of a feature add up, but each sees only its own defaults.
                let before: Vec<(Key, Vec<u16>)> = self.feats.iter().filter(|(k, _)| k.3 == tag).map(|(k, v)| (k.clone(), v.clone())).collect();
                self.feats.retain(|k, _| k.3 != tag);
                self.statements()?;
                self.end_block(&tag)?;
                for (k, mut v) in before {
                    let list = self.feats.entry(k).or_default();
                    list.retain(|i| !v.contains(i));
                    v.append(list);
                    *list = v;
                }
                (self.feature, self.flag, self.mark_set, self.cur) = (None, 0, None, None);
            }
            "lookup" => {
                let name = self.name()?;
                if self.eat(';') {
                    let Some(&(pos, i)) = self.named.get(&name) else { return self.err(format!("unknown lookup `{}`", name)) };
                    self.cur = None;
                    self.use_lookup(pos, i);
                    return Ok(());
                }
                self.eat_word("useExtension");
                self.need('{')?;
                if self.block.is_some() {
                    return self.err("lookup blocks cannot be nested");
                }
                self.block = Some(name.clone());
                self.cur = None;
                if self.feature.is_none() {
                    (self.flag, self.mark_set) = (0, None);
                }
                self.statements()?;
                self.end_block(&name)?;
                (self.block, self.cur) = (None, None);
                if self.feature.is_none() {
                    (self.flag, self.mark_set) = (0, None);
                }
                // An empty lookup may still be named by a rule.
                if !self.named.contains_key(&name) {
                    let i = self.push_lookup(false, 1);
                    self.named.insert(name, (false, i));
                }
            }
            "script" => {
                let script = self.tag()?;
                self.need(';')?;
                if script != self.script || self.language != "dflt" {
                    (self.flag, self.mark_set) = (0, None);
                }
                self.script = script;
                self.set_language("dflt".into(), true, false);
            }
            "language" => {
                let lang = self.tag()?;
                let (mut include, mut required) = (true, false);
                while !self.eat(';') {
                    match self.name()?.as_str() {
                        "exclude_dflt" | "excludeDFLT" => include = false,
                        "include_dflt" | "includeDFLT" => {}
                        "required" => required = true,
                        other => return self.err(format!("unexpected `{}`", other)),
                    }
                }
                self.set_language(lang, include, required);
            }
            "lookupflag" => self.lookupflag()?,
            "subtable" => {
                self.new_subtable = true;
                self.need(';')?;
            }
            "sub" | "substitute" => self.substitute(false)?,
            "rsub" | "reversesub" => self.substitute(true)?,
            "pos" | "position" => self.position(false)?,
            "enum" | "enumerate" => {
                self.i += 1; // pos
                self.position(true)?;
            }
            "ignore" => {
                let pos = matches!(self.name()?.as_str(), "pos" | "position");
                loop {
                    let p = self.pattern(false)?;
                    if p.is_empty() {
                        return self.err("a rule needs glyphs");
                    }
                    if p.iter().all(|s| !s.glyphs.is_empty()) {
                        let li = self.lookup(pos, if pos { 8 } else { 6 })?;
                        let (rule, _) = self.chain(&p)?;
                        self.add_chain(pos, li, rule);
                    }
                    if !self.eat(',') {
                        break;
                    }
                }
                self.need(';')?;
            }
            "markClass" => {
                let g = self.glyphs()?.0;
                let a = self.anchor()?;
                let Some(Tok::Class(c)) = self.peek().cloned() else { return self.err("expected a mark class") };
                self.i += 1;
                self.need(';')?;
                let a = a.unwrap_or((0, 0));
                self.mark_classes.entry(c).or_default().extend(g.into_iter().map(|n| (n, a)));
            }
            "anchorDef" => {
                let a = (self.num()?, self.num()?);
                if self.eat_word("contourpoint") {
                    self.num()?;
                }
                let n = self.name()?;
                self.need(';')?;
                self.anchors.insert(n, a);
            }
            "valueRecordDef" => {
                let v = self.value()?;
                let n = self.name()?;
                self.need(';')?;
                self.values.insert(n, v);
            }
            "table" if self.is_word("GDEF") => {
                self.i += 1;
                self.need('{')?;
                while !self.is_sym('}') {
                    if !self.eat_word("GlyphClassDef") {
                        if self.peek().is_none() {
                            return self.err("expected `}`");
                        }
                        self.skip_statement();
                        continue;
                    }
                    let mut map = BTreeMap::new();
                    for class in 1..=4 {
                        if self.at_glyphs() {
                            for g in self.glyphs()?.0 {
                                map.insert(g, class);
                            }
                        }
                        self.eat(',');
                    }
                    self.need(';')?;
                    self.gdef = Some(map);
                }
                self.end_block("GDEF")?;
            }
            "anon" | "anonymous" => {
                let tag = self.name()?;
                while let Some(t) = self.peek().cloned() {
                    self.i += 1;
                    if t == Tok::Sym('}') && self.eat_word(&tag) {
                        break;
                    }
                }
            }
            "include" => {
                self.i -= 1;
                self.warn("`include` was skipped: it works in code read from a file, such as load_features(path)".into());
                self.skip_statement();
            }
            "featureNames" | "cvParameters" if self.feature.is_some() => {
                // The first name for Windows English (also what a bare string means) is kept.
                let tag = self.feature.clone().unwrap_or_default();
                let start = self.i;
                self.skip_statement();
                let (mut label, mut k) = (word == "featureNames", start);
                while k < self.i {
                    match &self.t[k].0 {
                        Tok::Name(n) if n == "FeatUILabelNameID" => label = true,
                        Tok::Name(n) if n.starts_with("FeatUI") || n.starts_with("Sample") || n.starts_with("Param") => label = false,
                        Tok::Text(text) if label => {
                            let ids: Vec<i32> = self.t[start..k].iter().rev().map_while(|t| match &t.0 {
                                Tok::Num(v) => Some(*v),
                                Tok::Name(h) => i32::from_str_radix(h.strip_prefix("0x")?, 16).ok(),
                                _ => None,
                            }).collect();
                            if ids.is_empty() || ids == [3] || ids == [0x409, 1, 3] {
                                self.m.set_names.entry(tag.clone()).or_insert_with(|| unescape(text));
                            }
                        }
                        _ => {}
                    }
                    k += 1;
                }
            }
            "table" | "featureNames" | "cvParameters" | "parameters" | "sizemenuname" | "name" | "conditionset" | "variation" => {
                let what = if word == "table" { format!("table {}", self.name()?) } else { word.to_string() };
                self.warn(format!("`{}` was skipped", what));
                self.skip_statement();
            }
            other => {
                self.i -= 1;
                return self.err(format!("unknown statement `{}`", other));
            }
        }
        Ok(())
    }

    // ---- Assembly ---------------------------------------------------------------

    fn finish(mut self) -> (LayoutModel, Vec<String>) {
        // Mark positioning lookups.
        for (li, b) in std::mem::take(&mut self.marks) {
            let mut marks: Vec<crate::gpos::MarkRec> = Vec::new();
            for (k, c) in b.classes.iter().enumerate() {
                for (g, a) in &self.mark_classes[c] {
                    if !marks.iter().any(|m| m.0 == *g) {
                        marks.push((g.clone(), k as u16, *a));
                    }
                }
            }
            let n = b.classes.len();
            let row = |c: &BTreeMap<usize, (i16, i16)>| -> Vec<Anchor> { (0..n).map(|k| c.get(&k).copied()).collect() };
            let l = &mut self.m.pos_lookups[li as usize];
            let one = || b.bases.iter().map(|(g, c)| (g.clone(), row(&c[0]))).collect();
            l.subtables.push(match l.kind {
                4 => PosSubtable::MarkBase { marks, bases: one() },
                6 => PosSubtable::MarkMark { marks, bases: one() },
                _ => PosSubtable::MarkLig { marks, ligs: b.bases.iter().map(|(g, c)| (g.clone(), c.iter().map(row).collect())).collect() },
            });
        }
        // Longer ligatures are tried first.
        for st in self.m.lookups.iter_mut().flat_map(|l| l.subtables.iter_mut()) {
            if let Subtable::Ligature(v) = st {
                v.sort_by_key(|r| std::cmp::Reverse(r.0.len()));
            }
        }
        self.build_aalt();
        // A feature is a tag with a list of lookups; language systems share equal ones.
        for pos in [false, true] {
            let mut features: Vec<(String, Vec<u16>)> = Vec::new();
            let mut systems: BTreeMap<(String, String), LangSys> = BTreeMap::new();
            for ((_, s, l, tag), list) in self.feats.iter().filter(|(k, v)| k.0 == pos && !v.is_empty()) {
                let mut list = list.clone();
                list.sort_unstable();
                let entry = (tag.clone(), list);
                let fi = features.iter().position(|f| *f == entry).unwrap_or_else(|| {
                    features.push(entry);
                    features.len() - 1
                }) as u16;
                let ls = systems.entry((s.clone(), l.clone())).or_insert_with(|| LangSys { script: s.clone(), lang: l.clone(), required: None, features: Vec::new() });
                if self.required.contains(&(pos, s.clone(), l.clone(), tag.clone())) {
                    ls.required = Some(fi);
                } else {
                    ls.features.push(fi);
                }
            }
            let systems = systems.into_values().collect();
            if pos {
                (self.m.pos_features, self.m.pos_langsys) = (features, systems);
            } else {
                (self.m.features, self.m.langsys) = (features, systems);
            }
        }
        // Glyph classes: given, or marks from the mark classes.
        self.m.glyph_class = self.gdef.take().unwrap_or_else(|| self.mark_classes.values().flatten().map(|(g, _)| (g.clone(), 3)).collect());
        // Kerning drawn in the app is added unless the code has its own `kern`.
        let own_kern = self.m.pos_features.iter().any(|f| f.0 == "kern" && f.1.iter().any(|&i| self.m.pos_lookups[i as usize].kind == 2));
        if own_kern && !self.project.kerning_pairs.is_empty() {
            // The same kerning is also stored as pairs: editing those replaces these lookups.
            for i in self.m.pos_features.iter().filter(|f| f.0 == "kern").flat_map(|f| f.1.clone()).collect::<Vec<_>>() {
                let l = &mut self.m.pos_lookups[i as usize];
                l.kern = l.kind == 2;
            }
        }
        self.m.kern_hash = if own_kern { kern_hash(self.project) } else { 0 };
        (self.m, self.warnings)
    }

    /// `aalt`: everything the listed features can turn a glyph into.
    fn build_aalt(&mut self) {
        let mut alts: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (g, to) in std::mem::take(&mut self.aalt_rules) {
            let list = alts.entry(g).or_default();
            for t in to {
                if !list.contains(&t) {
                    list.push(t);
                }
            }
        }
        for tag in std::mem::take(&mut self.aalt) {
            let mut lookups: BTreeSet<u16> = self.feats.iter().filter(|(k, _)| !k.0 && k.3 == tag).flat_map(|(_, v)| v.iter().copied()).collect();
            for li in lookups.clone() {
                for st in &self.m.lookups[li as usize].subtables {
                    if let Subtable::Chain(r) = st {
                        lookups.extend(r.actions.iter().map(|a| a.1));
                    }
                }
            }
            for st in lookups.iter().flat_map(|&i| &self.m.lookups[i as usize].subtables) {
                let rules: Vec<(&String, Vec<String>)> = match st {
                    Subtable::Single(v) => v.iter().map(|r| (&r.0, vec![r.1.clone()])).collect(),
                    Subtable::Alternate(v) => v.iter().map(|r| (&r.0, r.1.clone())).collect(),
                    Subtable::Ligature(v) => v.iter().filter(|r| r.0.len() == 1).map(|r| (&r.0[0], vec![r.1.clone()])).collect(),
                    _ => continue,
                };
                for (g, to) in rules {
                    let list = alts.entry(g.clone()).or_default();
                    for t in to {
                        if !list.contains(&t) {
                            list.push(t);
                        }
                    }
                }
            }
        }
        if alts.is_empty() {
            return;
        }
        let (one, many): (Vec<_>, Vec<_>) = alts.into_iter().partition(|(_, v)| v.len() == 1);
        (self.flag, self.mark_set) = (0, None);
        self.feature = Some("aalt".into());
        self.langs = if self.systems.is_empty() { vec![("DFLT".into(), "dflt".into())] } else { self.systems.clone() };
        if !one.is_empty() {
            let i = self.push_lookup(false, 1);
            self.add_sub(i, Subtable::Single(one.into_iter().map(|(g, mut v)| (g, v.remove(0))).collect()));
            self.use_lookup(false, i);
        }
        if !many.is_empty() {
            let i = self.push_lookup(false, 3);
            self.add_sub(i, Subtable::Alternate(many));
            self.use_lookup(false, i);
        }
        self.feature = None;
    }
}

/// Compile feature code against the glyphs of a project. Returns the layout and warnings.
pub fn compile(text: &str, project: &FontProject) -> Result<(LayoutModel, Vec<String>), String> {
    compile_source(&Source { text: text.to_string(), ..Default::default() }, project)
}

fn compile_source(source: &Source, project: &FontProject) -> Result<(LayoutModel, Vec<String>), String> {
    let mut c = Compiler {
        project,
        source,
        t: lex(&source.text),
        i: 0,
        m: LayoutModel::default(),
        warnings: Vec::new(),
        warned: BTreeSet::new(),
        set_ids: HashMap::new(),
        classes: HashMap::new(),
        mark_classes: HashMap::new(),
        anchors: HashMap::new(),
        values: HashMap::new(),
        systems: Vec::new(),
        named: HashMap::new(),
        marks: BTreeMap::new(),
        inline: Vec::new(),
        feats: BTreeMap::new(),
        required: BTreeSet::new(),
        aalt: Vec::new(),
        aalt_rules: Vec::new(),
        gdef: None,
        feature: None,
        block: None,
        script: "DFLT".into(),
        language: "dflt".into(),
        langs: Vec::new(),
        flag: 0,
        mark_set: None,
        cur: None,
        new_subtable: false,
    };
    c.statements()?;
    if c.peek().is_some() {
        return c.err("unexpected `}`");
    }
    Ok(c.finish())
}

/// Make `code` the feature code of the font. On a mistake the font keeps what it had.
pub fn replace(project: &mut FontProject, code: &str) -> Result<String, String> {
    replace_source(project, Source { text: code.to_string(), ..Default::default() })
}

/// Make a feature file the feature code of the font, with everything it includes.
pub fn replace_from_file(project: &mut FontProject, path: &Path) -> Result<String, String> {
    let source = Source::open(path)?;
    match source.problems.as_slice() {
        [] => replace_source(project, source),
        [first, more @ ..] => Err(first.clone() + &and_more(more.len())),
    }
}

fn and_more(n: usize) -> String {
    if n == 0 { String::new() } else { format!(" (and {} more)", n) }
}

fn replace_source(project: &mut FontProject, source: Source) -> Result<String, String> {
    let (m, warnings) = compile_source(&source, project)?;
    let n = m.features.len() + m.pos_features.len();
    let rules = m.rule_count();
    project.layout = m;
    project.opentype_fea = source.text;
    let note = warnings.first().map_or(String::new(), |w| format!("; {} warnings, first: {}", warnings.len(), w));
    Ok(format!("{} features, {} rules{}", n, rules, note))
}

/// Like [`adopt`] for a font just read from `path`: fills in the includes and notes in the project
/// what could not be read. Includes stay inside `root`, or the folder of the font without one.
pub fn adopt_from(project: &mut FontProject, path: &Path, root: Option<&Path>) {
    if !project.layout.is_empty() || project.opentype_fea.trim().is_empty() {
        return;
    }
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let folder = path.parent().unwrap_or(&path).to_path_buf();
    let kind = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    // The UFO specification counts from the folder the UFO is in; many people count from the file.
    let (name, bases) = match kind.as_str() {
        "ufo" => ("features.fea", vec![folder.clone(), path.clone()]),
        "fontra" => ("features.txt", vec![path.clone(), folder.clone()]),
        _ => ("feature code", vec![folder.clone()]),
    };
    let source = Source::read(&project.opentype_fea, name, &bases, root.unwrap_or(&folder));
    let mut notes = source.problems.clone();
    match compile_source(&source, project) {
        Ok((m, warnings)) => {
            if m.features.len() + m.pos_features.len() > 0 {
                project.layout = m;
            }
            // Includes that failed were already named.
            notes.extend(warnings.into_iter().filter(|w| source.problems.is_empty() || !w.contains("`include`")));
        }
        Err(e) => notes.push(format!("{}. The features are not used until this is put right", e)),
    }
    project.opentype_fea = source.text;
    if let [first, more @ ..] = notes.as_slice() {
        project.notes.push(first.clone() + &and_more(more.len()));
        project.notes.extend(more.iter().take(20).cloned());
    }
}

/// Compile the project's own feature code into its layout when nothing was imported yet.
/// Returns a line for the status bar; the code itself is kept.
pub fn adopt(project: &mut FontProject) -> Option<String> {
    if !project.layout.is_empty() || project.opentype_fea.trim().is_empty() {
        return None;
    }
    Some(match compile(&project.opentype_fea, project) {
        Ok((m, warnings)) => {
            let n = m.features.len() + m.pos_features.len();
            if n > 0 {
                project.layout = m;
            }
            match warnings.first() {
                Some(w) => format!("{} features compiled; {} warnings, first: {}", n, warnings.len(), w),
                None => format!("{} features compiled", n),
            }
        }
        Err(e) => e,
    })
}

// =============================================================================
// Writing
// =============================================================================

fn class_text(g: &[String]) -> String {
    match g {
        [one] => one.clone(),
        many => format!("[{}]", many.join(" ")),
    }
}

fn value_text(v: &Val) -> String {
    if v[0] == 0 && v[1] == 0 && v[3] == 0 { v[2].to_string() } else { format!("<{} {} {} {}>", v[0], v[1], v[2], v[3]) }
}

fn anchor_text(a: &Anchor) -> String {
    a.map_or("<anchor NULL>".to_string(), |(x, y)| format!("<anchor {} {}>", x, y))
}

/// Write the layout as feature code that any FEA compiler reads.
pub fn write(m: &LayoutModel) -> String {
    let mut s = String::from("# Feature code written by GlyphForge\n");
    let mut systems: BTreeSet<(bool, &str, bool, &str)> = BTreeSet::new();
    for l in m.langsys.iter().chain(&m.pos_langsys) {
        // DFLT first, and each script's default language first.
        systems.insert((l.script != "DFLT", &l.script, l.lang != "dflt", &l.lang));
        systems.insert((l.script != "DFLT", &l.script, false, "dflt"));
    }
    for (_, script, _, lang) in &systems {
        let _ = writeln!(s, "languagesystem {} {};", script, lang);
    }
    // Lookups without rules are left out, and so is every mention of them.
    let has_sub = |i: u16| m.lookups.get(i as usize).is_some_and(|l| !l.subtables.is_empty());
    let has_pos = |i: u16| m.pos_lookups.get(i as usize).is_some_and(|l| !l.subtables.is_empty());
    let set = |id: &u32| class_text(m.sets.get(*id as usize).map_or(&[][..], |v| v));
    let chain = |r: &ChainRule, verb: &str, prefix: &str| -> String {
        let live: Vec<(u16, u16)> = r.actions.iter().copied().filter(|a| if verb == "pos" { has_pos(a.1) } else { has_sub(a.1) }).collect();
        let mut p: Vec<String> = r.back.iter().rev().map(&set).collect();
        for (k, id) in r.input.iter().enumerate() {
            let mut t = format!("{}'", set(id));
            for a in live.iter().filter(|a| a.0 as usize == k) {
                let _ = write!(t, " lookup {}{}", prefix, a.1);
            }
            p.push(t);
        }
        p.extend(r.look.iter().map(&set));
        format!("  {}{} {};\n", if live.is_empty() { "ignore " } else { "" }, verb, p.join(" "))
    };
    let flags = |flag: u16, mark_set: Option<u16>| -> String {
        let mut f: Vec<String> = [(1, "RightToLeft"), (2, "IgnoreBaseGlyphs"), (4, "IgnoreLigatures"), (8, "IgnoreMarks")]
            .iter()
            .filter(|(b, _)| flag & b != 0)
            .map(|(_, n)| n.to_string())
            .collect();
        if flag >> 8 != 0 {
            let g: Vec<String> = m.mark_attach.iter().filter(|(_, &c)| c == flag >> 8).map(|(n, _)| n.clone()).collect();
            f.push(format!("MarkAttachmentType [{}]", g.join(" ")));
        }
        if let (true, Some(g)) = (flag & 0x10 != 0, mark_set.and_then(|i| m.mark_sets.get(i as usize))) {
            f.push(format!("UseMarkFilteringSet [{}]", g.join(" ")));
        }
        if f.is_empty() { String::new() } else { format!("  lookupflag {};\n", f.join(" ")) }
    };

    // Lookups that contextual rules call must come first.
    fn order(n: usize, deps: impl Fn(usize) -> Vec<usize>) -> Vec<usize> {
        fn visit(i: usize, deps: &impl Fn(usize) -> Vec<usize>, state: &mut [bool], out: &mut Vec<usize>) {
            if i < state.len() && !state[i] {
                state[i] = true;
                for d in deps(i) {
                    visit(d, deps, state, out);
                }
                out.push(i);
            }
        }
        let (mut state, mut out) = (vec![false; n], Vec::new());
        (0..n).for_each(|i| visit(i, &deps, &mut state, &mut out));
        out
    }

    for i in order(m.lookups.len(), |i| m.lookups[i].subtables.iter().flat_map(|t| if let Subtable::Chain(r) = t { r.actions.iter().map(|a| a.1 as usize).collect() } else { Vec::new() }).collect()) {
        if !has_sub(i as u16) {
            continue;
        }
        let l = &m.lookups[i];
        let _ = write!(s, "\nlookup SUB_{} {{\n{}", i, flags(l.flag, l.mark_set));
        for st in &l.subtables {
            match st {
                Subtable::Single(v) => v.iter().for_each(|(a, b)| s.push_str(&format!("  sub {} by {};\n", a, b))),
                Subtable::Multiple(v) => v.iter().for_each(|(a, b)| s.push_str(&format!("  sub {} by {};\n", a, if b.is_empty() { "NULL".into() } else { b.join(" ") }))),
                Subtable::Alternate(v) => v.iter().for_each(|(a, b)| s.push_str(&format!("  sub {} from [{}];\n", a, b.join(" ")))),
                Subtable::Ligature(v) => v.iter().for_each(|(a, b)| s.push_str(&format!("  sub {} by {};\n", a.join(" "), b))),
                Subtable::Chain(r) => s.push_str(&chain(r, "sub", "SUB_")),
                Subtable::Reverse { back, look, map } => {
                    let (a, b): (Vec<String>, Vec<String>) = map.iter().cloned().unzip();
                    let side = |v: Vec<String>| v.join(" ");
                    let _ = writeln!(s, "  rsub {} [{}]' {} by [{}];", side(back.iter().rev().map(&set).collect()), a.join(" "), side(look.iter().map(&set).collect()), b.join(" "));
                }
            }
        }
        let _ = writeln!(s, "}} SUB_{};", i);
    }

    for i in order(m.pos_lookups.len(), |i| m.pos_lookups[i].subtables.iter().flat_map(|t| if let PosSubtable::Chain(r) = t { r.actions.iter().map(|a| a.1 as usize).collect() } else { Vec::new() }).collect()) {
        if !has_pos(i as u16) {
            continue;
        }
        let l = &m.pos_lookups[i];
        let mut body = flags(l.flag, l.mark_set);
        // Mark classes of this lookup. Subtables that place a mark the same way share its class:
        // within one lookup a mark may belong to one class only.
        let mut names: BTreeMap<(usize, u16), String> = BTreeMap::new();
        let mut placed: HashMap<(&str, (i16, i16)), String> = HashMap::new();
        for (si, st) in l.subtables.iter().enumerate() {
            let (PosSubtable::MarkBase { marks, .. } | PosSubtable::MarkMark { marks, .. } | PosSubtable::MarkLig { marks, .. }) = st else { continue };
            for (g, c, a) in marks {
                if let Some(n) = placed.get(&(g.as_str(), *a)) {
                    names.entry((si, *c)).or_insert_with(|| n.clone());
                }
            }
            for (g, c, a) in marks {
                let n = names.entry((si, *c)).or_insert_with(|| format!("@MARK_{}_{}_{}", i, si, c)).clone();
                placed.entry((g.as_str(), *a)).or_insert_with(|| {
                    let _ = writeln!(s, "markClass {} <anchor {} {}> {};", g, a.0, a.1, n);
                    n
                });
            }
        }
        for (si, st) in l.subtables.iter().enumerate() {
            let refs = |row: &[Anchor]| -> String {
                row.iter().enumerate().filter_map(|(c, a)| names.get(&(si, c as u16)).filter(|_| a.is_some()).map(|n| format!(" {} mark {}", anchor_text(a), n))).collect()
            };
            match st {
                PosSubtable::Single(v) => v.iter().for_each(|(g, v)| body.push_str(&format!("  pos {} {};\n", g, value_text(v)))),
                PosSubtable::Pair(v) => v.iter().for_each(|(a, b, v, w)| {
                    body.push_str(&if *w == [0; 4] { format!("  pos {} {} {};\n", a, b, value_text(v)) } else { format!("  pos {} {} {} {};\n", a, value_text(v), b, value_text(w)) })
                }),
                PosSubtable::PairClass { first, second, values } => {
                    if si > 0 {
                        body.push_str("  subtable;\n");
                    }
                    let bracket = |id: &u32| format!("[{}]", m.sets[*id as usize].join(" "));
                    for (r, a) in first.iter().enumerate() {
                        for (c, b) in second.iter().enumerate() {
                            let (v, w) = values[r * (second.len() + 1) + c + 1];
                            if (v, w) != ([0; 4], [0; 4]) {
                                body.push_str(&if w == [0; 4] {
                                    format!("  pos {} {} {};\n", bracket(a), bracket(b), value_text(&v))
                                } else {
                                    format!("  pos {} {} {} {};\n", bracket(a), value_text(&v), bracket(b), value_text(&w))
                                });
                            }
                        }
                    }
                }
                PosSubtable::Cursive(v) => v.iter().for_each(|(g, a, b)| body.push_str(&format!("  pos cursive {} {} {};\n", g, anchor_text(a), anchor_text(b)))),
                PosSubtable::MarkBase { bases, .. } | PosSubtable::MarkMark { bases, .. } => {
                    let word = if matches!(st, PosSubtable::MarkBase { .. }) { "base" } else { "mark" };
                    bases.iter().filter(|b| b.1.iter().any(|a| a.is_some())).for_each(|(g, row)| body.push_str(&format!("  pos {} {}{};\n", word, g, refs(row))));
                }
                PosSubtable::MarkLig { ligs, .. } => {
                    for (g, comps) in ligs {
                        let c: Vec<String> = comps.iter().map(|r| Some(refs(r)).filter(|t| !t.is_empty()).unwrap_or_else(|| " <anchor NULL>".into())).collect();
                        body.push_str(&format!("  pos ligature {}{};\n", g, c.join("\n    ligComponent")));
                    }
                }
                PosSubtable::Chain(r) => body.push_str(&chain(r, "pos", "POS_")),
            }
        }
        let _ = write!(s, "\nlookup POS_{} {{\n{}}} POS_{};\n", i, body, i);
    }

    // Features, language by language.
    let tags: BTreeSet<&String> = m.features.iter().chain(&m.pos_features).map(|f| &f.0).collect();
    for tag in tags {
        let mut body = String::new();
        let mut script = "";
        for (_, sc, _, lang) in &systems {
            let mut uses = String::new();
            let mut required = false;
            for (features, langsys, prefix) in [(&m.features, &m.langsys, "SUB_"), (&m.pos_features, &m.pos_langsys, "POS_")] {
                let Some(ls) = langsys.iter().find(|l| l.script == *sc && l.lang == *lang) else { continue };
                for &f in ls.features.iter().chain(&ls.required) {
                    if let Some((_, list)) = features.get(f as usize).filter(|x| x.0 == *tag) {
                        required |= ls.required == Some(f);
                        list.iter().filter(|&&i| if prefix == "SUB_" { has_sub(i) } else { has_pos(i) }).for_each(|i| uses.push_str(&format!("    lookup {}{};\n", prefix, i)));
                    }
                }
            }
            if script != *sc && (*lang == "dflt" || !uses.is_empty()) {
                let _ = writeln!(body, "  script {};", sc);
                script = *sc;
            }
            if *lang != "dflt" {
                let _ = writeln!(body, "  language {} exclude_dflt{};", lang, if required { " required" } else { "" });
            }
            body.push_str(&uses);
        }
        if tag == "aalt" {
            // Script statements are not allowed here: it applies to every language system.
            let used: BTreeSet<u16> = m.features.iter().filter(|f| f.0 == "aalt").flat_map(|f| f.1.iter().copied()).filter(|&i| has_sub(i)).collect();
            body = used.iter().map(|i| format!("  lookup SUB_{};\n", i)).collect();
        }
        if let Some(n) = m.set_names.get(tag) {
            let name = format!("name \"{}\";", escape(n));
            let block = if tag.starts_with("cv") { format!("  cvParameters {{\n    FeatUILabelNameID {{ {} }};\n  }};\n", name) } else { format!("  featureNames {{ {} }};\n", name) };
            body.insert_str(0, &block);
        }
        if body.contains("lookup ") {
            let _ = write!(s, "\nfeature {} {{\n{}}} {};\n", tag, body, tag);
        }
    }
    if !m.glyph_class.is_empty() {
        let c = |k: u16| -> String {
            let g: Vec<&str> = m.glyph_class.iter().filter(|(_, &v)| v == k).map(|(n, _)| n.as_str()).collect();
            if g.is_empty() { String::new() } else { format!("[{}]", g.join(" ")) }
        };
        let _ = write!(s, "\ntable GDEF {{\n  GlyphClassDef {}, {}, {}, {};\n}} GDEF;\n", c(1), c(2), c(3), c(4));
    }
    s
}

/// Feature code for a source file: the project's own text while it still says the same as the
/// layout, otherwise code written from the layout. `kerning` keeps imported kerning lookups in
/// the code while nobody edited the kerning; formats that also store kerning pairs and would
/// apply both leave them out.
pub fn source_text(project: &FontProject, kerning: bool) -> String {
    if project.layout.is_empty() {
        return project.opentype_fea.clone();
    }
    match compile(&project.opentype_fea, project) {
        Ok((m, _)) if !project.opentype_fea.trim().is_empty() && LayoutModel { kern_hash: 0, ..m.clone() } == LayoutModel { kern_hash: 0, ..project.layout.clone() } => project.opentype_fea.clone(),
        _ => {
            let mut m = project.layout.clone();
            if !kerning || m.kern_hash != kern_hash(project) {
                for l in m.pos_lookups.iter_mut().filter(|l| l.kern) {
                    l.subtables.clear();
                }
            }
            write(&m)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Glyph;

    fn font() -> FontProject {
        let mut p = FontProject::new("T");
        for n in "a b c d e f i x a.alt b.alt c.alt f_i f_f_i acute grave A V T one two".split(' ') {
            p.glyphs.insert(n.into(), Glyph::new(n, None));
        }
        p
    }

    const CODE: &str = r#"
        languagesystem DFLT dflt;
        languagesystem latn TRK;
        @low = [a - c]; # a range
        @alt = [a.alt b.alt c.alt];
        markClass [acute grave] <anchor 10 500> @TOP;
        lookup swap { sub @low by @alt; } swap;
        feature liga {
            sub f i by f_i;
            sub f f i by f_f_i;
            script latn;
            language TRK exclude_dflt;
            sub f f i by x;
        } liga;
        feature calt {
            ignore sub d a' b, e a';
            sub [d e] @low' lookup swap x;
            sub one' two by x;
            sub a' b' by f_i;
        } calt;
        feature salt { sub a from [a.alt b.alt]; } salt;
        feature kern { lookupflag IgnoreMarks; pos A V -60; pos [A T] [V a] -20; pos [A T] [b] -10; } kern;
        feature mark { pos base a <anchor 200 510> mark @TOP; } mark;
        feature aalt { feature salt; } aalt;
    "#;

    #[test]
    fn set_names_survive_code_font_and_project() {
        let mut p = crate::opentype::seed_demo_project();
        let code = "feature ss01 {\n  featureNames { name 1 \"Mac\"; name 3 1 0x409 \"Open \\00e9 \\0022A\\0022\"; };\n  sub A by O;\n} ss01;\nfeature cv02 {\n  cvParameters { FeatUILabelNameID { name \"Round\"; }; FeatUITooltipTextNameID { name \"tip\"; }; Character 0x41; };\n  sub O by A;\n} cv02;";
        replace(&mut p, code).unwrap();
        let want: BTreeMap<String, String> = [("ss01", "Open é \"A\""), ("cv02", "Round")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        assert_eq!(p.layout.set_names, want);
        assert_eq!(compile(&write(&p.layout), &p).unwrap().0.set_names, want);
        assert_eq!(crate::gsub::layout_from_text(&crate::gsub::layout_to_text(&p.layout)).set_names, want);
        for font in [crate::ttf_compiler::compile_static_ttf(&p, "Regular"), crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap(), crate::otf_cff::compile_static_otf(&p, "Regular")] {
            assert_eq!(crate::importers::import_ttf_bytes(&font).unwrap().layout.set_names, want);
        }
        crate::features::add_rule(&mut p, "ss01", "name \"Plain\"").unwrap();
        assert_eq!(p.layout.set_names["ss01"], "Plain");
        assert!(crate::features::add_rule(&mut p, "ss07", "name X").is_err());
    }

    #[test]
    fn code_compiles_to_the_expected_layout() {
        let (m, w) = compile(CODE, &font()).unwrap();
        assert!(w.is_empty(), "{:?}", w);
        let tags: Vec<&str> = m.features.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(tags.iter().filter(|t| **t == "liga").count(), 2);
        assert!(tags.contains(&"aalt") && tags.contains(&"calt"));
        assert_eq!(m.pos_lookups[0].flag, 8);
        let PosSubtable::PairClass { first, second, values } = &m.pos_lookups[0].subtables[1] else { panic!() };
        assert_eq!((first.len(), second.len()), (1, 2));
        assert_eq!((values[1].0[2], values[2].0[2]), (-20, -10));
        assert_eq!(m.glyph_class.get("acute"), Some(&3));
        let Subtable::Ligature(v) = &m.lookups[1].subtables[0] else { panic!() };
        assert_eq!(v[0].0.len(), 3, "longest ligature first");
    }

    #[test]
    fn written_code_compiles_to_the_same_layout() {
        let p = font();
        let (m, _) = compile(CODE, &p).unwrap();
        let (again, w) = compile(&write(&m), &p).unwrap();
        assert!(w.is_empty(), "{:?}\n{}", w, write(&m));
        assert_eq!(again.rule_count(), m.rule_count());
        assert_eq!(write(&again), write(&compile(&write(&again), &p).unwrap().0));
    }

    #[test]
    fn includes_are_read_and_mistakes_in_them_have_a_file_and_line() {
        let top = std::env::temp_dir().join(format!("gf-include-{}", std::process::id()));
        let dir = top.join("font");
        fs::create_dir_all(dir.join("parts/deep")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("main.fea", "# include(no.fea);\ninclude ( parts/classes.fea ) ;\nfeature liga { include(parts/liga.fea) } liga;\nfeature salt { sub @low by @alt; } salt;");
        write("parts/classes.fea", "@low = [a b];\ninclude(deep/more.fea);\n");
        write("parts/deep/more.fea", "@alt = [a.alt b.alt];");
        write("parts/liga.fea", "\u{feff}sub f i by f_i;\nsub zz by a;");
        let mut p = font();
        let said = replace_from_file(&mut p, &dir.join("main.fea")).unwrap();
        assert!(said.starts_with("2 features, 3 rules") && said.contains("parts/liga.fea, line 2: no glyph named `zz`"), "{said}");
        // The code stands on its own now.
        assert_eq!(compile(&p.opentype_fea, &p).unwrap().0.rule_count(), 3);
        assert_eq!(p.opentype_fea.matches("include(").count(), 1, "only the comment: {}", p.opentype_fea);

        // Mistakes, in the included file and after it.
        write("parts/liga.fea", "sub f i by f_i;\nsub f i = f_i;");
        let e = replace_from_file(&mut p, &dir.join("main.fea")).unwrap_err();
        assert!(e.starts_with("parts/liga.fea, line 2: "), "{e}");
        write("parts/liga.fea", "");
        write("late.fea", "include(parts/deep/more.fea);\n\nfeature x");
        assert!(replace_from_file(&mut p, &dir.join("late.fea")).unwrap_err().starts_with("late.fea, line 3: "));

        // Circles, missing files, and ways out of the folder.
        write("a.fea", "include(b.fea);");
        write("b.fea", "\ninclude(a.fea);");
        fs::write(top.join("secret.fea"), "@x = [a];").unwrap();
        write("c.fea", "include(../secret.fea);");
        write("d.fea", "\n\ninclude(gone.fea);");
        let mut cases = vec![("a.fea", "b.fea, line 2: include(a.fea): the file includes itself"), ("c.fea", "c.fea, line 1: include(../secret.fea): the file is outside"), ("d.fea", "d.fea, line 3: include(gone.fea): no such file")];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(top.join("secret.fea"), dir.join("link.fea")).unwrap();
            write("e.fea", "include(link.fea);");
            cases.push(("e.fea", "e.fea, line 1: include(link.fea): the file is outside"));
        }
        let before = p.opentype_fea.clone();
        for (file, want) in cases {
            let e = replace_from_file(&mut p, &dir.join(file)).unwrap_err();
            assert!(e.starts_with(want), "{e}");
        }
        assert_eq!(p.opentype_fea, before);

        // In a UFO, paths count from the folder it is in. What fails is noted, the rest is used.
        let ufo = dir.join("T.ufo");
        p.glyphs.values_mut().for_each(|g| {
            g.layers.insert("Regular".into(), crate::model::GlyphLayer::new("Regular", 500.0, Vec::new()));
        });
        crate::formats_io::export_ufo_v3(&p, "Regular", &ufo).unwrap();
        fs::write(ufo.join("features.fea"), "include(parts/classes.fea);\ninclude(gone.fea);\nfeature salt { sub @low by @alt; } salt;").unwrap();
        let back = crate::formats_io::open_any(&ufo).unwrap();
        assert_eq!(back.layout.rule_count(), 2, "{:?}", back.notes);
        assert_eq!(back.notes, ["features.fea, line 2: include(gone.fea): no such file"]);
        assert!(back.opentype_fea.contains("include(gone.fea);"));
        fs::remove_dir_all(&top).ok();
    }

    #[test]
    fn mistakes_are_reported_with_their_line() {
        let p = font();
        assert!(compile("feature liga {\n sub f i = f_i;\n} liga;", &p).unwrap_err().contains("line 2"));
        assert!(compile("feature liga { sub @no by a; } liga;", &p).unwrap_err().contains("@no"));
        assert!(compile("feature liga { sub f i by f_i;", &p).is_err());
        let (_, w) = compile("feature liga { sub q by a; } liga;", &p).unwrap();
        assert_eq!(w, ["no glyph named `q`"]);
    }
}
