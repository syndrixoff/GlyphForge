//! Rectangle and ellipse tools, the X / Y / W / H of the selection, and arrow nudges that take
//! the handles of a point with it.

use super::*;

pub const TAG_COORD: u32 = 2910;

/// Put the points of `picked`, or all of them when none are picked, where `f` says.
fn place(layer: &mut GlyphLayer, picked: &[NodeRef], f: impl Fn(Pt) -> Pt) {
    for (elem_idx, e) in layer.elements.iter_mut().enumerate().filter(|(_, e)| e.editable()) {
        for (contour_idx, c) in e.contours.iter_mut().enumerate() {
            let own: Vec<usize> = (0..c.nodes.len()).filter(|&node_idx| picked.is_empty() || picked.contains(&NodeRef { elem_idx, contour_idx, node_idx })).collect();
            if !own.is_empty() {
                crate::path_edit::map_points(c, &own, &f);
            }
        }
    }
}

/// Twice the signed area of a contour's points; positive when it runs counter-clockwise.
fn area(c: &Contour) -> f32 {
    let n = c.nodes.len();
    (0..n).map(|i| (c.nodes[i].pt, c.nodes[(i + 1) % n].pt)).map(|(a, b)| a.x * b.y - b.x * a.y).sum()
}

impl GlyphForgeApp {
    fn picked(&self) -> Vec<NodeRef> {
        let mut picked = self.selected_nodes.clone();
        if let Some(n) = self.selected_node.filter(|n| !picked.contains(n)) {
            picked.push(n);
        }
        picked
    }

    /// Move the picked points. `false` when nothing is picked.
    pub(super) fn nudge_picked(&mut self, dx: f32, dy: f32) -> bool {
        let picked = self.picked();
        if picked.is_empty() {
            return false;
        }
        self.project.push_undo();
        let Some(layer) = self.active_layer_mut() else { return false };
        place(layer, &picked, |p| Pt::new(p.x + dx, p.y + dy));
        self.status_hint = format!("{} point(s) moved by ({:.0}, {:.0})", picked.len(), dx, dy);
        true
    }

