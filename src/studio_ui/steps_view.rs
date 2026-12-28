//! Features page: a text followed through the features, one lookup at a time. The list on the
//! left has every step; the glyphs before and after the chosen one are drawn beside it.

use super::*;
use crate::shape_steps::{report::Cell, trace, Run, Shaping};

pub const TAG_STEPS_TOGGLE: u32 = 1870;
pub const TAG_STEPS_PREV: u32 = 1871;
pub const TAG_STEPS_NEXT: u32 = 1872;
pub const TAG_STEPS_TEXT: u32 = 1873;
pub const TAG_STEPS_OPTIONS: u32 = 1874;
/// Rows of the list of steps.
pub const TAG_STEPS_ROW: u32 = 1875;
const MAX_ROWS: usize = 24;

type Picture = (u32, u32, std::sync::Arc<[u8]>);

pub struct StepsUi {
    pub on: bool,
    pub text: String,
    pub options: String,
    pub on_options: bool,
    /// The chosen row of the list.
    pub sel: usize,
    first: usize,
    rows: usize,
    font: Option<Shaping>,
    key: String,
    runs: Vec<Run>,
    error: String,
    pictures: (String, Vec<Picture>),
}

impl Default for StepsUi {
    fn default() -> Self {
        Self { on: false, text: String::new(), options: String::new(), on_options: false, sel: 0, first: 0, rows: 1, font: None, key: String::new(), runs: Vec::new(), error: String::new(), pictures: Default::default() }
    }
}

/// A row of the list: a run and its first glyphs, a step of it, or its last glyphs.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Start(usize),
    Step(usize, usize),
    End(usize),
}

impl StepsUi {
    fn list(&self) -> Vec<Row> {
        self.runs.iter().enumerate().flat_map(|(r, run)| std::iter::once(Row::Start(r)).chain((0..run.steps.len()).map(move |s| Row::Step(r, s))).chain([Row::End(r)])).collect()
    }

    /// The font may have changed.
    pub fn forget(&mut self) {
        self.font = None;
        self.key.clear();
        self.pictures.0.clear();
    }
}

impl GlyphForgeApp {
    /// Follow this text on the Features page.
    pub fn follow_text(&mut self, text: &str, options: &str) {
        self.tab = WorkspaceTab::Features;
        (self.steps.on, self.steps.on_options, self.steps.sel, self.steps.first) = (true, false, 0, 0);
        (self.steps.text, self.steps.options) = (text.into(), options.into());
        self.caret_back = 0;
        self.steps.forget();
    }

    /// Choose a step, counted over all runs.
    pub fn show_step(&mut self, index: usize) {
        self.refresh_steps();
        let n = self.steps.list().len();
        self.steps.sel = index.min(n.saturating_sub(1));
        let rows = self.steps.rows.max(1);
        self.steps.first = self.steps.first.clamp((self.steps.sel + 1).saturating_sub(rows), self.steps.sel);
    }

    pub(super) fn steps_click(&mut self, tag: u32) {
        match tag {
            TAG_STEPS_TOGGLE if self.steps.on => (self.steps.on, self.caret_back) = (false, 0),
            TAG_STEPS_TOGGLE => {
                // Begin with the text of the Notepad, so that there is something to see.
                if self.steps.text.is_empty() {
                    (self.steps.text, self.steps.options) = (self.notepad_text.clone(), self.notepad_features.clone());
                }
                let (text, options) = (self.steps.text.clone(), self.steps.options.clone());
                self.follow_text(&text, &options);
            }
            TAG_STEPS_PREV => self.show_step(self.steps.sel.saturating_sub(1)),
            TAG_STEPS_NEXT => self.show_step(self.steps.sel + 1),
            TAG_STEPS_TEXT => (self.steps.on_options, self.caret_back) = (false, 0),
            TAG_STEPS_OPTIONS => (self.steps.on_options, self.caret_back) = (true, 0),
            t => self.show_step(self.steps.first + (t - TAG_STEPS_ROW) as usize),
        }
    }

    /// Keys of the page; `None` leaves them to others.
    pub(super) fn steps_key(&mut self, key: &str) -> Option<bool> {
        match key {
            "up" => self.steps_click(TAG_STEPS_PREV),
            "down" | "enter" => self.steps_click(TAG_STEPS_NEXT),
            "escape" => self.steps_click(TAG_STEPS_TOGGLE),
            _ => return None,
        }
        Some(true)
    }

