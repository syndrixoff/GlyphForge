//! Hint commands in the Instructions tool: choose a kind, click the points on the canvas. The
//! commands are drawn as arrows over the hinted pixels and listed in the card.

use super::instruct_tool::*;
use super::*;
use crate::tt_commands::{self, Act, Command, Commands, Outline, Spot, To, Width};

pub const TAG_CMD_TAB: u32 = 1120;
pub const TAG_CMD_KIND: u32 = 1121;
pub const TAG_CMD_AXIS: u32 = 1126;
pub const TAG_CMD_CHOICE: u32 = 1127;
pub const TAG_CMD_AUTO: u32 = 1128;
pub const TAG_CMD_DELETE: u32 = 1129;
pub const TAG_CMD_EARLIER: u32 = 1130;
pub const TAG_CMD_LATER: u32 = 1131;
pub const TAG_CMD_FIELD: u32 = 1132;
pub const TAG_CMD_UP: u32 = 1134;
pub const TAG_CMD_DOWN: u32 = 1135;
pub const TAG_CMD_LESS: u32 = 1136;
pub const TAG_CMD_MORE: u32 = 1137;
pub const TAG_CMD_ROW: u32 = 1140;
pub const TAG_CMD_END: u32 = 1160;
const ROWS: usize = 16;
/// The tab of the Instructions card with the commands.
pub const COMMANDS: usize = 4;

const KINDS: [&str; 5] = ["Align", "Link", "Double", "Between", "Delta"];

#[derive(Default)]
pub struct CommandUi {
    /// What the next clicks on points make; without it a click picks a command.
    pub kind: Option<Act>,
    pub across: bool,
    clicked: Vec<Spot>,
    pub pick: Option<usize>,
    first: usize,
    rows: usize,
    notes: Vec<(usize, String)>,
    noted: String,
}

fn kind_of(i: usize) -> Act {
    match i {
        0 => Act::Align(To::Zone),
        1 => Act::Link(Width::Auto),
        2 => Act::Double(Width::Auto),
        3 => Act::Between { round: false },
        _ => Act::Delta { sizes: Vec::new(), by: 4, last: false },
    }
}

fn number_of(a: &Act) -> usize {
    match a {
        Act::Align(_) => 0,
        Act::Link(_) => 1,
        Act::Double(_) => 2,
        Act::Between { .. } => 3,
        Act::Delta { .. } => 4,
    }
}

fn to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-3)).clamp(0.0, 1.0);
    (a.0 + dx * t - p.0).hypot(a.1 + dy * t - p.1)
}

impl GlyphForgeApp {
    pub(super) fn on_commands(&self) -> bool {
        self.tool == ActiveTool::Instructions && self.instruct.what == COMMANDS
    }

    fn commands_now(&self) -> (Commands, Outline) {
        tt_commands::current(&self.project, &self.active_glyph).unwrap_or_default()
    }

    /// The points as they are in the master on the canvas.
    fn command_points(&self) -> Outline {
        let g = self.project.glyphs.get(&self.active_glyph);
        g.and_then(|g| tt_commands::outline(&self.project, g, &self.active_master)).unwrap_or_default()
    }

    fn place_of(&self, o: &Outline, s: &Spot) -> Option<(f32, f32)> {
        o.get(s.contour)?.get(s.node).map(|p| self.last_canvas_transform.to_screen(p.0))
    }

    fn pick_command(&mut self, i: Option<usize>) {
        let list = self.commands_now().0.list;
        self.command.pick = i.filter(|i| *i < list.len());
        self.instruct.edit = self.command.pick.map_or(String::new(), |i| list[i].text());
        if let Some(i) = self.command.pick {
            let rows = self.command.rows.max(1);
            if i < self.command.first || i >= self.command.first + rows {
                self.command.first = i / rows * rows;
            }
        }
    }

    fn command_action(&mut self, id: &str, input: &str, then: Option<usize>) {
        if self.instruction_action(id, input) {
            self.pick_command(then);
        }
    }

    /// Enter in the field: change the picked command, or add one.
    pub(super) fn apply_command_line(&mut self) {
        let text = self.instruct.edit.trim().to_string();
        let count = self.commands_now().0.list.len();
        match self.command.pick {
            Some(i) => self.command_action("tt_set_hint", &format!("{} {}", i, text), Some(i)),
            None => self.command_action("tt_hint", &text, Some(count)),
        }
    }

