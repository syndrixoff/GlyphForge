//! The glyph being edited in a line of text: its neighbours as the font shapes them, a click to
//! edit one of them, and the kerning on both sides.

use super::*;
use crate::line::{Line, Pair, Place};
use min_engine::scene::ElementId;

/// Opens and closes the line.
pub const TAG_LINE: u32 = 588;
/// Less and more kerning on the left, then on the right.
const TAG_KERN: u32 = 589;
pub const TAG_LINE_END: u32 = 593;

/// Text, master, the glyph when the text is made for it, the undo history (its length stands
/// still when full, its last state does not), and the glyph's anchors.
type Key = (String, String, String, [usize; 3], Vec<(u32, u32)>);

#[derive(Debug, Clone, Default)]
pub struct LineUi {
    pub on: bool,
    /// The text made for the glyph, used while no proof text is typed.
    text: String,
    line: Line,
    /// What the line was shaped from.
    key: Option<Key>,
    /// Which glyph of the line is on the canvas.
    at: usize,
}

impl LineUi {
    /// Forget what was shaped; the line stays open.
    pub(super) fn reset(&mut self) {
        *self = Self { on: self.on, ..Default::default() };
    }
}

impl GlyphForgeApp {
    /// Shape the line again when something that decides it has changed.
    fn ensure_line(&mut self) {
        let own = self.shell.proof_text.clone();
        let has = |l: &Line, g: &str| l.items.iter().any(|i| i.name == g);
        let text = if !own.is_empty() {
            own
        } else if has(&self.line_ui.line, &self.active_glyph) && !self.line_ui.text.is_empty() {
            self.line_ui.text.clone()
        } else {
            self.line_ui.text = crate::line::text_around(&self.project, &self.active_glyph);
            self.line_ui.text.clone()
        };
        let anchors = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master));
        let anchors = anchors.map_or_else(Vec::new, |l| l.anchors.iter().map(|a| (a.pt.x.to_bits(), a.pt.y.to_bits())).collect());
        let glyph = if self.shell.proof_text.is_empty() { self.active_glyph.clone() } else { String::new() };
        let last = self.project.undo_stack.last().map_or(0, |s| s.id());
        let history = [self.project.undo_stack.len(), self.project.redo_stack.len(), last];
        let key = (text, self.active_master.clone(), glyph, history, anchors);
        if self.line_ui.key.as_ref() != Some(&key) {
            self.line_ui.line = Line::shape(&self.project, &key.1, &key.0);
            self.line_ui.text.clone_from(&key.0);
            // No text leads to this glyph: put it between its neighbours by name.
            if self.shell.proof_text.is_empty() && !has(&self.line_ui.line, &self.active_glyph) {
                self.line_ui.text = crate::line::text_with(&self.project, &self.active_glyph);
                self.line_ui.line = Line::shape(&self.project, &key.1, &self.line_ui.text);
                // The font takes it apart even there.
                if !has(&self.line_ui.line, &self.active_glyph) {
                    self.line_ui.line = Line::by_name(&self.project, &key.1, &self.active_glyph);
                    if self.line_ui.key.as_ref().is_none_or(|k| k.2 != key.2) {
                        self.line_ui.at = self.line_ui.line.items.len() / 2;
                    }
                }
            }
            self.line_ui.key = Some(key);
        }
    }

    /// The line and which of its glyphs is on the canvas, preferring the middle one.
    fn line_places(&mut self) -> Option<(Vec<Place>, usize)> {
        if !self.line_ui.on {
            return None;
        }
        self.ensure_line();
        let places = self.line_ui.line.layout(&self.project, &self.active_master);
        let me = |i: &usize| places.get(*i).is_some_and(|p| p.name == self.active_glyph);
        let at = Some(self.line_ui.at).filter(me).or_else(|| (0..places.len()).filter(me).min_by_key(|i| i.abs_diff(places.len() / 2)))?;
        self.line_ui.at = at;
        Some((places, at))
    }

    /// The pairs on the left and right of the glyph on the canvas.
    fn line_pairs(places: &[Place], at: usize) -> [Option<(Pair, i32)>; 2] {
        let right = places[at + 1..].iter().find(|p| !p.mark).and_then(|p| p.kern.clone());
        [places[at].kern.clone(), right.filter(|_| !places[at].mark)]
    }

    pub(super) fn draw_line(&mut self, scene: &mut Scene, root: ElementId, area: Rect, th: StudioTheme) {
        let Some((places, at)) = self.line_places() else {
            if self.line_ui.on {
                let said = format!("{} does not come out of this text: type one that forms it in the strip below", self.active_glyph);
                self.text(scene, root, Rect::new(area.x, area.y + 62.0, area.w, 18.0), &said, 11.0, th.text_muted, TextAlign::Center);
            }
            return;
        };
        let t = self.last_canvas_transform;
        let me = places[at].clone();
        for (i, p) in places.iter().enumerate() {
            let (ox, oy) = (p.x - me.x, p.y - me.y);
            let left = t.origin_x + (p.pen - me.x) * t.scale;
            // What is wholly off the canvas is not drawn.
            if i == at || left > area.x + area.w || left + p.width.max(400.0) * t.scale < area.x {
                continue;
            }
            if let Some(l) = crate::instances::layer_at(&self.project, &p.name, &self.active_master).map(|l| l.into_owned()) {
                self.fill_glyph(scene, root, &p.name, &l, &|v| t.origin_x + (v + ox) * t.scale, &|v| t.baseline_y - (v + oy) * t.scale, th.glyph_stroke.mul_alpha(0.6));
            }
        }
        for p in places.iter().filter(|p| !p.mark) {
            let Some((_, value)) = p.kern.as_ref().filter(|k| k.1 != 0) else { continue };
            let x = t.origin_x + (p.pen - me.x) * t.scale;
            if x > area.x + 20.0 && x < area.x + area.w - 20.0 {
                self.text(scene, root, Rect::new(x - 24.0, t.baseline_y + 4.0, 48.0, 14.0), &format!("{:+}", value), 10.0, th.accent, TextAlign::Center);
            }
        }
        for (side, pair) in Self::line_pairs(&places, at).into_iter().enumerate() {
            let Some((pair, value)) = pair else { continue };
            let x = if side == 0 { area.x + 24.0 } else { area.x + area.w - 270.0 };
            let y = area.y + 62.0;
            self.glass(scene, root, Rect::new(x, y, 246.0, 30.0), 12.0, th.accent_border, th);
            let mut label: String = format!("{} {}", pair.0, pair.1).chars().take(17).collect();
            label.push_str(&format!("  {:+}", value));
            self.text(scene, root, Rect::new(x + 10.0, y, 140.0, 30.0), &label, 11.0, th.text_primary, TextAlign::Left);
            for (k, label) in ["-10", "+10"].into_iter().enumerate() {
                self.button(scene, root, Rect::new(x + 154.0 + k as f32 * 44.0, y + 4.0, 40.0, 22.0), TAG_KERN + (2 * side + k) as u32, label, th.text_primary, th);
            }
        }
    }

    pub(super) fn line_click(&mut self, tag: u32) {
        if tag == TAG_LINE {
            self.line_ui = LineUi { on: !self.line_ui.on, ..Default::default() };
            self.status_hint = if self.line_ui.on { "Line: click a neighbour to edit it; type in the strip below to change the text".into() } else { "Line closed".into() };
            return;
        }
        let k = (tag - TAG_KERN) as usize;
        let Some((places, at)) = self.line_places() else { return };
        let Some((pair, value)) = Self::line_pairs(&places, at)[k / 2].clone() else { return };
        // Shift for single units.
        let step = if self.shift_held { 1 } else { 10 };
        let next = (value + if k % 2 == 0 { -step } else { step }).clamp(i16::MIN as i32, i16::MAX as i32);
        self.project.push_undo();
        self.status_hint = format!("Kerning {} {} is {:+}", pair.0, pair.1, next);
        self.project.set_kern(&self.active_master, pair, next);
    }

    /// A press beside the glyph, on a neighbour: that one is edited now, where it stands.
    pub(super) fn press_neighbour(&mut self, x: f32, y: f32) -> bool {
        use ActiveTool as T;
        if matches!(self.tool, T::PenPreview | T::Rapid | T::Knife | T::PowerBrush | T::Trowel | T::Cleaner | T::Rectangle | T::Ellipse | T::Sketch) {
            return false;
        }
        let Some((places, at)) = self.line_places() else { return false };
        let pt = self.last_canvas_transform.to_font(x, y);
        let width = crate::instances::layer_at(&self.project, &self.active_glyph, &self.active_master).map_or(0.0, |l| l.advance_width);
        let Some((top, bottom)) = self.project.master(&self.active_master).map(|m| (m.metrics.ascender, m.metrics.descender)) else { return false };
        if (0.0..=width).contains(&pt.x) || pt.y > top || pt.y < bottom {
            return false;
        }
        // Outlines that reach past the width, as those of a mark, stay the glyph's own.
        let own = crate::instances::layer_at(&self.project, &self.active_glyph, &self.active_master);
        let own = own.map(|l| crate::ttf_compiler::resolved_layer_contours(&self.project, &l, &self.active_master, 0));
        if own.is_some_and(|c| parts_view::hits(&c, pt, 6.0 / self.last_canvas_transform.scale.max(1e-3))) {
            return false;
        }
        let me = places[at].x;
        let Some(i) = (0..places.len()).find(|&i| i != at && !places[i].mark && (0.0..places[i].width).contains(&(pt.x + me - places[i].pen))) else { return false };
        let name = places[i].name.clone();
        if !self.project.glyphs.contains_key(&name) {
            return false;
        }
        self.pan.0 += (places[i].x - me) * self.last_canvas_transform.scale;
        self.line_ui.at = i;
        self.pick_part(None);
        self.show_glyph(name);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> GlyphForgeApp {
        let mut a = GlyphForgeApp::new();
        let mut p = crate::opentype::seed_demo_project();
        p.kerning_pairs.clear();
        p.master_kerning.clear();
        p.kerning_classes.clear();
        a.show_project(p, None);
        a.show_glyph("A".into());
        a.shell.proof_text = "AOA".into();
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        a
    }

    fn press(a: &mut GlyphForgeApp, at: Pt) {
        let t = a.last_canvas_transform;
        a.pointer = t.to_screen(at);
        let tag = WidgetTag(TAG_CANVAS_SURFACE);
        a.handle_action(InputAction::Press { tag });
        a.handle_action(InputAction::Click { tag });
    }

    #[test]
    fn a_glyph_no_text_leads_to_is_still_shown_in_a_line() {
        let mut a = app();
        a.shell.proof_text.clear();
        assert!(crate::codemode::execute_script(&mut a.project, "action(\"new_glyph\", \"A.x 500\")").ok);
        a.show_glyph("A.x".into());
        a.line_click(TAG_LINE);
        let (places, at) = a.line_places().unwrap();
        assert_eq!((places[at].name.as_str(), places.len()), ("A.x", 5));
    }

    #[test]
    fn the_line_follows_the_glyph_the_font_and_a_full_undo_history() {
        let mut a = app();
        a.shell.proof_text.clear();
        a.line_click(TAG_LINE);
        a.line_places().unwrap();
        // A form that the text made for its letter does not lead to.
        assert!(crate::codemode::execute_script(&mut a.project, "action(\"new_glyph\", \"A.x 500\")").ok);
        a.show_glyph("A.x".into());
        let (places, at) = a.line_places().expect("the line holds A.x");
        assert_eq!(places[at].name, "A.x");

        a.shell.proof_text = "AOA".into();
        a.show_glyph("A".into());
        while a.project.undo_stack.len() < 500 {
            a.project.push_undo();
        }
        let before = a.line_places().unwrap().0[1].pen;
        a.project.push_undo();
        let m = a.active_master.clone();
        a.project.set_kern(&m, ("A".into(), "O".into()), -90);
        assert_eq!(a.project.undo_stack.len(), 500);
        assert_eq!(a.line_places().unwrap().0[1].pen, before - 90.0);

        let mut other = crate::opentype::seed_demo_project();
        other.kerning_pairs.clear();
        other.master_kerning.clear();
        other.kerning_classes.clear();
        for l in other.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.advance_width += 111.0;
        }
        a.show_project(other, None);
        a.show_glyph("A".into());
        let width = a.project.glyphs["A"].layers[&a.active_master].advance_width;
        assert_eq!(a.line_places().unwrap().0[1].pen, width);
    }

    #[test]
    fn the_glyphs_own_outline_past_its_width_is_not_a_neighbour() {
        let mut a = app();
        for l in a.project.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.advance_width = 100.0;
        }
        a.tool = ActiveTool::Contour;
        a.line_click(TAG_LINE);
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        let l = &a.project.glyphs["A"].layers[&a.active_master];
        let far = l.elements[0].contours.iter().flat_map(|c| &c.nodes).map(|n| n.pt).max_by(|p, q| p.x.total_cmp(&q.x)).unwrap();
        assert!(far.x > 100.0 && a.line_places().is_some());
        press(&mut a, far);
        assert_eq!(a.active_glyph, "A");
    }

    #[test]
    fn a_kerning_drag_does_not_change_a_pair_that_is_not_shown() {
        let mut a = app();
        a.line_click(TAG_LINE);
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        a.tool = ActiveTool::Kerning;
        let pairs = a.project.kerning_pairs.clone();
        let t = a.last_canvas_transform;
        a.pointer = t.to_screen(Pt::new(100.0, 300.0));
        let tag = WidgetTag(TAG_CANVAS_SURFACE);
        a.handle_action(InputAction::Press { tag });
        a.handle_drag(tag, a.pointer.0 + 80.0, a.pointer.1);
        a.handle_action(InputAction::Click { tag });
        assert_eq!(a.project.kerning_pairs, pairs);
    }

    #[test]
    fn a_neighbour_is_clicked_and_the_kerning_beside_the_glyph_changed() {
        let mut a = app();
        a.line_click(TAG_LINE);
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        let (places, at) = a.line_places().unwrap();
        assert_eq!((places.len(), places[at].name.as_str()), (3, "A"));
        let undo = a.project.undo_stack.len();
        let v = places.iter().position(|p| p.name == "O").unwrap();
        let spot = Pt::new(places[v].pen - places[at].x + places[v].width / 2.0, 300.0);
        let screen = a.last_canvas_transform.to_screen(Pt::new(places[v].x - places[at].x, 0.0));
        press(&mut a, spot);
        assert_eq!(a.active_glyph, "O");
        assert_eq!(a.project.undo_stack.len(), undo);
        // It stays where it was on the screen.
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        assert!((a.last_canvas_transform.origin_x - screen.0).abs() < 0.5);
        a.line_click(TAG_KERN + 1);
        let m = a.active_master.clone();
        assert_eq!(a.project.kern_value(&m, &("A".into(), "O".into())), 10);
        a.line_click(TAG_KERN + 2);
        assert_eq!(a.project.kern_value(&m, &("O".into(), "A".into())), -10);
        let (places, at) = a.line_places().unwrap();
        assert_eq!(places[at].kern.as_ref().map(|k| k.1), Some(10));
        assert_eq!(places[at + 1].kern.as_ref().map(|k| k.1), Some(-10));
        a.line_click(TAG_LINE);
        assert!(a.line_places().is_none());
    }
}
