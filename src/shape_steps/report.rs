//! The steps of a run, and how they are written as text.

use super::syllabic;
use super::plan::{masks, plan, Kind, Pause, Piece};
use super::*;

/// A glyph as it stands before or after a step. `x` and `y` are its offset, as drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub name: String,
    pub width: i32,
    pub x: i32,
    pub y: i32,
    /// This step changed it.
    pub touched: bool,
}

/// One lookup that did something, or one thing the shaper does by itself.
#[derive(Debug, Clone)]
pub struct Step {
    /// `true` for positioning; `None` when no lookup is involved.
    pub lookup: Option<(bool, u16)>,
    pub tags: Vec<String>,
    pub title: String,
    pub matches: Vec<Match>,
    pub before: Vec<Cell>,
    pub after: Vec<Cell>,
    /// Positions count from here on.
    pub placed: bool,
}

/// A part of the text with one script and direction.
#[derive(Debug, Clone)]
pub struct Run {
    pub text: String,
    pub head: String,
    pub rtl: bool,
    pub start: Vec<Cell>,
    pub steps: Vec<Step>,
    /// Lookups of the features in use that found nothing, in order.
    pub idle: Vec<(bool, u16)>,
    /// The last glyphs, in reading order.
    pub last: Vec<Cell>,
    pub notes: Vec<String>,
    /// Compared with the shaper that draws text in the app: `None` when that was not possible.
    pub same: Option<bool>,
}

impl Shaping {
    fn cells(&self, g: &[G], rtl: bool, placed: bool) -> Vec<Cell> {
        let mut g = g.to_vec();
        if placed {
            settle(&mut g, rtl);
        }
        // Before positioning every glyph has the width it is drawn with.
        let own = |g: &G| g.width.unwrap_or_else(|| self.widths.get(g.gid as usize).copied().unwrap_or(0));
        g.iter().map(|g| Cell { name: self.name(g.gid).into(), width: if placed { g.adv } else { own(g) }, x: g.dx, y: g.dy, touched: false }).collect()
    }

    fn step(&self, b: &mut Buf, rtl: bool, before: &[G], old: Vec<Cell>, placed: bool) -> Step {
        let mut after = self.cells(&b.g, rtl, placed);
        for (c, g) in after.iter_mut().zip(&b.g) {
            c.touched = match old.get(g.src) {
                Some(o) => (&o.name, o.width, o.x, o.y) != (&c.name, c.width, c.x, c.y) || b.g.iter().filter(|x| x.src == g.src).count() > 1,
                None => true,
            } || before.get(g.src).is_some_and(|x| x.lig_id != g.lig_id && g.lig_base);
        }
        Step { lookup: None, tags: Vec::new(), title: String::new(), matches: std::mem::take(&mut b.found), before: old, after, placed }
    }

