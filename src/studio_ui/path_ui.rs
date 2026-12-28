//! Drawing by hand on the canvas: dragging points, handles and segments, adding points.

use super::*;
use crate::path_edit as edit;

/// How near a segment a press counts as on it, in pixels.
const REACH: f32 = 6.0;

#[derive(Default)]
pub struct PathUi {
    /// The segment being dragged.
    pub(super) segment: Option<SegmentDrag>,
    /// The press did all there was to do: moving the mouse now does nothing.
    pub(super) used: bool,
    /// The dragged point has moved.
    pub(super) moved: bool,
    /// A picked point pressed with Shift, to take out if it is not dragged.
    pub(super) unpick: Option<NodeRef>,
    /// Where the drag last asked the dragged point to be.
    pub(super) asked: Option<Pt>,
    /// What could be redone before a press that may turn out to change nothing.
    redo: Vec<crate::model::Snapshot>,
}

impl PathUi {
    pub(super) fn holds(&self) -> bool {
        self.used || self.segment.is_some()
    }
}

pub(super) struct SegmentDrag {
    contour: usize,
    segment: usize,
    t: f32,
    /// Where it was pressed and how far it has moved since.
    from: Pt,
    moved: Pt,
    /// The press made a curve of a line, which stays an edit of its own.
    bent: bool,
}

