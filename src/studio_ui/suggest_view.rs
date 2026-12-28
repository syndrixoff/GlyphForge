//! Suggestions while a point is dragged: snapping to them, and thin guides with their value.

use super::*;
use crate::suggest::{handles, At, Field, Near, On};

#[derive(Default)]
pub struct SuggestUi {
    /// What stays around the dragged point, measured when it is taken.
    field: Option<Field>,
    /// The suggestions the point is on now.
    pub shown: Vec<Near>,
}

impl GlyphForgeApp {
    /// Where a place of the glyph is in the window.
    pub fn canvas_point(&self, x: f32, y: f32) -> (f32, f32) {
        self.last_canvas_transform.to_screen(Pt::new(x, y))
    }

    pub(super) fn start_suggest(&mut self, r: NodeRef) {
        self.near = SuggestUi::default();
        let Some(l) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)).filter(|_| self.snapping_enabled) else { return };
        let at = |n: &NodeRef| (n.elem_idx, n.contour_idx, n.node_idx);
        let mut moving: Vec<At> = self.selected_nodes.iter().map(at).collect();
        if let Some(c) = l.elements.get(r.elem_idx).and_then(|e| e.contours.get(r.contour_idx)) {
            moving.extend(handles(c, r.node_idx).into_iter().map(|i| (r.elem_idx, r.contour_idx, i)));
        }
        self.near.field = Some(Field::new(&self.project, l, &self.active_master, at(&r), &moving));
    }

    pub(super) fn start_anchor_suggest(&mut self, name: &str) {
        self.near = SuggestUi::default();
        let Some(l) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)).filter(|_| self.snapping_enabled) else { return };
        let slope = crate::parts::slope(&self.project, &self.active_master);
        self.near.field = Some(Field::for_anchor(&self.project, l, &self.active_master, name, slope));
    }

    /// Take a suggestion where it is nearer than what the point snapped to already.
    pub(super) fn suggest_snap(&mut self, raw: Pt, pt: Pt, mark: (Option<f32>, Option<f32>)) -> (Pt, (Option<f32>, Option<f32>)) {
        self.near.shown.clear();
        let Some(f) = self.near.field.as_ref().filter(|_| self.snapping_enabled) else { return (pt, mark) };
        let reach = 6.0 / self.last_canvas_transform.scale.abs().max(1e-5);
        let (to, why) = f.snap(raw, mark, reach, !self.shift_held);
        let (x, y) = (why.iter().any(|n| matches!(n.on, On::X(_))), why.iter().any(|n| matches!(n.on, On::Y(_))));
        let line = why.iter().any(|n| matches!(n.on, On::Line(_)));
        self.near.shown = why;
        let to = Pt::new(if x || line { to.x.round() } else { pt.x }, if y || line { to.y.round() } else { pt.y });
        // A mark that a tangent moved the point away from is not shown.
        let keep = |v: Option<f32>, p: f32, taken: bool| v.filter(|v| !taken && (v - p).abs() < 0.6);
        (to, (keep(mark.0, to.x, x), keep(mark.1, to.y, y)))
    }

    /// With Shift the point stays on one axis: only the suggestions along it count.
    pub(super) fn suggest_only(&mut self, along_x: bool) {
        self.near.shown.retain(|n| matches!(n.on, On::X(_)) == along_x);
    }

    pub(super) fn draw_suggestions(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let Some(at) = self.dragging_node.and_then(|r| self.node_at(r)).or_else(|| self.held_anchor()) else { return };
        let t = self.last_canvas_transform;
        for (i, n) in self.near.shown.iter().enumerate() {
            let ((ax, ay), (bx, by)) = (t.to_screen(n.from), t.to_screen(at));
            let long = (bx - ax).hypot(by - ay).max(1.0);
            let (dx, dy) = ((bx - ax) / long, (by - ay) / long);
            // A little past both ends; a width ends where it is measured.
            let over = if matches!(n.what, "stem" | "halfway") { 0.0 } else { 18.0 };
            self.line(scene, root, ax - dx * over, ay - dy * over, bx + dx * over, by + dy * over, th.sigma, 1.0);
            if over == 0.0 {
                for (x, y) in [(ax, ay), (bx, by)] {
                    self.line(scene, root, x - dy * 5.0, y - dx * 5.0, x + dy * 5.0, y + dx * 5.0, th.sigma, 1.0);
                }
            }
            let label = n.label();
            let r = Rect::new(bx + 14.0, by - 30.0 - i as f32 * 22.0, label.chars().count() as f32 * 6.4 + 16.0, 19.0);
            scene.insert(Some(root), r, Primitive::Rect { fill: th.hud_bg, radius: 9.0, border_color: Some(th.sigma.mul_alpha(0.6)), border_width: 1.0 });
            self.text(scene, root, r, &label, 10.5, th.text_primary, TextAlign::Center);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_point_takes_the_stem_width_of_the_others() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        let l = a.project.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap();
        l.elements = vec![Element::outline("o", vec![Contour::rect(103.0, 0.0, 196.0, 700.0), Contour::rect(301.0, 0.0, 431.0, 713.0)])];
        a.active_glyph = "A".into();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let t = a.last_canvas_transform;
        let r = NodeRef { elem_idx: 0, contour_idx: 1, node_idx: 2 };
        let tag = encode_node_tag(r);
        let drag = |a: &mut GlyphForgeApp, to: Pt| {
            a.pointer = t.to_screen(Pt::new(431.0, 713.0));
            a.handle_action(InputAction::Press { tag });
            let (x, y) = t.to_screen(to);
            assert!(a.handle_drag(tag, x, y));
            a.node_at(r).unwrap()
        };
        // 301 + 93, level with the top of the other stem.
        assert_eq!(drag(&mut a, Pt::new(395.5, 698.5)), Pt::new(394.0, 700.0));
        let labels: Vec<String> = a.near.shown.iter().map(|n| n.label()).collect();
        assert_eq!(labels, ["stem 93", "edge 700"]);
        a.build_scene(&mut scene, 1440.0, 900.0);
        // The Snap toggle turns them off.
        a.handle_action(InputAction::Click { tag });
        a.snapping_enabled = false;
        assert_eq!(drag(&mut a, Pt::new(395.4, 698.4)), Pt::new(395.0, 698.0));
        assert!(a.near.shown.is_empty());
    }
}