    fn lookup_kind(&self, pos: bool, i: u16) -> &'static str {
        if pos {
            crate::features::POS_KINDS.get(self.m.pos_lookups[i as usize].kind as usize).copied().unwrap_or("?")
        } else {
            crate::features::SUB_KINDS.get(self.m.lookups[i as usize].kind as usize).copied().unwrap_or("?")
        }
    }

    pub(super) fn run(&self, p: &Piece, opt: &ShapeOptions) -> Run {
        let plan = plan(self, p, opt);
        let mut b = Buf { g: self.first(p, &plan), seed: 1, ..Buf::default() };
        masks(&mut b.g, p, &plan);
        let mut run = Run { text: p.text.clone(), head: String::new(), rtl: p.rtl, start: self.cells(&b.g, p.rtl, false), steps: Vec::new(), idle: Vec::new(), last: Vec::new(), notes: Vec::new(), same: None };
        let shown = |t: &Option<String>, lang: &str| t.as_deref().map_or("none".to_string(), |t| format!("{}/{}", t.trim(), lang));
        run.head = format!(
            "{}{}, rules of {} for GSUB and {} for GPOS",
            if p.script.is_empty() { "no script" } else { p.script.trim() },
            if p.rtl { ", right to left (glyphs are listed in reading order)" } else { "" },
            shown(&plan.script[0], &plan.lang[0]),
            shown(&plan.script[1], &plan.lang[1])
        );

        for (lookups, pause) in &plan.stages {
            for l in lookups {
                let Some(how) = plan.how(self, false, p.rtl, l) else { continue };
                self.one(&mut b, &mut run, &how, &l.tags);
            }
            if *pause != Pause::None {
                self.mark_places(&mut b);
                let before = b.g.clone();
                let title = match plan.kind {
                    Kind::Khmer | Kind::Myanmar | Kind::Universal => syllabic::pause(self, &plan, &p.script, *pause, &mut b),
                    _ => indic::pause(self, &plan, &p.script, *pause, &mut b),
                };
                if let Some(title) = title {
                    if before.iter().map(|g| g.gid).ne(b.g.iter().map(|g| g.gid)) {
                        let old = self.cells(&before, p.rtl, false);
                        let mut step = self.step(&mut b, p.rtl, &before, old, false);
                        for (i, (c, g)) in step.after.iter_mut().zip(&b.g).enumerate() {
                            c.touched = g.src != i || g.ch == 0x25CC;
                        }
                        step.title = title.into();
                        run.steps.push(step);
                    }
                }
            }
        }

        for g in &mut b.g {
            g.adv = g.width.unwrap_or_else(|| self.widths.get(g.gid as usize).copied().unwrap_or(0));
        }
        let early = matches!(plan.kind, Kind::Universal | Kind::Myanmar);
        let zero = !matches!(plan.kind, Kind::Indic | Kind::Khmer | Kind::Hangul);
        if zero && early {
            self.no_width(&mut b, &mut run, plan.has_pos);
        }
        for l in &plan.pos {
            let Some(how) = plan.how(self, true, p.rtl, l) else { continue };
            self.one(&mut b, &mut run, &how, &l.tags);
        }
        if zero && !early {
            self.no_width(&mut b, &mut run, plan.has_pos);
        }
        self.hide(&mut b, &mut run);
        settle(&mut b.g, p.rtl);
        run.last = self.cells(&b.g, p.rtl, true);
        if b.calls > MAX_CALLS || b.g.len() > MAX_GLYPHS {
            run.notes.push("stopped: the rules call each other without end".into());
        }
        self.compare(p, opt, &plan, &mut run);
        run
    }

    fn mark_places(&self, b: &mut Buf) {
        b.g.iter_mut().enumerate().for_each(|(i, g)| g.src = i);
    }

    /// Run a lookup and keep what it did.
    fn one(&self, b: &mut Buf, run: &mut Run, how: &How, tags: &[String]) {
        self.mark_places(b);
        let before = b.g.clone();
        self.run_lookup(b, how);
        if b.found.is_empty() {
            run.idle.push((how.pos, how.lookup));
            return;
        }
        let old = self.cells(&before, run.rtl, how.pos);
        let mut step = self.step(b, run.rtl, &before, old, how.pos);
        step.lookup = Some((how.pos, how.lookup));
        step.tags = tags.to_vec();
        step.title = self.lookup_kind(how.pos, how.lookup).into();
        run.steps.push(step);
    }

    fn no_width(&self, b: &mut Buf, run: &mut Run, has_pos: bool) {
        if !b.g.iter().any(|g| g.is_mark() && g.adv != 0) {
            return;
        }
        self.mark_places(b);
        let before = b.g.clone();
        for g in b.g.iter_mut().filter(|g| g.is_mark()) {
            if !has_pos && !run.rtl {
                g.dx -= g.adv;
            }
            g.adv = 0;
        }
        let old = self.cells(&before, run.rtl, true);
        let mut step = self.step(b, run.rtl, &before, old, true);
        step.title = "marks take no width".into();
        run.steps.push(step);
    }

    fn hide(&self, b: &mut Buf, run: &mut Run) {
        // Glyphs that were substituted show, whatever they came from.
        let hidden = |g: &G| g.ignorable && !g.substituted;
        if !b.g.iter().any(hidden) {
            return;
        }
        self.mark_places(b);
        let before = b.g.clone();
        let space = self.cmap.get(&0x20).copied();
        for g in b.g.iter_mut().filter(|g| hidden(g)) {
            (g.adv, g.dx, g.dy) = (0, 0, 0);
            g.gid = space.unwrap_or(g.gid);
        }
        if space.is_none() {
            // Taken out: what is attached across the gap must be placed first.
            settle(&mut b.g, run.rtl);
            b.g.retain(|g| !hidden(g));
        }
        let old = self.cells(&before, run.rtl, true);
        let mut step = self.step(b, run.rtl, &before, old, true);
        step.title = "joiners and other hidden characters take no space".into();
        run.steps.push(step);
    }

    /// Hold the result against the shaper that draws text in the app.
    fn compare(&self, p: &Piece, opt: &ShapeOptions, plan: &plan::Plan, run: &mut Run) {
        let missing = match plan.kind {
            Kind::Hangul => "the features ljmo, vjmo and tjmo of separate jamo are not followed",
            _ => "",
        };
        if !missing.is_empty() {
            run.notes.push(missing.into());
        }
        if run.steps.iter().any(|s| s.tags.iter().any(|t| t == "stch")) {
            run.notes.push("stretching marks (stch) are not followed to the end".into());
        }
        if p.forced {
            run.notes.push("not compared: the script was given by you, and the app shapes by the script of the letters".into());
            return;
        }
        let mut got = min_engine::text::shape_font_line(&self.font, &p.text, &opt.features, opt.language.as_deref()).unwrap_or_default();
        if p.rtl {
            got.reverse();
        }
        let theirs: Vec<Cell> = got.iter().map(|g| Cell { name: self.name(g.gid).into(), width: g.advance, x: g.dx, y: g.dy, touched: false }).collect();
        let same = theirs == run.last;
        run.same = Some(same);
        if same {
            return;
        }
        let names = |c: &[Cell]| c.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        if names(&theirs) == names(&run.last) && !plan.has_pos {
            // The font has no positioning for this script, so the shaper places marks by their size.
            let mut after = theirs.clone();
            after.iter_mut().zip(&run.last).for_each(|(a, b)| a.touched = a != b);
            run.steps.push(Step { lookup: None, tags: Vec::new(), title: "the font has no positioning for this script: the shaper places the marks by their size".into(), matches: Vec::new(), before: run.last.clone(), after, placed: true });
            run.last = theirs;
            run.same = Some(true);
            return;
        }
        run.notes.push(format!("the app's shaper ends with other glyphs or positions: {}", window(&theirs, 0, theirs.len(), true)));
        if matches!(plan.kind, Kind::Universal | Kind::Myanmar) {
            run.notes.push("the steps follow HarfBuzz; the app's shaper is behind it for signs after punctuation and some Myanmar and Batak marks".into());
        }
    }
}

