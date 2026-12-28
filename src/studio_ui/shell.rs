//! The frame around the glyph: glyph sidebar, tool bar, metrics card, preview strip, the right
//! panel with one-click actions, and the command palette that reaches everything by typing.

use super::*;
use crate::actions::ACTIONS;

/// Width of the glyph sidebar of the Glyph Studio.
pub const SIDE_W: f32 = 236.0;
pub const DOCK_W: f32 = 316.0;
/// Room at the bottom of the canvas for the metrics card and the preview strip.
pub const STRIP_H: f32 = 92.0;
pub const CARD_H: f32 = 52.0;
/// Tags of the tabs of the glyphs opened last.
pub(super) const TAG_RECENT: u32 = 2030;
pub(super) const RECENT: usize = 8;
/// Accept and Discard of a proposal.
pub(super) const TAG_PROPOSAL: u32 = 2040;
/// Ball handles: two for each ball.
pub(super) const TAG_BALL: u32 = 3100;

pub const TAG_PALETTE_OPEN: u32 = 2500;
pub const TAG_SIDE_SEARCH: u32 = 2501;
pub const TAG_SIDE_TOGGLE: u32 = 2502;
pub const TAG_PALETTE_SCRIM: u32 = 2503;
pub const TAG_PALETTE_BOX: u32 = 2504;
/// Glyph cells of the sidebar.
pub const TAG_SIDE_CELL: u32 = 2520;
/// One-click actions of the right panel, in the order of [`QUICK`].
pub const TAG_QUICK: u32 = 2600;
pub const TAG_QUICK_ALL: u32 = 2620;
pub const TAG_PALETTE_ROW: u32 = 2700;
/// Minus and plus of left bearing, width and right bearing.
pub const TAG_NUDGE: u32 = 2900;

/// Values of the metrics card that take a number or a formula (left, width, right), and the recipe.
pub const TAG_LINK: u32 = 2070;

/// The actions that need no values: action id and button text.
pub const QUICK: [(&str, &str); 12] = [
    ("flip_h", "Flip H"),
    ("flip_v", "Flip V"),
    ("rotate", "Rotate 90°"),
    ("slant", "Slant 10°"),
    ("union", "Merge"),
    ("extremes", "Extremes"),
    ("harmonize", "Harmonize"),
    ("simplify", "Simplify"),
    ("round", "Round"),
    ("reverse", "Reverse"),
    ("direction_tt", "Direction"),
    ("auto_anchors", "Anchors"),
];

#[derive(Default)]
pub struct ShellUi {
    pub side_hidden: bool,
    pub side_query: String,
    /// Typing goes into the sidebar search.
    pub side_typing: bool,
    side_page: usize,
    side_pages: usize,
    side_names: Vec<String>,
    /// The glyph the sidebar last scrolled to.
    side_follow: String,
    pub palette: Option<Palette>,
    /// Curvature comb on the outline.
    pub comb: bool,
    /// The other masters behind the glyph.
    pub all_masters: bool,
    /// The coordinate being typed: which of X, Y, W, H, and its text.
    pub coord: Option<(usize, String)>,
    /// The metrics field being typed in: which one of the card, and its text.
    pub link: Option<(usize, String)>,
    /// Own words for the preview strip.
    pub proof_text: String,
    pub proof_typing: bool,
    /// Category and script of the sidebar, as places in their lists; 0 is all.
    pub filter: [usize; 2],
    /// Which of the two lists is open.
    pub filter_open: Option<usize>,
}

pub const TAG_PROOF: u32 = 2920;
pub const TAG_FILTER: u32 = 2930;
pub const TAG_FILTER_PICK: u32 = 2940;

const CATEGORIES: [&str; 7] = ["All kinds", "Letters", "Numbers", "Punctuation", "Symbols", "Marks", "Unencoded"];

/// Name and code point ranges of the scripts the sidebar can show.
const SCRIPTS: [(&str, &[(u32, u32)]); 15] = [
    ("All scripts", &[]),
    ("Latin", &[(0x41, 0x5A), (0x61, 0x7A), (0xC0, 0x24F), (0x1E00, 0x1EFF)]),
    ("Greek", &[(0x370, 0x3FF), (0x1F00, 0x1FFF)]),
    ("Cyrillic", &[(0x400, 0x52F)]),
    ("Armenian", &[(0x530, 0x58F)]),
    ("Hebrew", &[(0x590, 0x5FF)]),
    ("Arabic", &[(0x600, 0x6FF), (0x750, 0x77F), (0x8A0, 0x8FF), (0xFB50, 0xFDFF), (0xFE70, 0xFEFF)]),
    ("Devanagari", &[(0x900, 0x97F)]),
    ("Bengali", &[(0x980, 0x9FF)]),
    ("Tamil", &[(0xB80, 0xBFF)]),
    ("Other Indic", &[(0xA00, 0xB7F), (0xC00, 0xDFF)]),
    ("Thai", &[(0xE00, 0xE7F)]),
    ("Georgian", &[(0x10A0, 0x10FF)]),
    ("Kana", &[(0x3040, 0x30FF)]),
    ("Han and Hangul", &[(0x1100, 0x11FF), (0x3400, 0x9FFF), (0xAC00, 0xD7AF)]),
];

fn category(unicode: Option<u32>) -> usize {
    let Some(c) = unicode.and_then(char::from_u32) else { return 6 };
    let u = c as u32;
    if matches!(u, 0x300..=0x36F | 0x1AB0..=0x1AFF | 0x20D0..=0x20FF | 0x901..=0x903 | 0x93C..=0x94D | 0xB82 | 0xBBE..=0xBCD | 0xBD7 | 0x64B..=0x65F) {
        5
    } else if c.is_alphabetic() {
        1
    } else if c.is_numeric() {
        2
    } else if c.is_ascii_punctuation() && !"$+<=>^`|~".contains(c) || matches!(u, 0xA1 | 0xA7 | 0xAB | 0xB6 | 0xB7 | 0xBB | 0xBF | 0x2010..=0x205E) {
        3
    } else {
        4
    }
}

fn passes(unicode: Option<u32>, filter: [usize; 2]) -> bool {
    let kind = filter[0] == 0 || category(unicode) == filter[0];
    let script = filter[1] == 0 || unicode.is_some_and(|u| SCRIPTS[filter[1]].1.iter().any(|r| (r.0..=r.1).contains(&u)));
    kind && script
}

#[derive(Default)]
pub struct Palette {
    pub query: String,
    pub sel: usize,
    /// An action waiting for its values: `query` holds them.
    pub action: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Action(usize),
    Glyph(String),
    Tool(ActiveTool),
    /// A button of the window: its title and tag.
    Command(&'static str, u32),
    /// A step without a button: its id and title.
    Step(&'static str, &'static str),
}

pub(crate) const COMMANDS: [(&str, u32); 33] = [
    ("Shapes of the glyph", super::shapes_view::TAG_SHAPES),
    ("Show all masters", super::TAG_ALL_MASTERS),
    ("Check joining strokes", super::checks_view::TAG_CHECK_JOINS),
    ("Check colliding marks and dots", super::checks_view::TAG_CHECK_MARKS),
    ("Check results", super::checks_view::TAG_CHECK_SHOW),
    ("Font Map encoding", super::encoding_view::TAG_ENCODING),
    ("Glyph history (git)", super::history_view::TAG_HISTORY),
    ("Import SVG file", super::curve_aids::TAG_SVG),
    ("Tunni lines", super::curve_aids::TAG_TUNNI),
    ("Outline audit marks", super::curve_aids::TAG_AUDIT),
    ("Fix safe audit findings of this glyph", super::curve_aids::TAG_AUDIT_FIX),
    ("Compare mode", super::compare_view::TAG_COMPARE_TOGGLE),
    ("Compare: add a font", super::compare_view::TAG_COMPARE_ADD),
    ("Compare: show my font alone", super::compare_view::TAG_COMPARE_ALONE),
    ("Font Map page", 1006),
    ("Glyph Studio page", 1001),
    ("Variations page", 1002),
    ("Kerning page", 1003),
    ("Features page", 1007),
    ("Actions page", 1008),
    ("Notepad page", 1004),
    ("Code Mode page", 1005),
    ("New font", super::file_guard::TAG_FILE_NEW),
    ("Open font", TAG_FILE_OPEN),
    ("Save", TAG_FILE_SAVE),
    ("Undo", TAG_EDIT_UNDO),
    ("Redo", TAG_EDIT_REDO),
    ("Switch theme dark light", TAG_THEME_TOGGLE),
    ("Export TTF", TAG_EXPORT_TTF),
    ("Export OTF", TAG_EXPORT_OTF),
    ("Export WOFF2", TAG_EXPORT_WOFF2),
    ("Export variable TTF", TAG_EXPORT_VF),
    ("Export variable OTF", TAG_EXPORT_VF_OTF),
];

/// Every word of `query` is in `text`; a lower number is a better match.
fn rank(text: &str, query: &str) -> Option<usize> {
    let text = text.to_lowercase();
    let mut score = 0;
    for w in query.to_lowercase().split_whitespace() {
        let at = text.find(w)?;
        score += if at == 0 { 0 } else if text[..at].ends_with([' ', '_']) { 1 } else { 3 };
    }
    Some(score * 100 + text.len())
}

impl GlyphForgeApp {
    pub fn side_shown(&self) -> bool {
        self.tab == WorkspaceTab::GlyphStudio && !self.shell.side_hidden
    }

