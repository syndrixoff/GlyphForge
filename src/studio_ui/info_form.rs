//! The font info form: every setting of the "Font info" actions on one page. It uses the action
//! fields of the Actions page; a value counts on Enter, Tab, or when another place is clicked.

use super::*;
use crate::actions::{current_value, Action, ACTIONS};
use min_engine::scene::ElementId;

/// One master back and forward for the values that masters have on their own.
const TAG_MASTER_BACK: u32 = 341;
const TAG_MASTER_NEXT: u32 = 342;
/// The choices of `CHOICES`, counted through.
const TAG_CHOICE: u32 = 350;
pub const TAG_INFO_END: u32 = 400;

const GROUP: &str = "Font info";
const COLUMNS: [&[(&str, &[&str])]; 2] = [
    &[
        ("Names", &["family", "version", "designer", "designer_url", "manufacturer", "manufacturer_url", "description", "sample_text"]),
        ("Rights", &["copyright", "trademark", "license", "license_url", "vendor_id", "embedding"]),
    ],
    &[
        ("Sizes and lines", &["upm", "grid", "ascender", "descender", "cap_height", "x_height", "italic_angle", "line_gap", "hhea", "win", "underline", "vertical_line"]),
        ("Compiled fonts", &["typo_metrics", "production_names", "export_overlaps", "export_directions", "export_snapshots"]),
    ],
];
const CHOICES: [(&str, &[(&str, &str)]); 6] = [
    ("embedding", &[("installable", "Any use"), ("editable", "Editable"), ("preview", "Preview"), ("restricted", "None"), ("no-subsetting", "Whole only"), ("bitmap-only", "Bitmaps")]),
    ("typo_metrics", &[("yes", "Yes"), ("no", "No")]),
    ("production_names", &[("yes", "Yes"), ("no", "No")]),
    ("export_overlaps", &[("remove", "Merge"), ("keep", "Keep")]),
    ("export_directions", &[("fix", "Correct"), ("keep", "Keep")]),
    ("export_snapshots", &[("no", "Leave out"), ("yes", "Put in")]),
];

#[derive(Debug, Clone, Default)]
pub struct InfoForm {
    /// The value the open field started with.
    was: String,
    /// The master whose values are shown; none for all of them.
    master: Option<String>,
}

fn choices(id: &str) -> Option<(u32, &'static [(&'static str, &'static str)])> {
    let mut tag = TAG_CHOICE;
    for (of, list) in CHOICES {
        if of == id {
            return Some((tag, list));
        }
        tag += list.len() as u32;
    }
    None
}

fn per_master(a: &Action) -> bool {
    a.params.ends_with(" master")
}

fn at(id: &str) -> Option<usize> {
    ACTIONS.iter().position(|a| a.id == id && a.group == GROUP)
}

/// The fields in the order of the form.
fn order() -> impl Iterator<Item = usize> {
    COLUMNS.iter().flat_map(|c| c.iter()).flat_map(|s| s.1.iter()).filter_map(|id| at(id))
}

impl GlyphForgeApp {
    pub(super) fn on_info_form(&self) -> bool {
        self.tab == WorkspaceTab::Actions && ACTIONS[self.act_sel].group == GROUP
    }

    fn info_master(&self) -> Option<&str> {
        self.info.master.as_deref().filter(|n| self.project.masters.iter().any(|m| m.name == *n))
    }

    /// What the font says now. Empty where it says nothing.
    fn info_value(&self, id: &str) -> String {
        let one = |p: &FontProject| current_value(p, id).filter(|v| v != "automatic").unwrap_or_default();
        let own = at(id).is_some_and(|i| per_master(&ACTIONS[i]));
        match self.info_master().filter(|_| own).and_then(|n| self.project.master(n)) {
            Some(m) => {
                let mut p = FontProject::new("");
                p.masters = vec![m.clone()];
                one(&p)
            }
            None => one(&self.project),
        }
    }

