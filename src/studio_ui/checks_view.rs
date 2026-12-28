//! The joining and colliding-mark checks in the window: a list of findings over the workspace,
//! where a click on a line opens its glyph.

use super::*;
use crate::collisions::Look;
use crate::proof::ShapeOptions;

pub const TAG_CHECK_JOINS: u32 = 300;
pub const TAG_CHECK_MARKS: u32 = 301;
pub const TAG_CHECK_EVERY: u32 = 302;
/// Close the list; also the dimmed window behind a panel.
pub const TAG_PANEL_CLOSE: u32 = 303;
pub const TAG_CHECK_PREV: u32 = 304;
pub const TAG_CHECK_NEXT: u32 = 305;
/// Show the last list again.
pub const TAG_CHECK_SHOW: u32 = 306;
/// The panel itself, so that a click on it does not close it.
pub const TAG_PANEL: u32 = 307;
/// Lines of the list, up to 12.
pub const TAG_CHECK_ROW: u32 = 308;
pub const CHECK_ROWS: usize = 12;

#[derive(Debug, Clone)]
pub struct Finding {
    pub glyph: String,
    pub head: String,
    pub detail: String,
}

#[derive(Default)]
pub struct ChecksUi {
    pub open: bool,
    /// The button that made the list; 0 when there is none yet.
    pub kind: u32,
    pub summary: String,
    pub rows: Vec<Finding>,
    pub page: usize,
    per_page: usize,
}

/// A line of the text report as a heading and the rest.
fn finding(glyph: &str, line: &str) -> Finding {
    let (head, detail) = line.split_once(": ").unwrap_or((line, ""));
    Finding { glyph: glyph.into(), head: head.into(), detail: detail.into() }
}

impl GlyphForgeApp {
    /// A panel covers the workspace, and the palette is not over it.
    pub(super) fn panel_open(&self) -> bool {
        (self.checks.open || self.encoding.choosing || self.history.open) && self.shell.palette.is_none()
    }

    pub(super) fn close_panels(&mut self) {
        (self.checks.open, self.encoding.choosing, self.history.open) = (false, false, false);
    }

    /// Run one of the checks (`TAG_CHECK_JOINS`, `_MARKS` or `_EVERY`) and show what it found.
    pub fn run_check(&mut self, kind: u32) {
        self.settle_links();
        let master = crate::smart::home(&self.project, &self.active_master).to_string();
        let found = if kind == TAG_CHECK_JOINS {
            let room = crate::joins::usual_room(&self.project, &master);
            crate::joins::find(&self.project, &master, room, &ShapeOptions::default()).map(|(bad, pairs)| {
                let lines = crate::joins::lines(&bad, pairs, usize::MAX);
                let rows = bad.iter().zip(&lines[1..]).map(|(b, l)| finding(&b.glyph, l)).collect();
                (lines[0].clone(), rows)
            })
        } else {
            let look = Look { every: kind == TAG_CHECK_EVERY, ..Look::default() };
            crate::collisions::find(&self.project, &master, "", &look).map(|found| {
                let lines = crate::collisions::lines(&found, &look, usize::MAX);
                let rows: Vec<Finding> = if look.every {
                    lines.iter().filter_map(|l| l.split_once(" with ").map(|(g, rest)| Finding { glyph: g.into(), head: g.into(), detail: format!("runs into {rest}") })).collect()
                } else {
                    found.iter().zip(&lines).map(|(c, l)| finding(c.within.as_ref().unwrap_or(&c.glyph), l)).collect()
                };
                (format!("{} places where ink meets in {}", found.len(), if look.every { "every letter with every mark" } else { "the sample texts" }), rows)
            })
        };
        self.close_panels();
        let u = &mut self.checks;
        (u.open, u.kind, u.page) = (true, kind, 0);
        (u.summary, u.rows) = found.unwrap_or_else(|e| (e, Vec::new()));
        self.shell.palette = None;
        self.status_hint = self.checks.summary.clone();
    }

