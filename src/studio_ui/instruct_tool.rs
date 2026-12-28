//! The Instructions tool: the TrueType program of a glyph, `fpgm`, `prep` or the control values,
//! line by line, with the hinted pixels and points on the canvas.

use super::*;
use crate::tt_code;
use crate::tt_interp::{Mode, Point};

pub const TAG_TT_WHAT: u32 = 2420;
pub const TAG_TT_TAKE: u32 = 2424;
pub const TAG_TT_AUTO: u32 = 2425;
pub const TAG_TT_FIELD: u32 = 2426;
pub const TAG_TT_INSERT: u32 = 2427;
pub const TAG_TT_DELETE: u32 = 2428;
pub const TAG_TT_UNTIL: u32 = 2429;
pub const TAG_TT_SMALLER: u32 = 2430;
pub const TAG_TT_LARGER: u32 = 2431;
pub const TAG_TT_MODE: u32 = 2432;
pub const TAG_TT_UP: u32 = 2433;
pub const TAG_TT_DOWN: u32 = 2434;
pub const TAG_TT_PREV: u32 = 2435;
pub const TAG_TT_STEP: u32 = 2436;
pub const TAG_TT_RESET: u32 = 2437;
pub const TAG_TT_LINE: u32 = 2440;
/// Points of the hinted outline on the canvas.
pub const TAG_TT_POINT: u32 = 3200;

const WHAT: [&str; 4] = ["Glyph", "fpgm", "prep", "cvt"];

pub struct InstructUi {
    pub what: usize,
    pub picked: usize,
    first: usize,
    rows: usize,
    pub edit: String,
    pub typing: bool,
    pub ppem: i32,
    pub full: bool,
    /// Stop the glyph's program after the picked line.
    pub until: bool,
    key: String,
    lines: Vec<String>,
    shown: Vec<Vec<Point>>,
    pub stack: Vec<i32>,
    pub debug: crate::tt_interp::DebugState,
    note: String,
}

impl InstructUi {
    /// Read everything again at the next frame.
    pub(super) fn stale(&mut self) {
        self.key.clear();
    }
}

impl Default for InstructUi {
    fn default() -> Self {
        Self { what: 0, picked: 0, first: 0, rows: 1, edit: String::new(), typing: false, ppem: 16, full: false, until: false, key: String::new(), lines: Vec::new(), shown: Vec::new(), stack: Vec::new(), debug: Default::default(), note: String::new() }
    }
}

/// A TrueType contour as a polygon: off-curve points are quadratic handles.
fn polygon(c: &[Point]) -> Vec<(f32, f32)> {
    let n = c.len();
    let at = |i: usize| (c[i % n].x as f32 / 64.0, c[i % n].y as f32 / 64.0);
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let mut out = Vec::new();
    for i in 0..n {
        if c[i].on {
            out.push(at(i));
            continue;
        }
        let from = if c[(i + n - 1) % n].on { at(i + n - 1) } else { mid(at(i + n - 1), at(i)) };
        let to = if c[(i + 1) % n].on { at(i + 1) } else { mid(at(i), at(i + 1)) };
        for k in 0..6 {
            let t = k as f32 / 6.0;
            let (a, b) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t));
            out.push((a * from.0 + b * at(i).0 + t * t * to.0, a * from.1 + b * at(i).1 + t * t * to.1));
        }
    }
    out
}