    /// Whether the masters differ in a value that is shown for all of them.
    fn info_mixed(&self, id: &str) -> bool {
        let Some(first) = self.project.masters.first().filter(|_| self.info_master().is_none()).map(|m| &m.metrics) else { return false };
        let of = |m: &crate::model::FontMetrics| match id {
            "ascender" => m.typo_ascender,
            "descender" => m.typo_descender,
            "cap_height" => m.cap_height,
            "x_height" => m.x_height,
            "italic_angle" => m.italic_angle,
            _ => 0.0,
        };
        self.project.masters.iter().any(|m| of(&m.metrics) != of(first))
    }

    /// Fill the open field with what the font says.
    pub(super) fn info_load(&mut self) {
        self.act_input = self.info_value(ACTIONS[self.act_sel].id);
        self.info.was = self.act_input.clone();
        self.caret_back = 0;
    }

    /// Set the typed value if it was changed. `false` when the font does not take it.
    pub(super) fn info_commit(&mut self) -> bool {
        if !self.on_info_form() || self.act_input == self.info.was {
            return true;
        }
        let typed = self.act_input.clone();
        if let Some(m) = self.info_master().filter(|_| per_master(&ACTIONS[self.act_sel])).map(str::to_string) {
            self.act_input = format!("{} {}", typed.trim(), m);
        }
        if !self.run_selected_action() {
            // Not taken: the reason is in the status line and the text stays.
            self.act_input = typed;
            return false;
        }
        self.info_load();
        true
    }

    fn info_step(&mut self, forward: bool) {
        let list: Vec<usize> = order().filter(|i| choices(ACTIONS[*i].id).is_none()).collect();
        let now = list.iter().position(|i| *i == self.act_sel);
        let to = match now {
            None => 0,
            Some(i) if forward => (i + 1) % list.len(),
            Some(i) => (i + list.len() - 1) % list.len(),
        };
        self.select_action(list[to]);
    }

    pub(super) fn info_key(&mut self, key: &str) -> Option<bool> {
        if !self.on_info_form() || self.shell.palette.is_some() {
            return None;
        }
        match key {
            "enter" => {
                self.info_commit();
            }
            "escape" => self.info_load(),
            "tab" | "down" | "backtab" | "up" => {
                if self.info_commit() {
                    self.info_step(matches!(key, "tab" | "down"));
                }
            }
            _ => return None,
        }
        Some(true)
    }

    pub(super) fn info_click(&mut self, tag: u32) {
        if matches!(tag, TAG_MASTER_BACK | TAG_MASTER_NEXT) {
            let names: Vec<String> = self.project.masters.iter().map(|m| m.name.clone()).collect();
            // 0 stands for all masters.
            let now = self.info_master().and_then(|n| names.iter().position(|m| m == n)).map_or(0, |i| i + 1);
            let count = names.len() + 1;
            let to = (now + if tag == TAG_MASTER_NEXT { 1 } else { count - 1 }) % count;
            self.info.master = to.checked_sub(1).map(|i| names[i].clone());
            self.info_load();
            return;
        }
        for (id, list) in CHOICES {
            let Some((first, _)) = choices(id) else { continue };
            let Some((value, _)) = tag.checked_sub(first).and_then(|i| list.get(i as usize)) else { continue };
            let Some(i) = at(id) else { continue };
            self.select_action(i);
            let now = self.info_value(id);
            self.act_input = if id == "embedding" { with_right(&now, value) } else { value.to_string() };
            self.info_commit();
            return;
        }
    }

