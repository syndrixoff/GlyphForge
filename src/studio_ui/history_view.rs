//! The history of the open glyph from git: the commits that changed it, the older drawing over
//! the present one, and a button that brings it back.

use super::*;
use crate::history::{commits, drawing, restore, Commit};
use std::path::PathBuf;

pub const TAG_HISTORY: u32 = 329;
pub const TAG_HISTORY_RESTORE: u32 = 330;
pub const TAG_HISTORY_PREV: u32 = 331;
pub const TAG_HISTORY_NEXT: u32 = 332;
/// Commits of the list, up to 8.
pub const TAG_HISTORY_ROW: u32 = 333;
const ROWS: usize = 8;

#[derive(Default)]
pub struct HistoryUi {
    pub open: bool,
    source: PathBuf,
    glyph: String,
    master: String,
    pub commits: Vec<Commit>,
    pub page: usize,
    /// The chosen commit and its drawing.
    pub chosen: Option<(usize, GlyphLayer)>,
    pub said: String,
}

impl GlyphForgeApp {
    /// Look up the commits that changed the open glyph.
    pub fn show_history(&mut self) {
        self.shell.palette = None;
        let Some(path) = self.current_project_path.clone() else {
            self.status_hint = "Glyph history needs a font that was opened from a file in a git repository".into();
            return;
        };
        let (glyph, master) = (self.active_glyph.clone(), crate::smart::home(&self.project, &self.active_master).to_string());
        match commits(std::path::Path::new(&path), &glyph, &master) {
            Ok((list, more)) => {
                let said = match (list.len(), more) {
                    (0, _) => format!("No commit has `{glyph}` yet"),
                    (n, false) => format!("{n} commits changed this drawing"),
                    (n, true) => format!("{n} commits changed this drawing; older ones were not looked at"),
                };
                self.close_panels();
                self.history = HistoryUi { open: true, source: path.into(), glyph, master, commits: list, page: 0, chosen: None, said };
                if !self.history.commits.is_empty() {
                    self.choose_commit(0);
                }
            }
            Err(e) => self.status_hint = e,
        }
    }

    fn choose_commit(&mut self, i: usize) {
        let h = &mut self.history;
        let Some(c) = h.commits.get(i) else { return };
        match drawing(&h.source, &c.rev, &h.glyph, &h.master) {
            Ok(l) => h.chosen = Some((i, l)),
            Err(e) => (h.chosen, h.said) = (None, e),
        }
    }

    pub(super) fn history_click(&mut self, tag: u32) {
        let pages = self.history.commits.len().div_ceil(ROWS).max(1);
        match tag {
            TAG_HISTORY => self.show_history(),
            TAG_HISTORY_PREV => self.history.page = self.history.page.saturating_sub(1),
            TAG_HISTORY_NEXT => self.history.page = (self.history.page + 1).min(pages - 1),
            TAG_HISTORY_RESTORE => {
                let h = &self.history;
                let Some(rev) = h.chosen.as_ref().and_then(|c| h.commits.get(c.0)).map(|c| c.rev.clone()) else { return };
                let (source, glyph, master) = (h.source.clone(), h.glyph.clone(), h.master.clone());
                self.project.push_undo();
                self.status_hint = match restore(&mut self.project, &source, &rev, &glyph, &master) {
                    Ok(said) => {
                        self.history.open = false;
                        self.follow_links();
                        self.show_glyph(glyph);
                        format!("{said}; undo brings the newer one back")
                    }
                    Err(e) => {
                        self.project.undo_stack.pop();
                        e
                    }
                };
            }
            t => self.choose_commit(self.history.page * ROWS + (t - TAG_HISTORY_ROW) as usize),
        }
    }