    /// What the palette offers for its query, best first.
    pub fn palette_entries(&self) -> Vec<Entry> {
        let Some(p) = &self.shell.palette else { return Vec::new() };
        let q = p.query.trim();
        if q.is_empty() {
            let common = ["compose", "width", "offset", "union", "autohint", "add_master", "kern", "upm"];
            let actions = common.iter().filter_map(|id| ACTIONS.iter().position(|a| a.id == *id)).map(Entry::Action);
            return actions.chain([Entry::Command("Export TTF", TAG_EXPORT_TTF), Entry::Command("Save", TAG_FILE_SAVE)]).collect();
        }
        let mut found: Vec<(usize, Entry)> = Vec::new();
        for (i, a) in ACTIONS.iter().enumerate() {
            if let Some(r) = rank(&format!("{} {} {}", a.title, a.group, a.id), q) {
                found.push((r + 10, Entry::Action(i)));
            }
        }
        for (title, tag) in COMMANDS {
            if let Some(r) = rank(title, q) {
                found.push((r, Entry::Command(title, tag)));
            }
        }
        for (id, title) in crate::keymap::steps() {
            if let Some(r) = rank(title, q) {
                found.push((r + 8, Entry::Step(id, title)));
            }
        }
        for t in ActiveTool::ALL {
            if let Some(r) = rank(&format!("{} tool", t.full_name()), q) {
                found.push((r + 5, Entry::Tool(t)));
            }
        }
        let exact = self.project.glyphs.contains_key(q).then(|| (0, Entry::Glyph(q.to_string())));
        let near = self.project.glyphs.keys().filter(|n| n.starts_with(q) && *n != q).take(5).map(|n| (400 + n.len(), Entry::Glyph(n.clone())));
        found.extend(exact.into_iter().chain(near));
        // One character means the glyph that has it.
        let mut chars = q.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if let Some((n, _)) = self.project.glyphs.iter().find(|(_, g)| g.all_unicodes().contains(&(c as u32))) {
                found.push((1, Entry::Glyph(n.clone())));
            }
        }
        found.sort_by_key(|f| f.0);
        found.dedup_by(|a, b| a.1 == b.1);
        found.into_iter().take(10).map(|f| f.1).collect()
    }

    pub fn open_palette(&mut self) {
        self.read_keys();
        self.keys.waiting = None;
        self.shell.palette = Some(Palette::default());
        self.shell.side_typing = false;
        self.caret_back = 0;
    }

    /// Run one action on the present glyph with its usual values.
    pub fn run_quick(&mut self, id: &str) {
        let Some(i) = ACTIONS.iter().position(|a| a.id == id) else { return };
        self.run_with(i, ACTIONS[i].default.to_string());
    }

    /// Run one action on the present glyph with these values.
    pub(super) fn run_with(&mut self, i: usize, values: String) {
        self.select_action(i);
        self.act_input = values;
        let all = std::mem::replace(&mut self.act_all, false);
        self.run_selected_action();
        self.act_all = all;
    }

    /// Choose the picked line of the palette. Returns a window action, if it was one.
    pub fn palette_enter(&mut self) -> Option<WindowAction> {
        let p = self.shell.palette.as_ref()?;
        if let Some(i) = p.action {
            let input = p.query.clone();
            self.shell.palette = None;
            self.run_with(i, input);
            return None;
        }
        let entry = self.palette_entries().into_iter().nth(p.sel)?;
        match entry {
            Entry::Action(i) => {
                let a = &ACTIONS[i];
                if a.params.is_empty() {
                    self.shell.palette = None;
                    self.run_quick(a.id);
                } else {
                    self.ask_values(i);
                }
                None
            }
            Entry::Glyph(n) => {
                self.shell.palette = None;
                self.show_glyph(n);
                None
            }
            Entry::Tool(t) => {
                self.shell.palette = None;
                self.run_command(crate::keymap::Run::Tool(t));
                None
            }
            Entry::Step(id, _) => {
                self.shell.palette = None;
                self.run_command(crate::keymap::Run::Step(id));
                None
            }
            Entry::Command(_, tag) => {
                self.shell.palette = None;
                self.handle_action_inner(InputAction::Click { tag: WidgetTag(tag) })
            }
        }
    }

    /// Ask for the values of an action in the palette, with the present or usual ones filled in.
    pub(super) fn ask_values(&mut self, i: usize) {
        self.select_action(i);
        let mut value = self.act_input.clone();
        if value.is_empty() {
            value = match ACTIONS[i].id {
                "export_profile" | "remove_profile" => self.project.profiles.first().map(|p| p.name.clone()),
                "remove_filter" => self.project.filters.first().map(|f| f.name.clone()),
                _ => None,
            }.unwrap_or_default();
        }
        if let Some(p) = &mut self.shell.palette {
            (p.action, p.query) = (Some(i), value);
        }
        self.caret_back = 0;
    }

    pub fn show_glyph(&mut self, name: String) {
        self.status_hint = format!("Glyph: {}", name);
        self.active_glyph = name;
        (self.selected_node, self.pen_active_contour) = (None, None);
        self.selected_nodes.clear();
        self.tab = WorkspaceTab::GlyphStudio;
    }

    pub(super) fn shell_click(&mut self, tag: u32) -> Option<WindowAction> {
        self.shell.link = None;
        match tag {
            TAG_PALETTE_OPEN => self.open_palette(),
            TAG_PALETTE_SCRIM => self.shell.palette = None,
            TAG_SIDE_SEARCH => (self.shell.side_typing, self.caret_back) = (true, 0),
            TAG_SIDE_TOGGLE => self.shell.side_hidden = !self.shell.side_hidden,
            TAG_QUICK_ALL => self.open_palette(),
            TAG_PROOF => (self.shell.proof_typing, self.caret_back) = (true, 0),
            t if (edit_tools::TAG_COORD..edit_tools::TAG_COORD + 4).contains(&t) => {
                let which = (t - edit_tools::TAG_COORD) as usize;
                let now = self.coordinates().map_or(String::new(), |v| format!("{:.0}", v[which]));
                (self.shell.coord, self.caret_back) = (Some((which, now)), 0);
            }
            t if (TAG_FILTER..TAG_FILTER + 2).contains(&t) => {
                let which = (t - TAG_FILTER) as usize;
                self.shell.filter_open = (self.shell.filter_open != Some(which)).then_some(which);
            }
            t if (TAG_FILTER_PICK..TAG_FILTER_PICK + 20).contains(&t) => {
                if let Some(which) = self.shell.filter_open.take() {
                    self.shell.filter[which] = (t - TAG_FILTER_PICK) as usize;
                    (self.shell.side_page, self.shell.side_follow) = (0, String::new());
                }
            }
            t if (TAG_SIDE_CELL..TAG_QUICK).contains(&t) => {
                if let Some(n) = self.shell.side_names.get((t - TAG_SIDE_CELL) as usize).cloned() {
                    self.shell.side_typing = false;
                    self.show_glyph(n);
                }
            }
            t if (TAG_QUICK..TAG_QUICK + QUICK.len() as u32).contains(&t) => self.run_quick(QUICK[(t - TAG_QUICK) as usize].0),
            t if (TAG_PALETTE_ROW..TAG_PALETTE_ROW + 20).contains(&t) => {
                if let Some(p) = &mut self.shell.palette {
                    p.sel = (t - TAG_PALETTE_ROW) as usize;
                }
                return self.palette_enter();
            }
            t if (TAG_NUDGE..TAG_NUDGE + 6).contains(&t) => {
                let k = (t - TAG_NUDGE) as usize;
                let step = if self.snapping_enabled { 10.0 } else { 1.0 };
                let by = if k % 2 == 0 { -step } else { step };
                let (glyph, master) = (self.active_glyph.clone(), self.active_master.clone());
                let side = [0, 2, 1][k / 2];
                let Some(now) = crate::links::measure(&self.project, &glyph, &master).and_then(|m| m[side]) else { return None };
                self.project.push_undo();
                if crate::links::put(&mut self.project, &glyph, side, &master, (now + by).round()) {
                    self.status_hint = format!("{} {} of {}: {:.0}", master, crate::links::SIDES[side], glyph, now + by);
                } else {
                    self.project.undo_stack.pop();
                }
            }
            _ => {}
        }
        None
    }

