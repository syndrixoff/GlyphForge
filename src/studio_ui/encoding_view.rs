//! The Font Map ordered by an encoding: its slots first, empty ones too, then every other glyph.

use super::*;
use crate::encodings::{Encoding, STANDARD};

pub const TAG_ENCODING: u32 = 320;
/// The built-in encodings, in the order of `STANDARD`.
pub const TAG_ENCODING_PICK: u32 = 321;
pub const TAG_ENCODING_NONE: u32 = 325;
pub const TAG_ENCODING_FILE: u32 = 326;
pub const TAG_ENCODING_ADD: u32 = 327;

#[derive(Default)]
pub struct EncodingUi {
    pub choosing: bool,
    pub shown: Option<Encoding>,
    /// The slot of each cell of the page that is shown.
    pub cells: Vec<Option<usize>>,
}

impl GlyphForgeApp {
    /// Order the Font Map by a built-in encoding or one from a file; empty text for none.
    pub fn show_encoding(&mut self, what: &str) {
        let u = &mut self.encoding;
        u.choosing = false;
        match Some(what).filter(|w| !w.is_empty()).map(Encoding::open).transpose() {
            Ok(e) => {
                u.shown = e;
                (self.tab, self.font_map_page) = (WorkspaceTab::FontMap, 0);
                self.status_hint = match &self.encoding.shown {
                    Some(e) => e.lines(&self.project, true).swap_remove(0),
                    None => "Font Map in Unicode order".into(),
                };
            }
            Err(e) => self.status_hint = e,
        }
    }

    fn add_from_encoding(&mut self, only: Option<String>) {
        let Some(e) = self.encoding.shown.clone() else { return };
        // No undo step when there is nothing to add.
        if only.is_none() && e.filled(&self.project).iter().all(Option::is_some) {
            self.status_hint = "No slot is missing a glyph".into();
            return;
        }
        self.project.push_undo();
        self.status_hint = match e.add_missing(&mut self.project, only.as_deref()) {
            Ok(added) if added.len() == 1 => format!("Added the empty glyph {}", added[0]),
            Ok(added) => format!("Added {} empty glyphs", added.len()),
            Err(e) => e,
        };
    }

    pub(super) fn encoding_click(&mut self, tag: u32) {
        match tag {
            TAG_ENCODING => {
                self.close_panels();
                (self.encoding.choosing, self.shell.palette, self.tab) = (true, None, WorkspaceTab::FontMap);
            }
            TAG_ENCODING_NONE => self.show_encoding(""),
            TAG_ENCODING_FILE => {
                let path = std::env::var("GLYPHFORGE_ENCODING_PATH").ok().or_else(|| pick_native_open_path("Open an Encoding — GlyphForge", "Encodings | *.enc *.txt *.TXT"));
                if let Some(p) = path {
                    self.show_encoding(&p);
                }
            }
            TAG_ENCODING_ADD => self.add_from_encoding(None),
            t => {
                if let Some(s) = STANDARD.get((t - TAG_ENCODING_PICK) as usize) {
                    self.show_encoding(s.0);
                }
            }
        }
    }

    /// The cell was an empty slot: create its glyph.
    pub(super) fn add_slot(&mut self, cell: usize) -> bool {
        let slot = self.encoding.cells.get(cell).copied().flatten().filter(|_| self.font_map_visible_glyphs.get(cell).is_some_and(String::is_empty));
        let code = slot.and_then(|i| self.encoding.shown.as_ref()?.slots.get(i)).map(|s| format!("{:#x}", s.code));
        match code {
            Some(c) => {
                self.add_from_encoding(Some(c));
                true
            }
            None => false,
        }
    }

    /// The cells of the Font Map as glyph name and slot; an empty name is an empty slot. With a
    /// search or a filter only the glyphs it finds are shown.
    pub(super) fn encoding_cells(&self, matched: Vec<String>) -> Vec<(String, Option<usize>)> {
        let Some(e) = &self.encoding.shown else { return matched.into_iter().map(|n| (n, None)).collect() };
        let all = self.font_map_filter == FontMapFilter::All && self.font_map_query.trim().is_empty();
        let found: std::collections::BTreeSet<&str> = matched.iter().map(String::as_str).collect();
        let mut placed = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for (i, g) in e.filled(&self.project).into_iter().enumerate() {
            match g {
                Some(g) if found.contains(g.as_str()) => {
                    placed.insert(g.clone());
                    out.push((g, Some(i)));
                }
                None if all => out.push((String::new(), Some(i))),
                _ => {}
            }
        }
        out.extend(matched.iter().filter(|n| !placed.contains(*n)).map(|n| (n.clone(), None)));
        out
    }