impl GlyphForgeApp {
    fn layer_now(&self) -> Option<&GlyphLayer> {
        self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master))
    }

    /// The nodes of contour number `contour`, as `flat` counts.
    fn refs(&self, contour: usize, nodes: impl IntoIterator<Item = usize>) -> Vec<NodeRef> {
        let Some(l) = self.layer_now() else { return Vec::new() };
        let mut left = contour;
        for (elem_idx, e) in l.elements.iter().enumerate().filter(|(_, e)| e.visible) {
            if left < e.contours.len() {
                if e.locked {
                    return Vec::new();
                }
                return nodes.into_iter().map(|node_idx| NodeRef { elem_idx, contour_idx: left, node_idx }).collect();
            }
            left -= e.contours.len();
        }
        Vec::new()
    }

    fn pick(&mut self, refs: Vec<NodeRef>) {
        self.selected_node = refs.first().copied();
        self.selected_nodes = refs;
    }

    /// The segment under a place on screen.
    pub(super) fn segment_at(&self, x: f32, y: f32) -> Option<(usize, usize, f32)> {
        let t = &self.last_canvas_transform;
        let (ci, si, at, d) = edit::nearest(self.layer_now()?, t.to_font(x, y))?;
        (d * t.scale.abs() <= REACH).then_some((ci, si, at))
    }

    /// An undo step for a press that may turn out to change nothing.
    pub(super) fn hold_undo(&mut self) {
        self.path.redo = std::mem::take(&mut self.project.redo_stack);
        self.project.push_undo();
    }

    /// Nothing changed: take the step back, and keep what could be redone.
    pub(super) fn drop_undo(&mut self) {
        self.project.undo_stack.pop();
        self.project.redo_stack = std::mem::take(&mut self.path.redo);
    }

    /// Change the structure of the glyph in every drawing that matches, as one undo step.
    pub(super) fn reshape(&mut self, f: impl Fn(&mut GlyphLayer) -> Result<(), String>) -> Option<String> {
        self.hold_undo();
        let key = self.active_master.clone();
        let done = self.project.glyphs.get_mut(&self.active_glyph).ok_or_else(|| "no glyph".to_string()).and_then(|g| {
            let skipped = edit::on_drawings(g, &key, f)?;
            Ok(edit::skipped_note(g, &skipped))
        });
        done.map_err(|e| {
            self.drop_undo();
            self.status_hint = e;
        })
        .ok()
    }

    /// A new point on a segment, in every master that matches.
    fn add_point(&mut self, contour: usize, segment: usize, t: f32) -> bool {
        if let Some(Err(e)) = self.layer_now().map(|l| edit::contour_mut(&mut l.clone(), contour).map(|_| ())) {
            self.status_hint = e;
            return false;
        }
        let at = std::cell::Cell::new(None);
        let key = self.active_master.clone();
        let Some(note) = self.reshape(|l| {
            let p = crate::variations::insert_point(l, contour, segment, t)?;
            // The first call is for the drawing on screen.
            at.set(at.get().or(Some(p)));
            Ok(())
        }) else {
            return false;
        };
        let p = at.get().unwrap_or(Pt::new(0.0, 0.0));
        let found = self.layer_now().and_then(|l| edit::contour(l, contour)).and_then(|c| c.nodes.iter().position(|n| n.is_on_curve() && n.pt == p));
        let refs = self.refs(contour, found);
        self.pick(refs);
        self.status_hint = format!("Point added at ({:.0}, {:.0}) in {}{}", p.x, p.y, key, note);
        true
    }

    /// A press on a segment: the Contour tool takes hold of it (Ctrl adds a point, Alt bends a
    /// straight line), the pens add a point when they are not drawing.
    pub(super) fn press_segment(&mut self, x: f32, y: f32) -> bool {
        let pen = matches!(self.tool, ActiveTool::PenPreview | ActiveTool::Rapid) && self.pen_active_contour.is_none();
        if !pen && self.tool != ActiveTool::Contour {
            return false;
        }
        let Some((contour, segment, t)) = self.segment_at(x, y) else { return false };
        if pen || self.ctrl_held {
            self.path.used = true;
            self.add_point(contour, segment, t);
            return true;
        }
        let Some(found) = self.layer_now().and_then(|l| edit::contour(l, contour)).and_then(|c| edit::segments(c).into_iter().nth(segment)) else { return false };
        if self.layer_now().is_some_and(|l| edit::contour_mut(&mut l.clone(), contour).is_err()) {
            self.status_hint = format!("Contour {} belongs to a locked shape", contour);
            self.path.used = true;
            return true;
        }
        let bent = self.alt_held && found.off.is_empty();
        if bent {
            if self.reshape(|l| edit::curve_segment(l, contour, segment)).is_none() {
                return true;
            }
        } else {
            self.hold_undo();
        }
        let from = self.snap_pt(self.last_canvas_transform.to_font(x, y));
        self.path.segment = Some(SegmentDrag { contour, segment, t, from, moved: Pt::new(0.0, 0.0), bent });
        true
    }

    pub(super) fn drag_segment(&mut self, x: f32, y: f32) -> bool {
        let at = self.snap_pt(self.last_canvas_transform.to_font(x, y));
        let shift = self.shift_held;
        let Some(d) = self.path.segment.as_mut() else { return self.path.used };
        let mut total = at.sub(d.from);
        if shift && total.x.abs() >= total.y.abs() {
            total.y = 0.0;
        } else if shift {
            total.x = 0.0;
        }
        let (contour, segment, t, by) = (d.contour, d.segment, d.t, total.sub(d.moved));
        d.moved = total;
        let Some(layer) = self.active_layer_mut() else { return false };
        let done = edit::contour_mut(layer, contour).and_then(|c| edit::drag_segment(c, segment, t, by));
        self.status_hint = done.map_or_else(|e| e, |()| format!("Segment moved by ({:.0}, {:.0})", total.x, total.y));
        true
    }

    /// The mouse comes up. A segment that was only clicked is selected.
    pub(super) fn drop_segment(&mut self) -> bool {
        if std::mem::take(&mut self.path.used) {
            return true;
        }
        let Some(d) = self.path.segment.take() else { return false };
        if d.moved == Pt::new(0.0, 0.0) {
            // Nothing moved: unless a line was bent into a curve, there is nothing to undo.
            if !d.bent {
                self.drop_undo();
            }
            let Some(s) = self.layer_now().and_then(|l| edit::contour(l, d.contour)).and_then(|c| edit::segments(c).into_iter().nth(d.segment)) else { return true };
            let mut refs = self.refs(d.contour, [s.from].into_iter().chain(s.off).chain([s.to]));
            if self.shift_held {
                let new: Vec<NodeRef> = refs.into_iter().filter(|r| !self.selected_nodes.contains(r)).collect();
                refs = self.selected_nodes.iter().copied().chain(new).collect();
            }
            self.pick(refs);
            self.status_hint = format!("Segment {} of contour {}: drag to reshape, Ctrl+click to add a point", d.segment, d.contour);
        }
        true
    }

    /// Ctrl+U: turn the straight segment after the selected node into a cubic curve, in every
    /// master that matches.
    pub fn line_to_curve(&mut self) -> bool {
        let Some(n) = self.selected_node else { return false };
        let contour = self.flat(n);
        let layer = self.layer_now();
        let Some(segment) = layer.and_then(|l| edit::contour(l, contour)).and_then(|c| edit::segments(c).iter().position(|s| s.from == n.node_idx && s.off.is_empty())) else { return false };
        let Some(note) = self.reshape(|l| edit::curve_segment(l, contour, segment)) else { return false };
        self.selected_nodes.clear();
        self.status_hint = format!("Segment converted to a curve: drag its handles{}", note);
        true
    }

    pub fn delete_selected_node(&mut self) -> bool {
        let before = self.project.glyphs.get(&self.active_glyph).cloned();
        let done = self.delete_nodes();
        if let (true, Some(a), Some(b)) = (done, before, self.project.glyphs.get(&self.active_glyph)) {
            self.status_hint.push_str(&edit::broken_note(&a, b, &self.active_master));
        }
        done
    }
    /// The number of a contour among those of the shapes that show, as the path edits count.
    fn flat(&self, r: NodeRef) -> usize {
        let layer = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master));
        layer.map_or(0, |l| l.elements.iter().take(r.elem_idx).filter(|e| e.visible).map(|e| e.contours.len()).sum()) + r.contour_idx
    }

    /// The dragged node goes to `pt`, the other picked ones with it. A handle of a smooth point
    /// turns its partner, unless Alt is down: then the point becomes a corner.
    pub(super) fn drag_node(&mut self, nref: NodeRef, pt: Pt) -> bool {
        let unpair = self.alt_held;
        let asked = self.path.asked.replace(pt);
        let mut picked = self.selected_nodes.clone();
        if !picked.contains(&nref) {
            picked = vec![nref];
        }
        let Some(layer) = self.active_layer_mut() else { return false };
        let Some(c) = layer.elements.get_mut(nref.elem_idx).and_then(|e| e.contours.get_mut(nref.contour_idx)) else { return false };
        let Some(node) = c.nodes.get(nref.node_idx) else { return false };
        // The others follow the pointer, not the dragged point: a handle held to a line stays
        // behind the pointer, and adding that up would carry them away.
        let (delta, handle) = (pt.sub(asked.unwrap_or(node.pt)), !node.is_on_curve());
        let mut cornered = Vec::new();
        if handle && picked.len() == 1 {
            let kinds: Vec<NodeKind> = c.nodes.iter().map(|n| n.kind).collect();
            edit::move_handle(c, nref.node_idx, pt, unpair);
            cornered = (0..c.nodes.len()).filter(|&i| c.nodes[i].kind != kinds[i]).collect();
        } else {
            for (elem_idx, e) in layer.elements.iter_mut().enumerate() {
                for (contour_idx, c) in e.contours.iter_mut().enumerate() {
                    let own: Vec<usize> = picked.iter().filter(|r| r.elem_idx == elem_idx && r.contour_idx == contour_idx).map(|r| r.node_idx).collect();
                    if !own.is_empty() {
                        edit::move_nodes(c, &own, delta);
                    }
                }
            }
        }
        if !cornered.is_empty() {
            self.corner_elsewhere(self.flat(nref), &cornered);
        }
        self.path.moved |= delta != Pt::new(0.0, 0.0);
        let at = self.node_at(nref).unwrap_or(pt);
        (self.selected_node, self.dragging_node) = (Some(nref), Some(nref));
        self.status_hint = format!("Node [{}:{}:{}] -> ({:.0}, {:.0})", nref.elem_idx, nref.contour_idx, nref.node_idx, at.x, at.y);
        true
    }

    /// The same points become corners in the drawings that match this one.
    fn corner_elsewhere(&mut self, contour: usize, nodes: &[usize]) {
        let Some(g) = self.project.glyphs.get_mut(&self.active_glyph) else { return };
        let Some(base) = g.layers.get(&self.active_master).cloned() else { return };
        for (_, l) in g.layers.iter_mut().filter(|(n, l)| **n != self.active_master && crate::variations::can_interpolate(&base, l)) {
            if let Ok(c) = edit::contour_mut(l, contour) {
                nodes.iter().for_each(|&i| c.nodes[i].kind = NodeKind::Corner);
            }
        }
    }

    /// Enter on a selected on-curve node: corner <-> smooth, in every drawing that matches.
    pub fn toggle_node_type(&mut self) -> bool {
        let Some(n) = self.selected_node else { return false };
        let contour = self.flat(n);
        let layer = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master));
        let Some(node) = layer.and_then(|l| edit::contour(l, contour)).and_then(|c| c.nodes.get(n.node_idx)).filter(|x| x.is_on_curve()) else { return false };
        let smooth = node.kind == NodeKind::Corner;
        self.project.push_undo();
        let key = self.active_master.clone();
        let Some(g) = self.project.glyphs.get_mut(&self.active_glyph) else { return false };
        match edit::on_drawings(g, &key, |l| edit::set_smooth(edit::contour_mut(l, contour)?, n.node_idx, smooth)) {
            Ok(skipped) => {
                self.status_hint = format!("Node set to {}{}", if smooth { "smooth" } else { "corner" }, edit::skipped_note(g, &skipped));
                true
            }
            Err(e) => {
                self.project.undo_stack.pop();
                self.status_hint = e;
                false
            }
        }
    }
}