    /// Keys while the palette or the sidebar search takes them. `None`: not ours.
    pub(super) fn shell_nav_key(&mut self, key: &str) -> Option<bool> {
        if self.shell.palette.is_some() {
            let n = self.palette_entries().len().max(1);
            match key {
                "escape" => self.shell.palette = None,
                "enter" => self.pending_window_action = self.palette_enter(),
                "up" | "down" => {
                    if let Some(p) = &mut self.shell.palette {
                        p.sel = (p.sel.min(n - 1) + if key == "up" { n - 1 } else { 1 }) % n;
                    }
                }
                _ => return None,
            }
            return Some(true);
        }
        if let Some(done) = self.parts_key(key).or_else(|| self.shapes_key(key)) {
            return Some(done);
        }
        if let Some((which, text)) = self.shell.link.clone() {
            match key {
                "escape" => self.shell.link = None,
                "enter" => {
                    self.shell.link = None;
                    self.set_link(which, text.trim());
                }
                _ => return None,
            }
            return Some(true);
        }
        if let Some((which, text)) = self.shell.coord.clone() {
            match key {
                "escape" => self.shell.coord = None,
                "enter" => {
                    self.shell.coord = None;
                    match text.trim().parse::<f32>() {
                        Ok(v) if v.is_finite() => self.set_coordinate(which, v),
                        _ => self.status_hint = "Type a number".into(),
                    }
                }
                _ => return None,
            }
            return Some(true);
        }
        if self.instruct.typing && self.tool == ActiveTool::Instructions && matches!(key, "escape" | "enter") {
            if key == "enter" {
                self.apply_instruction_line();
            }
            self.instruct.typing = false;
            return Some(true);
        }
        if self.shell.proof_typing && matches!(key, "escape" | "enter") {
            self.shell.proof_typing = false;
            return Some(true);
        }
        if self.shell.side_typing && self.side_shown() {
            match key {
                "escape" => {
                    self.shell.side_typing = false;
                    self.shell.side_query.clear();
                }
                "enter" => {
                    self.shell.side_typing = false;
                    if let Some(n) = self.shell.side_names.first().cloned() {
                        self.show_glyph(n);
                    }
                }
                _ => return None,
            }
            return Some(true);
        }
        None
    }

    /// Turn the pages of the sidebar. `false` when the pointer is elsewhere.
    pub(super) fn shell_scroll(&mut self, dy: i32) -> bool {
        if !self.side_shown() || self.pointer.0 >= SIDE_W || self.pointer.0 <= 0.0 || dy == 0 {
            return false;
        }
        self.shell.side_page = if dy < 0 { (self.shell.side_page + 1).min(self.shell.side_pages.saturating_sub(1)) } else { self.shell.side_page.saturating_sub(1) };
        true
    }

    /// A character typed where no field takes it: a tool, `/` for the palette, or what the user chose.
    pub(super) fn shell_key(&mut self, ch: char) -> bool {
        use crate::keymap::Chord;
        let key = Chord::typed(ch);
        // With Shift or Caps Lock a letter counts as the plain one, unless it has its own command.
        self.press_chord(&key).or_else(|| self.press_chord(&Chord { shift: false, ..key })).unwrap_or(false)
    }

    /// A tooltip with the keys of a command.
    pub(super) fn tip(&self, text: &str, id: &str) -> String {
        let keys = self.keys.map.keys_of(id);
        if keys.is_empty() { text.to_string() } else { format!("{} ({})", text, keys) }
    }

