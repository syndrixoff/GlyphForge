//! The groups of the Kerning page: make, fill, rename and delete kerning groups.

use super::*;
use crate::kern_groups::{add_to_group, delete_group, remove_from_group, rename_group};

/// Shows the groups or the pairs; `450` also leads back.
pub const TAG_GROUPS: u32 = 450;
pub const TAG_GROUP_DELETE: u32 = 451;
pub const TAG_GROUP_MORE: u32 = 452;
pub const TAG_GROUP_ROW: u32 = 453;
pub const TAG_GROUP_MEMBER: u32 = 470;
const ROWS: usize = 17;
const MEMBERS: usize = 30;

#[derive(Default)]
pub(super) struct GroupsView {
    pub on: bool,
    chosen: Option<String>,
    /// First group listed and first member shown.
    top: usize,
    from: usize,
}

impl GlyphForgeApp {
    fn groups_listed(&self) -> Vec<String> {
        self.project.kerning_classes.keys().cloned().collect()
    }

    fn group_chosen(&self) -> Option<String> {
        self.groups.chosen.clone().filter(|k| self.project.kerning_classes.contains_key(k)).or_else(|| self.groups_listed().into_iter().next())
    }

    fn members(&self) -> Vec<String> {
        self.group_chosen().and_then(|k| self.project.kerning_classes.get(&k).cloned()).unwrap_or_default()
    }

    /// Run a change of the groups as one undo step; a refused one changes nothing.
    fn group_edit(&mut self, change: impl FnOnce(&mut FontProject) -> Result<String, String>) -> bool {
        self.project.push_undo();
        let done = change(&mut self.project);
        let fine = done.is_ok();
        if !fine {
            self.project.undo();
        }
        self.status_hint = done.unwrap_or_else(|e| e).replace('\n', "; ");
        fine
    }

    /// Enter: glyph names go into the chosen group, `name A B` into the named one (made if there
    /// is none), `> name` renames the chosen one.
    pub(super) fn type_group(&mut self) {
        let typed = self.kern_input.clone();
        let words: Vec<&str> = typed.split_whitespace().collect();
        let chosen = self.group_chosen();
        let (name, done) = match words.as_slice() {
            [] => return,
            [">", new] => {
                let Some(old) = chosen else { return };
                let new = new.trim_start_matches('@').to_string();
                (new.clone(), self.group_edit(|p| rename_group(p, &old, &new)))
            }
            _ => {
                let glyphs = words.iter().all(|w| self.project.glyphs.contains_key(*w));
                let (name, rest) = match chosen.filter(|_| glyphs) {
                    Some(k) => (k, &words[..]),
                    None => (words[0].trim_start_matches('@').to_string(), &words[1..]),
                };
                (name.clone(), self.group_edit(|p| add_to_group(p, &name, rest)))
            }
        };
        if done {
            self.groups.chosen = Some(name);
            self.kern_input.clear();
        }
    }

    pub(super) fn delete_chosen_group(&mut self) {
        if let Some(k) = self.group_chosen() {
            self.group_edit(|p| delete_group(p, &k));
        }
    }

    pub(super) fn step_group(&mut self, delta: isize) {
        let list = self.groups_listed();
        let at = self.group_chosen().and_then(|k| list.iter().position(|g| *g == k)).unwrap_or(0);
        let to = (at as isize + delta).clamp(0, list.len().max(1) as isize - 1) as usize;
        self.groups.chosen = list.get(to).cloned();
        self.groups.top = self.groups.top.min(to).max((to + 1).saturating_sub(ROWS));
        self.groups.from = 0;
    }

    pub(super) fn group_click(&mut self, tag: u32) {
        match tag {
            TAG_GROUPS => {
                self.groups.on = !self.groups.on;
                self.kern_input.clear();
            }
            TAG_GROUP_DELETE => self.delete_chosen_group(),
            TAG_GROUP_MORE => {
                let n = self.members().len();
                self.groups.from = if self.groups.from + MEMBERS < n { self.groups.from + MEMBERS } else { 0 };
            }
            t if (TAG_GROUP_ROW..TAG_GROUP_ROW + ROWS as u32).contains(&t) => {
                self.groups.chosen = self.groups_listed().into_iter().nth(self.groups.top + (t - TAG_GROUP_ROW) as usize);
                self.groups.from = 0;
            }
            t if (TAG_GROUP_MEMBER..TAG_GROUP_MEMBER + MEMBERS as u32).contains(&t) => {
                let glyph = self.members().into_iter().nth(self.groups.from + (t - TAG_GROUP_MEMBER) as usize);
                if let (Some(k), Some(g)) = (self.group_chosen(), glyph) {
                    self.group_edit(|p| remove_from_group(p, &k, &[&g]));
                }
            }
            _ => {}
        }
    }