    fn refresh_steps(&mut self) {
        let s = &mut self.steps;
        // Another font may have been opened while the page shows.
        let font = format!("{}\u{0}{}\u{0}{}\u{0}{}\u{0}", self.project.family_name, self.project.glyphs.len(), self.project.layout.rule_count(), self.active_master);
        let key = format!("{font}{}\u{0}{}", s.text, s.options);
        if s.key == key {
            return;
        }
        if !s.key.starts_with(&font) {
            s.font = None;
        }
        s.key = key;
        s.pictures.0.clear();
        let project = &self.project;
        let master = &self.active_master;
        let font = s.font.get_or_insert_with(|| Shaping::new(project, master));
        let found = crate::proof::ShapeOptions::parse(&s.options).and_then(|o| trace(font, project, &s.text, &o));
        (s.runs, s.error) = match found {
            Ok(r) => (r, String::new()),
            Err(e) => (Vec::new(), e),
        };
        s.sel = s.sel.min(s.list().len().saturating_sub(1));
        s.first = s.first.min(s.sel);
    }

    /// Glyphs side by side as a picture, the changed ones in their own colour.
    fn cells_picture(&self, cells: &[Cell], rtl: bool, w: f32, h: f32, inks: [Color; 2]) -> Picture {
        let mut row: Vec<&Cell> = cells.iter().collect();
        if rtl {
            row.reverse();
        }
        let upm = self.project.masters.iter().find(|m| m.name == self.active_master).map_or(1000.0, |m| m.metrics.upm).max(1.0);
        let total = |r: &[&Cell]| r.iter().map(|c| c.width.max(0) as f32).sum::<f32>().max(upm * 0.5);
        let largest = h / 1.75;
        // A long run is cut around what changed rather than drawn too small to see.
        let (mut a, mut b) = (0, row.len());
        let to = row.iter().position(|c| c.touched).unwrap_or(0);
        while b - a > 1 && total(&row[a..b]) * largest.min(30.0) / upm > w - 24.0 {
            if to - a > b - 1 - to { a += 1 } else { b -= 1 }
        }
        let row = &row[a..b];
        let scale = (largest / upm).min((w - 24.0) / total(row));
        let (iw, ih) = (w.max(1.0) as usize, h.max(1.0) as usize);
        let mut out = vec![0u8; iw * ih * 4];
        let left = ((w - total(row) * scale) * 0.5).max(0.0);
        for touched in [false, true] {
            let mut pen = 0.0;
            let mut placed: Vec<crate::proof::Placed> = Vec::new();
            for c in row {
                if c.touched == touched {
                    placed.push((c.name.clone(), pen + c.x as f32, c.y as f32));
                }
                pen += c.width as f32;
            }
            let ink = inks[touched as usize];
            crate::proof::cover(&self.project, &self.active_master, &placed, &[scale, 0.0, 0.0, -scale, left, h * 0.64], iw, ih, |i, a| {
                if a > out[i * 4 + 3] {
                    out[i * 4..i * 4 + 4].copy_from_slice(&[ink.r, ink.g, ink.b, a]);
                }
            });
        }
        (iw as u32, ih as u32, out.into())
    }