    pub(super) fn check_click(&mut self, tag: u32) {
        match tag {
            TAG_CHECK_JOINS | TAG_CHECK_MARKS | TAG_CHECK_EVERY => self.run_check(tag),
            // Close, or a click beside whichever panel is up.
            TAG_PANEL_CLOSE => self.close_panels(),
            TAG_CHECK_SHOW if self.checks.kind == 0 => self.run_check(TAG_CHECK_MARKS),
            TAG_CHECK_SHOW => {
                self.close_panels();
                (self.checks.open, self.shell.palette) = (true, None);
            }
            TAG_CHECK_PREV => self.turn_check_page(-1),
            TAG_CHECK_NEXT => self.turn_check_page(1),
            t if (TAG_CHECK_ROW..TAG_CHECK_ROW + CHECK_ROWS as u32).contains(&t) => {
                let i = self.checks.page * self.checks.per_page + (t - TAG_CHECK_ROW) as usize;
                let Some(f) = self.checks.rows.get(i).cloned() else { return };
                if !self.project.glyphs.contains_key(&f.glyph) {
                    self.status_hint = format!("The font has no glyph `{}` any more: run the check again", f.glyph);
                    return;
                }
                self.checks.open = false;
                self.show_glyph(f.glyph);
                self.status_hint = format!("{}: {}", f.head, f.detail);
            }
            _ => {}
        }
    }

    pub(super) fn turn_check_page(&mut self, by: i32) {
        let pages = self.checks.rows.len().div_ceil(self.checks.per_page.max(1)).max(1);
        self.checks.page = self.checks.page.saturating_add_signed(by as isize).min(pages - 1);
    }

