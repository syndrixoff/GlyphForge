//! Kerning on the canvas and in the proof strip: the value the two glyphs really get in the open
//! master, and right-to-left pairs drawn the way they read.

use super::*;

impl GlyphForgeApp {
    /// The pair on the canvas: its kerning in the open master and whether it runs right to left.
    pub(super) fn canvas_pair(&self) -> (i32, bool) {
        let (a, b) = (&self.active_glyph, &self.kern_pair_right);
        let rtl = crate::kern_groups::Directions::new(&self.project).pair(&self.project, a, b);
        (self.project.kern_shown(&self.active_master, a, b), rtl)
    }

    /// Where the second glyph of the canvas pair stands, in font units from the open glyph.
    pub(super) fn partner_at(&self, active_width: f32, partner_width: f32) -> f32 {
        match self.canvas_pair() {
            (v, false) => active_width + v as f32,
            (v, true) => -(partner_width + v as f32),
        }
    }

    /// Give the canvas pair a value in the open master; an unchanged value writes nothing, so that
    /// a click does not make an exception to a group.
    pub(super) fn kern_canvas_pair(&mut self, value: i32) {
        let upm = self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm) as i32;
        let pair = (self.active_glyph.clone(), self.kern_pair_right.clone());
        let now = self.canvas_pair().0;
        let value = value.clamp((-upm).min(now), upm.max(now));
        if value != now {
            self.project.set_kern(&self.active_master, pair.clone(), value);
        }
        self.status_hint = format!("Kerning {} + {} = {:+}u in {}", pair.0, pair.1, value, self.active_master);
    }

    pub(super) fn drag_kerning(&mut self, x: f32) {
        let (start_x, start) = match self.kern_drag_start {
            Some(at) => at,
            None => {
                let at = (x, self.canvas_pair().0);
                self.project.push_undo();
                *self.kern_drag_start.insert(at)
            }
        };
        let scale = self.last_canvas_transform.scale;
        let units = if scale.abs() < 1e-5 { 0.0 } else { (x - start_x) / scale };
        // Right to left the second glyph is on the left: moving it away is moving it left.
        let units = if self.canvas_pair().1 { -units } else { units };
        self.kern_canvas_pair(start + (units / 5.0).round() as i32 * 5);
    }

    /// The glyphs of the proof strip from left to right, each with the room up to the next one.
    pub(super) fn strip_order(&self, line: &[String]) -> Vec<(usize, f32)> {
        let dirs = crate::kern_groups::Directions::new(&self.project);
        let rtl = line.iter().any(|n| dirs.glyph(n) == Some(true)) && !line.iter().any(|n| dirs.glyph(n) == Some(false));
        let kern = |i: usize| line.get(i + 1).map_or(0.0, |next| self.project.kern_shown(&self.active_master, &line[i], next) as f32);
        if rtl {
            (0..line.len()).rev().map(|i| (i, if i > 0 { kern(i - 1) } else { 0.0 })).collect()
        } else {
            (0..line.len()).map(|i| (i, kern(i))).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    fn black_app() -> GlyphForgeApp {
        let mut a = GlyphForgeApp::new();
        assert!(a.project.masters.iter().any(|m| m.name == "Black") && a.project.default_master_name() == "Regular");
        a.project.kerning_pairs.clear();
        a.project.master_kerning.clear();
        a.project.kerning_classes.clear();
        a.project.kerning_classes.insert("L".into(), vec!["A".into()]);
        a.project.kerning_pairs.insert(("@L".into(), "V".into()), -50);
        a.project.master_kerning.entry("Black".into()).or_default().insert(("@L".into(), "V".into()), -90);
        a.active_glyph = "A".into();
        a.kern_pair_right = "V".into();
        a.tool = ActiveTool::Kerning;
        a.last_canvas_transform.scale = 0.5;
        a
    }

    #[test]
    fn canvas_kerning_shows_and_changes_the_open_master_only() {
        let mut a = black_app();
        a.active_master = "Black".into();
        assert_eq!(a.canvas_pair(), (-90, false));
        a.drag_kerning(100.0);
        a.drag_kerning(100.0);
        assert!(!a.project.kerning_pairs.contains_key(&("A".into(), "V".into())), "no move, no exception");
        a.drag_kerning(90.0);
        assert_eq!(a.project.kern_shown("Black", "A", "V"), -110);
        assert_eq!(a.project.kern_shown("Regular", "A", "V"), -50);
        a.nudge_inline_kern(10);
        assert_eq!((a.project.kern_shown("Black", "A", "V"), a.project.kern_shown("Regular", "A", "V")), (-100, -50));
        // A change in the default master leaves the group value of the others.
        let mut a = black_app();
        a.nudge_inline_kern(10);
        assert_eq!((a.project.kern_shown("Regular", "A", "V"), a.project.kern_shown("Black", "A", "V")), (-40, -90));
    }

    #[test]
    fn right_to_left_pairs_are_dragged_and_lined_up_from_the_right() {
        let mut a = black_app();
        for n in ["alef-ar", "beh-ar"] {
            let mut g = a.project.glyphs["A"].clone();
            (g.name, g.unicode) = (n.into(), None);
            a.project.glyphs.insert(n.into(), g);
        }
        (a.active_glyph, a.kern_pair_right) = ("alef-ar".into(), "beh-ar".into());
        a.drag_kerning(100.0);
        a.drag_kerning(90.0);
        assert_eq!(a.project.kern_shown(&a.active_master, "alef-ar", "beh-ar"), 20, "dragging left moves beh away");
        assert_eq!(a.partner_at(600.0, 500.0), -520.0);
        let line = ["alef-ar".to_string(), "beh-ar".to_string()];
        assert_eq!(a.strip_order(&line), [(1, 20.0), (0, 0.0)]);
        assert_eq!(a.strip_order(&["A".into(), "V".into()]), [(0, -50.0), (1, 0.0)]);
    }
}