    fn steps_panel(&self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 18.0, border_color: Some(th.border_subtle), border_width: 1.0 });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_steps_canvas(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, h: f32, th: StudioTheme) {
        self.refresh_steps();
        self.text(scene, root, Rect::new(x + 24.0, y + 12.0, 220.0, 28.0), "Feature steps", 15.0, th.text_primary, TextAlign::Left);
        self.icon_button(scene, root, Rect::new(x + w - 54.0, y + 12.0, 30.0, 30.0), TAG_STEPS_TOGGLE, Icon::Close, "Back to the features (Esc)", th, th.text_secondary, false);
        let fw = (w - 62.0) * 0.64;
        for (tag, r, options, hint) in [
            (TAG_STEPS_TEXT, Rect::new(x + 24.0, y + 48.0, fw, 38.0), false, "Type a text to follow; /name picks a glyph by name"),
            (TAG_STEPS_OPTIONS, Rect::new(x + 38.0 + fw, y + 48.0, w - 62.0 - fw, 38.0), true, "Options:  ss01 -liga lang=ta script=taml"),
        ] {
            let on = self.steps.on_options == options;
            let value = if options { &self.steps.options } else { &self.steps.text };
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: th.recessed_bg, radius: 19.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            let room = (r.w / 7.6) as usize;
            let shown = if on && !value.is_empty() { self.field_view(value, room) } else if value.is_empty() { hint.to_string() } else { value.chars().take(room).collect() };
            self.text(scene, root, Rect::new(r.x + 18.0, r.y, r.w - 36.0, r.h), &shown, 12.0, if value.is_empty() { th.text_muted } else { th.text_primary }, TextAlign::Left);
        }

        // ---- Left: every step ---------------------------------------------------------
        let (lx, ly, lw, lh) = (x + 24.0, y + 100.0, 262.0, h - 124.0);
        self.steps_panel(scene, root, Rect::new(lx, ly, lw, lh), th);
        let row_h = 32.0;
        let rows = (((lh - 60.0) / row_h) as usize).clamp(1, MAX_ROWS);
        self.steps.rows = rows;
        let list = self.steps.list();
        let sel = self.steps.sel;
        self.steps.first = self.steps.first.min(list.len().saturating_sub(rows)).clamp((sel + 1).saturating_sub(rows), sel);
        let first = self.steps.first;
        for (slot, row) in list.iter().enumerate().skip(first).take(rows) {
            let tag = TAG_STEPS_ROW + (slot - first) as u32;
            let r = Rect::new(lx + 8.0, ly + 8.0 + (slot - first) as f32 * row_h, lw - 16.0, row_h - 4.0);
            let (on, hv) = (slot == sel, self.hover_amt(tag));
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) }, radius: 13.0, border_color: on.then_some(th.accent_border), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            let (name, side, tint) = match *row {
                Row::Start(n) => (format!("Run {}", n + 1), self.steps.runs[n].text.chars().take(14).collect(), th.text_primary),
                Row::End(_) => ("Result".to_string(), String::new(), th.text_primary),
                Row::Step(n, s) => {
                    let s = &self.steps.runs[n].steps[s];
                    match s.lookup {
                        Some((pos, i)) => (s.tags.join(" "), format!("{} {}", if pos { "GPOS" } else { "GSUB" }, i), if pos { th.sigma } else { th.accent }),
                        None => (s.title.clone(), String::new(), th.text_secondary),
                    }
                }
            };
            let room = if side.is_empty() { 34 } else { 20 };
            let name: String = if name.chars().count() > room { name.chars().take(room - 1).chain(['…']).collect() } else { name };
            self.text(scene, root, Rect::new(r.x + 12.0, r.y, r.w - 24.0, r.h), &name, 12.0, tint, TextAlign::Left);
            self.text(scene, root, Rect::new(r.x + 12.0, r.y, r.w - 24.0, r.h), &side, 10.0, th.text_muted, TextAlign::Right);
        }
        let py = ly + lh - 40.0;
        self.icon_button(scene, root, Rect::new(lx + 10.0, py, 30.0, 30.0), TAG_STEPS_PREV, Icon::ChevronLeft, "Previous step (Up)", th, th.text_secondary, true);
        self.icon_button(scene, root, Rect::new(lx + lw - 40.0, py, 30.0, 30.0), TAG_STEPS_NEXT, Icon::ChevronRight, "Next step (Down)", th, th.text_secondary, false);
        let count = if list.is_empty() { "Nothing to follow".to_string() } else { format!("{} of {}", sel + 1, list.len()) };
        self.text(scene, root, Rect::new(lx + 44.0, py, lw - 88.0, 30.0), &count, 10.5, th.text_muted, TextAlign::Center);

        // ---- Right: the chosen step -----------------------------------------------------
        let (rx, rw) = (lx + lw + 14.0, w - 48.0 - lw - 14.0);
        self.steps_panel(scene, root, Rect::new(rx, ly, rw, lh), th);
        let Some(&row) = list.get(sel) else {
            let note = if self.steps.error.is_empty() { "Type a text above to see what each lookup does with it" } else { &self.steps.error };
            self.text(scene, root, Rect::new(rx + 20.0, ly + 30.0, rw - 40.0, 26.0), note, 13.0, if self.steps.error.is_empty() { th.text_muted } else { th.err }, TextAlign::Center);
            return;
        };
        // Title, notes in lines, and the rows of glyphs with their caption and text.
        let run = &self.steps.runs[match row { Row::Start(r) | Row::Step(r, _) | Row::End(r) => r }];
        let rtl = run.rtl;
        let (title, said, bad, sets): (String, Vec<String>, bool, Vec<(&str, Vec<Cell>, String)>) = match row {
            Row::Start(_) => (format!("The text `{}`", run.text), vec![run.head.clone()], false, vec![("First glyphs", run.start.clone(), crate::shape_steps::report::row(&run.start, false))]),
            Row::Step(_, s) => {
                let s = &run.steps[s];
                let (before, after) = s.change();
                (s.name(), s.rules(), false, vec![("Before", s.before.clone(), before), ("After", s.after.clone(), after)])
            }
            Row::End(_) => {
                let mut said = vec![match run.same {
                    Some(true) => "The same as the app's shaper",
                    Some(false) => "Differs from the app's shaper",
                    None => "Not compared with the app's shaper",
                }.to_string()];
                said.extend(run.notes.iter().cloned());
                for (pos, name) in [(false, "GSUB"), (true, "GPOS")] {
                    let idle: Vec<String> = run.idle.iter().filter(|l| l.0 == pos).map(|l| l.1.to_string()).collect();
                    if !idle.is_empty() {
                        said.push(format!("No match in {name}: {}", idle.join(" ")));
                    }
                }
                ("Result".into(), said, run.same == Some(false), vec![("Last glyphs", run.last.clone(), crate::shape_steps::report::row(&run.last, true))])
            }
        };
        let cut = |t: &str, size: f32| -> String {
            let room = ((rw - 40.0) / size / 0.56) as usize;
            if t.chars().count() > room { t.chars().take(room.saturating_sub(1)).chain(['…']).collect() } else { t.to_string() }
        };
        self.text(scene, root, Rect::new(rx + 20.0, ly + 12.0, rw - 40.0, 26.0), &cut(&title, 15.0), 15.0, th.text_primary, TextAlign::Left);
        // Glyphs get two thirds of the card, the rules what is left.
        let lines = (((lh * 0.34 - 44.0) / 19.0) as usize).max(1);
        for (i, l) in said.iter().take(lines).enumerate() {
            let last = i + 1 == lines && said.len() > lines;
            let l = if last { format!("… {} more", said.len() - i) } else { l.clone() };
            self.text(scene, root, Rect::new(rx + 20.0, ly + 42.0 + i as f32 * 19.0, rw - 40.0, 19.0), &cut(&l, 11.5), 11.5, if bad && i == 0 { th.err } else { th.text_secondary }, TextAlign::Left);
        }
        let top = ly + 42.0 + said.len().min(lines) as f32 * 19.0 + 10.0;
        let each = (ly + lh - 14.0 - top) / sets.len() as f32;
        let ph = (each - 48.0).max(20.0);
        let key = format!("{sel} {rw} {ph} {:?} {}", th.glyph_stroke, self.active_master);
        if self.steps.pictures.0 != key {
            let made = sets.iter().map(|s| self.cells_picture(&s.1, rtl, rw - 28.0, ph, [th.glyph_stroke, th.accent])).collect();
            self.steps.pictures = (key, made);
        }
        for (i, (name, _, text)) in sets.iter().enumerate() {
            let y0 = top + i as f32 * each;
            self.text(scene, root, Rect::new(rx + 20.0, y0, 200.0, 18.0), name, 10.5, th.accent, TextAlign::Left);
            let r = Rect::new(rx + 14.0, y0 + 20.0, rw - 28.0, ph);
            scene.insert(Some(root), r, Primitive::Rect { fill: th.recessed_bg, radius: 14.0, border_color: None, border_width: 0.0 });
            if let Some((iw, ih, pixels)) = self.steps.pictures.1.get(i) {
                scene.insert(Some(root), r, Primitive::ImageRgba { width: *iw, height: *ih, pixels: pixels.clone(), radius: 14.0 });
            }
            self.text(scene, root, Rect::new(rx + 20.0, y0 + 20.0 + ph + 2.0, rw - 40.0, 18.0), &cut(text, 10.5), 10.5, th.text_muted, TextAlign::Left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_walked_and_the_text_is_typed() {
        let mut a = GlyphForgeApp::new();
        a.project.layout = Default::default();
        let layers = a.project.glyphs["A"].layers.clone();
        for (n, u) in [("f", Some(0x66)), ("i", Some(0x69)), ("f_i", None)] {
            a.project.glyphs.insert(n.into(), crate::model::Glyph { layers: layers.clone(), ..crate::model::Glyph::new(n, u) });
        }
        crate::features::add_rule(&mut a.project, "liga", "f i -> f_i").unwrap();
        a.follow_text("", "");
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        for c in "fi".chars() {
            a.handle_text(c);
        }
        assert_eq!(a.steps.text, "fi");
        a.build_scene(&mut scene, 1440.0, 900.0);
        let rows = a.steps.list();
        assert!(rows.iter().any(|r| matches!(r, Row::Step(0, 0))), "{}", a.steps.error);
        for (key, want) in [("down", 1), ("up", 0), ("up", 0), ("enter", 1)] {
            a.handle_nav_key(key);
            assert_eq!(a.steps.sel, want);
        }
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_STEPS_ROW + 2) });
        assert_eq!(a.steps.sel, 2);
        for _ in 0..30 {
            a.handle_action(InputAction::Click { tag: WidgetTag(TAG_STEPS_NEXT) });
        }
        assert_eq!(a.steps.sel, rows.len() - 1);
        // Options have their own field; a mistake in them is shown instead of the steps.
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_STEPS_OPTIONS) });
        for c in "lig".chars() {
            a.handle_text(c);
        }
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(!a.steps.error.is_empty() && a.steps.list().is_empty());
        a.handle_nav_key("escape");
        assert!(!a.steps.on);
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.tab, WorkspaceTab::Features);
    }
}