#[cfg(test)]
pub(in crate::studio_ui) mod tests {
    use super::*;
    use crate::path_commands::tests::{font, nodes};

    pub(in crate::studio_ui) fn app() -> GlyphForgeApp {
        let mut a = GlyphForgeApp::new();
        a.project = font();
        (a.active_glyph, a.active_master, a.snapping_enabled) = ("a".into(), "Regular".into(), false);
        a.tool = ActiveTool::Contour;
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        a
    }

    pub(in crate::studio_ui) fn drag(a: &mut GlyphForgeApp, tag: WidgetTag, from: Pt, to: Pt) {
        a.pointer = a.last_canvas_transform.to_screen(from);
        a.handle_action(InputAction::Press { tag });
        let s = a.last_canvas_transform.to_screen(to);
        a.pointer = s;
        a.handle_drag(tag, s.0, s.1);
        a.handle_action(InputAction::Click { tag });
    }

    fn near(p: Pt, x: f32, y: f32) -> bool {
        p.dist(Pt::new(x, y)) < 0.5
    }

    fn press(a: &mut GlyphForgeApp, at: Pt, to: Option<Pt>) {
        let cv = WidgetTag(TAG_CANVAS_SURFACE);
        drag(a, cv, at, to.unwrap_or(at));
    }

