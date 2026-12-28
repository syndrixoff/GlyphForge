//! Saved filters and tags in the Font Map.

use super::*;

/// Keep the present search as a filter.
pub const TAG_FILTER_SAVE: u32 = 1740;
/// Saved filters, up to 18.
pub const TAG_FILTER_SAVED: u32 = 1741;
const MOST: usize = 18;

impl GlyphForgeApp {
    /// Height of the row under the usual filters; none when there is nothing to show in it.
    pub(super) fn filter_bar_h(&self) -> f32 {
        if self.project.filters.is_empty() && self.font_map_query.trim().is_empty() { 0.0 } else { 34.0 }
    }

    pub(super) fn build_filter_bar(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, th: StudioTheme) {
        if self.filter_bar_h() == 0.0 {
            return;
        }
        let now = self.font_map_query.trim().to_string();
        let known = self.project.filters.iter().any(|f| f.query == now);
        let room = |s: &str| s.chars().count() as f32 * 6.8 + 24.0;
        let mut pills: Vec<(u32, String, bool)> = self.project.filters.iter().take(MOST).enumerate().map(|(i, f)| (TAG_FILTER_SAVED + i as u32, f.name.chars().take(28).collect(), f.query == now)).collect();
        if !now.is_empty() && !known {
            pills.insert(0, (TAG_FILTER_SAVE, "Save this search…".into(), false));
        }
        let mut at = x + 20.0;
        let mut shown = 0;
        for (tag, label, on) in &pills {
            let pw = room(label).max(56.0);
            if at + pw > x + w - 90.0 {
                break;
            }
            let r = Rect::new(at, y, pw, 26.0);
            let save = *tag == TAG_FILTER_SAVE;
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: if *on { th.accent } else if save { th.accent_soft } else { th.recessed_bg }, radius: 11.0, border_color: Some(if *on || save { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(*tag), true);
            let ink = if *on { Color::rgb(255, 255, 255) } else if save { th.accent } else { th.text_secondary };
            self.text(scene, root, r, label, 11.0, ink, TextAlign::Center);
            if let Some(f) = self.project.filters.get((*tag - TAG_FILTER_SAVED.min(*tag)) as usize).filter(|_| !save) {
                self.tooltips.push((*tag, r, f.query.clone(), false));
            }
            at += pw + 8.0;
            shown += 1;
        }
        let more = pills.len() - shown + self.project.filters.len().saturating_sub(MOST);
        if more > 0 {
            self.text(scene, root, Rect::new(at, y, 80.0, 26.0), &format!("+{} more", more), 10.5, th.text_muted, TextAlign::Left);
        }
    }

    pub(super) fn filter_click(&mut self, tag: u32) {
        if tag == TAG_FILTER_SAVE {
            let Some(i) = crate::actions::ACTIONS.iter().position(|a| a.id == "save_filter") else { return };
            self.open_palette();
            let rest = format!(" = {}", self.font_map_query.trim());
            self.caret_back = rest.chars().count();
            if let Some(p) = &mut self.shell.palette {
                (p.action, p.query) = (Some(i), rest);
            }
            self.status_hint = "Type a name for the filter, then Enter".into();
            return;
        }
        let Some(f) = self.project.filters.get((tag - TAG_FILTER_SAVED) as usize) else { return };
        // A second click shows everything again.
        let off = self.font_map_query.trim() == f.query;
        self.status_hint = if off { "All glyphs".into() } else { format!("Filter {}: {}", f.name, f.query) };
        self.font_map_query = if off { String::new() } else { f.query.clone() };
        self.font_map_filter = FontMapFilter::All;
        (self.font_map_page, self.caret_back) = (0, 0);
    }
}

/// The tags of a glyph in the room of a cell.
pub(super) fn tag_line(tags: &[String], room: usize) -> String {
    let all = tags.join(", ");
    if all.chars().count() <= room { all } else { all.chars().take(room.saturating_sub(1)).chain(['…']).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_is_saved_and_clicked_in_the_font_map() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        let click = |a: &mut GlyphForgeApp, t: u32| a.handle_action(InputAction::Click { tag: WidgetTag(t) });
        crate::actions::run(&mut a.project, "tag_add", "draft", &["O".into()]).unwrap();
        click(&mut a, 1006);
        "tag:draft".chars().for_each(|c| {
            a.handle_text(c);
        });
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.font_map_visible_glyphs, ["O"]);
        click(&mut a, TAG_FILTER_SAVE);
        "Drafts".chars().for_each(|c| {
            a.handle_text(c);
        });
        a.handle_nav_key("enter");
        assert_eq!(a.project.filters, [crate::filters::SavedFilter { name: "Drafts".into(), query: "tag:draft".into() }]);
        click(&mut a, TAG_FILTER_SAVED);
        assert_eq!(a.font_map_query, "");
        click(&mut a, TAG_FILTER_SAVED);
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.font_map_visible_glyphs, ["O"]);
    }
}