    pub(super) fn delete_command(&mut self) -> bool {
        match self.command.pick {
            Some(i) => self.command_action("tt_unhint", &i.to_string(), i.checked_sub(1)),
            None => self.status_hint = "Pick a command first".into(),
        }
        true
    }

    /// Escape: forget the points clicked so far, then the kind.
    pub(super) fn leave_command(&mut self) -> bool {
        if self.command.clicked.is_empty() {
            self.command.kind = None;
            self.pick_command(None);
        }
        self.command.clicked.clear();
        true
    }

    /// Change the kind that is being placed, or the picked command.
    fn change_act(&mut self, f: impl Fn(&Act) -> Act) {
        if let Some(k) = &self.command.kind {
            self.command.kind = Some(f(k));
        } else if let Some((i, c)) = self.command.pick.and_then(|i| Some((i, self.commands_now().0.list.get(i)?.clone()))) {
            let c = Command { act: f(&c.act), ..c };
            self.command_action("tt_set_hint", &format!("{} {}", i, c.text()), Some(i));
        } else {
            self.status_hint = "Choose a kind of command, or pick one in the list".into();
        }
    }

    fn ask_for_point(&mut self) {
        let Some(k) = &self.command.kind else { return };
        let ask = match (k, self.command.clicked.len()) {
            (Act::Align(_), _) => "Click the point to align",
            (Act::Link(_), 0) => "Click the point the link starts from",
            (Act::Link(_), _) => "Now the point it leads to",
            (Act::Double(_), 0) => "Click one edge of the stem",
            (Act::Double(_), _) => "Now the other edge",
            (Act::Between { .. }, 0) => "Click the first of the two points that hold it",
            (Act::Between { .. }, 1) => "Now the second one",
            (Act::Between { .. }, _) => "Now the point that stays between them",
            (Act::Delta { .. }, _) => "Click the point to move at this size",
        };
        self.status_hint = ask.into();
    }