impl GlyphForgeApp {
    /// Read the program and run it again when anything it depends on has changed.
    fn refresh_instructions(&mut self) {
        let u = &self.instruct;
        let outline = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)).map_or((0, 0.0), |l| (l.all_contours().len(), l.advance_width));
        let key = format!("{} {} {} {} {} {} {} {} {:?} {}", u.what, self.active_glyph, self.active_master, u.ppem, u.full, u.until, u.picked, self.project.undo_stack.len(), outline, self.project.family_name);
        if key == u.key {
            return;
        }
        let what = if matches!(u.what, 0 | tt_hint_tool::COMMANDS) { self.active_glyph.as_str() } else { WHAT[u.what] };
        let (lines, mut note) = match tt_code::program_text(&self.project, what, &self.active_master) {
            Ok(t) => (t.lines().map(str::to_string).collect::<Vec<_>>(), String::new()),
            Err(e) => (Vec::new(), e),
        };
        let picked = u.picked.min(lines.len().saturating_sub(1));
        // Where the line after the picked one starts.
        let until = (u.until && u.what == 0).then(|| {
            let code = tt_code::assemble(&lines.join("\n")).ok()?;
            tt_code::disassemble(&code).get(picked + 1).map(|l| l.at)
        });
        let mode = if u.full { Mode::Full } else { Mode::Smooth };
        let mut view = tt_code::Preview::new(&self.project, &self.active_master, u.ppem, mode);
        let mut shown = Vec::new();
        let mut stack = Vec::new();
        let mut debug = crate::tt_interp::DebugState::default();
        if let Some(e) = view.error() {
            note = e;
        }
        if let Some((h, _)) = view.glyph(&self.project, &self.active_glyph, until.flatten()) {
            if let Some((at, e)) = h.error {
                note = format!("Stops at byte {}: {}", at, e);
            }
            shown = h.contours;
            stack = h.stack;
            debug = h.debug;
        }
        let u = &mut self.instruct;
        (u.key, u.lines, u.shown, u.stack, u.debug, u.note, u.picked) = (key, lines, shown, stack, debug, note, picked);
        if !u.typing && u.what != tt_hint_tool::COMMANDS {
            u.edit = u.lines.get(picked).cloned().unwrap_or_default();
        }
    }

    fn pick_line(&mut self, i: usize) {
        self.instruct.picked = i.min(self.instruct.lines.len().saturating_sub(1));
        self.instruct.edit = self.instruct.lines.get(self.instruct.picked).cloned().unwrap_or_default();
        // The list follows the picked line.
        let u = &mut self.instruct;
        u.first = u.first.clamp((u.picked + 1).saturating_sub(u.rows.max(1)), u.picked);
    }

    /// Put `lines` in place of the program that is shown.
    fn write_program(&mut self, lines: Vec<String>) -> bool {
        let (id, input) = match self.instruct.what {
            0 => ("tt_glyph", lines.join("\n")),
            1 | 2 => ("tt_program", format!("{} {}", WHAT[self.instruct.what], lines.join("\n"))),
            _ => return false,
        };
        self.instruction_action(id, &input)
    }

    pub(super) fn instruction_action(&mut self, id: &str, input: &str) -> bool {
        self.project.push_undo();
        let glyph = [self.active_glyph.clone()];
        let done = crate::actions::run(&mut self.project, id, input, &glyph);
        let ok = done.is_ok();
        self.status_hint = done.unwrap_or_else(|e| {
            self.project.undo_stack.pop();
            e
        });
        self.instruct.key.clear();
        ok
    }

    /// Enter in the field: the typed line replaces the picked one.
    pub(super) fn apply_instruction_line(&mut self) {
        self.instruct.typing = false;
        if self.on_commands() {
            return self.apply_command_line();
        }
        let (text, at) = (self.instruct.edit.trim().to_string(), self.instruct.picked);
        if self.instruct.what == 3 {
            let words: Vec<&str> = text.split([':', ' ']).filter(|w| !w.is_empty()).collect();
            if let [n, v] = words[..] {
                let input = format!("{} {} {}", n, v, self.active_master.replace(' ', "_"));
                self.instruction_action("tt_cvt", &input);
            } else {
                self.status_hint = "Type a number and its value, such as 5: 120".into();
            }
            return;
        }
        let mut lines = self.instruct.lines.clone();
        if at < lines.len() {
            lines[at] = text;
        } else {
            lines.push(text);
        }
        self.write_program(lines);
    }

    pub(super) fn instruct_click(&mut self, tag: u32) {
        self.instruct.typing = tag == TAG_TT_FIELD || tag >= TAG_TT_POINT;
        self.caret_back = 0;
        match tag {
            t if (TAG_TT_WHAT..TAG_TT_WHAT + 4).contains(&t) => {
                (self.instruct.what, self.instruct.picked, self.instruct.first) = ((t - TAG_TT_WHAT) as usize, 0, 0);
                self.instruct.key.clear();
            }
            TAG_TT_TAKE => {
                self.instruction_action("tt_auto", "");
            }
            TAG_TT_AUTO => {
                self.instruction_action("tt_clear_all", "");
            }
            TAG_TT_INSERT => {
                let mut lines = self.instruct.lines.clone();
                let at = (self.instruct.picked + 1).min(lines.len());
                lines.insert(at, "SVTCA[y]".into());
                if self.write_program(lines) {
                    self.instruct.picked = at;
                }
            }
            TAG_TT_DELETE => {
                let mut lines = self.instruct.lines.clone();
                if self.instruct.picked < lines.len() {
                    lines.remove(self.instruct.picked);
                    self.write_program(lines);
                }
            }
            TAG_TT_UNTIL => self.instruct.until = !self.instruct.until,
            TAG_TT_PREV => {
                self.instruct.until = true;
                let prev = self.instruct.picked.saturating_sub(1);
                self.pick_line(prev);
            }
            TAG_TT_STEP => {
                self.instruct.until = true;
                let next = (self.instruct.picked + 1).min(self.instruct.lines.len().saturating_sub(1));
                self.pick_line(next);
            }
            TAG_TT_RESET => {
                self.instruct.until = true;
                self.instruct.first = 0;
                self.pick_line(0);
            }
            TAG_TT_SMALLER => self.instruct.ppem = (self.instruct.ppem - 1).max(6),
            TAG_TT_LARGER => self.instruct.ppem = (self.instruct.ppem + 1).min(96),
            TAG_TT_MODE => self.instruct.full = !self.instruct.full,
            TAG_TT_UP => self.instruct.first = self.instruct.first.saturating_sub(self.instruct.rows),
            TAG_TT_DOWN => {
                if self.instruct.first + self.instruct.rows < self.instruct.lines.len() {
                    self.instruct.first += self.instruct.rows;
                }
            }
            t if (TAG_TT_LINE..TAG_TT_LINE + 20).contains(&t) => self.pick_line(self.instruct.first + (t - TAG_TT_LINE) as usize),
            // A point on the canvas adds its number to the line.
            t if t >= TAG_TT_POINT => {
                let edit = &mut self.instruct.edit;
                if edit.starts_with("PUSH") {
                    edit.push_str(&format!(" {}", t - TAG_TT_POINT));
                } else {
                    *edit = format!("PUSH {}", t - TAG_TT_POINT);
                }
            }
            _ => {}
        }
    }

    /// Pixels, the hinted outline and its numbered points over the glyph.
    pub(super) fn draw_instructions(&mut self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        self.refresh_instructions();
        let t = self.last_canvas_transform;
        let upm = self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm);
        let px = upm / self.instruct.ppem as f32;
        let (sx, sy) = (|v: f32| t.origin_x + v * px * t.scale, |v: f32| t.baseline_y - v * px * t.scale);
        let loops: Vec<Vec<(f32, f32)>> = self.instruct.shown.iter().filter(|c| c.len() > 1).map(|c| polygon(c)).collect();
        let Some(b) = loops.iter().flatten().fold(None, |b: Option<(f32, f32, f32, f32)>, p| Some(b.map_or((p.0, p.1, p.0, p.1), |b| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))))) else { return };
        let (x0, y0, x1, y1) = (b.0.floor() as i32 - 1, b.1.floor() as i32 - 1, b.2.ceil() as i32 + 1, b.3.ceil() as i32 + 1);
        if (x1 - x0) * (y1 - y0) > 20_000 {
            return;
        }
        // A pixel is dark when its centre is inside, as with no smoothing.
        for row in y0..y1 {
            let y = row as f32 + 0.5;
            let mut cuts: Vec<(f32, i32)> = Vec::new();
            for l in &loops {
                for k in 0..l.len() {
                    let (a, b) = (l[k], l[(k + 1) % l.len()]);
                    if (a.1 <= y) != (b.1 <= y) {
                        cuts.push((a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1), if b.1 > a.1 { 1 } else { -1 }));
                    }
                }
            }
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for w in cuts.windows(2) {
                wind += w[0].1;
                if wind != 0 {
                    let (from, to) = ((w[0].0 - 0.5).ceil(), (w[1].0 - 0.5).floor());
                    if to >= from {
                        let r = Rect::new(sx(from), sy(row as f32 + 1.0), sx(to + 1.0) - sx(from), sy(row as f32) - sy(row as f32 + 1.0));
                        scene.insert(Some(root), r, Primitive::Rect { fill: th.accent.mul_alpha(0.28), radius: 0.0, border_color: None, border_width: 0.0 });
                    }
                }
            }
        }
        for x in x0..=x1 {
            self.line(scene, root, sx(x as f32), sy(y0 as f32), sx(x as f32), sy(y1 as f32), th.border_strong, 1.0);
        }
        for y in y0..=y1 {
            self.line(scene, root, sx(x0 as f32), sy(y as f32), sx(x1 as f32), sy(y as f32), th.border_strong, 1.0);
        }
        for l in &loops {
            for k in 0..l.len() {
                let (a, b) = (l[k], l[(k + 1) % l.len()]);
                self.line(scene, root, sx(a.0), sy(a.1), sx(b.0), sy(b.1), th.accent, 1.8);
            }
        }
        if self.on_commands() {
            return self.draw_commands(scene, root, th);
        }
        let points: Vec<Point> = self.instruct.shown.iter().flatten().copied().take(600).collect();
        for (i, p) in points.into_iter().enumerate() {
            let (x, y) = (sx(p.x as f32 / 64.0), sy(p.y as f32 / 64.0));
            let id = scene.insert(Some(root), Rect::new(x - 7.0, y - 7.0, 14.0, 14.0), Primitive::Circle { cx: 7.0, cy: 7.0, radius: 3.5, fill: if p.on { th.accent } else { th.handle_dot }, stroke: None });
            scene.set_interactive(id, WidgetTag(TAG_TT_POINT + i as u32), true);
            self.text(scene, root, Rect::new(x + 3.0, y - 14.0, 30.0, 12.0), &i.to_string(), 9.0, th.text_primary, TextAlign::Left);
        }
    }

    pub(super) fn build_instruct_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        self.refresh_instructions();
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 16.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        let (x, w) = (r.x + 10.0, r.w - 20.0);
        let button = |app: &mut Self, scene: &mut Scene, r: Rect, tag: u32, label: &str, on: bool| {
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 9.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            app.text(scene, root, r, label, 10.5, th.text_primary, TextAlign::Center);
        };
        let (quarter, fifth) = ((w - 12.0) / 4.0, (w - 16.0) / 5.0);
        button(self, scene, Rect::new(x, r.y + 8.0, fifth, 24.0), tt_hint_tool::TAG_CMD_TAB, "Hints", self.on_commands());
        for (i, label) in WHAT.into_iter().enumerate() {
            button(self, scene, Rect::new(x + (i + 1) as f32 * (fifth + 4.0), r.y + 8.0, fifth, 24.0), TAG_TT_WHAT + i as u32, label, self.instruct.what == i);
        }
        if self.on_commands() {
            return self.build_command_card(scene, root, r, th);
        }
        let own = self.project.instructions.is_some();
        let state = if own { "Own instructions" } else { "Automatic" };
        self.text(scene, root, Rect::new(x, r.y + 38.0, w - 110.0, 22.0), state, 10.5, th.text_muted, TextAlign::Left);
        let (tag, label) = if own { (TAG_TT_AUTO, "Back to automatic") } else { (TAG_TT_TAKE, "Edit these") };
        button(self, scene, Rect::new(x + w - 108.0, r.y + 38.0, 108.0, 22.0), tag, label, false);
        // Preview size and mode.
        let y = r.y + 66.0;
        button(self, scene, Rect::new(x, y, 26.0, 24.0), TAG_TT_SMALLER, "-", false);
        self.text(scene, root, Rect::new(x + 30.0, y, 46.0, 24.0), &format!("{} px", self.instruct.ppem), 11.0, th.text_primary, TextAlign::Center);
        button(self, scene, Rect::new(x + 80.0, y, 26.0, 24.0), TAG_TT_LARGER, "+", false);
        button(self, scene, Rect::new(x + 112.0, y, 66.0, 24.0), TAG_TT_MODE, if self.instruct.full { "Full" } else { "Smooth" }, false);
        button(self, scene, Rect::new(x + 184.0, y, w - 184.0, 24.0), TAG_TT_UNTIL, "Run to line", self.instruct.until);
        // Step-by-step debugger bar & live VM state (Stack, RP0..2, Storage, Steps).
        let dy = r.y + 96.0;
        let bw = (w - 8.0) / 3.0;
        button(self, scene, Rect::new(x, dy, bw, 22.0), TAG_TT_PREV, "← Prev", false);
        button(self, scene, Rect::new(x + bw + 4.0, dy, bw, 22.0), TAG_TT_STEP, "Step →", self.instruct.until);
        button(self, scene, Rect::new(x + (bw + 4.0) * 2.0, dy, bw, 22.0), TAG_TT_RESET, "↺ Reset", false);

        let dbg_y = dy + 26.0;
        scene.insert(Some(root), Rect::new(x, dbg_y, w, 36.0), Primitive::Rect { fill: th.recessed_bg, radius: 8.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        let stack_str = if self.instruct.stack.is_empty() {
            "empty".to_string()
        } else {
            self.instruct.stack.iter().rev().take(6).map(|v| v.to_string()).collect::<Vec<_>>().join(", ")
        };
        let d = &self.instruct.debug;
        let line1 = format!("Stack[{}]: {}   ·   Steps: {}  IP: {}", self.instruct.stack.len(), stack_str, d.steps, d.ip);
        let stor_str = if d.storage.is_empty() {
            "—".to_string()
        } else {
            d.storage.iter().take(3).map(|(k, v)| format!("S[{}]={}", k, v)).collect::<Vec<_>>().join(" ")
        };
        let line2 = format!("RP: {}/{}/{}  FV:({},{})  Stor: {}", d.rp[0], d.rp[1], d.rp[2], d.free.0, d.free.1, stor_str);
        self.text(scene, root, Rect::new(x + 8.0, dbg_y + 2.0, w - 16.0, 16.0), &line1, 9.5, th.text_primary, TextAlign::Left);
        self.text(scene, root, Rect::new(x + 8.0, dbg_y + 18.0, w - 16.0, 16.0), &line2, 9.0, th.text_muted, TextAlign::Left);

        // The program.
        let top = dbg_y + 42.0;
        let rows = (((r.h - (top - r.y) - 92.0) / 19.0) as usize).clamp(1, 20);
        self.instruct.rows = rows;
        self.instruct.first = self.instruct.first.min(self.instruct.lines.len().saturating_sub(1)) / rows * rows;
        let back = scene.insert(Some(root), Rect::new(x, top, w, rows as f32 * 19.0 + 4.0), Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: None, border_width: 0.0 });
        scene.set_interactive(back, WidgetTag(TAG_TITLEBAR_DRAG + 9), false);
        let visible: Vec<String> = self.instruct.lines.iter().skip(self.instruct.first).take(rows).cloned().collect();
        for (i, line) in visible.iter().enumerate() {
            let row = Rect::new(x + 2.0, top + 2.0 + i as f32 * 19.0, w - 4.0, 19.0);
            let at = self.instruct.first + i;
            let id = scene.insert(Some(root), row, Primitive::Rect { fill: if at == self.instruct.picked { th.accent_soft } else { Color::rgba(0, 0, 0, 0) }, radius: 7.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(id, WidgetTag(TAG_TT_LINE + i as u32), true);
            self.text(scene, root, Rect::new(row.x + 4.0, row.y, 30.0, row.h), &(at + 1).to_string(), 9.0, th.text_muted, TextAlign::Left);
            let short: String = line.chars().take(38).collect();
            self.text(scene, root, Rect::new(row.x + 34.0, row.y, row.w - 38.0, row.h), &short, 10.5, th.text_primary, TextAlign::Left);
        }
        if visible.is_empty() {
            self.text(scene, root, Rect::new(x + 8.0, top + 4.0, w - 16.0, 18.0), "No instructions", 10.5, th.text_muted, TextAlign::Left);
        }
        // The picked line, its help and what can be done with it.
        let y = top + rows as f32 * 19.0 + 10.0;
        let field = Rect::new(x, y, w, 26.0);
        let id = scene.insert(Some(root), field, Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: Some(if self.instruct.typing { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(TAG_TT_FIELD), true);
        let shown = if self.instruct.typing { self.field_view(&self.instruct.edit, 40) } else { self.instruct.edit.chars().take(40).collect() };
        self.text(scene, root, Rect::new(x + 8.0, y, w - 16.0, 26.0), &shown, 11.0, th.text_primary, TextAlign::Left);
        let help = if self.instruct.note.is_empty() && self.instruct.what < 3 { tt_code::help(&self.instruct.edit).to_string() } else { self.instruct.note.clone() };
        let ink = if self.instruct.note.is_empty() { th.text_muted } else { th.err };
        self.text(scene, root, Rect::new(x, y + 30.0, w, 16.0), &help.chars().take(48).collect::<String>(), 9.5, ink, TextAlign::Left);
        let y = y + 50.0;
        for (i, (label, tag)) in [("Insert", TAG_TT_INSERT), ("Delete", TAG_TT_DELETE), ("Earlier", TAG_TT_UP), ("Later", TAG_TT_DOWN)].into_iter().enumerate() {
            button(self, scene, Rect::new(x + i as f32 * (quarter + 4.0), y, quarter, 24.0), tag, label, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_shown_edited_and_previewed() {
        let mut a = GlyphForgeApp::new();
        a.tool = ActiveTool::Instructions;
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(!a.instruct.lines.is_empty() && !a.instruct.shown.is_empty(), "{}", a.instruct.note);
        a.instruct_click(TAG_TT_TAKE);
        assert!(a.project.instructions.is_some());
        a.build_scene(&mut scene, 1440.0, 900.0);
        let count = a.instruct.lines.len();
        a.instruct_click(TAG_TT_INSERT);
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!((a.instruct.lines.len(), a.instruct.picked), (count + 1, 1));
        a.instruct_click(TAG_TT_FIELD);
        a.instruct.edit = "SVTCA[x-axis]".into();
        a.handle_nav_key("enter");
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.instruct.lines[1], "SVTCA[x-axis]", "{}", a.status_hint);
        a.instruct_click(TAG_TT_DELETE);
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.instruct.lines.len(), count);
        a.instruct_click(TAG_TT_FIELD);
        a.instruct.edit.clear();
        a.instruct_click(TAG_TT_POINT + 3);
        assert_eq!(a.instruct.edit, "PUSH 3");
        a.instruct_click(TAG_TT_AUTO);
        assert!(a.project.instructions.is_none() && a.project.undo());
    }
}