    pub(super) fn build_info_form(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        (self.act_page, self.act_rows) = (0, (TAG_ACTION_PREV - TAG_ACTION_ROW_BASE) as usize);
        // Undone or changed elsewhere while the field was open and untouched.
        if self.act_input == self.info.was && self.info_value(ACTIONS[self.act_sel].id) != self.info.was {
            self.info_load();
        }
        let foot = 52.0;
        let lines = |c: &[(&str, &[&str])]| c.iter().map(|s| s.1.len() + 1 + usize::from(s.1.contains(&"embedding") || s.1.contains(&"ascender"))).sum::<usize>();
        let most = COLUMNS.iter().map(|c| lines(c)).max().unwrap_or(1);
        let row = ((r.h - foot - 24.0) / most as f32).clamp(18.0, 38.0);
        let list = self.group_actions();
        let cw = (r.w - 14.0) / 2.0;
        for (ci, column) in COLUMNS.iter().enumerate() {
            let x = r.x + ci as f32 * (cw + 14.0);
            scene.insert(Some(root), Rect::new(x, r.y, cw, r.h - foot), Primitive::Rect { fill: th.surface_bg, radius: 18.0, border_color: Some(th.border_subtle), border_width: 1.0 });
            let mut y = r.y + 10.0;
            for (title, ids) in column.iter() {
                self.text(scene, root, Rect::new(x + 18.0, y, cw - 36.0, row), title, 13.0, th.accent, TextAlign::Left);
                y += row;
                for id in ids.iter() {
                    let Some(i) = at(id) else { continue };
                    if *id == "ascender" {
                        self.build_master_line(scene, root, Rect::new(x + 18.0, y, cw - 36.0, row), th);
                        y += row;
                    }
                    let slot = list.iter().position(|a| *a == i).unwrap_or(0);
                    y += self.build_info_row(scene, root, Rect::new(x + 18.0, y, cw - 36.0, row), i, slot, th);
                }
            }
        }
        let help = ACTIONS[self.act_sel].help.replace('`', "");
        let max = ((r.w - 20.0) / 6.2).max(20.0) as usize;
        let mut said = vec![String::new()];
        for word in help.split(' ') {
            let n = said.len() - 1;
            if !said[n].is_empty() && said[n].chars().count() + word.chars().count() >= max {
                said.push(word.to_string());
            } else {
                said[n] = format!("{} {}", said[n], word).trim_start().to_string();
            }
        }
        for (i, l) in said.iter().take(2).enumerate() {
            self.text(scene, root, Rect::new(r.x + 10.0, r.y + r.h - foot + 10.0 + i as f32 * 18.0, r.w - 20.0, 18.0), l, 11.5, th.text_secondary, TextAlign::Left);
        }
    }

    fn build_master_line(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        let label = (r.w * 0.34).min(150.0);
        self.text(scene, root, Rect::new(r.x, r.y, label, r.h), "Values of", 11.5, th.text_muted, TextAlign::Left);
        let side = (r.h - 6.0).min(28.0);
        let y = r.y + (r.h - side) / 2.0;
        let name = self.info_master().unwrap_or("all masters").to_string();
        self.icon_button(scene, root, Rect::new(r.x + label, y, side, side), TAG_MASTER_BACK, Icon::ChevronLeft, "Previous master", th, th.text_secondary, true);
        self.icon_button(scene, root, Rect::new(r.x + r.w - side, y, side, side), TAG_MASTER_NEXT, Icon::ChevronRight, "Next master", th, th.text_secondary, false);
        self.text(scene, root, Rect::new(r.x + label + side, r.y, r.w - label - 2.0 * side, r.h), &name, 12.0, th.text_primary, TextAlign::Center);
    }