    pub(super) fn build_checks(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        if !self.checks.open {
            return;
        }
        let w = 940.0f32.min(width - 60.0);
        let h = 660.0f32.min(height - 60.0);
        let r = self.build_panel(scene, root, width, height, w, h, th);
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 16.0, 300.0, 22.0), "Font checks", 15.0, th.text_primary, TextAlign::Left);
        let mut at = r.x + r.w - 24.0;
        for (tag, label, pw) in [(TAG_PANEL_CLOSE, "Close", 68.0), (TAG_CHECK_EVERY, "Every mark", 96.0), (TAG_CHECK_MARKS, "Marks and dots", 122.0), (TAG_CHECK_JOINS, "Joining strokes", 122.0)] {
            at -= pw;
            self.pill(scene, root, Rect::new(at, r.y + 14.0, pw, 28.0), tag, label, self.checks.kind == tag, th);
            at -= 8.0;
        }
        let room = ((r.w - 48.0) / 6.2) as usize;
        let summary: String = self.checks.summary.chars().take(room).collect();
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 50.0, r.w - 48.0, 18.0), &summary, 11.5, th.text_secondary, TextAlign::Left);
        let per = (((r.h - 130.0) / 44.0) as usize).clamp(1, CHECK_ROWS);
        self.checks.per_page = per;
        self.turn_check_page(0);
        let shown: Vec<Finding> = self.checks.rows.iter().skip(self.checks.page * per).take(per).cloned().collect();
        for (i, f) in shown.iter().enumerate() {
            let row = Rect::new(r.x + 16.0, r.y + 76.0 + i as f32 * 44.0, r.w - 32.0, 40.0);
            let id = scene.insert(Some(root), row, Primitive::Rect { fill: th.surface_elev, radius: 11.0, border_color: Some(th.border_subtle), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_CHECK_ROW + i as u32), true);
            let head: String = f.head.chars().take(room).collect();
            let detail: String = f.detail.chars().take(((row.w - 24.0) / 5.6) as usize).collect();
            self.text(scene, root, Rect::new(row.x + 12.0, row.y + 4.0, row.w - 24.0, 17.0), &head, 11.5, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(row.x + 12.0, row.y + 21.0, row.w - 24.0, 15.0), &detail, 10.0, th.text_muted, TextAlign::Left);
        }
        let pages = self.checks.rows.len().div_ceil(per).max(1);
        let y = r.y + r.h - 42.0;
        if pages > 1 {
            self.pill(scene, root, Rect::new(r.x + 24.0, y, 60.0, 26.0), TAG_CHECK_PREV, "Prev", false, th);
            self.text(scene, root, Rect::new(r.x + 90.0, y, 90.0, 26.0), &format!("Page {} / {}", self.checks.page + 1, pages), 11.0, th.text_secondary, TextAlign::Center);
            self.pill(scene, root, Rect::new(r.x + 186.0, y, 60.0, 26.0), TAG_CHECK_NEXT, "Next", false, th);
        }
        if !shown.is_empty() {
            self.text(scene, root, Rect::new(r.x + r.w - 324.0, y, 300.0, 26.0), "Click a line to open its glyph", 10.5, th.text_muted, TextAlign::Right);
        }
    }

    /// A panel in the middle of the window over everything, closed by a click beside it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_panel(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, w: f32, h: f32, th: StudioTheme) -> Rect {
        self.build_scrim(scene, root, Rect::new(0.0, 0.0, width, height), TAG_PANEL_CLOSE);
        let r = Rect::new((width - w) * 0.5, (height - h) * 0.5, w, h);
        let back = self.raised(scene, root, r, 20.0, th);
        scene.set_interactive(back, WidgetTag(TAG_PANEL), false);
        r
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn pill(&mut self, scene: &mut Scene, root: ElementId, r: Rect, tag: u32, label: &str, on: bool, th: StudioTheme) {
        let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent } else { th.surface_elev }, radius: 11.0, border_color: Some(if on { th.accent } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(tag), true);
        self.text(scene, root, r, label, 11.0, if on { Color::rgb(255, 255, 255) } else { th.text_primary }, TextAlign::Center);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn findings_are_listed_and_a_click_opens_the_glyph() {
        let mut a = GlyphForgeApp::new();
        let click = |a: &mut GlyphForgeApp, t: u32| a.handle_action(InputAction::Click { tag: WidgetTag(t) });
        // A dot on i that the arm of f runs into.
        let font = crate::collisions::tests::font();
        a.project = font;
        a.active_master = "Regular".into();
        click(&mut a, 1006);
        click(&mut a, TAG_CHECK_JOINS);
        assert!(a.checks.open && a.checks.rows.is_empty() && a.checks.summary.contains("joining"), "{}", a.checks.summary);
        a.project.glyphs.get_mut("a").unwrap().unicode = Some(0x61);
        click(&mut a, TAG_CHECK_EVERY);
        assert!(!a.checks.rows.is_empty(), "{}", a.checks.summary);
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let glyph = a.checks.rows[0].glyph.clone();
        click(&mut a, TAG_CHECK_ROW);
        assert!(!a.checks.open);
        assert_eq!((a.tab, a.active_glyph.as_str()), (WorkspaceTab::GlyphStudio, glyph.as_str()));
        click(&mut a, TAG_CHECK_SHOW);
        assert!(a.checks.open);
        // Keys do nothing to the glyph behind the list.
        let (tool, glyphs) = (a.tool, a.project.glyphs.clone());
        a.insert_text("p");
        a.handle_nav_key("delete");
        a.key_down(crate::keymap::Chord::new(false, false, false, "delete"));
        assert!(a.checks.open && a.tool == tool && a.project.glyphs == glyphs);
        a.handle_nav_key("escape");
        assert!(!a.checks.open);
        // Another font has other findings.
        click(&mut a, TAG_CHECK_SHOW);
        a.show_project(FontProject::new("Other"), None);
        assert!(!a.checks.open && a.checks.kind == 0 && a.checks.rows.is_empty());
    }
}
