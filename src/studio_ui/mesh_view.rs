//! The grid of a live mesh on the canvas, whose points are dragged.

use super::*;
use min_engine::scene::ElementId;

/// The points of the grid, row by row from the bottom left.
const TAG_MESH: u32 = 700;
const MOST: u32 = ((crate::effects::shaping::MOST_MESH + 1) * (crate::effects::shaping::MOST_MESH + 1)) as u32;

/// A point of the mesh that is held: its number, how far it was moved, and the pointer then.
#[derive(Debug, Clone)]
pub struct Held {
    point: usize,
    start: Pt,
    from: Pt,
    changed: bool,
}

pub(super) fn is_mesh(tag: u32) -> bool {
    (TAG_MESH..TAG_MESH + MOST).contains(&tag)
}

impl GlyphForgeApp {
    /// The mesh picked in the card of the live filters.
    fn mesh_slot(&self) -> Option<(Option<usize>, usize)> {
        if !self.live.open || self.shapes.open || self.parts.open || self.tab != WorkspaceTab::GlyphStudio {
            return None;
        }
        crate::effects::slots(self.live_layer()?).get(self.live.pick).copied()
    }

    fn mesh_grid(&self) -> Option<(usize, Vec<(Pt, Pt)>)> {
        crate::effects::mesh_points(&self.project, self.live_layer()?, self.mesh_slot()?)
    }

    pub(super) fn press_mesh(&mut self, tag: u32) {
        if !is_mesh(tag) {
            return;
        }
        let point = (tag - TAG_MESH) as usize;
        let Some((base, now)) = self.mesh_grid().and_then(|g| g.1.get(point).copied()) else { return };
        let from = self.last_canvas_transform.to_font(self.pointer.0, self.pointer.1);
        self.hold_undo();
        self.live.mesh = Some(Held { point, start: now.sub(base), from, changed: false });
    }

    pub(super) fn drag_mesh(&mut self, x: f32, y: f32) -> bool {
        let (Some(slot), Some(mut held)) = (self.mesh_slot(), self.live.mesh.clone()) else { return false };
        let by = held.start.add(self.last_canvas_transform.to_font(x, y).sub(held.from));
        let by = Pt::new(by.x.round(), by.y.round());
        held.changed |= by != held.start;
        let k = held.point;
        self.live.mesh = Some(held);
        if let Some(l) = self.active_layer_mut() {
            crate::effects::set_mesh_point(l, slot, k, by);
        }
        self.status_hint = format!("Mesh point moved by ({:.0}, {:.0}) in {}", by.x, by.y, self.active_master);
        true
    }

    pub(super) fn drop_mesh(&mut self) {
        if self.live.mesh.take().is_some_and(|h| !h.changed) {
            self.drop_undo();
        }
    }

    pub(super) fn draw_mesh(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let Some((cols, points)) = self.mesh_grid() else { return };
        let at: Vec<(f32, f32)> = points.iter().map(|p| self.last_canvas_transform.to_screen(p.1)).collect();
        let row = cols + 1;
        for (k, a) in at.iter().enumerate() {
            let right = (k % row < cols).then(|| at[k + 1]);
            for b in right.into_iter().chain(at.get(k + row).copied()) {
                self.line(scene, root, a.0, a.1, b.0, b.1, th.sigma.mul_alpha(0.6), 1.2);
            }
        }
        for (k, a) in at.iter().enumerate() {
            let held = self.live.mesh.as_ref().is_some_and(|h| h.point == k) || self.hovered == Some(TAG_MESH + k as u32);
            let dot = Primitive::Circle { cx: 11.0, cy: 11.0, radius: if held { 7.0 } else { 5.4 }, fill: th.sigma, stroke: Some((th.surface_bg, 1.6)) };
            let id = scene.insert(Some(root), Rect::new(a.0 - 11.0, a.1 - 11.0, 22.0, 22.0), dot);
            scene.set_interactive(id, WidgetTag(TAG_MESH + k as u32), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_ui::path_ui::tests::app;

    #[test]
    fn a_mesh_point_is_dragged_in_the_open_master() {
        let mut a = app();
        let draw = |a: &mut GlyphForgeApp| {
            let mut s = Scene::new();
            a.build_scene(&mut s, 1440.0, 900.0);
            s
        };
        a.live.open = true;
        crate::actions::run(&mut a.project, "live_mesh", "2 2", &["a".into()]).unwrap();
        let tag = WidgetTag(TAG_MESH + 8);
        assert!(draw(&mut a).find_tag(tag).is_some());
        let steps = a.project.undo_stack.len();
        a.handle_action(InputAction::Press { tag });
        a.handle_action(InputAction::Click { tag });
        assert_eq!(a.project.undo_stack.len(), steps, "a click changes nothing");
        a.handle_action(InputAction::Press { tag });
        let k = a.last_canvas_transform.scale;
        let from = a.pointer;
        a.handle_drag(tag, from.0 + 30.0 * k, from.1 - 50.0 * k);
        a.handle_action(InputAction::Click { tag });
        let text = |a: &GlyphForgeApp, m: &str| crate::effects::line(&a.project.glyphs["a"].layers[m].filters[0]);
        assert!(text(&a, "Regular").ends_with(" 30,50"), "{}", text(&a, "Regular"));
        assert!(text(&a, "Black").ends_with(" 0,0"));
        assert!(a.project.undo() && text(&a, "Regular").ends_with(" 0,0"));
        // Nothing of it is left on the canvas when the card is closed.
        a.live.open = false;
        assert!(draw(&mut a).find_tag(tag).is_none());
    }
}