    pub(super) fn build_kern_groups(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, h: f32, th: StudioTheme) {
        let card = |scene: &mut Scene, r: Rect, fill: Color, radius: f32, border: Color| scene.insert(Some(root), r, Primitive::Rect { fill, radius, border_color: Some(border), border_width: 1.0 });
        self.text(scene, root, Rect::new(x + 24.0, y + 16.0, 200.0, 26.0), "Kerning groups", 15.5, th.text_primary, TextAlign::Left);
        let list = self.groups_listed();
        let chosen = self.group_chosen();
        let (lx, ly, lw, lh) = (x + 24.0, y + 52.0, 300.0f32.min(w * 0.4), h - 72.0);
        card(scene, Rect::new(lx, ly, lw, lh), th.surface_bg, 18.0, th.border_subtle);
        let fits = (((lh - 16.0) / 34.0) as usize).clamp(1, ROWS);
        for (slot, k) in list.iter().skip(self.groups.top).take(fits).enumerate() {
            let tag = TAG_GROUP_ROW + slot as u32;
            let hv = self.hover_amt(tag);
            let on = chosen.as_ref() == Some(k);
            let r = Rect::new(lx + 8.0, ly + 8.0 + slot as f32 * 34.0, lw - 16.0, 30.0);
            let id = card(scene, r, if on { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) }, 12.0, if on { th.accent_border } else { th.surface_bg });
            scene.set_interactive(id, WidgetTag(tag), true);
            self.text(scene, root, Rect::new(r.x + 12.0, r.y, r.w - 70.0, r.h), &format!("@{}", k), 11.5, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(r.x + r.w - 58.0, r.y, 46.0, r.h), &self.project.kerning_classes[k].len().to_string(), 11.0, th.text_muted, TextAlign::Right);
        }
        let (rx, rw) = (lx + lw + 14.0, w - lw - 62.0);
        card(scene, Rect::new(rx, ly, rw, lh), th.surface_bg, 18.0, th.border_subtle);
        let chip = |app: &mut Self, scene: &mut Scene, r: Rect, label: &str, tag: u32| {
            let hv = app.hover_amt(tag);
            let id = card(scene, r, th.surface_bg.lerp(th.surface_elev, hv), 12.0, th.border_strong);
            scene.set_interactive(id, WidgetTag(tag), true);
            app.text(scene, root, r, label, 11.0, th.text_primary, TextAlign::Center);
        };
        chip(self, scene, Rect::new(rx + 16.0, ly + 14.0, 70.0, 28.0), "Pairs", TAG_GROUPS);
        match &chosen {
            None => self.text(scene, root, Rect::new(rx + 20.0, ly + 54.0, rw - 40.0, 28.0), "No groups yet. Type a name and its glyphs below.", 12.0, th.text_muted, TextAlign::Left),
            Some(k) => {
                chip(self, scene, Rect::new(rx + 94.0, ly + 14.0, 108.0, 28.0), "Delete group", TAG_GROUP_DELETE);
                let members = self.members();
                self.text(scene, root, Rect::new(rx + 20.0, ly + 54.0, rw - 40.0, 28.0), &format!("@{}   {} glyphs, click one to take it out", k, members.len()), 13.0, th.text_primary, TextAlign::Left);
                let cols = (((rw - 24.0) / 128.0) as usize).max(1);
                let shown = MEMBERS.min(cols * (((lh - 190.0) / 32.0) as usize).max(1));
                self.groups.from = if self.groups.from < members.len() { self.groups.from } else { 0 };
                for (i, n) in members.iter().skip(self.groups.from).take(shown).enumerate() {
                    let r = Rect::new(rx + 16.0 + (i % cols) as f32 * 128.0, ly + 92.0 + (i / cols) as f32 * 32.0, 120.0, 26.0);
                    chip(self, scene, r, n, TAG_GROUP_MEMBER + i as u32);
                }
                if members.len() > shown {
                    chip(self, scene, Rect::new(rx + 16.0, ly + lh - 94.0, 90.0, 28.0), "More", TAG_GROUP_MORE);
                }
            }
        }
        let iy = ly + lh - 54.0;
        card(scene, Rect::new(rx + 14.0, iy, rw - 70.0, 38.0), th.recessed_bg, 19.0, if self.kern_input.is_empty() { th.border_subtle } else { th.accent_border });
        let (shown, col) = if self.kern_input.is_empty() {
            ("Glyphs to add:  Oacute Ograve    New group:  O O Q    Rename:  > round".to_string(), th.text_muted)
        } else {
            (self.field_view(&self.kern_input, ((rw - 110.0) / 7.2) as usize), th.text_primary)
        };
        self.text(scene, root, Rect::new(rx + 32.0, iy, rw - 110.0, 38.0), &shown, 12.0, col, TextAlign::Left);
        self.icon_button(scene, root, Rect::new(rx + rw - 50.0, iy + 2.0, 34.0, 34.0), TAG_KERN_SET, Icon::Plus, "Add (Enter)", th, th.accent, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_are_typed_and_clicked_on_the_kerning_page() {
        let mut a = GlyphForgeApp::new();
        a.project.kerning_classes.clear();
        a.project.kerning_pairs.clear();
        a.tab = WorkspaceTab::Superkerning;
        a.group_click(TAG_GROUPS);
        let typed = |a: &mut GlyphForgeApp, s: &str| {
            a.kern_input = s.into();
            a.type_group();
        };
        typed(&mut a, "round O");
        typed(&mut a, "A");
        assert_eq!(a.project.kerning_classes["round"], ["O", "A"]);
        typed(&mut a, "> bowl");
        typed(&mut a, "x nothing");
        assert_eq!(a.project.kerning_classes.keys().collect::<Vec<_>>(), ["bowl"]);
        assert_eq!(a.kern_input, "x nothing", "a refused line stays to be mended");
        a.group_click(TAG_GROUP_MEMBER);
        assert_eq!(a.project.kerning_classes["bowl"], ["A"]);
        a.project.undo();
        assert_eq!(a.project.kerning_classes["bowl"], ["O", "A"]);
        a.group_click(TAG_GROUP_DELETE);
        assert!(a.project.kerning_classes.is_empty());
        a.project.undo();
        assert!(a.project.kerning_classes.contains_key("bowl"));
    }
}
