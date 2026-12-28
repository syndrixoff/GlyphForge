//! The design grid behind the glyph, and the keys for the next and previous master.

use super::*;
use crate::grid::USUAL;

pub const TAG_GRID: u32 = 1185;

impl GlyphForgeApp {
    pub(super) fn design_grid(&self) -> crate::grid::Grid {
        self.project.info.grid.unwrap_or(USUAL)
    }

    pub(super) fn toggle_grid(&mut self) {
        self.show_grid = !self.show_grid;
        let set = "action(\"grid\", \"units parts\") or the Actions page changes it";
        self.status_hint = format!("Grid of {} units: {}. {}", self.design_grid().step(), if self.show_grid { "shown" } else { "hidden" }, set);
    }

    /// The lines in view: upright or level, where, and whether a full step begins there.
    /// Steps too narrow to see are left out.
    fn grid_lines(&self, area: Rect) -> Vec<(bool, f32, bool)> {
        let (g, t) = (self.design_grid(), self.last_canvas_transform);
        let scale = t.scale.abs().max(1e-5);
        let (mut heavy, mut fine) = (g.units, g.step());
        if g.parts == 1 && heavy * scale >= 5.0 {
            heavy *= 10.0;
        }
        // Zoomed out, only every tenth full step, and so on.
        while heavy * scale < 5.0 {
            (fine, heavy) = (heavy, heavy * 10.0);
        }
        let mut out = Vec::new();
        let (a, b) = (t.to_font(area.x, area.y), t.to_font(area.x + area.w, area.y + area.h));
        let ratio = (heavy / fine).round() as i64;
        for (step, full) in [(fine, false), (heavy, true)] {
            if step * scale < 5.0 {
                continue;
            }
            for (upright, a, b) in [(true, a.x, b.x), (false, a.y, b.y)] {
                for i in (a.min(b) / step).ceil() as i64..=(a.max(b) / step).floor() as i64 {
                    if full || i % ratio != 0 {
                        let at = t.to_screen(Pt::new(i as f32 * step, i as f32 * step));
                        out.push((upright, if upright { at.0 } else { at.1 }, full));
                    }
                }
            }
        }
        out
    }

    pub(super) fn draw_grid(&self, scene: &mut Scene, root: ElementId, area: Rect, th: StudioTheme) {
        if !self.show_grid {
            return;
        }
        for (upright, at, full) in self.grid_lines(area) {
            let col = if full { th.metric_line.mul_alpha(0.45) } else { th.grid_line };
            let (x0, y0, x1, y1) = if upright { (at, area.y, at, area.y + area.h) } else { (area.x, at, area.x + area.w, at) };
            self.line(scene, root, x0, y0, x1, y1, col, 1.0);
        }
    }

    /// `[` and `]`: the same glyph in the master before or after, around the end. Picked points
    /// stay picked where the masters match.
    pub(super) fn step_master(&mut self, by: isize) {
        let n = self.project.masters.len();
        if n < 2 {
            self.status_hint = "This font has one master".into();
            return;
        }
        let home = crate::smart::home(&self.project, &self.active_master);
        let at = self.project.masters.iter().position(|m| m.name == home).unwrap_or(0);
        let to = self.project.masters[(at as isize + by).rem_euclid(n as isize) as usize].name.clone();
        let layer = |m: &str| self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(m));
        let same = layer(&self.active_master).zip(layer(&to)).is_some_and(|(a, b)| {
            let shape = |l: &GlyphLayer| l.elements.iter().map(|e| e.contours.iter().map(|c| c.nodes.len()).collect::<Vec<_>>()).collect::<Vec<_>>();
            shape(a) == shape(b)
        });
        if !same {
            self.selected_node = None;
            self.selected_nodes.clear();
        }
        self.pen_active_contour = None;
        self.dragging_node = None;
        self.status_hint = format!("Active Master: {}{}", to, if layer(&to).is_none() { " (the glyph is not drawn here)" } else { "" });
        self.active_master = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_snap_to_the_grid_of_the_font_and_its_button_shows_it() {
        let (mut a, mut scene) = (GlyphForgeApp::new(), Scene::new());
        a.project.font_guides.clear();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.snap_pt(Pt::new(307.0, 224.0)), Pt::new(310.0, 220.0));
        crate::actions::run(&mut a.project, "grid", "100 4", &[]).unwrap();
        assert_eq!(a.snap_pt(Pt::new(307.0, 224.0)), Pt::new(300.0, 225.0));
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_GRID) });
        assert!(a.show_grid, "{}", a.status_hint);
        let area = Rect::new(240.0, 60.0, 880.0, 700.0);
        for (grid, zoom) in [("100 4", 1.0), ("100 4", 0.02), ("100 4", 40.0), ("0.01", 1.0), ("10", 1.0), ("16000", 1.0)] {
            crate::actions::run(&mut a.project, "grid", grid, &[]).unwrap();
            a.zoom = zoom;
            a.build_scene(&mut scene, 1440.0, 900.0);
            let mut x: Vec<f32> = a.grid_lines(area).iter().filter(|l| l.0).map(|l| l.1).collect();
            x.sort_by(f32::total_cmp);
            assert!(x.iter().all(|x| (239.0..1121.0).contains(x)) && x.windows(2).all(|w| w[1] - w[0] > 4.9), "{} {} {:?}", grid, zoom, x);
        }
        a.zoom = 1.0;
        crate::actions::run(&mut a.project, "grid", "100 4", &[]).unwrap();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let (at, lines) = (a.last_canvas_transform.to_screen(Pt::new(0.0, 0.0)), a.grid_lines(area));
        assert!(lines.iter().any(|l| l.0 && l.2 && (l.1 - at.0).abs() < 0.01) && lines.iter().any(|l| !l.0 && l.2 && (l.1 - at.1).abs() < 0.01));
        assert!(lines.iter().filter(|l| l.0 && !l.2).count() > 15);
    }

    #[test]
    fn bracket_keys_walk_the_masters_and_keep_the_points() {
        let mut a = GlyphForgeApp::new();
        a.active_glyph = "A".into();
        let names: Vec<String> = a.project.masters.iter().map(|m| m.name.clone()).collect();
        assert!(names.len() > 1);
        for n in &names {
            let l = GlyphLayer::new(n, 500.0, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, 9.0, 9.0)])]);
            a.project.glyphs.get_mut("A").unwrap().layers.insert(n.clone(), l);
        }
        a.active_master = names[0].clone();
        let r = NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 2 };
        (a.selected_node, a.selected_nodes) = (Some(r), vec![r]);
        assert!(a.insert_text("]"));
        assert_eq!((&a.active_master, a.selected_nodes.len()), (&names[1], 1));
        a.project.glyphs.get_mut("A").unwrap().layers.get_mut(&names[0]).unwrap().elements.clear();
        assert!(a.insert_text("["));
        assert_eq!((&a.active_master, a.selected_nodes.len()), (&names[0], 0));
        a.insert_text("[");
        assert_eq!(&a.active_master, names.last().unwrap());
        // In a text field they are letters.
        a.tab = WorkspaceTab::CodeMode;
        a.insert_text("]");
        assert_eq!(&a.active_master, names.last().unwrap());
    }
}