/// `name+width@x,y`, with positions only where they say something.
fn cell(c: &Cell, placed: bool) -> String {
    let mut out = c.name.clone();
    if placed {
        out += &format!("+{}", c.width);
        if c.x != 0 || c.y != 0 {
            out += &format!("@{},{}", c.x, c.y);
        }
    }
    out
}

/// A whole run.
pub fn row(c: &[Cell], placed: bool) -> String {
    window(c, 0, c.len(), placed)
}

fn window(c: &[Cell], from: usize, to: usize, placed: bool) -> String {
    let mut out: Vec<String> = c[from..to].iter().map(|c| cell(c, placed)).collect();
    if from > 0 {
        out.insert(0, format!("…{from}"));
    }
    if to < c.len() {
        out.push(format!("{}…", c.len() - to));
    }
    if out.is_empty() { "nothing".into() } else { out.join(" ") }
}

impl Step {
    pub fn name(&self) -> String {
        match self.lookup {
            Some((pos, i)) => format!("{} {} {}, {}", if pos { "GPOS" } else { "GSUB" }, i, self.tags.join(" "), self.title),
            None => self.title.clone(),
        }
    }

    /// The rules that matched, one line each; rules called by another one are indented.
    pub fn rules(&self) -> Vec<String> {
        self.matches
            .iter()
            .map(|m| {
                let skipped = if m.skipped.is_empty() { String::new() } else { format!(" (skips {})", m.skipped.join(" ")) };
                let called = if m.depth > 0 { format!("lookup {} ", m.lookup) } else { String::new() };
                format!("{}at {}, {}rule {}: {}{}", "  ".repeat(m.depth), m.at, called, m.rule, m.text, skipped)
            })
            .collect()
    }

    /// The part of the run that changed with a glyph on each side, before and after.
    pub fn change(&self) -> (String, String) {
        let same = |a: &Cell, b: &Cell| cell(a, self.placed) == cell(b, self.placed);
        let (a, b) = (&self.before, &self.after);
        let head = a.iter().zip(b).take_while(|(a, b)| same(a, b)).count();
        let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| same(a, b)).count().min(a.len().min(b.len()) - head);
        let from = head.saturating_sub(1);
        let part = |c: &Vec<Cell>| if a.len().max(b.len()) <= 12 { window(c, 0, c.len(), self.placed) } else { window(c, from, (c.len() - tail + 1).min(c.len()), self.placed) };
        if head == a.len() && head == b.len() {
            return ("no change".into(), "no change".into());
        }
        (part(a), part(b))
    }
}

/// The runs as text, one short block per step.
pub fn lines(runs: &[Run]) -> Vec<String> {
    let mut out = Vec::new();
    for (n, r) in runs.iter().enumerate() {
        out.push(format!("run {} of {} `{}`: {}", n + 1, runs.len(), r.text, r.head));
        out.push(format!("start: {}", window(&r.start, 0, r.start.len(), false)));
        for (i, s) in r.steps.iter().enumerate() {
            out.push(format!("{}. {}", i + 1, s.name()));
            out.extend(s.rules().into_iter().map(|l| format!("   {l}")));
            let (before, after) = s.change();
            if before == after {
                out.push("   = no change".into());
            } else {
                out.push(format!("   - {before}"));
                out.push(format!("   + {after}"));
            }
        }
        let list = |pos: bool| r.idle.iter().filter(|l| l.0 == pos).map(|l| l.1.to_string()).collect::<Vec<_>>().join(" ");
        for (pos, name) in [(false, "GSUB"), (true, "GPOS")] {
            let l = list(pos);
            if !l.is_empty() {
                out.push(format!("no match in {name}: {l}"));
            }
        }
        out.push(format!("result: {}", window(&r.last, 0, r.last.len(), true)));
        out.push(match r.same {
            Some(true) => "check: the same as the app's shaper".into(),
            Some(false) => "check: DIFFERS from the app's shaper".into(),
            None => "check: not made".to_string(),
        });
        out.extend(r.notes.iter().map(|n| format!("note: {n}")));
    }
    out
}