    // ------------------------------------------------------------------------
    // Drawing
    // ------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub(super) fn button(&mut self, scene: &mut Scene, root: ElementId, r: Rect, tag: u32, label: &str, ink: Color, th: StudioTheme) {
        let id = scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_elev, radius: 10.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(tag), true);
        self.text(scene, root, r, label, 11.0, ink, TextAlign::Center);
    }

    pub(super) fn card(&self, scene: &mut Scene, root: ElementId, r: Rect, title: &str, th: StudioTheme) {
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 16.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        if !title.is_empty() {
            self.text(scene, root, Rect::new(r.x + 12.0, r.y + 8.0, r.w - 24.0, 16.0), title, 10.5, th.text_muted, TextAlign::Left);
        }
    }

    /// The glyphs of the font beside the canvas.
    pub(super) fn build_sidebar(&mut self, scene: &mut Scene, root: ElementId, y: f32, h: f32, th: StudioTheme) {
        scene.insert(Some(root), Rect::new(0.0, y, SIDE_W, h), Primitive::Rect { fill: th.chrome_bg, radius: 0.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        let search = Rect::new(10.0, y + 10.0, SIDE_W - 56.0, 30.0);
        let typing = self.shell.side_typing;
        let id = scene.insert(Some(root), search, Primitive::Rect { fill: th.recessed_bg, radius: 15.0, border_color: Some(if typing { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(TAG_SIDE_SEARCH), true);
        draw_icon(scene, root, Icon::Search, Rect::new(search.x + 8.0, search.y, 18.0, search.h), 13.0, th.text_muted, 1.4);
        let shown = if typing {
            self.field_view(&self.shell.side_query, 18)
        } else if self.shell.side_query.is_empty() {
            "Search glyphs".to_string()
        } else {
            self.shell.side_query.clone()
        };
        let ink = if self.shell.side_query.is_empty() { th.text_muted } else { th.text_primary };
        self.text(scene, root, Rect::new(search.x + 30.0, search.y, search.w - 38.0, search.h), &shown, 11.5, ink, TextAlign::Left);
        let tip = self.tip("Hide glyphs", "sidebar");
        self.icon_button(scene, root, Rect::new(SIDE_W - 40.0, y + 10.0, 30.0, 30.0), TAG_SIDE_TOGGLE, Icon::ChevronLeft, &tip, th, th.text_secondary, false);

        let half = (SIDE_W - 26.0) / 2.0;
        for (i, label) in [CATEGORIES[self.shell.filter[0]], SCRIPTS[self.shell.filter[1]].0].into_iter().enumerate() {
            let r = Rect::new(10.0 + i as f32 * (half + 6.0), y + 46.0, half, 24.0);
            let on = self.shell.filter_open == Some(i) || self.shell.filter[i] > 0;
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_bg }, radius: 10.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_FILTER + i as u32), true);
            self.text(scene, root, Rect::new(r.x + 8.0, r.y, r.w - 26.0, r.h), label, 10.0, th.text_primary, TextAlign::Left);
            draw_icon(scene, root, Icon::ChevronDown, Rect::new(r.x + r.w - 20.0, r.y, 16.0, r.h), 10.0, th.text_muted, 1.4);
        }
        if let Some(which) = self.shell.filter_open {
            let n = if which == 0 { CATEGORIES.len() } else { SCRIPTS.len() };
            let mut counts = vec![0usize; n];
            for g in self.project.glyphs.values() {
                for (i, c) in counts.iter_mut().enumerate() {
                    let mut filter = self.shell.filter;
                    filter[which] = i;
                    *c += usize::from(passes(g.unicode, filter));
                }
            }
            for (i, count) in counts.into_iter().enumerate() {
                let r = Rect::new(10.0, y + 76.0 + i as f32 * 28.0, SIDE_W - 20.0, 26.0);
                let on = self.shell.filter[which] == i;
                let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_bg }, radius: 10.0, border_color: Some(th.border_subtle), border_width: 1.0 });
                scene.set_interactive(id, WidgetTag(TAG_FILTER_PICK + i as u32), true);
                let label = if which == 0 { CATEGORIES[i] } else { SCRIPTS[i].0 };
                let ink = if count == 0 { th.text_muted } else { th.text_primary };
                self.text(scene, root, Rect::new(r.x + 12.0, r.y, r.w - 70.0, r.h), label, 11.0, ink, TextAlign::Left);
                self.text(scene, root, Rect::new(r.x + r.w - 62.0, r.y, 50.0, r.h), &count.to_string(), 10.0, th.text_muted, TextAlign::Right);
            }
            return;
        }

        let mut found = query_font_map(&self.project, &self.active_master, FontMapFilter::All, &self.shell.side_query);
        if self.shell.filter != [0, 0] {
            found.retain(|n| self.project.glyphs.get(n).is_some_and(|g| passes(g.unicode, self.shell.filter)));
        }
        const COLS: usize = 4;
        let cell_w = (SIDE_W - 20.0 - 3.0 * 4.0) / COLS as f32;
        let cell_h = 60.0;
        let rows = (((h - 106.0) / (cell_h + 4.0)) as usize).clamp(1, 80 / COLS);
        let per = COLS * rows;
        self.shell.side_pages = found.len().div_ceil(per).max(1);
        // Turn to the glyph when another one is opened.
        let follow = format!("{}\t{}", self.active_glyph, self.shell.side_query);
        if self.shell.side_follow != follow {
            self.shell.side_follow = follow;
            self.shell.side_page = found.iter().position(|n| *n == self.active_glyph).map_or(0, |i| i / per);
        }
        self.shell.side_page = self.shell.side_page.min(self.shell.side_pages - 1);
        self.shell.side_names = found.iter().skip(self.shell.side_page * per).take(per).cloned().collect();
        let upm = self.project.masters.first().map_or(1000.0, |m| m.metrics.upm).max(1.0);
        for (i, name) in self.shell.side_names.clone().iter().enumerate() {
            let r = Rect::new(10.0 + (i % COLS) as f32 * (cell_w + 4.0), y + 78.0 + (i / COLS) as f32 * (cell_h + 4.0), cell_w, cell_h);
            let on = *name == self.active_glyph;
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_bg }, radius: 10.0, border_color: Some(if on { th.accent } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_SIDE_CELL + i as u32), true);
            let ink = if on { th.accent } else { th.text_primary };
            if let Some(layer) = crate::instances::layer_at(&self.project, name, &self.active_master) {
                let sc = (34.0 / upm).min((cell_w - 8.0) / layer.advance_width.max(1.0));
                let (x0, base) = (r.x + (cell_w - layer.advance_width * sc) * 0.5, r.y + 33.0);
                self.fill_glyph(scene, root, name, &layer, &|v| x0 + v * sc, &|v| base - v * sc, ink);
            }
            let short: String = if name.chars().count() > 8 { name.chars().take(7).chain(['…']).collect() } else { name.clone() };
            self.text(scene, root, Rect::new(r.x + 2.0, r.y + cell_h - 15.0, cell_w - 4.0, 13.0), &short, 8.5, th.text_muted, TextAlign::Center);
        }
        let foot = format!("{} glyphs  ·  {}/{}", found.len(), self.shell.side_page + 1, self.shell.side_pages);
        self.text(scene, root, Rect::new(12.0, y + h - 22.0, SIDE_W - 24.0, 18.0), &foot, 10.0, th.text_muted, TextAlign::Center);
    }

    /// The tools in a bar over the canvas.
    pub(super) fn build_tool_bar(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, th: StudioTheme) {
        let n = ActiveTool::ALL.len();
        let groups = (n - 1) / 4;
        let cell = ((w - 16.0 - groups as f32 * 8.0) / n as f32).clamp(20.0, 36.0);
        let total = cell * n as f32 + groups as f32 * 8.0 + 8.0;
        let left = x + (w - total) * 0.5;
        let bar = Rect::new(left, y, total, 40.0);
        let id = self.glass(scene, root, bar, 16.0, th.border_strong, th);
        scene.set_interactive(id, WidgetTag(TAG_TITLEBAR_DRAG + 9), false);
        let at = |i: usize| left + 4.0 + i as f32 * cell + (i / 4) as f32 * 8.0;
        for i in (4..n).step_by(4) {
            self.line(scene, root, at(i) - 4.0, y + 10.0, at(i) - 4.0, y + 30.0, th.border_subtle, 1.0);
        }
        let active = ActiveTool::ALL.iter().position(|t| *t == self.tool).unwrap_or(0);
        self.tool_bar_target = at(active) - left;
        if !self.animated || self.tool_bar_y < 0.0 {
            self.tool_bar_y = self.tool_bar_target;
        }
        scene.insert(Some(root), Rect::new(left + self.tool_bar_y, y + 4.0, cell, 32.0), Primitive::Rect { fill: th.accent_soft, radius: 11.0, border_color: Some(th.accent_border), border_width: 1.0 });
        for (i, tool) in ActiveTool::ALL.into_iter().enumerate() {
            let tag = TAG_TOOL_BASE + i as u32;
            let hv = self.hover_amt(tag);
            let r = Rect::new(at(i), y + 4.0, cell, 32.0);
            let tid = scene.insert(Some(root), r, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 11.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(tid, WidgetTag(tag), true);
            let col = if self.tool == tool { th.accent } else { th.text_secondary.lerp(th.text_primary, hv) };
            draw_icon(scene, root, Icon::for_tool(tool), r, 17.0 + hv * 2.0, col, 1.6);
            self.tooltips.push((tag, r, self.tip(&format!("{} — {}", tool.full_name(), tool.hint()), &crate::keymap::tool_id(tool)), false));
        }
    }

    /// The outlines of the other masters, faint, behind the glyph.
    pub(super) fn draw_all_masters(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let Some(g) = self.project.glyphs.get(&self.active_glyph).filter(|_| self.shell.all_masters) else { return };
        let t = self.last_canvas_transform;
        let (sx, sy) = (|v: f32| t.origin_x + v * t.scale, |v: f32| t.baseline_y - v * t.scale);
        for m in self.project.masters.iter().filter(|m| m.name != self.active_master) {
            let Some(layer) = g.layers.get(&m.name) else { continue };
            let shown = crate::ttf_compiler::flatten_layer_components(&self.project, layer, &m.name);
            for c in shown.elements.iter().filter(|e| e.visible).flat_map(|e| &e.contours) {
                let p = flatten_contour(c, 12);
                let n = if c.closed { p.len() } else { p.len().saturating_sub(1) };
                for i in 0..n {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    self.line(scene, root, sx(a.x), sy(a.y), sx(b.x), sy(b.y), th.text_muted.mul_alpha(0.6), 1.2);
                }
            }
        }
    }

    /// The outlines proposed for the glyph, over the canvas.
    pub(super) fn draw_proposal(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let offer = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.proposal.as_ref());
        let Some(layer) = offer.and_then(|p| p.layers.get(&self.active_master)) else { return };
        let t = self.last_canvas_transform;
        let (sx, sy) = (|v: f32| t.origin_x + v * t.scale, |v: f32| t.baseline_y - v * t.scale);
        let shown = crate::ttf_compiler::flatten_layer_components(&self.project, layer, &self.active_master);
        self.fill_layer(scene, root, &shown, &sx, &sy, th.sigma.mul_alpha(0.22));
        for c in shown.elements.iter().flat_map(|e| &e.contours) {
            let p = flatten_contour(c, 12);
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                self.line(scene, root, sx(a.x), sy(a.y), sx(b.x), sy(b.y), th.sigma, 1.8);
            }
        }
    }

    /// The balls of the glyph, with a dot at each middle to move it and one on its rim to size it.
    pub(super) fn draw_balls(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        if self.tool != ActiveTool::Contour {
            return;
        }
        let layer = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master));
        let Some(e) = layer.and_then(|l| l.elements.iter().find(|e| !e.balls.is_empty())) else { return };
        let t = self.last_canvas_transform;
        for (i, b) in e.balls.iter().enumerate() {
            let col = if b.weight < 0.0 { th.err } else { th.sigma };
            let (x, y) = (t.origin_x + b.at.x * t.scale, t.baseline_y - b.at.y * t.scale);
            let r = b.radius * t.scale;
            let at = |k: usize| {
                let a = k as f32 / 40.0 * std::f32::consts::TAU;
                (x + r * a.cos(), y + r * a.sin())
            };
            for k in 0..40 {
                let (from, to) = (at(k), at(k + 1));
                self.line(scene, root, from.0, from.1, to.0, to.1, col.mul_alpha(0.55), 1.0);
            }
            for (which, (cx, cy), size) in [(0, (x, y), 13.0), (1, at(35), 10.0)] {
                let id = scene.insert(Some(root), Rect::new(cx - size * 0.5, cy - size * 0.5, size, size), Primitive::Rect { fill: if which == 0 { col } else { th.canvas_bg }, radius: size * 0.5, border_color: Some(col), border_width: 1.5 });
                scene.set_interactive(id, WidgetTag(TAG_BALL + i as u32 * 2 + which), true);
            }
        }
    }

    /// Move or size a ball under the pointer.
    pub(super) fn drag_ball(&mut self, tag: u32, x: f32, y: f32) -> bool {
        if !(TAG_BALL..TAG_BALL + 2 * crate::metaball::MOST as u32).contains(&tag) {
            return false;
        }
        let (i, rim) = (((tag - TAG_BALL) / 2) as usize, (tag - TAG_BALL) % 2 == 1);
        let to = self.last_canvas_transform.to_font(x, y);
        let layer = self.project.glyphs.get_mut(&self.active_glyph).and_then(|g| g.layers.get_mut(&self.active_master));
        let Some(e) = layer.and_then(|l| l.elements.iter_mut().find(|e| !e.balls.is_empty())) else { return false };
        if i >= e.balls.len() {
            return false;
        }
        let done = crate::metaball::edit(e, |b| {
            if rim {
                b[i].radius = (to.x - b[i].at.x).hypot(to.y - b[i].at.y).round().clamp(5.0, 4000.0);
            } else {
                b[i].at = crate::model::Pt::new(to.x.round(), to.y.round());
            }
        });
        self.status_hint = match done {
            Ok(()) => format!("Ball {}: {:.0}, {:.0}, radius {:.0}", i + 1, e.balls[i].at.x, e.balls[i].at.y, e.balls[i].radius),
            Err(why) => why,
        };
        true
    }

    /// What is proposed, with the buttons to accept or discard it.
    pub(super) fn build_proposal_card(&mut self, scene: &mut Scene, root: ElementId, area: Rect, th: StudioTheme) {
        let Some(note) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.proposal.as_ref()).map(|p| p.note.clone()) else { return };
        let w = 480.0f32.min(area.w - 24.0);
        let r = Rect::new(area.x + (area.w - w) * 0.5, area.y, w, area.h);
        self.card(scene, root, r, "", th);
        let waiting: Vec<&String> = self.project.glyphs.iter().filter(|(_, g)| g.proposal.is_some()).map(|(n, _)| n).collect();
        let place = if waiting.len() < 2 { String::new() } else { format!(" {} of {}", waiting.iter().take_while(|n| **n <= &self.active_glyph).count(), waiting.len()) };
        let said: String = format!("Proposed{}: {}", place, if note.is_empty() { "a change" } else { &note }).chars().take(((w - 200.0) / 7.0) as usize).collect();
        self.text(scene, root, Rect::new(r.x + 14.0, r.y + 11.0, w - 200.0, 18.0), &said, 12.0, th.sigma, TextAlign::Left);
        self.button(scene, root, Rect::new(r.x + w - 174.0, r.y + 6.0, 80.0, 28.0), TAG_PROPOSAL, "Accept", th.accent, th);
        self.button(scene, root, Rect::new(r.x + w - 88.0, r.y + 6.0, 80.0, 28.0), TAG_PROPOSAL + 1, "Discard", th.text_secondary, th);
    }

    pub(super) fn proposal_click(&mut self, accept: bool) {
        self.project.push_undo();
        let id = if accept { "accept_proposal" } else { "discard_proposal" };
        let done = crate::actions::run(&mut self.project, id, "", std::slice::from_ref(&self.active_glyph));
        self.status_hint = done.unwrap_or_else(|e| e);
        if let Some((next, _, left)) = self.project.step_proposal(&self.active_glyph, true).filter(|n| n.0 != self.active_glyph) {
            self.status_hint.push_str(&format!("; {} waiting, next is {} (command palette: Next waiting proposal)", left, next));
        }
        (self.selected_node, self.pen_active_contour) = (None, None);
        self.selected_nodes.clear();
    }

    /// Start typing in a field of the metrics card.
    pub(super) fn link_click(&mut self, which: usize) {
        (self.shell.side_typing, self.shell.proof_typing, self.shell.coord, self.instruct.typing) = (false, false, None, false);
        let Some(g) = self.project.glyphs.get(&self.active_glyph) else { return };
        let now = match [0, 2, 1].get(which) {
            None => g.links.recipe.clone().unwrap_or_default(),
            Some(&side) => match g.links.key(side, &self.active_master) {
                Some(t) => t.to_string(),
                None => crate::links::measure(&self.project, &self.active_glyph, &self.active_master).and_then(|m| m[side]).map_or(String::new(), |v| format!("{:.0}", v)),
            },
        };
        self.status_hint = if which == 3 { "Type a recipe such as A+acutecomb; empty ends it" } else { "Type a number, or a formula such as =n+10; empty ends the link" }.into();
        (self.shell.link, self.caret_back) = (Some((which, now)), 0);
    }

    /// Take what was typed: a formula or recipe for every master, a number for this one.
    fn set_link(&mut self, which: usize, text: &str) {
        let (glyph, master) = (self.active_glyph.clone(), self.active_master.clone());
        let Some(links) = self.project.glyphs.get(&glyph).map(|g| g.links.clone()) else { return };
        let one = std::slice::from_ref(&glyph);
        self.project.push_undo();
        let done = match [0, 2, 1].get(which) {
            None if text == links.recipe.as_deref().unwrap_or("") => Err(String::new()),
            None => crate::actions::run(&mut self.project, "recipe", if text.is_empty() { "none" } else { text }, one),
            Some(&side) => {
                let name = crate::links::SIDES[side];
                let own = links.own.get(&master).is_some_and(|k| k[side].is_some());
                let place = if own { format!(" in={}", master) } else { String::new() };
                match text.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() < 1e5) {
                    _ if Some(text) == links.key(side, &master) => Err(String::new()),
                    _ if text.is_empty() && links.key(side, &master).is_none() => Err(String::new()),
                    _ if text.is_empty() => crate::actions::run(&mut self.project, "unlink", &format!("{}{}", name, place), one),
                    Some(v) => {
                        let linked = links.key(side, &master).is_some();
                        if linked {
                            let _ = crate::actions::run(&mut self.project, "unlink", name, one);
                        }
                        let moved = crate::links::put(&mut self.project, &glyph, side, &master, v);
                        if moved || linked { Ok(format!("{} {} of {}: {}{}", master, name, glyph, v, if linked { "; its formula is gone" } else { "" })) } else { Err(String::new()) }
                    }
                    None => crate::actions::run(&mut self.project, "link", &format!("{} {}{}", name, text, place), one),
                }
            }
        };
        self.status_hint = done.unwrap_or_else(|e| {
            self.project.undo_stack.pop();
            e
        });
    }

    /// Tabs of the glyphs opened last, at the bottom left of the canvas.
    pub(super) fn build_recent_tabs(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, th: StudioTheme) {
        self.recent.retain(|n| self.project.glyphs.contains_key(n));
        if !self.recent.contains(&self.active_glyph) && self.project.glyphs.contains_key(&self.active_glyph) {
            if self.recent.len() == RECENT {
                self.recent.remove(0);
            }
            self.recent.push(self.active_glyph.clone());
        }
        // One glyph needs no tabs.
        if self.recent.len() < 2 {
            return;
        }
        let each = (w / self.recent.len() as f32 - 6.0).clamp(30.0, 66.0);
        for (i, name) in self.recent.clone().into_iter().enumerate() {
            let r = Rect::new(x + i as f32 * (each + 6.0), y, each, 28.0);
            if r.x + r.w > x + w {
                break;
            }
            let on = name == self.active_glyph;
            let label: String = name.chars().take((each / 7.0) as usize).collect();
            self.button(scene, root, r, TAG_RECENT + i as u32, &label, if on { th.accent } else { th.text_secondary }, th);
            if on {
                self.line(scene, root, r.x + 9.0, r.y + r.h - 3.0, r.x + r.w - 9.0, r.y + r.h - 3.0, th.accent, 2.0);
            }
        }
    }

    /// The clickable ground of a metrics field; framed while it is typed in.
    fn link_field(&self, scene: &mut Scene, root: ElementId, r: Rect, which: u32, typing: bool, th: StudioTheme) {
        let fill = if typing { th.recessed_bg } else { Color::rgba(0, 0, 0, 0) };
        let id = scene.insert(Some(root), r, Primitive::Rect { fill, radius: 8.0, border_color: typing.then_some(th.accent_border), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(TAG_LINK + which), true);
    }

    /// Glyph switcher, bearings and width under the glyph.
    pub(super) fn build_metrics_card(&mut self, scene: &mut Scene, root: ElementId, area: Rect, th: StudioTheme) {
        let w = 560.0f32.min(area.w - 24.0);
        let r = Rect::new(area.x + (area.w - w) * 0.5, area.y + area.h - STRIP_H - CARD_H - 8.0, w, CARD_H);
        self.card(scene, root, r, "", th);
        // The canvas below must not take clicks between the controls.
        for (i, icon, tip, bx) in [(0u32, Icon::ChevronLeft, "Previous glyph (Left)", r.x + 8.0), (1, Icon::ChevronRight, "Next glyph (Right)", r.x + 112.0)] {
            self.icon_button(scene, root, Rect::new(bx, r.y + 12.0, 26.0, 28.0), TAG_GLYPH_BASE + i, icon, tip, th, th.text_secondary, false);
        }
        let name_r = Rect::new(r.x + 36.0, r.y + 6.0, 74.0, 24.0);
        let id = scene.insert(Some(root), name_r, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 10.0, border_color: None, border_width: 0.0 });
        scene.set_interactive(id, WidgetTag(TAG_GLYPH_BASE + 2), true);
        let mut shown: String = self.active_glyph.chars().take(9).collect();
        if self.active_glyph.chars().count() > 9 {
            shown.push('…');
        }
        self.text(scene, root, name_r, &shown, 12.5, th.text_primary, TextAlign::Center);
        self.tooltips.push((TAG_GLYPH_BASE + 2, name_r, format!("{}: open the Font Map", self.active_glyph), false));
        let code = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.unicode).map_or(String::new(), |u| format!("U+{:04X}", u));
        let cut = |s: &str, room: usize| if s.chars().count() > room { s.chars().take(room - 1).chain(['…']).collect() } else { s.to_string() };
        let Some(g) = self.project.glyphs.get(&self.active_glyph) else { return };
        let links = g.links.clone();
        // The recipe takes the place of the code point; either one can be clicked.
        let part_r = Rect::new(r.x + 36.0, r.y + 29.0, 74.0, 17.0);
        let typing = self.shell.link.as_ref().filter(|l| l.0 == 3).map(|l| self.field_view(&l.1, 13));
        self.link_field(scene, root, part_r, 3, typing.is_some(), th);
        let tip = match &links.recipe {
            Some(r) => format!("{} · rebuilt from {}", code, r),
            None => format!("{} · click to build it from a recipe", code),
        };
        self.tooltips.push((TAG_LINK + 3, part_r, tip, false));
        let ink = if typing.is_some() { th.text_primary } else if links.recipe.is_some() { th.accent } else { th.text_muted };
        let line = typing.unwrap_or_else(|| links.recipe.as_deref().map_or(code, |r| cut(r, 13)));
        self.text(scene, root, part_r, &line, 9.5, ink, TextAlign::Center);

        let Some(layer) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)).cloned() else { return };
        let [lsb, rsb, adv] = crate::links::measure_layer(&self.project, &layer, &self.active_master);
        let empty = layer.advance_width;
        let (lsb, adv, rsb) = (lsb.unwrap_or(0.0), adv.unwrap_or(empty), rsb.unwrap_or(empty));
        let col_w = (w - 152.0 - 66.0) / 3.0;
        for (k, (label, value)) in [("LSB", lsb), ("WIDTH", adv), ("RSB", rsb)].into_iter().enumerate() {
            let cx = r.x + 146.0 + k as f32 * col_w;
            // A formula stands where the name of the side was, in a warning colour when out of date.
            let side = [0, 2, 1][k];
            let key = links.key(side, &self.active_master);
            let fits = key.is_none() || crate::links::in_step(&self.project, &self.active_glyph, side, &self.active_master);
            let (head, ink) = match key {
                Some(t) => (cut(&format!("{} {}", label, t), (col_w / 5.4) as usize), if fits { th.accent } else { th.warn }),
                None => (label.to_string(), th.text_muted),
            };
            self.text(scene, root, Rect::new(cx, r.y + 5.0, col_w, 14.0), &head, 9.0, ink, TextAlign::Center);
            let typing = self.shell.link.as_ref().filter(|l| l.0 == k).map(|l| self.field_view(&l.1, ((col_w - 60.0) / 7.0) as usize));
            let field = Rect::new(cx + 29.0, r.y + 21.0, col_w - 58.0, 22.0);
            self.link_field(scene, root, field, k as u32, typing.is_some(), th);
            let tip = match key {
                Some(t) if fits => format!("Linked: {}", t),
                Some(t) => format!("Out of date: {}", t),
                None => "Click to type a number or a formula such as =n".to_string(),
            };
            self.tooltips.push((TAG_LINK + k as u32, field, tip, false));
            for (j, icon) in [Icon::Minus, Icon::Plus].into_iter().enumerate() {
                let tag = TAG_NUDGE + (k * 2 + j) as u32;
                let bx = if j == 0 { cx + 4.0 } else { cx + col_w - 28.0 };
                let tip = format!("{} {}", if j == 0 { "Decrease" } else { "Increase" }, label.to_lowercase());
                self.icon_button(scene, root, Rect::new(bx, r.y + 20.0, 24.0, 24.0), tag, icon, &tip, th, th.text_muted, false);
            }
            let shown = typing.unwrap_or_else(|| format!("{:.0}", value));
            self.text(scene, root, Rect::new(cx + 28.0, r.y + 22.0, col_w - 56.0, 20.0), &shown, 13.0, th.text_primary, TextAlign::Center);
        }
        let zr = Rect::new(r.x + w - 62.0, r.y + 6.0, 54.0, 22.0);
        self.button(scene, root, zr, TAG_ZOOM_FIT, &format!("{:.0}%", self.zoom * 100.0), th.text_secondary, th);
        self.tooltips.push((TAG_ZOOM_FIT, zr, "Fit the glyph".to_string(), false));
        let stems = detect_stems(&layer);
        let stem = if stems.is_empty() { "no stems".to_string() } else { format!("stem {:.0}", stems.iter().map(|s| s.thickness).sum::<f32>() / stems.len() as f32) };
        self.text(scene, root, Rect::new(zr.x, r.y + 30.0, zr.w, 16.0), &stem, 9.5, th.accent, TextAlign::Center);
    }

    /// The glyph between its usual neighbours, as it will look in text.
    pub(super) fn build_preview_strip(&mut self, scene: &mut Scene, root: ElementId, area: Rect, th: StudioTheme) {
        let r = Rect::new(area.x, area.y + area.h - STRIP_H, area.w, STRIP_H);
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 0.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        let typing = self.shell.proof_typing;
        let back = scene.insert(Some(root), r, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 0.0, border_color: typing.then_some(th.accent_border), border_width: 1.5 });
        scene.set_interactive(back, WidgetTag(TAG_PROOF), false);
        let own = self.shell.proof_text.clone();
        let upper = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.unicode).and_then(char::from_u32).is_some_and(char::is_uppercase);
        let wanted: Vec<char> = if own.is_empty() { if upper { vec!['H', 'O'] } else { vec!['n', 'o'] } } else { own.chars().take(60).collect() };
        let mut names: Vec<Option<&String>> = vec![None; wanted.len()];
        for (n, g) in &self.project.glyphs {
            for code in g.all_unicodes() {
                wanted.iter().zip(&mut names).filter(|(c, _)| **c as u32 == code).for_each(|(_, slot)| *slot = Some(n));
            }
        }
        let me = self.active_glyph.clone();
        let line: Vec<String> = if own.is_empty() {
            let (a, b) = (names[0], names[1]);
            [a, a, None, a, b, b, None, b, b].into_iter().map(|n| n.unwrap_or(&me).clone()).collect()
        } else {
            names.into_iter().flatten().cloned().collect()
        };
        let hint = if typing { format!("Type a proof, Enter to finish:  {}", self.field_view(&own, 60)) } else { "Click to type your own proof".to_string() };
        self.text(scene, root, Rect::new(r.x + 12.0, r.y + 4.0, r.w - 24.0, 14.0), &hint, 9.5, th.text_muted, TextAlign::Left);
        let label = if self.line_ui.on { "Close line" } else { "Edit in line" };
        self.button(scene, root, Rect::new(r.x + r.w - 104.0, r.y + 4.0, 94.0, 20.0), line_view::TAG_LINE, label, th.accent, th);
        let upm = self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm).max(1.0);
        let order = self.strip_order(&line);
        let layers: Vec<(f32, GlyphLayer)> = order
            .iter()
            .filter_map(|&(i, kern)| {
                let l = crate::instances::layer_at(&self.project, &line[i], &self.active_master)?.into_owned();
                Some((l.advance_width + kern, l))
            })
            .collect();
        let line: Vec<String> = order.iter().map(|&(i, _)| line[i].clone()).collect();
        let total: f32 = layers.iter().map(|l| l.0).sum();
        let sc = (58.0 / upm).min((r.w - 40.0) / total.max(1.0));
        let (mut x, base) = (r.x + (r.w - total * sc) * 0.5, r.y + STRIP_H * 0.70);
        self.draw_reference_line(scene, root, &line, x, base, sc);
        for (i, (adv, l)) in layers.iter().enumerate() {
            let ink = if line[i] == me { th.accent } else { th.glyph_stroke };
            self.fill_glyph(scene, root, &line[i], l, &|v| x + v * sc, &|v| base - v * sc, ink);
            x += adv * sc;
        }
    }

    /// Curvature of every curve as strokes standing on it.
    pub(super) fn draw_comb(&self, scene: &mut Scene, root: ElementId, layer: &GlyphLayer, th: StudioTheme) {
        let t = self.last_canvas_transform;
        let screen = |p: Pt| (t.origin_x + p.x * t.scale, t.baseline_y - p.y * t.scale);
        let upm = self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm);
        for c in layer.elements.iter().filter(|e| e.visible).flat_map(|e| &e.contours) {
            let n = c.nodes.len();
            for i in 0..n {
                if !c.nodes[i].is_on_curve() || n < 3 {
                    continue;
                }
                let mut p = vec![c.nodes[i].pt];
                for k in 1..=3 {
                    p.push(c.nodes[(i + k) % n].pt);
                    if c.nodes[(i + k) % n].is_on_curve() {
                        break;
                    }
                }
                // A quadratic curve is the same curve with two handles.
                let p = match p[..] {
                    [a, q, b] => vec![a, a.lerp(q, 2.0 / 3.0), b.lerp(q, 2.0 / 3.0), b],
                    _ => p,
                };
                let [a, b, c2, d] = p[..] else { continue };
                let mut last: Option<(f32, f32)> = None;
                for s in 0..=12 {
                    let u = s as f32 / 12.0;
                    let (ab, bc, cd) = (a.lerp(b, u), b.lerp(c2, u), c2.lerp(d, u));
                    let (e, f) = (ab.lerp(bc, u), bc.lerp(cd, u));
                    let at = e.lerp(f, u);
                    let d1 = f.sub(e).scale(3.0);
                    let d2 = cd.sub(bc).sub(bc.sub(ab)).scale(6.0);
                    let len = d1.x.hypot(d1.y);
                    if len < 1e-3 {
                        continue;
                    }
                    let k = (d1.x * d2.y - d1.y * d2.x) / (len * len * len);
                    let size = (k * upm * upm * 0.02).clamp(-upm * 0.25, upm * 0.25);
                    let tip = Pt::new(at.x + d1.y / len * size, at.y - d1.x / len * size);
                    let (s0, s1) = (screen(at), screen(tip));
                    self.line(scene, root, s0.0, s0.1, s1.0, s1.1, th.sigma.mul_alpha(0.55), 1.0);
                    if let Some(l) = last {
                        self.line(scene, root, l.0, l.1, s1.0, s1.1, th.sigma, 1.2);
                    }
                    last = Some(s1);
                }
            }
        }
    }

    /// Masters, one-click actions (or the card of the tool), checks and export.
    pub(super) fn build_dock(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, h: f32, th: StudioTheme) {
        let mut cy = y + 10.0;
        self.build_masters_card(scene, root, x, cy, w, th);
        cy += 154.0;
        let export_h = self.export_card_h();
        if self.tab != WorkspaceTab::GlyphStudio {
            self.build_context_summary_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 146.0), th);
            self.build_export(scene, root, x, y + h - export_h - 10.0, w, export_h, th);
            return;
        }
        match self.tool {
            ActiveTool::Instructions => self.build_instruct_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, (y + h - export_h - 18.0 - cy).max(230.0)), th),
            ActiveTool::Hints => self.build_hint_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 284.0), th),
            ActiveTool::Colour => self.build_color_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 284.0 + color_tool::FILL_H), th),
            ActiveTool::Sketch => self.build_sketch_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 284.0), th),
            _ if self.guide_picked() => self.build_guide_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 200.0), th),
            _ if self.shapes.open => {
                let free = (y + h - export_h - 18.0 - cy).max(230.0);
                self.build_shapes_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, free), th);
            }
            _ if self.parts.open => {
                let free = (y + h - export_h - 18.0 - cy).max(230.0);
                self.build_parts_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, free), th);
            }
            _ if self.live.open => {
                let free = (y + h - export_h - 18.0 - cy).max(230.0);
                self.build_live_card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, free), th);
            }
            _ => {
                self.build_coordinates(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 66.0), th);
                cy += 76.0;
                let cw = (w - 24.0 - 24.0 - 12.0) / 3.0;
                self.card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 166.0), "ONE CLICK", th);
                let palette = format!("All  {}", self.keys.map.keys_of("palette").split(", ").next().unwrap_or(""));
                self.button(scene, root, Rect::new(x + w - 108.0, cy + 6.0, 84.0, 20.0), TAG_QUICK_ALL, &palette, th.accent, th);
                for (i, (id, label)) in QUICK.iter().enumerate() {
                    let r = Rect::new(x + 24.0 + (i % 3) as f32 * (cw + 6.0), cy + 32.0 + (i / 3) as f32 * 32.0, cw, 28.0);
                    self.button(scene, root, r, TAG_QUICK + i as u32, label, th.text_primary, th);
                    if let Some(a) = ACTIONS.iter().find(|a| a.id == *id) {
                        self.tooltips.push((TAG_QUICK + i as u32, r, a.title.to_string(), false));
                    }
                }
                cy += 176.0;
                self.card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 92.0), "RESHAPE", th);
                self.button(scene, root, Rect::new(x + w - 128.0, cy + 6.0, 104.0, 20.0), live_card::TAG_LIVE, "Live filters", th.accent, th);
                self.button(scene, root, Rect::new(x + w - 208.0, cy + 6.0, 74.0, 20.0), parts_view::TAG_PARTS, "Anchors", th.accent, th);
                let fw = (w - 24.0 - 24.0 - 6.0) / 2.0;
                for (i, label) in ["Stem +10u", "Smart corners", "Ink traps", "Oblique 10°"].into_iter().enumerate() {
                    let r = Rect::new(x + 24.0 + (i % 2) as f32 * (fw + 6.0), cy + 28.0 + (i / 2) as f32 * 30.0, fw, 26.0);
                    self.button(scene, root, r, TAG_ACTION_BASE + i as u32, label, th.text_primary, th);
                }
                cy += 102.0;
                if cy + 72.0 > y + h - export_h - 16.0 {
                    return self.build_export(scene, root, x, y + h - export_h - 10.0, w, export_h, th);
                }
                self.card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, 72.0), "CONTOUR CHECK", th);
                self.button(scene, root, Rect::new(x + w - 182.0, cy + 6.0, 70.0, 20.0), curve_aids::TAG_AUDIT, if self.aids.audit { "Hide" } else { "Show" }, th.accent, th);
                self.button(scene, root, Rect::new(x + w - 106.0, cy + 6.0, 82.0, 20.0), curve_aids::TAG_AUDIT_FIX, "Fix safe", th.accent, th);
                let (found, safe) = { let m = self.audit_marks(); (m.len(), m.iter().filter(|m| m.safe).count()) };
                if let Some(layer) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)) {
                    for (i, iss) in audit_glyph_layer(layer).iter().take(1).enumerate() {
                        let (col, msg) = match iss.severity {
                            AuditSeverity::Pass => (th.ok, format!("{} closed contours, no errors", layer.all_contours().len())),
                            AuditSeverity::Warning => (th.warn, iss.message.chars().take(40).collect()),
                            AuditSeverity::Error => (th.err, iss.message.chars().take(40).collect()),
                        };
                        self.text(scene, root, Rect::new(x + 24.0, cy + 28.0 + i as f32 * 19.0, w - 48.0, 17.0), &msg, 10.5, col, TextAlign::Left);
                    }
                    let drawing = if found == 0 { "Audit: nothing to look at".to_string() } else { format!("Audit: {} to look at, {} safe to fix", found, safe) };
                    self.text(scene, root, Rect::new(x + 24.0, cy + 47.0, w - 48.0, 17.0), &drawing, 10.5, if found == 0 { th.text_muted } else { th.warn }, TextAlign::Left);
                }
            }
        }
        self.build_export(scene, root, x, y + h - export_h - 10.0, w, export_h, th);
    }

    /// Compact project and tab summary shown on non-drawing tabs.
    fn build_context_summary_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        self.card(scene, root, r, "PROJECT", th);
        let upm = self.project.masters.first().map_or(1000.0, |m| m.metrics.upm).round() as i32;
        let family: String = self.project.family_name.chars().take(26).collect();
        let line1 = format!("{}  ·  {} UPM", family, upm);
        let line2 = format!("{} glyphs  ·  {} masters", self.project.glyphs.len(), self.project.masters.len());
        let line3 = format!("{} axes  ·  {} kern pairs", self.project.axes.len(), self.project.kerning_pairs.len());
        let fea_lines = self.project.opentype_fea.lines().filter(|l| !l.trim().is_empty()).count();
        let line4 = if fea_lines == 0 {
            format!("Active: {}  ·  FEA: none", self.active_glyph)
        } else {
            format!("Active: {}  ·  FEA: {} lines", self.active_glyph, fea_lines)
        };
        let hint = match self.tab {
            WorkspaceTab::FontMap => "Click any glyph cell to edit in Studio",
            WorkspaceTab::NotepadSpecimen => "Type live text; shaping uses active master",
            WorkspaceTab::CodeMode => "Run scripts atomically or via --mcp",
            WorkspaceTab::Features => "Edit OpenType FEA rules and recompile",
            WorkspaceTab::VariationsSigma => "Drag axis sliders to inspect instances",
            WorkspaceTab::Superkerning => "Tune pair kerning and class metrics",
            WorkspaceTab::Actions => "Run batch transforms across glyphs",
            WorkspaceTab::GlyphStudio => "",
        };
        let rows = [
            (line1, th.text_primary),
            (line2, th.text_secondary),
            (line3, th.text_secondary),
            (line4, th.text_secondary),
            (hint.to_string(), th.text_muted),
        ];
        for (i, (txt, col)) in rows.into_iter().enumerate() {
            self.text(scene, root, Rect::new(r.x + 12.0, r.y + 30.0 + i as f32 * 21.0, r.w - 24.0, 18.0), &txt, 10.5, col, TextAlign::Left);
        }
    }

    /// Export stays at the bottom of the panel.
    #[allow(clippy::too_many_arguments)]
    fn build_export(&mut self, scene: &mut Scene, root: ElementId, x: f32, cy: f32, w: f32, export_h: f32, th: StudioTheme) {
        self.card(scene, root, Rect::new(x + 12.0, cy, w - 24.0, export_h), "EXPORT", th);
        let three = (w - 48.0 - 12.0) / 3.0;
        for (i, (label, tag)) in [("TTF", TAG_EXPORT_TTF), ("OTF", TAG_EXPORT_OTF), ("WOFF2", TAG_EXPORT_WOFF2)].into_iter().enumerate() {
            self.button(scene, root, Rect::new(x + 24.0 + i as f32 * (three + 6.0), cy + 28.0, three, 28.0), tag, label, th.accent, th);
        }
        let two = (w - 48.0 - 6.0) / 2.0;
        for (i, (label, tag)) in [("Variable TTF", TAG_EXPORT_VF), ("Variable OTF", TAG_EXPORT_VF_OTF)].into_iter().enumerate() {
            self.button(scene, root, Rect::new(x + 24.0 + i as f32 * (two + 6.0), cy + 62.0, two, 28.0), tag, label, th.sigma, th);
        }
        self.build_profiles(scene, root, x, cy, w, export_h, th);
    }

    /// The command palette over everything.
    pub(super) fn build_palette(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        let Some(p) = &self.shell.palette else { return };
        let (query, sel, action) = (p.query.clone(), p.sel, p.action);
        let entries = if action.is_some() { Vec::new() } else { self.palette_entries() };
        self.build_scrim(scene, root, Rect::new(0.0, 0.0, width, height), TAG_PALETTE_SCRIM);
        let w = 600.0f32.min(width - 40.0);
        let h = if action.is_some() || self.keys.waiting.is_some() { 118.0 } else { 62.0 + entries.len().max(1) as f32 * 34.0 };
        let r = Rect::new((width - w) * 0.5, height * 0.14, w, h);
        let back = self.raised(scene, root, r, 20.0, th);
        scene.set_interactive(back, WidgetTag(TAG_PALETTE_BOX), false);
        let field = Rect::new(r.x + 12.0, r.y + 12.0, w - 24.0, 38.0);
        scene.insert(Some(root), field, Primitive::Rect { fill: th.recessed_bg, radius: 14.0, border_color: Some(th.accent_border), border_width: 1.0 });
        let shown = if query.is_empty() && action.is_none() { "Type an action, a glyph, a tool or a page".to_string() } else { self.field_view(&query, ((w - 60.0) / 7.6) as usize) };
        self.text(scene, root, Rect::new(field.x + 16.0, field.y, field.w - 32.0, field.h), &shown, 13.0, if query.is_empty() { th.text_muted } else { th.text_primary }, TextAlign::Left);
        if self.build_waiting(scene, root, r, th) {
            return;
        }
        if let Some(i) = action {
            let a = &ACTIONS[i];
            self.text(scene, root, Rect::new(r.x + 24.0, r.y + 56.0, w - 48.0, 18.0), &format!("{}  ·  values: {}", a.title, a.params), 12.0, th.accent, TextAlign::Left);
            let help: String = a.help.chars().take(((w - 48.0) / 6.2) as usize).collect();
            self.text(scene, root, Rect::new(r.x + 24.0, r.y + 78.0, w - 48.0, 18.0), &help, 11.0, th.text_secondary, TextAlign::Left);
            return;
        }
        if entries.is_empty() {
            self.text(scene, root, Rect::new(r.x + 24.0, r.y + 58.0, w - 48.0, 30.0), "Nothing matches", 12.0, th.text_muted, TextAlign::Left);
        }
        let sel = sel.min(entries.len().saturating_sub(1));
        for (i, e) in entries.iter().enumerate() {
            let row = Rect::new(r.x + 12.0, r.y + 56.0 + i as f32 * 34.0, w - 24.0, 32.0);
            let id = scene.insert(Some(root), row, Primitive::Rect { fill: if i == sel { th.accent_soft } else { Color::rgba(0, 0, 0, 0) }, radius: 11.0, border_color: (i == sel).then_some(th.accent_border), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_PALETTE_ROW + i as u32), true);
            let (title, note) = match e {
                Entry::Action(i) => (ACTIONS[*i].title.to_string(), ACTIONS[*i].group.to_string()),
                Entry::Glyph(n) => (n.clone(), "Glyph".to_string()),
                Entry::Tool(t) => (t.full_name().to_string(), "Tool".to_string()),
                Entry::Command(t, _) | Entry::Step(_, t) => (t.to_string(), "Command".to_string()),
            };
            let id = Self::entry_id(e);
            let keys = id.as_deref().map_or(String::new(), |id| self.keys.map.keys_of(id));
            let (note, ink) = if keys.is_empty() { (note, th.text_muted) } else { (keys, th.accent) };
            if i == sel && id.is_some() {
                let b = Rect::new(row.x + row.w - 230.0, row.y + 4.0, 92.0, 24.0);
                self.button(scene, root, b, super::keys_ui::TAG_SET_KEY, "Set key  F2", th.text_secondary, th);
            }
            self.text(scene, root, Rect::new(row.x + 14.0, row.y, row.w - 250.0, row.h), &title, 12.5, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(row.x + row.w - 134.0, row.y, 120.0, row.h), &note, 10.5, ink, TextAlign::Right);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(a: &mut GlyphForgeApp, s: &str) {
        for c in s.chars() {
            a.handle_text(c);
        }
    }

    #[test]
    fn the_palette_runs_actions_opens_glyphs_and_picks_tools() {
        let mut a = GlyphForgeApp::new();
        a.handle_shortcut(true, false, "p");
        typed(&mut a, "set width");
        a.handle_nav_key("enter"); // asks for the value
        assert!(a.shell.palette.as_ref().is_some_and(|p| p.action.is_some()));
        a.shell.palette.as_mut().unwrap().query = "555".into();
        a.handle_nav_key("enter");
        assert_eq!(a.project.glyphs["A"].layers["Regular"].advance_width, 555.0);
        assert!(a.shell.palette.is_none() && a.project.undo());
        typed(&mut a, "/");
        typed(&mut a, "dollar");
        a.handle_nav_key("enter");
        assert_eq!(a.active_glyph, "dollar");
        typed(&mut a, "k");
        assert_eq!(a.tool, ActiveTool::Knife);
    }

    #[test]
    fn title_bar_buttons_never_lie_on_each_other() {
        let mut a = GlyphForgeApp::new();
        for width in (500..1500).step_by(7) {
            a.build_scene(&mut Scene::new(), width as f32, 700.0);
            let mut bar: Vec<_> = a.tooltips.iter().filter(|t| t.1.y < 50.0).map(|t| (t.1.x, t.1.x + t.1.w, t.0)).collect();
            bar.sort_by(|x, y| x.0.total_cmp(&y.0));
            // The pages, new, open and save, and the window buttons are always there.
            assert!(bar.len() >= 14 && bar[0].0 >= 46.0 && bar.iter().all(|b| b.1 <= width as f32), "{width}: {bar:?}");
            assert!(bar.windows(2).all(|w| w[0].1 <= w[1].0), "{width}: {bar:?}");
        }
    }

    #[test]
    fn one_click_buttons_and_the_sidebar_work() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let width = a.project.glyphs["A"].layers["Regular"].advance_width;
        a.shell_click(TAG_NUDGE + 3);
        assert_eq!(a.project.glyphs["A"].layers["Regular"].advance_width, width + 10.0);
        let at = a.shell.side_names.iter().position(|n| n == "O").unwrap() as u32;
        a.shell_click(TAG_SIDE_CELL + at);
        assert_eq!(a.active_glyph, "O");
        a.shell_click(TAG_SIDE_SEARCH);
        typed(&mut a, "dol");
        a.build_scene(&mut scene, 1440.0, 900.0);
        a.handle_nav_key("enter");
        assert_eq!(a.active_glyph, "dollar");
        let before = a.project.glyphs["dollar"].layers["Regular"].clone();
        a.shell_click(TAG_QUICK); // flip
        assert_ne!(a.project.glyphs["dollar"].layers["Regular"], before);
    }

    #[test]
    fn metrics_fields_take_numbers_formulas_and_recipes() {
        use min_engine::input::InputAction;
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let mut enter = |a: &mut GlyphForgeApp, field: u32, text: &str| {
            a.handle_action(InputAction::Click { tag: WidgetTag(TAG_LINK + field) });
            a.build_scene(&mut scene, 1440.0, 900.0);
            assert!(a.shell.link.is_some());
            while a.shell.link.as_ref().is_some_and(|l| !l.1.is_empty()) {
                a.handle_backspace();
            }
            typed(a, text);
            a.handle_nav_key("enter");
            assert!(a.shell.link.is_none());
        };
        let side = |a: &GlyphForgeApp, g: &str| crate::links::measure(&a.project, g, "Regular").unwrap()[0].unwrap();
        let other = crate::links::measure(&a.project, "A", "Black").unwrap();
        enter(&mut a, 0, "77");
        assert_eq!(side(&a, "A"), 77.0);
        assert_eq!(crate::links::measure(&a.project, "A", "Black").unwrap(), other, "a number counts in the open master only");
        a.show_glyph("O".into());
        enter(&mut a, 0, "=A+3");
        assert_eq!(side(&a, "O"), 80.0);
        // An edit of A on its own page moves O, in the same undo step.
        a.show_glyph("A".into());
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_NUDGE + 1) });
        assert_eq!((side(&a, "A"), side(&a, "O")), (87.0, 90.0));
        assert!(a.status_hint.contains("updated by links: O"), "{}", a.status_hint);
        a.handle_shortcut(true, false, "z");
        assert_eq!((side(&a, "A"), side(&a, "O")), (77.0, 80.0));
        a.show_glyph("O".into());
        enter(&mut a, 0, "");
        assert!(a.project.glyphs["O"].links.is_empty());
        enter(&mut a, 3, "A");
        assert_eq!(a.project.glyphs["O"].links.recipe.as_deref(), Some("A"));
        assert_eq!(side(&a, "O"), 77.0);
        let steps = a.project.undo_stack.len();
        enter(&mut a, 3, "A+nothing");
        assert!(a.status_hint.contains("no glyph named `nothing`"), "{}", a.status_hint);
        assert_eq!(a.project.undo_stack.len(), steps);
    }

    #[test]
    fn a_ball_handle_is_on_the_canvas_and_drags_its_ball() {
        let mut a = GlyphForgeApp::default();
        a.tool = ActiveTool::Contour;
        crate::actions::run(&mut a.project, "metaball", "300 300 100", std::slice::from_ref(&a.active_glyph)).unwrap();
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(scene.find_tag(WidgetTag(TAG_BALL + 1)).is_some());
        let t = a.last_canvas_transform;
        assert!(a.handle_drag(WidgetTag(TAG_BALL), t.origin_x + 500.0 * t.scale, t.baseline_y - 300.0 * t.scale));
        let ball = a.project.glyphs[&a.active_glyph].layers[&a.active_master].elements.iter().find_map(|e| e.balls.first()).unwrap();
        assert!((ball.at.x - 500.0).abs() < 2.0 && (ball.radius - 100.0).abs() < 0.1, "{ball:?}");
    }

    #[test]
    fn dock_is_context_aware_across_tabs() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        a.tab = WorkspaceTab::GlyphStudio;
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(scene.find_tag(WidgetTag(TAG_QUICK)).is_some(), "GlyphStudio should show ONE CLICK");
        assert!(scene.find_tag(WidgetTag(TAG_EXPORT_TTF)).is_some(), "GlyphStudio should show EXPORT");

        for tab in [
            WorkspaceTab::FontMap,
            WorkspaceTab::NotepadSpecimen,
            WorkspaceTab::CodeMode,
            WorkspaceTab::Features,
            WorkspaceTab::VariationsSigma,
            WorkspaceTab::Superkerning,
            WorkspaceTab::Actions,
        ] {
            a.tab = tab;
            let mut s = Scene::new();
            a.build_scene(&mut s, 1440.0, 900.0);
            assert!(s.find_tag(WidgetTag(TAG_QUICK)).is_none(), "{tab:?} should hide drawing-only ONE CLICK");
            assert!(s.find_tag(WidgetTag(TAG_ACTION_BASE)).is_none(), "{tab:?} should hide drawing-only RESHAPE");
            assert!(s.find_tag(WidgetTag(TAG_EXPORT_TTF)).is_some(), "{tab:?} should keep EXPORT");
        }
    }
}