    /// One setting. Returns the height it took.
    fn build_info_row(&mut self, scene: &mut Scene, root: ElementId, r: Rect, action: usize, slot: usize, th: StudioTheme) -> f32 {
        let act = &ACTIONS[action];
        let label = (r.w * 0.34).min(150.0);
        let on = action == self.act_sel;
        self.text(scene, root, Rect::new(r.x, r.y, label - 6.0, r.h), act.title, 11.5, if on { th.text_primary } else { th.text_secondary }, TextAlign::Left);
        let high = (r.h - 6.0).min(28.0);
        let y = r.y + (r.h - high) / 2.0;
        let (x, w) = (r.x + label, r.w - label);
        if let Some((first, list)) = choices(act.id) {
            let now = self.info_value(act.id);
            let per_line = if list.len() > 4 { 4 } else { list.len().max(4) };
            let cw = (w - 6.0 * (per_line - 1) as f32) / per_line as f32;
            for (i, (value, name)) in list.iter().enumerate() {
                let c = Rect::new(x + (i % per_line) as f32 * (cw + 6.0), y + (i / per_line) as f32 * r.h, cw, high);
                let picked = now.split_whitespace().any(|v| v == *value);
                let hv = self.hover_amt(first + i as u32);
                let fill = if picked { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, 0.5 + hv * 0.5) };
                let id = scene.insert(Some(root), c, Primitive::Rect { fill, radius: high / 2.0, border_color: Some(if picked { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
                scene.set_interactive(id, WidgetTag(first + i as u32), true);
                self.text(scene, root, c, name, 11.0, if picked { th.accent } else { th.text_secondary }, TextAlign::Center);
            }
            return r.h * list.len().div_ceil(per_line) as f32;
        }
        let f = Rect::new(x, y, w, high);
        let id = scene.insert(Some(root), f, Primitive::Rect { fill: th.recessed_bg, radius: high * 0.4, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(TAG_ACTION_ROW_BASE + slot as u32), true);
        let room = ((w - 24.0) / 7.4).max(4.0) as usize;
        let value = self.info_value(act.id);
        let mixed = per_master(act) && self.info_mixed(act.id);
        let (shown, ink) = if on {
            (self.field_view(&self.act_input, room), th.text_primary)
        } else if value.is_empty() {
            (if matches!(act.id, "underline" | "vertical_line") { "automatic".to_string() } else { String::new() }, th.text_muted)
        } else {
            let cut: String = value.chars().take(room).collect();
            (if cut.len() < value.len() { format!("{}…", cut) } else { cut }, th.text_primary)
        };
        self.text(scene, root, Rect::new(f.x + 12.0, f.y, f.w - 24.0, f.h), &shown, 12.0, ink, TextAlign::Left);
        if mixed {
            self.text(scene, root, Rect::new(f.x + 60.0, f.y, f.w - 72.0, f.h), "differs between masters", 10.0, th.warn, TextAlign::Right);
        }
        r.h
    }
}

/// Embedding rights with one of the four main ones replaced, or an extra one turned on or off.
fn with_right(now: &str, value: &str) -> String {
    let extra = |w: &str| matches!(w, "no-subsetting" | "bitmap-only");
    let mut words: Vec<&str> = now.split_whitespace().collect();
    if extra(value) {
        match words.iter().position(|w| *w == value) {
            Some(i) => drop(words.remove(i)),
            None => words.push(value),
        }
    } else {
        words.retain(|w| extra(w));
        words.insert(0, value);
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> (GlyphForgeApp, Scene) {
        let mut a = GlyphForgeApp::new();
        a.handle_action(InputAction::Click { tag: WidgetTag(1008) });
        a.select_action(at("family").unwrap());
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        (a, scene)
    }

    fn click(a: &mut GlyphForgeApp, tag: u32) {
        a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
    }

    fn field(a: &GlyphForgeApp, id: &str) -> u32 {
        TAG_ACTION_ROW_BASE + a.group_actions().iter().position(|i| ACTIONS[*i].id == id).unwrap() as u32
    }

    fn write(a: &mut GlyphForgeApp, text: &str) {
        while !a.act_input.is_empty() {
            a.handle_backspace();
        }
        for c in text.chars() {
            a.handle_text(c);
        }
    }

    #[test]
    fn every_setting_has_a_place_and_nothing_overlaps() {
        assert_eq!(order().count(), ACTIONS.iter().filter(|a| a.group == GROUP).count());
        for h in [640.0, 900.0] {
            let (mut a, mut scene) = form();
            scene.clear();
            a.build_scene(&mut scene, 1440.0, h);
            let tags: Vec<u32> = (0..31).map(|i| TAG_ACTION_ROW_BASE + i).chain(TAG_MASTER_BACK..TAG_INFO_END).collect();
            let boxes: Vec<Rect> = tags.iter().filter_map(|t| scene.find_tag(WidgetTag(*t))).map(|id| scene.get(id).unwrap().bounds).collect();
            assert_eq!(boxes.len(), order().count() - CHOICES.len() + CHOICES.iter().map(|c| c.1.len()).sum::<usize>() + 2);
            for (i, b) in boxes.iter().enumerate() {
                assert!(b.y + b.h <= h, "{b:?}");
                for c in &boxes[i + 1..] {
                    assert!(b.x + b.w <= c.x || c.x + c.w <= b.x || b.y + b.h <= c.y || c.y + c.h <= b.y, "{b:?} {c:?}");
                }
            }
        }
    }

    #[test]
    fn a_value_counts_when_the_field_is_left_and_comes_back_with_undo() {
        let (mut a, mut scene) = form();
        let steps = a.project.undo_stack.len();
        write(&mut a, "Quill Sans");
        let to = field(&a, "designer");
        click(&mut a, to);
        assert_eq!((a.project.family_name.as_str(), a.project.undo_stack.len()), ("Quill Sans", steps + 1));
        // Leaving untouched fields changes nothing.
        a.handle_nav_key("tab");
        a.handle_nav_key("backtab");
        assert_eq!((ACTIONS[a.act_sel].id, a.project.undo_stack.len()), ("designer", steps + 1));
        let to = field(&a, "family");
        click(&mut a, to);
        write(&mut a, "Other");
        a.handle_nav_key("enter");
        assert!(a.handle_shortcut(true, false, "z"));
        a.build_scene(&mut scene, 1440.0, 900.0);
        click(&mut a, 1001);
        assert_eq!(a.project.family_name, "Quill Sans");
        // Escape drops what was typed.
        click(&mut a, 1008);
        write(&mut a, "Nothing");
        a.handle_nav_key("escape");
        assert_eq!(a.act_input, "Quill Sans");
    }

    #[test]
    fn one_master_gets_its_own_value_and_a_wrong_one_stays_to_be_mended() {
        let (mut a, _) = form();
        let to = field(&a, "x_height");
        click(&mut a, to);
        click(&mut a, TAG_MASTER_NEXT);
        let first = a.project.masters[0].name.clone();
        write(&mut a, "501");
        a.handle_nav_key("enter");
        let heights: Vec<f32> = a.project.masters.iter().map(|m| m.metrics.x_height).collect();
        assert!(heights[0] == 501.0 && heights[1..].iter().all(|h| *h != 501.0), "{first}: {heights:?}");
        click(&mut a, TAG_MASTER_BACK);
        assert!(a.info_mixed("x_height"));
        write(&mut a, "tall");
        a.handle_nav_key("tab");
        assert_eq!((ACTIONS[a.act_sel].id, a.act_input.as_str()), ("x_height", "tall"));
    }

    #[test]
    fn choices_are_set_with_a_click() {
        let (mut a, _) = form();
        let tag = |id: &str, v: &str| choices(id).map(|(t, l)| t + l.iter().position(|c| c.0 == v).unwrap() as u32).unwrap();
        for (id, v) in [("embedding", "preview"), ("embedding", "no-subsetting"), ("export_overlaps", "keep"), ("typo_metrics", "no")] {
            click(&mut a, tag(id, v));
            assert!(a.info_value(id).contains(v), "{id} {v}: {}", a.status_hint);
        }
        assert_eq!(a.info_value("embedding"), "preview no-subsetting");
        click(&mut a, tag("embedding", "no-subsetting"));
        assert_eq!(a.info_value("embedding"), "preview");
    }
}