    pub(super) fn build_history(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        if !self.history.open {
            return;
        }
        let w = 940.0f32.min(width - 60.0);
        let h = 560.0f32.min(height - 60.0);
        let r = self.build_panel(scene, root, width, height, w, h, th);
        let title = format!("History of {} in {}", self.history.glyph, self.history.master);
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 16.0, r.w - 140.0, 22.0), &title, 15.0, th.text_primary, TextAlign::Left);
        self.pill(scene, root, Rect::new(r.x + r.w - 92.0, r.y + 14.0, 68.0, 28.0), checks_view::TAG_PANEL_CLOSE, "Close", false, th);
        let said: String = self.history.said.chars().take(((r.w - 48.0) / 6.2) as usize).collect();
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 46.0, r.w - 48.0, 18.0), &said, 11.5, th.text_secondary, TextAlign::Left);
        let list_w = r.w * 0.56;
        let chosen = self.history.chosen.as_ref().map(|c| c.0);
        let from = self.history.page * ROWS;
        let shown: Vec<Commit> = self.history.commits.iter().skip(from).take(ROWS).cloned().collect();
        for (i, c) in shown.iter().enumerate() {
            let row = Rect::new(r.x + 16.0, r.y + 72.0 + i as f32 * 50.0, list_w, 45.0);
            if row.y + row.h > r.y + r.h - 50.0 {
                break;
            }
            let on = chosen == Some(from + i);
            let id = scene.insert(Some(root), row, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 11.0, border_color: Some(if on { th.accent } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_HISTORY_ROW + i as u32), true);
            let room = ((row.w - 24.0) / 6.0) as usize;
            let subject: String = c.subject.chars().take(room).collect();
            let who: String = format!("{}  {}  {}", &c.rev[..c.rev.len().min(10)], c.date, c.author).chars().take(room).collect();
            self.text(scene, root, Rect::new(row.x + 12.0, row.y + 5.0, row.w - 24.0, 18.0), &subject, 11.5, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(row.x + 12.0, row.y + 24.0, row.w - 24.0, 15.0), &who, 10.0, th.text_muted, TextAlign::Left);
        }
        let y = r.y + r.h - 42.0;
        let pages = self.history.commits.len().div_ceil(ROWS).max(1);
        if pages > 1 {
            self.pill(scene, root, Rect::new(r.x + 24.0, y, 60.0, 26.0), TAG_HISTORY_PREV, "Newer", false, th);
            self.text(scene, root, Rect::new(r.x + 90.0, y, 90.0, 26.0), &format!("Page {} / {}", self.history.page + 1, pages), 11.0, th.text_secondary, TextAlign::Center);
            self.pill(scene, root, Rect::new(r.x + 186.0, y, 60.0, 26.0), TAG_HISTORY_NEXT, "Older", false, th);
        }
        // The old drawing in ink over the present one in grey.
        let view = Rect::new(r.x + list_w + 32.0, r.y + 72.0, r.w - list_w - 48.0, r.h - 130.0);
        scene.insert(Some(root), view, Primitive::Rect { fill: th.recessed_bg, radius: 14.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        let Some((_, old)) = self.history.chosen.clone() else { return };
        let now = self.project.glyphs.get(&self.history.glyph).and_then(|g| g.layers.get(&self.history.master)).cloned();
        let drawn: Vec<&GlyphLayer> = now.iter().chain([&old]).collect();
        let (x0, bottom, x1, top) = crate::history::frame(&self.project, &self.history.master, &drawn);
        let sc = ((view.w - 30.0) / (x1 - x0).max(1.0)).min((view.h - 50.0) / (top - bottom).max(1.0));
        let (left, base) = (view.x + (view.w - (x1 - x0) * sc) * 0.5 - x0 * sc, view.y + 14.0 + top * sc);
        let (to_x, to_y) = (|x: f32| left + x * sc, |y: f32| base - y * sc);
        scene.insert(Some(root), Rect::new(view.x + 10.0, base, view.w - 20.0, 1.0), Primitive::Rect { fill: th.border_strong, radius: 0.0, border_color: None, border_width: 0.0 });
        if let Some(l) = &now {
            self.fill_layer(scene, root, l, &to_x, &to_y, th.text_muted.mul_alpha(0.45));
        }
        self.fill_layer(scene, root, &old, &to_x, &to_y, th.accent.mul_alpha(0.75));
        let widths = now.as_ref().map_or(format!("then {:.0}u, not in the font now", old.advance_width), |l| format!("then {:.0}u (colour), now {:.0}u (grey)", old.advance_width, l.advance_width));
        self.text(scene, root, Rect::new(view.x, view.y + view.h - 26.0, view.w, 18.0), &widths, 10.5, th.text_secondary, TextAlign::Center);
        self.pill(scene, root, Rect::new(view.x + view.w - 176.0, y, 176.0, 28.0), TAG_HISTORY_RESTORE, "Restore this drawing", false, th);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_drawing_is_shown_and_restored_from_the_panel() {
        let dir = std::env::temp_dir().join(format!("gf-history-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        let file = dir.join("f.gforge");
        let mut a = GlyphForgeApp::new();
        let click = |a: &mut GlyphForgeApp, t: u32| a.handle_action(InputAction::Click { tag: WidgetTag(t) });
        click(&mut a, TAG_HISTORY);
        assert!(!a.history.open && a.status_hint.contains("git"), "{}", a.status_hint);
        a.active_glyph = "A".into();
        let width = |a: &GlyphForgeApp| a.project.glyphs["A"].layers["Regular"].advance_width;
        let first = width(&a);
        for (i, w) in [first, first + 100.0].into_iter().enumerate() {
            a.project.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().advance_width = w;
            a.save_project_path(&file.to_string_lossy()).unwrap();
            git(&["add", "-A"]);
            git(&["commit", "-q", "-m", &format!("save {i}")]);
        }
        click(&mut a, TAG_HISTORY);
        click(&mut a, super::super::checks_view::TAG_PANEL_CLOSE);
        assert!(!a.history.open, "Close does nothing");
        click(&mut a, TAG_HISTORY);
        assert_eq!(a.history.commits.len(), 2, "{}", a.status_hint);
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        click(&mut a, TAG_HISTORY_ROW + 1);
        click(&mut a, TAG_HISTORY_RESTORE);
        assert_eq!(width(&a), first, "{}", a.status_hint);
        assert!(!a.history.open);
        click(&mut a, 107);
        assert_eq!(width(&a), first + 100.0, "{}", a.status_hint);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