    /// An empty slot in its cell.
    pub(super) fn build_empty_slot(&mut self, scene: &mut Scene, root: ElementId, r: Rect, slot: usize, th: StudioTheme) {
        let Some(s) = self.encoding.shown.as_ref().and_then(|e| e.slots.get(slot)).cloned() else { return };
        let name: String = s.name.chars().take(16).collect();
        self.text(scene, root, Rect::new(r.x + 6.0, r.y + 4.0, r.w - 44.0, 15.0), &name, 9.5, th.text_muted, TextAlign::Left);
        self.text(scene, root, Rect::new(r.x + r.w - 42.0, r.y + 4.0, 36.0, 15.0), &format!("{:02X}", s.code), 8.5, th.text_muted, TextAlign::Right);
        let sample: String = s.unicode.and_then(char::from_u32).filter(|c| !c.is_control() && !c.is_whitespace()).map(String::from).unwrap_or_default();
        self.text(scene, root, Rect::new(r.x, r.y + r.h * 0.5 - 20.0, r.w, 30.0), &sample, 24.0, th.text_muted.mul_alpha(0.55), TextAlign::Center);
        self.text(scene, root, Rect::new(r.x, r.y + r.h - 18.0, r.w, 14.0), "empty · click to add", 8.5, th.text_muted, TextAlign::Center);
    }

    pub(super) fn build_encoding_choice(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        if !self.encoding.choosing {
            return;
        }
        let r = self.build_panel(scene, root, width, height, 360.0, 330.0, th);
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 16.0, r.w - 48.0, 22.0), "Font Map encoding", 15.0, th.text_primary, TextAlign::Left);
        let now = self.encoding.shown.as_ref().map(|e| e.title.clone());
        let mut list: Vec<(u32, &str, bool)> = vec![(TAG_ENCODING_NONE, "Unicode order", now.is_none())];
        list.extend(STANDARD.iter().enumerate().map(|(i, s)| (TAG_ENCODING_PICK + i as u32, s.1, now.as_deref() == Some(s.1))));
        list.push((TAG_ENCODING_FILE, "From a file…", now.as_ref().is_some_and(|n| !STANDARD.iter().any(|s| s.1 == n))));
        for (i, (tag, label, on)) in list.into_iter().enumerate() {
            self.pill(scene, root, Rect::new(r.x + 24.0, r.y + 50.0 + i as f32 * 42.0, r.w - 48.0, 34.0), tag, label, on, th);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_slots_are_shown_and_a_click_adds_the_glyph() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        let click = |a: &mut GlyphForgeApp, t: u32| a.handle_action(InputAction::Click { tag: WidgetTag(t) });
        click(&mut a, 1006);
        click(&mut a, TAG_ENCODING);
        a.build_scene(&mut scene, 1440.0, 900.0);
        click(&mut a, TAG_ENCODING_PICK);
        a.build_scene(&mut scene, 1440.0, 900.0);
        // Latin-1 begins with the space and `!`, which the demo font lacks.
        assert_eq!(a.font_map_visible_glyphs[..2], ["", ""], "{}", a.status_hint);
        click(&mut a, TAG_FONTMAP_CELL_BASE + 1);
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.font_map_visible_glyphs[1], "exclam", "{}", a.status_hint);
        click(&mut a, TAG_ENCODING_ADD);
        let e = Encoding::open("latin1").unwrap();
        assert!(e.filled(&a.project).iter().all(Option::is_some), "{} {:?}", a.status_hint, e.lines(&a.project, true));
        // A click beside the choice closes it, and only one panel is up at a time.
        click(&mut a, TAG_ENCODING);
        click(&mut a, super::super::checks_view::TAG_PANEL_CLOSE);
        assert!(!a.encoding.choosing);
        click(&mut a, TAG_ENCODING);
        click(&mut a, super::super::checks_view::TAG_CHECK_MARKS);
        assert!(a.checks.open && !a.encoding.choosing);
        click(&mut a, super::super::checks_view::TAG_PANEL_CLOSE);
        click(&mut a, TAG_ENCODING_NONE);
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(a.encoding.shown.is_none() && !a.font_map_visible_glyphs.iter().any(String::is_empty));
    }
}