    #[test]
    fn segments_are_dragged_and_points_added_to_every_master() {
        let mut a = app();
        let shape = nodes(&a.project, "Regular");
        let first = edit::segments(&a.project.glyphs["a"].layers["Regular"].all_contours()[0])[0].clone();
        let mid = edit::point_on(a.project.glyphs["a"].layers["Regular"].all_contours()[0], &first, 0.5);
        // A click selects the segment and leaves nothing to undo.
        press(&mut a, mid, None);
        assert_eq!((a.selected_nodes.len(), a.project.undo_stack.len()), (4, 0), "{}", a.status_hint);
        press(&mut a, mid, Some(Pt::new(mid.x - 30.0, mid.y + 20.0)));
        let c = a.project.glyphs["a"].layers["Regular"].all_contours()[0].clone();
        assert!(edit::point_on(&c, &first, 0.5).dist(Pt::new(mid.x - 30.0, mid.y + 20.0)) < 2.0);
        assert!(c.nodes[0].pt == shape[0].pt && c.nodes[3].pt == shape[3].pt && c.nodes[1].pt != shape[1].pt);
        assert!(a.project.undo() && nodes(&a.project, "Regular") == shape);
        // Ctrl+click, or a click with the pen, adds a point in both masters.
        for tool in [ActiveTool::Contour, ActiveTool::PenPreview] {
            let mut a = app();
            (a.tool, a.ctrl_held) = (tool, tool == ActiveTool::Contour);
            press(&mut a, mid, None);
            let (r, b) = (nodes(&a.project, "Regular"), nodes(&a.project, "Black"));
            assert_eq!((r.len(), b.len()), (10, 10), "{}", a.status_hint);
            assert!(a.selected_node.is_some_and(|n| r[n.node_idx].pt.dist(mid) < 1.0));
        }
    }

    #[test]
    fn alt_bends_a_straight_line() {
        let mut a = app();
        for l in a.project.glyphs.get_mut("a").unwrap().layers.values_mut() {
            l.elements[0].contours = vec![Contour::rect(0.0, 0.0, 200.0, 200.0)];
        }
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        a.alt_held = true;
        press(&mut a, Pt::new(0.0, 100.0), Some(Pt::new(-40.0, 100.0)));
        let c = a.project.glyphs["a"].layers["Regular"].all_contours()[0].clone();
        assert_eq!((c.nodes.len(), nodes(&a.project, "Black").len()), (6, 6), "{}", a.status_hint);
        assert!((edit::point_on(&c, &edit::segments(&c)[0], 0.5).x + 40.0).abs() < 1.0);
    }

    #[test]
    fn a_dragged_handle_keeps_the_point_smooth() {
        let mut a = app();
        let tag = encode_node_tag(NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 2 });
        drag(&mut a, tag, Pt::new(100.0, 200.0), Pt::new(200.0, 100.0));
        let n = nodes(&a.project, "Regular");
        assert!(near(n[4].pt, 200.0, 300.0), "{:?}", n[4].pt);
        // Alt breaks the pair, and the point is a corner in every master.
        let mut a = app();
        a.alt_held = true;
        drag(&mut a, tag, Pt::new(100.0, 200.0), Pt::new(200.0, 100.0));
        let n = nodes(&a.project, "Regular");
        assert!(near(n[4].pt, 300.0, 200.0) && n[3].kind == NodeKind::Corner && nodes(&a.project, "Black")[3].kind == NodeKind::Corner);
        assert!(a.project.undo() && nodes(&a.project, "Black")[3].kind == NodeKind::Smooth);
    }
}