    /// Left, bottom, width and height of the picked points, or of the whole glyph.
    pub(super) fn coordinates(&self) -> Option<[f32; 4]> {
        if let Some(at) = self.chosen_part().and_then(|p| self.part_at(&p)) {
            return Some([at.x, at.y, 0.0, 0.0]);
        }
        let layer = self.project.glyphs.get(&self.active_glyph)?.layers.get(&self.active_master)?;
        let picked = self.picked();
        let mut b: Option<(f32, f32, f32, f32)> = None;
        for (elem_idx, e) in layer.elements.iter().enumerate().filter(|(_, e)| e.editable()) {
            for (contour_idx, c) in e.contours.iter().enumerate() {
                for (node_idx, n) in c.nodes.iter().enumerate() {
                    if picked.is_empty() || picked.contains(&NodeRef { elem_idx, contour_idx, node_idx }) {
                        let p = n.pt;
                        b = Some(b.map_or((p.x, p.y, p.x, p.y), |b| (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y))));
                    }
                }
            }
        }
        b.map(|b| [b.0, b.1, b.2 - b.0, b.3 - b.1])
    }

    /// Give the selection a new X, Y, width or height (`which` 0 to 3).
    pub(super) fn set_coordinate(&mut self, which: usize, value: f32) {
        let Some(old) = self.coordinates() else { return };
        if which < 2 && self.chosen_part().is_some() {
            let by = value - old[which];
            self.nudge_part(if which == 0 { by } else { 0.0 }, if which == 1 { by } else { 0.0 });
            return;
        }
        if which > 1 && (old[which] <= 0.0 || value <= 0.0) {
            self.status_hint = "A size must be more than zero".into();
            return;
        }
        let picked = self.picked();
        self.project.push_undo();
        let Some(layer) = self.active_layer_mut() else { return };
        place(layer, &picked, |p| match which {
            0 => Pt::new(p.x + value - old[0], p.y),
            1 => Pt::new(p.x, p.y + value - old[1]),
            2 => Pt::new((old[0] + (p.x - old[0]) * value / old[2]).round(), p.y),
            _ => Pt::new(p.x, (old[1] + (p.y - old[1]) * value / old[3]).round()),
        });
        self.status_hint = format!("{} is now {:.0}", ["X", "Y", "Width", "Height"][which], value);
    }

    /// Add the rectangle or ellipse dragged from one corner to the other.
    pub(super) fn add_shape(&mut self, a: Pt, b: Pt) -> bool {
        let (x0, x1) = (a.x.min(b.x).round(), a.x.max(b.x).round());
        let (y0, y1) = (a.y.min(b.y).round(), a.y.max(b.y).round());
        if x1 - x0 < 2.0 || y1 - y0 < 2.0 {
            return false;
        }
        let path = if self.tool == ActiveTool::Rectangle {
            format!("M {x0} {y0} L {x1} {y0} L {x1} {y1} L {x0} {y1} Z")
        } else {
            let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            // Length of a handle that makes a quarter circle.
            let (hx, hy) = (((x1 - x0) * 0.2761).round(), ((y1 - y0) * 0.2761).round());
            format!(
                "M {cx} {y0} C {} {y0} {x1} {} {x1} {cy} C {x1} {} {} {y1} {cx} {y1} C {} {y1} {x0} {} {x0} {cy} C {x0} {} {} {y0} {cx} {y0} Z",
                cx + hx, cy - hy, cy + hy, cx + hx, cx - hx, cy + hy, cy - hy, cx - hx,
            )
        };
        let Ok(mut shapes) = crate::contour_ops::parse_path(&path) else { return false };
        self.project.push_undo();
        let Some(layer) = self.active_layer_mut() else {
            self.project.undo_stack.pop();
            return false;
        };
        // Run the way the glyph's first contour runs.
        let clockwise = layer.elements.iter().flat_map(|e| &e.contours).next().is_some_and(|c| area(c) < 0.0);
        for c in shapes.iter_mut().filter(|c| (area(c) < 0.0) != clockwise) {
            c.nodes.reverse();
        }
        let ei = layer.drawing_element();
        layer.elements[ei].contours.extend(shapes);
        self.status_hint = format!("Added {:.0} x {:.0}", x1 - x0, y1 - y0);
        true
    }

    /// X and Y of the picked anchor or component, for its card.
    pub(super) fn build_part_place(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, th: StudioTheme) {
        let values = self.coordinates();
        for i in 0..2 {
            let f = Rect::new(x + i as f32 * (w / 2.0 + 3.0), y, w / 2.0 - 3.0, 26.0);
            self.coordinate_field(scene, root, f, i, ["X", "Y"][i], values, th);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn coordinate_field(&mut self, scene: &mut Scene, root: ElementId, f: Rect, i: usize, name: &str, values: Option<[f32; 4]>, th: StudioTheme) {
        let typing = self.shell.coord.as_ref().filter(|c| c.0 == i).map(|c| self.field_view(&c.1, 7));
        let id = scene.insert(Some(root), f, Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: Some(if typing.is_some() { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(TAG_COORD + i as u32), true);
        self.text(scene, root, Rect::new(f.x + 6.0, f.y, 12.0, f.h), name, 9.5, th.text_muted, TextAlign::Left);
        let shown = typing.unwrap_or_else(|| values.map_or("–".to_string(), |v| format!("{:.0}", v[i])));
        self.text(scene, root, Rect::new(f.x + 16.0, f.y, f.w - 20.0, f.h), &shown, 11.5, th.text_primary, TextAlign::Center);
    }

    /// Four fields; a click on one types a new value.
    pub(super) fn build_coordinates(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 16.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        let title = if self.picked().is_empty() { "COORDINATES  ·  GLYPH" } else { "COORDINATES  ·  SELECTION" };
        self.button(scene, root, Rect::new(r.x + r.w - 76.0, r.y + 5.0, 64.0, 20.0), super::shapes_view::TAG_SHAPES, "Shapes", th.accent, th);
        self.text(scene, root, Rect::new(r.x + 12.0, r.y + 8.0, r.w - 24.0, 16.0), title, 10.5, th.text_muted, TextAlign::Left);
        let values = self.coordinates();
        let fw = (r.w - 24.0 - 3.0 * 6.0) / 4.0;
        for (i, name) in ["X", "Y", "W", "H"].into_iter().enumerate() {
            let f = Rect::new(r.x + 12.0 + i as f32 * (fw + 6.0), r.y + 28.0, fw, 28.0);
            self.coordinate_field(scene, root, f, i, name, values, th);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_coordinates_and_nudges() {
        let mut a = GlyphForgeApp::new();
        let contours = |a: &GlyphForgeApp| a.project.glyphs["A"].layers["Regular"].all_contours().len();
        let before = contours(&a);
        a.tool = ActiveTool::Ellipse;
        assert!(a.add_shape(Pt::new(100.0, 100.0), Pt::new(300.0, 200.0)));
        assert_eq!(contours(&a), before + 1);
        let added = a.project.glyphs["A"].layers["Regular"].all_contours().len() - 1;
        let mine = |a: &GlyphForgeApp| a.project.glyphs["A"].layers["Regular"].all_contours()[added].clone();
        a.selected_nodes = (0..mine(&a).nodes.len()).map(|node_idx| NodeRef { elem_idx: 0, contour_idx: added, node_idx }).collect();
        assert_eq!(a.coordinates(), Some([100.0, 100.0, 200.0, 100.0]));
        a.set_coordinate(2, 400.0);
        a.set_coordinate(1, 0.0);
        assert_eq!(a.coordinates(), Some([100.0, 0.0, 400.0, 100.0]));
        // One on-curve point takes its two handles along.
        let at = mine(&a).nodes.iter().position(|n| n.is_on_curve()).unwrap();
        let old = mine(&a);
        (a.selected_nodes, a.selected_node) = (Vec::new(), Some(NodeRef { elem_idx: 0, contour_idx: added, node_idx: at }));
        assert!(a.nudge_picked(10.0, 0.0));
        assert_eq!(mine(&a).nodes.iter().zip(&old.nodes).filter(|(n, o)| n.pt != o.pt).count(), 3);
    }
}