    pub(super) fn command_click(&mut self, tag: u32) {
        self.instruct.typing = tag == TAG_CMD_FIELD;
        self.caret_back = 0;
        match tag {
            TAG_CMD_TAB => {
                (self.instruct.what, self.command.first) = (COMMANDS, 0);
                self.instruct.stale();
                self.pick_command(None);
            }
            t if (TAG_CMD_KIND..TAG_CMD_KIND + 5).contains(&t) => {
                let i = (t - TAG_CMD_KIND) as usize;
                let same = self.command.kind.as_ref().is_some_and(|k| number_of(k) == i);
                self.pick_command(None);
                self.command.kind = (!same).then(|| kind_of(i));
                self.command.clicked.clear();
                self.ask_for_point();
            }
            TAG_CMD_AXIS => {
                let picked = self.command.pick.and_then(|i| Some((i, self.commands_now().0.list.get(i)?.clone())));
                if let (None, Some((i, c))) = (&self.command.kind, picked) {
                    self.command.across = !c.across;
                    let c = Command { across: !c.across, ..c };
                    self.command_action("tt_set_hint", &format!("{} {}", i, c.text()), Some(i));
                } else {
                    self.command.across = !self.command.across;
                }
            }
            TAG_CMD_CHOICE => self.change_act(|a| a.next()),
            TAG_CMD_LESS | TAG_CMD_MORE => {
                let step = if tag == TAG_CMD_MORE { 1 } else { -1 };
                self.change_act(|a| match a {
                    Act::Delta { sizes, by, last } => {
                        let by = if by + step == 0 { step } else { (by + step).clamp(-64, 64) };
                        Act::Delta { sizes: sizes.clone(), by, last: *last }
                    }
                    a => a.clone(),
                });
            }
            TAG_CMD_AUTO => self.command_action("tt_hints_auto", if self.command.across { "both" } else { "" }, None),
            TAG_CMD_DELETE => drop(self.delete_command()),
            TAG_CMD_EARLIER | TAG_CMD_LATER => {
                let count = self.commands_now().0.list.len();
                let to = self.command.pick.and_then(|i| if tag == TAG_CMD_EARLIER { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < count) });
                if let (Some(i), Some(to)) = (self.command.pick, to) {
                    self.command_action("tt_move_hint", &format!("{} {}", i, to), Some(to));
                }
            }
            TAG_CMD_UP => self.command.first = self.command.first.saturating_sub(self.command.rows),
            TAG_CMD_DOWN => {
                if self.command.first + self.command.rows < self.commands_now().0.list.len() {
                    self.command.first += self.command.rows;
                }
            }
            t if (TAG_CMD_ROW..TAG_CMD_ROW + ROWS as u32).contains(&t) => {
                (self.command.kind, self.command.clicked) = (None, Vec::new());
                self.pick_command(Some(self.command.first + (t - TAG_CMD_ROW) as usize));
            }
            _ => {}
        }
    }

    /// A click on the canvas: a point for the kind being placed, else the command under it.
    pub(super) fn press_command(&mut self, x: f32, y: f32) -> bool {
        if !self.on_commands() {
            return false;
        }
        self.instruct.typing = false;
        let o = self.command_points();
        let Some(kind) = self.command.kind.clone() else {
            let far = |c: &Command| {
                let at: Vec<(f32, f32)> = c.points.iter().filter_map(|s| self.place_of(&o, s)).collect();
                let ends = match (&c.act, &at[..]) {
                    (Act::Between { .. }, [a, b, rest @ ..]) => rest.iter().flat_map(|p| [(*a, *p), (*b, *p)]).collect(),
                    (_, [a, rest @ ..]) if !rest.is_empty() => rest.iter().map(|p| (*a, *p)).collect(),
                    (_, [a, ..]) => vec![(*a, *a)],
                    _ => Vec::new(),
                };
                ends.into_iter().map(|(a, b)| to_segment((x, y), a, b)).fold(f32::MAX, f32::min)
            };
            let list = self.commands_now().0.list;
            let near = (0..list.len()).map(|i| (i, far(&list[i]))).filter(|f| f.1 <= 12.0).min_by(|a, b| a.1.total_cmp(&b.1));
            self.pick_command(near.map(|n| n.0));
            return true;
        };
        let away = |p: Pt| {
            let q = self.last_canvas_transform.to_screen(p);
            (q.0 - x).hypot(q.1 - y)
        };
        let all = o.iter().enumerate().flat_map(|(c, l)| l.iter().enumerate().map(move |(n, p)| (Spot { contour: c, node: n, at: p.0 }, p.1)));
        let Some(hit) = all.filter(|(s, k)| *k != 2 && away(s.at) <= 14.0).min_by(|a, b| away(a.0.at).total_cmp(&away(b.0.at))).map(|h| h.0) else {
            self.ask_for_point();
            return true;
        };
        if self.command.clicked.iter().any(|s| (s.contour, s.node) == (hit.contour, hit.node)) {
            self.ask_for_point();
            return true;
        }
        self.command.clicked.push(hit);
        if self.command.clicked.len() < kind.least() {
            self.ask_for_point();
            return true;
        }
        let points = std::mem::take(&mut self.command.clicked);
        let act = match kind {
            Act::Delta { by, last, .. } => Act::Delta { sizes: vec![(self.instruct.ppem as u16, self.instruct.ppem as u16)], by, last },
            k => k,
        };
        let c = Command { across: self.command.across, points, act };
        let count = self.commands_now().0.list.len();
        self.command_action("tt_hint", &c.text(), Some(count));
        true
    }

    /// Remarks on the commands, worked out again after an edit.
    fn command_remarks(&mut self) {
        let key = format!("{} {} {:?}", self.active_glyph, self.project.undo_stack.len(), self.project.glyphs.get(&self.active_glyph).map(|g| &g.tt_commands.list));
        if key != self.command.noted {
            self.command.notes = crate::ttf_compiler::command_notes(&self.project, &self.active_glyph);
            self.command.noted = key;
        }
    }

    /// The commands as arrows, and the points that can be clicked.
    pub(super) fn draw_commands(&mut self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let (list, o) = (self.commands_now().0.list, self.command_points());
        let placing = self.command.kind.is_some();
        let all = || o.iter().flatten().map(|p| self.last_canvas_transform.to_screen(p.0));
        let half = |f: fn(&(f32, f32)) -> f32| (all().map(|p| f(&p)).fold(f32::MAX, f32::min) + all().map(|p| f(&p)).fold(f32::MIN, f32::max)) / 2.0;
        let centre = (half(|p| p.0), half(|p| p.1));
        // Point numbers, left out where they would cover each other.
        let mut numbers: Vec<(f32, f32)> = Vec::new();
        for (c, contour) in o.iter().enumerate() {
            for (n, p) in contour.iter().enumerate().filter(|(_, p)| p.1 != 2) {
                let (x, y) = self.last_canvas_transform.to_screen(p.0);
                let clicked = self.command.clicked.iter().any(|s| (s.contour, s.node) == (c, n));
                let (r, fill) = if clicked { (6.0, th.warn) } else { (if placing { 4.5 } else { 3.0 }, if p.1 == 0 { th.text_secondary } else { th.handle_dot }) };
                scene.insert(Some(root), Rect::new(x - r, y - r, 2.0 * r, 2.0 * r), Primitive::Circle { cx: r, cy: r, radius: r, fill, stroke: None });
                if clicked || placing && numbers.iter().all(|q| (q.0 - x).abs() > 24.0 || (q.1 - y).abs() > 10.0) {
                    numbers.push((x, y));
                    self.text(scene, root, Rect::new(x + 5.0, y + 3.0, 40.0, 12.0), &format!("{}.{}", c, n), 9.0, th.text_secondary, TextAlign::Left);
                }
            }
        }
        for (i, c) in list.iter().enumerate() {
            let at: Vec<(f32, f32)> = c.points.iter().filter_map(|s| self.place_of(&o, s)).collect();
            if at.len() != c.points.len() {
                continue;
            }
            let held = self.command.pick == Some(i);
            let col = if held { th.warn } else if c.across { th.ok } else { th.accent };
            let w = if held { 3.0 } else { 1.8 };
            // A line that ends in a head, short of the point itself.
            let arrow = |app: &Self, scene: &mut Scene, a: (f32, f32), b: (f32, f32), head: bool, w: f32| {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = dx.hypot(dy).max(1.0);
                let (ux, uy) = (dx / len, dy / len);
                let tip = (b.0 - ux * 5.0, b.1 - uy * 5.0);
                app.line(scene, root, a.0, a.1, tip.0, tip.1, col, w);
                if head {
                    for side in [1.0, -1.0] {
                        app.line(scene, root, tip.0, tip.1, tip.0 - ux * 9.0 - uy * 5.0 * side, tip.1 - uy * 9.0 + ux * 5.0 * side, col, w);
                    }
                }
            };
            let mut label = |app: &Self, x: f32, y: f32| {
                let word = if held { format!("{}: {}", i, c.act.choice()) } else { i.to_string() };
                let wide = word.len() as f32 * 6.0 + 10.0;
                scene.insert(Some(root), Rect::new(x, y - 8.0, wide, 16.0), Primitive::Rect { fill: th.surface_bg, radius: 8.0, border_color: Some(col), border_width: 1.0 });
                app.text(scene, root, Rect::new(x, y - 8.0, wide, 16.0), &word, 9.5, col, TextAlign::Center);
            };
            // Next to an arrow, not on it.
            let beside = |label: &mut dyn FnMut(&Self, f32, f32), m: (f32, f32)| if c.across { label(self, m.0 - 8.0, m.1 - 14.0) } else { label(self, m.0 + 6.0, m.1) };
            let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            match &c.act {
                Act::Align(_) | Act::Delta { .. } => {
                    let p = at[0];
                    let inner = if c.across { p.0 <= centre.0 } else { p.1 >= centre.1 };
                    let up = if let Act::Delta { by, .. } = c.act { by.signum() as f32 } else if inner { 1.0 } else { -1.0 };
                    let delta = matches!(c.act, Act::Delta { .. });
                    // An alignment comes from outside to its line, a delta leads away from its point.
                    let away = if c.across { (30.0 * up, 0.0) } else { (0.0, -30.0 * up) };
                    if delta {
                        label(self, p.0 + away.0 + 6.0, p.1 + away.1 - 6.0);
                        arrow(self, scene, p, (p.0 + away.0, p.1 + away.1), true, w);
                    } else {
                        let from = (p.0 - away.0, p.1 - away.1);
                        label(self, from.0 + 6.0, from.1 + 4.0);
                        arrow(self, scene, from, p, true, w);
                        let (tx, ty) = if c.across { (0.0, 14.0) } else { (14.0, 0.0) };
                        self.line(scene, root, p.0 - tx, p.1 - ty, p.0 + tx, p.1 + ty, col, w);
                    }
                }
                Act::Link(width) => {
                    let level = *width == Width::Level;
                    if !level || held {
                        beside(&mut label, mid(at[0], at[1]));
                    }
                    at[1..].iter().for_each(|&p| arrow(self, scene, at[0], p, !level, if level && !held { 1.0 } else { w }));
                }
                Act::Double(_) => {
                    let m = mid(at[0], at[1]);
                    beside(&mut label, m);
                    arrow(self, scene, m, at[0], true, w);
                    arrow(self, scene, m, at[1], true, w);
                }
                Act::Between { .. } => {
                    label(self, at[2].0 + 10.0, at[2].1 - 10.0);
                    for &p in &at[2..] {
                        arrow(self, scene, at[0], p, true, if held { w } else { 1.0 });
                        arrow(self, scene, at[1], p, true, if held { w } else { 1.0 });
                    }
                }
            }
        }
    }

    /// The part of the card below its tabs.
    pub(super) fn build_command_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        self.command_remarks();
        let list = self.commands_now().0.list;
        self.command.pick = self.command.pick.filter(|i| *i < list.len());
        let (x, w) = (r.x + 10.0, r.w - 20.0);
        let button = |app: &mut Self, scene: &mut Scene, r: Rect, tag: u32, label: &str, on: bool| {
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 9.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            app.text(scene, root, r, label, 10.5, th.text_primary, TextAlign::Center);
        };
        let state = if list.is_empty() { "Hinted as before".to_string() } else { format!("{} command{}", list.len(), if list.len() == 1 { "" } else { "s" }) };
        self.text(scene, root, Rect::new(x, r.y + 38.0, w - 110.0, 22.0), &state, 10.5, th.text_muted, TextAlign::Left);
        button(self, scene, Rect::new(x + w - 108.0, r.y + 38.0, 108.0, 22.0), TAG_CMD_AUTO, "From automatic", false);
        let y = r.y + 66.0;
        button(self, scene, Rect::new(x, y, 26.0, 24.0), TAG_TT_SMALLER, "-", false);
        self.text(scene, root, Rect::new(x + 30.0, y, 46.0, 24.0), &format!("{} px", self.instruct.ppem), 11.0, th.text_primary, TextAlign::Center);
        button(self, scene, Rect::new(x + 80.0, y, 26.0, 24.0), TAG_TT_LARGER, "+", false);
        button(self, scene, Rect::new(x + 112.0, y, 66.0, 24.0), TAG_TT_MODE, if self.instruct.full { "Full" } else { "Smooth" }, false);
        let picked = self.command.pick.map(|i| list[i].clone()).filter(|_| self.command.kind.is_none());
        let across = picked.as_ref().map_or(self.command.across, |c| c.across);
        button(self, scene, Rect::new(x + 184.0, y, w - 184.0, 24.0), TAG_CMD_AXIS, if across { "Along x" } else { "Along y" }, across);
        // What the next clicks make.
        let fifth = (w - 16.0) / 5.0;
        for (i, label) in KINDS.into_iter().enumerate() {
            let on = self.command.kind.as_ref().is_some_and(|k| number_of(k) == i);
            button(self, scene, Rect::new(x + i as f32 * (fifth + 4.0), r.y + 98.0, fifth, 24.0), TAG_CMD_KIND + i as u32, label, on);
        }
        let y = r.y + 126.0;
        let act = self.command.kind.clone().or(picked.map(|c| c.act));
        match &act {
            Some(Act::Delta { by, last, .. }) => {
                button(self, scene, Rect::new(x, y, 26.0, 24.0), TAG_CMD_LESS, "-", false);
                self.text(scene, root, Rect::new(x + 30.0, y, 70.0, 24.0), &format!("{:+} px", *by as f32 / 8.0), 11.0, th.text_primary, TextAlign::Center);
                button(self, scene, Rect::new(x + 104.0, y, 26.0, 24.0), TAG_CMD_MORE, "+", false);
                button(self, scene, Rect::new(x + 136.0, y, w - 136.0, 24.0), TAG_CMD_CHOICE, if *last { "Final" } else { "Middle" }, false);
            }
            Some(a) => {
                let long = match a.choice().as_str() {
                    "zone" => "To its zone".into(),
                    "grid" => "To the grid".into(),
                    "up" => "Up to the grid".into(),
                    "down" => "Down to the grid".into(),
                    "half" => "To the middle of a pixel".into(),
                    "keep" => "Stay where it is".into(),
                    "auto" => "Standard stem if near".into(),
                    "stem" => "Standard stem".into(),
                    "own" => "Own width, whole pixels".into(),
                    "free" => "Own width".into(),
                    "level" => "Same height".into(),
                    "round" => "To the grid".into(),
                    "smooth" => "Not rounded".into(),
                    c => c.replace("cvt=", "Control value "),
                };
                button(self, scene, Rect::new(x, y, w, 24.0), TAG_CMD_CHOICE, &long, false);
            }
            None => self.text(scene, root, Rect::new(x, y, w, 24.0), "Choose a kind and click points", 10.5, th.text_muted, TextAlign::Left),
        }
        // The list.
        let top = r.y + 156.0;
        let rows = (((r.h - 156.0 - 92.0) / 19.0).max(1.0) as usize).min(ROWS);
        self.command.rows = rows;
        self.command.first = self.command.first.min(list.len().saturating_sub(1)) / rows * rows;
        let first = self.command.first;
        if list.len() > rows {
            // Pages of a long list.
            button(self, scene, Rect::new(x + w - 168.0, r.y + 38.0, 26.0, 22.0), TAG_CMD_UP, "<", false);
            button(self, scene, Rect::new(x + w - 138.0, r.y + 38.0, 26.0, 22.0), TAG_CMD_DOWN, ">", false);
        }
        scene.insert(Some(root), Rect::new(x, top, w, rows as f32 * 19.0 + 4.0), Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: None, border_width: 0.0 });
        for (i, c) in list.iter().enumerate().skip(first).take(rows) {
            let row = Rect::new(x + 2.0, top + 2.0 + (i - first) as f32 * 19.0, w - 4.0, 19.0);
            let on = self.command.pick == Some(i);
            let id = scene.insert(Some(root), row, Primitive::Rect { fill: if on { th.accent_soft } else { Color::rgba(0, 0, 0, 0) }, radius: 7.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(id, WidgetTag(TAG_CMD_ROW + (i - first) as u32), true);
            let doubt = self.command.notes.iter().any(|n| n.0 == i);
            self.text(scene, root, Rect::new(row.x + 4.0, row.y, 24.0, row.h), &i.to_string(), 9.0, if doubt { th.warn } else { th.text_muted }, TextAlign::Left);
            let short: String = c.text().chars().take(38).collect();
            self.text(scene, root, Rect::new(row.x + 28.0, row.y, row.w - 32.0, row.h), &short, 10.5, if c.across { th.ok } else { th.text_primary }, TextAlign::Left);
        }
        // The picked command as text, and what is odd about it.
        let y = top + rows as f32 * 19.0 + 10.0;
        let id = scene.insert(Some(root), Rect::new(x, y, w, 26.0), Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: Some(if self.instruct.typing { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(TAG_CMD_FIELD), true);
        let (shown, ink) = if self.instruct.typing {
            (self.field_view(&self.instruct.edit, 40), th.text_primary)
        } else if self.instruct.edit.is_empty() {
            ("Type a command: link y 0.3 0.5".into(), th.text_muted)
        } else {
            (self.instruct.edit.chars().take(40).collect(), th.text_primary)
        };
        self.text(scene, root, Rect::new(x + 8.0, y, w - 16.0, 26.0), &shown, 11.0, ink, TextAlign::Left);
        let note = self.command.notes.iter().find(|n| Some(n.0) == self.command.pick).map(|n| n.1.clone()).unwrap_or_default();
        self.text(scene, root, Rect::new(x, y + 30.0, w, 16.0), &note.chars().take(52).collect::<String>(), 9.5, th.warn, TextAlign::Left);
        let quarter = (w - 12.0) / 4.0;
        for (i, (label, tag)) in [("Delete", TAG_CMD_DELETE), ("Earlier", TAG_CMD_EARLIER), ("Later", TAG_CMD_LATER)].into_iter().enumerate() {
            button(self, scene, Rect::new(x + i as f32 * (quarter * 4.0 / 3.0 + 4.0), y + 50.0, quarter * 4.0 / 3.0, 24.0), tag, label, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_placed_by_clicking_points_and_changed_in_the_card() {
        let mut a = GlyphForgeApp::new();
        a.active_glyph = "A".into();
        a.tool = ActiveTool::Instructions;
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let click = |a: &mut GlyphForgeApp, tag: u32| {
            a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
        };
        let press = |a: &mut GlyphForgeApp, node: (usize, usize)| {
            let p = a.command_points()[node.0][node.1].0;
            let (x, y) = a.last_canvas_transform.to_screen(p);
            assert!(a.handle_canvas_press(x + 2.0, y - 2.0));
        };
        let text = |a: &GlyphForgeApp| a.commands_now().0.list.iter().map(|c| c.text()).collect::<Vec<_>>();
        click(&mut a, TAG_CMD_TAB);
        click(&mut a, TAG_CMD_KIND);
        press(&mut a, (0, 5));
        click(&mut a, TAG_CMD_KIND + 1);
        press(&mut a, (0, 5));
        press(&mut a, (1, 0));
        a.instruct.ppem = 13;
        click(&mut a, TAG_CMD_KIND + 4);
        click(&mut a, TAG_CMD_MORE);
        press(&mut a, (1, 0));
        assert_eq!(text(&a), ["align y 0.5 zone", "link y 0.5 1.0 auto", "delta y 1.0 13 +0.625 middle"], "{}", a.status_hint);
        a.build_scene(&mut scene, 1440.0, 900.0);
        // Without a kind a click picks; buttons and the field change what is picked.
        assert!(a.handle_nav_key("escape"));
        click(&mut a, TAG_CMD_ROW + 1);
        click(&mut a, TAG_CMD_CHOICE);
        assert_eq!(text(&a)[1], "link y 0.5 1.0 stem");
        click(&mut a, TAG_CMD_EARLIER);
        assert_eq!((text(&a)[0].as_str(), a.command.pick), ("link y 0.5 1.0 stem", Some(0)));
        click(&mut a, TAG_CMD_FIELD);
        a.instruct.edit = "double y 0.5 1.0".into();
        assert!(a.handle_nav_key("enter"));
        assert_eq!(text(&a)[0], "double y 0.5 1.0 auto");
        press(&mut a, (0, 5));
        assert!(a.command.pick.is_some());
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(a.handle_nav_key("delete"));
        assert_eq!(text(&a).len(), 2);
        assert!(a.project.undo());
        assert_eq!(text(&a).len(), 3);
        // A list longer than the card has pages; the picked command can be moved on any of them.
        let many: Vec<String> = (0..20).map(|i| format!("align y 0.{} keep", i % 4)).collect();
        crate::actions::run(&mut a.project, "tt_hint", &many.join(";"), &["A".into()]).unwrap();
        a.build_scene(&mut scene, 1440.0, 900.0);
        click(&mut a, TAG_CMD_DOWN);
        let first = a.command.first;
        assert!(first > 0);
        click(&mut a, TAG_CMD_ROW + 1);
        click(&mut a, TAG_CMD_EARLIER);
        assert_eq!(a.command.pick, Some(first));
        click(&mut a, TAG_CMD_UP);
        assert_eq!(a.command.first, 0);
        click(&mut a, TAG_CMD_AUTO);
        assert!(a.project.glyphs["A"].tt_commands.list.len() >= 2 && text(&a).iter().all(|t| !t.starts_with("delta")));
        a.build_scene(&mut scene, 1440.0, 900.0);
    }
}
