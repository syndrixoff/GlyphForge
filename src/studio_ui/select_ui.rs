//! What is selected on the canvas and what is done with it: shift to add, double click for a
//! contour, the box that scales and turns, lining up, and the ends and start points of paths.

use super::*;
use crate::path_edit as edit;
use crate::path_ops as ops;

/// The eight squares of the box, row by row from the bottom left, then the knob that turns.
pub const TAG_BOX: u32 = 500;
/// Where the squares sit, in parts of the box.
const SPOTS: [(f32, f32); 8] = [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)];
/// How far the box stands off the points, in pixels.
const PAD: f32 = 12.0;
/// How near a dragged end must come to another to join it, in pixels.
const JOIN: f32 = 8.0;

/// A drag of the box.
pub(super) struct Turn {
    handle: usize,
    /// The drawing and the pointer when it began.
    base: GlyphLayer,
    picked: Vec<(usize, usize)>,
    bounds: (f32, f32, f32, f32),
    from: Pt,
    changed: bool,
}

/// The point at an end of a contour, if this is one.
fn end_at(l: &GlyphLayer, n: usize, node: usize) -> Option<Pt> {
    ops::is_end(l, n, node).then(|| edit::contour(l, n).map(|c| c.nodes[node].pt)).flatten()
}

impl GlyphForgeApp {
    fn drawn(&self) -> Option<&GlyphLayer> {
        self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master))
    }

    fn number_of(&self, r: NodeRef) -> usize {
        self.drawn().map_or(0, |l| ops::number_of(l, r.elem_idx, r.contour_idx))
    }

    /// The picked points as contour and node.
    pub(super) fn picks(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = self.selected_nodes.iter().map(|&r| (self.number_of(r), r.node_idx)).collect();
        if let Some(r) = self.selected_node.filter(|r| !self.selected_nodes.contains(r)) {
            out.push((self.number_of(r), r.node_idx));
        }
        out.sort_unstable();
        out
    }

    /// The picks that are still there after the glyph changed under them.
    fn there(&self, picks: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
        let Some(l) = self.drawn() else { return Vec::new() };
        picks.into_iter().filter(|&(n, i)| edit::contour(l, n).is_some_and(|c| i < c.nodes.len())).collect()
    }

    pub(super) fn forget_selection(&mut self) {
        (self.selected_node, self.dragging_node, self.pen_active_contour) = (None, None, None);
        self.selected_nodes.clear();
    }

    fn pen_tool(&self) -> bool {
        matches!(self.tool, ActiveTool::PenPreview | ActiveTool::Rapid)
    }

    /// A press on the canvas, saying when the pen left the masters unlike each other.
    pub fn handle_canvas_press(&mut self, x: f32, y: f32) -> bool {
        let before = self.pen_tool().then(|| self.project.glyphs.get(&self.active_glyph).cloned()).flatten();
        let done = self.press_canvas(x, y);
        if let (Some(a), Some(b)) = (before, self.project.glyphs.get(&self.active_glyph)) {
            self.status_hint.push_str(&edit::broken_note(&a, b, &self.active_master));
        }
        done
    }

    /// The pen pressed on an end of an open path: go on from there, join to it, or close.
    fn pen_on_end(&mut self, r: NodeRef) -> bool {
        let n = self.number_of(r);
        let Some(at) = self.drawn().and_then(|l| end_at(l, n, r.node_idx)) else { return false };
        let Some(c) = self.drawn().and_then(|l| edit::contour(l, n)) else { return false };
        let (len, on) = (c.nodes.len(), c.nodes.iter().filter(|p| p.is_on_curve()).count());
        match self.pen_active_contour {
            None => {
                // The pen adds at the end of the list: turn the path round to go on from its start.
                if r.node_idx == 0 && len > 1 && self.reshape(|l| ops::set_start(l, n, len - 1)).is_none() {
                    return true;
                }
                (self.pen_active_contour, self.pen_out, self.pen_first_in, self.pen_press) = (Some((r.elem_idx, r.contour_idx)), None, None, None);
                self.selected_node = Some(NodeRef { node_idx: len - 1, ..r });
                self.selected_nodes = self.selected_node.into_iter().collect();
                self.status_hint = format!("Pen: going on from ({:.0}, {:.0})", at.x, at.y);
            }
            Some((ei, ci)) => {
                let drawing = self.drawn().map_or(0, |l| ops::number_of(l, ei, ci));
                let last = self.drawn().and_then(|l| edit::contour(l, drawing)).map_or(0, |c| c.nodes.len().saturating_sub(1));
                // Its own last point, or a path too short to make a shape.
                if drawing == n && (r.node_idx != 0 || on < 3) {
                    return true;
                }
                // With a curve being drawn the pen closes; without one the path closes in
                // every master that matches.
                if drawing == n && (self.pen_out.is_some() || self.pen_first_in.is_some()) {
                    let (x, y) = self.last_canvas_transform.to_screen(at);
                    self.handle_canvas_press(x, y);
                } else if let Some(note) = self.reshape(|l| ops::join(l, (drawing, last), (n, r.node_idx), false)) {
                    self.forget_selection();
                    self.status_hint = format!("Pen: {}{}", if drawing == n { "closed contour" } else { "joined" }, note);
                }
            }
        }
        true
    }

    /// A press on a point. Shift adds to the selection, or takes from it when nothing is dragged.
    pub(super) fn press_node(&mut self, r: NodeRef) {
        if self.pen_tool() && self.pen_on_end(r) {
            self.path.used = true;
            return;
        }
        self.hold_undo();
        self.path.asked = None;
        let had = self.selected_nodes.contains(&r);
        if !had && self.shift_held {
            self.selected_nodes.push(r);
        } else if !had {
            self.selected_nodes = vec![r];
        }
        self.path.unpick = (had && self.shift_held).then_some(r);
        self.path.moved = false;
        self.selected_node = Some(r);
        self.dragging_node = Some(r);
        self.drag_from = self.node_at(r);
        self.start_suggest(r);
        self.status_hint = format!("Dragging node [{}:{}:{}] (Snap: {})", r.elem_idx, r.contour_idx, r.node_idx, if self.snapping_enabled { "10u" } else { "OFF" });
    }

    /// The point is let go: an end dropped on another joins it.
    pub(super) fn release_node(&mut self) {
        let Some(r) = self.dragging_node.take() else { return };
        if !std::mem::take(&mut self.path.moved) {
            // Nothing moved, so there is nothing to undo.
            self.drop_undo();
            if let Some(off) = self.path.unpick.take() {
                self.selected_nodes.retain(|&x| x != off);
                self.selected_node = self.selected_nodes.first().copied();
            }
            return;
        }
        (self.path.unpick, self.path.asked) = (None, None);
        // Only a point dragged on its own joins: a group being moved may pass over an end.
        if self.selected_nodes.len() > 1 {
            return;
        }
        let n = self.number_of(r);
        let Some(at) = self.drawn().and_then(|l| end_at(l, n, r.node_idx)) else { return };
        let near = JOIN / self.last_canvas_transform.scale.abs().max(1e-5);
        let other = self.drawn().and_then(|l| {
            let ends = l.all_contours().into_iter().enumerate().flat_map(|(k, c)| [(k, 0), (k, c.nodes.len().saturating_sub(1))]);
            ends.filter(|&e| e != (n, r.node_idx) && (e.0 != n || l.all_contours()[n].nodes.len() > 2))
                .filter_map(|e| end_at(l, e.0, e.1).map(|p| (e, p, p.dist(at))))
                .filter(|x| x.2 <= near)
                .min_by(|a, b| a.2.total_cmp(&b.2))
        });
        let Some((to, p, _)) = other else { return };
        // The dragged end goes onto the other in every drawing that matches, as one point.
        let from = (n, r.node_idx);
        if let Some(c) = self.active_layer_mut().and_then(|l| edit::contour_mut(l, n).ok()) {
            edit::move_nodes(c, &[r.node_idx], p.sub(at));
        }
        let key = self.active_master.clone();
        let Some(g) = self.project.glyphs.get_mut(&self.active_glyph) else { return };
        match edit::on_drawings(g, &key, |l| ops::join(l, from, to, true)) {
            Ok(skipped) => {
                self.status_hint = format!("Ends joined{}", edit::skipped_note(g, &skipped));
                self.forget_selection();
            }
            Err(e) => self.status_hint = e,
        }
    }

    /// Pick every point of a contour; Shift adds them.
    fn pick_contour(&mut self, n: usize) {
        let Some(l) = self.drawn() else { return };
        let Ok((elem_idx, contour_idx)) = ops::locate(l, n) else { return };
        let all: Vec<NodeRef> = (0..l.elements[elem_idx].contours[contour_idx].nodes.len()).map(|node_idx| NodeRef { elem_idx, contour_idx, node_idx }).collect();
        if !self.shift_held {
            self.selected_nodes.clear();
        }
        self.selected_node = all.first().copied();
        let new: Vec<NodeRef> = all.into_iter().filter(|r| !self.selected_nodes.contains(r)).collect();
        self.selected_nodes.extend(new);
        self.status_hint = format!("Contour {} selected", n);
    }

    pub(super) fn double_click(&mut self, tag: WidgetTag) {
        if self.tool != ActiveTool::Contour {
            return;
        }
        if let Some(r) = decode_node_tag(tag) {
            self.pick_contour(self.number_of(r));
        } else if tag.0 == TAG_CANVAS_SURFACE {
            if let Some((n, _, _)) = self.segment_at(self.pointer.0, self.pointer.1) {
                self.pick_contour(n);
            }
        }
    }

    /// The box round two or more picked points, in font units.
    fn box_bounds(&self) -> Option<(f32, f32, f32, f32)> {
        if self.tool != ActiveTool::Contour || self.selected_nodes.len() < 2 || self.dragging_node.is_some() {
            return None;
        }
        ops::bounds(self.drawn()?, &self.there(self.picks())).filter(|b| b.2 - b.0 > 0.5 || b.3 - b.1 > 0.5)
    }

    pub(super) fn draw_box(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let Some(b) = self.turn.as_ref().and_then(|t| ops::bounds(self.drawn()?, &t.picked)).or_else(|| self.box_bounds()) else { return };
        let t = &self.last_canvas_transform;
        let ((left, bottom), (right, top)) = (t.to_screen(Pt::new(b.0, b.1)), t.to_screen(Pt::new(b.2, b.3)));
        let (x0, x1, y0, y1) = (left - PAD, right + PAD, top - PAD, bottom + PAD);
        let color = th.accent.mul_alpha(0.7);
        for (a, c) in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))] {
            self.line(scene, root, a.0, a.1, c.0, c.1, color, 1.0);
        }
        let knob = (x0 + (x1 - x0) / 2.0, y0 - 22.0);
        self.line(scene, root, knob.0, y0, knob.0, knob.1, color, 1.0);
        let flat = |v: f32| v < 0.5;
        for (i, (u, v)) in SPOTS.into_iter().enumerate() {
            // A box without width or height has no squares that would divide by it.
            if (flat(b.2 - b.0) && u != 0.5) || (flat(b.3 - b.1) && v != 0.5) {
                continue;
            }
            let (x, y) = (x0 + (x1 - x0) * u, y1 - (y1 - y0) * v);
            let id = scene.insert(Some(root), Rect::new(x - 6.0, y - 6.0, 12.0, 12.0), Primitive::Rect { fill: th.surface_bg, radius: 3.5, border_color: Some(th.accent), border_width: 1.5 });
            scene.set_interactive(id, WidgetTag(TAG_BOX + i as u32), true);
        }
        let id = scene.insert(Some(root), Rect::new(knob.0 - 7.0, knob.1 - 7.0, 14.0, 14.0), Primitive::Circle { cx: 7.0, cy: 7.0, radius: 6.0, fill: th.surface_bg, stroke: Some((th.accent, 1.5)) });
        scene.set_interactive(id, WidgetTag(TAG_BOX + 8), true);
    }

    /// Where each path starts and which way it runs.
    pub(super) fn draw_starts(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        if matches!(self.tool, ActiveTool::Hints | ActiveTool::Colour | ActiveTool::Sketch | ActiveTool::Instructions) || (self.quick_preview_on_drag && self.dragging_node.is_some()) {
            return;
        }
        let Some(l) = self.drawn() else { return };
        let t = &self.last_canvas_transform;
        for c in l.all_contours().into_iter().filter(|c| c.nodes.len() > 1) {
            let a = t.to_screen(c.nodes[0].pt);
            let Some(b) = c.nodes[1..].iter().map(|n| t.to_screen(n.pt)).find(|b| (b.0 - a.0).hypot(b.1 - a.1) > 1.0) else { continue };
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            let (dx, dy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
            // An arrow head beside the first point, outside its dot.
            let tip = (a.0 + dx * 20.0, a.1 + dy * 20.0);
            for side in [1.0, -1.0] {
                let back = (tip.0 - dx * 9.0 - dy * 5.0 * side, tip.1 - dy * 9.0 + dx * 5.0 * side);
                self.line(scene, root, tip.0, tip.1, back.0, back.1, th.accent, 2.0);
            }
        }
    }

    pub(super) fn press_box(&mut self, tag: u32) {
        if !(TAG_BOX..=TAG_BOX + 8).contains(&tag) {
            return;
        }
        let (Some(bounds), Some(base)) = (self.box_bounds(), self.drawn().cloned()) else { return };
        let from = self.last_canvas_transform.to_font(self.pointer.0, self.pointer.1);
        let picked = self.there(self.picks());
        self.hold_undo();
        self.turn = Some(Turn { handle: (tag - TAG_BOX) as usize, base, picked, bounds, from, changed: false });
    }

    /// Scale or turn from the drawing as it was. Shift keeps the shape, or turns in steps of 15
    /// degrees; Alt scales about the middle.
    pub(super) fn drag_box(&mut self, x: f32, y: f32) -> bool {
        let at = self.last_canvas_transform.to_font(x, y);
        let (shift, alt) = (self.shift_held, self.alt_held);
        let Some(t) = &self.turn else { return false };
        let (x0, y0, x1, y1) = t.bounds;
        let middle = Pt::new((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (mut about, mut sx, mut sy, mut degrees) = (middle, 1.0, 1.0, 0.0);
        if t.handle == 8 {
            let angle = |p: Pt| (p.y - middle.y).atan2(p.x - middle.x).to_degrees();
            degrees = angle(at) - angle(t.from);
            if shift {
                degrees = (degrees / 15.0).round() * 15.0;
            }
        } else {
            let (u, v) = SPOTS[t.handle];
            if !alt {
                about = Pt::new(x0 + (x1 - x0) * (1.0 - u), y0 + (y1 - y0) * (1.0 - v));
            }
            // How far the square has gone, over how far it was from the fixed place.
            let factor = |part: f32, lo: f32, hi: f32, fixed: f32, moved: f32| {
                let was = lo + (hi - lo) * part - fixed;
                if part == 0.5 || was.abs() < 0.5 { 1.0 } else { (was + moved) / was }
            };
            (sx, sy) = (factor(u, x0, x1, about.x, at.x - t.from.x), factor(v, y0, y1, about.y, at.y - t.from.y));
            if shift {
                let both = match (u == 0.5, v == 0.5) {
                    (true, _) => sy,
                    (_, true) => sx,
                    _ if (sx - 1.0).abs() > (sy - 1.0).abs() => sx,
                    _ => sy,
                };
                (sx, sy) = (both, both);
            }
        }
        let mut layer = t.base.clone();
        let done = ops::transform(&mut layer, &t.picked, about, sx, sy, degrees);
        let changed = layer != t.base;
        let mirrored = sx * sy < 0.0;
        if let Err(e) = done {
            self.status_hint = e;
            return true;
        }
        if let Some(l) = self.active_layer_mut() {
            *l = layer;
        }
        if let Some(t) = &mut self.turn {
            t.changed = changed;
        }
        let degrees = degrees - (degrees / 360.0).round() * 360.0;
        self.status_hint = if degrees != 0.0 { format!("Turned {:.0} degrees", degrees) } else { format!("Scaled to {:.0}% x {:.0}%", sx * 100.0, sy * 100.0) };
        if mirrored && self.project.glyphs.get(&self.active_glyph).is_some_and(|g| g.layers.len() > 1) {
            self.status_hint.push_str("; mirrored in this master only: the others still face the other way");
        }
        true
    }

    pub(super) fn drop_box(&mut self) {
        let Some(t) = self.turn.take() else { return };
        if !t.changed {
            self.drop_undo();
        }
    }

    /// Break, join, start point and lining up, from the palette or a key.
    pub(super) fn path_step(&mut self, id: &str) -> bool {
        let picks = self.there(self.picks());
        let one = (picks.len() == 1).then(|| picks[0]);
        let done = match id {
            "break_path" | "set_start_point" => match one {
                None => Err("Select one point first".to_string()),
                Some((n, i)) => {
                    let start = id == "set_start_point";
                    Ok(self.reshape(|l| if start { ops::set_start(l, n, i) } else { ops::break_at(l, n, i) }).map(|note| {
                        format!("{}{}", if start { "Start point set" } else { "Path broken" }, note)
                    }))
                }
            },
            "join_ends" => {
                let l = self.drawn();
                let ends: Vec<((usize, usize), Pt)> = picks.iter().filter_map(|&(n, i)| l.and_then(|l| end_at(l, n, i)).map(|p| ((n, i), p))).collect();
                match ends.as_slice() {
                    [a, b] => {
                        let (a, b, merge) = (a.0, b.0, a.1.dist(b.1) < 1.0);
                        Ok(self.reshape(|l| ops::join(l, a, b, merge)).map(|note| format!("Ends joined{}", note)))
                    }
                    _ => Err("Select the two ends to join".into()),
                }
            }
            "align_left" | "align_center" | "align_right" | "align_top" | "align_middle" | "align_bottom" | "distribute_horizontally" | "distribute_vertically" => {
                let how = match id {
                    "distribute_horizontally" => "across",
                    "distribute_vertically" => "down",
                    other => other.trim_start_matches("align_"),
                };
                self.project.push_undo();
                let done = self.active_layer_mut().ok_or_else(|| "nothing is drawn here".to_string()).and_then(|l| ops::align(l, &picks, how));
                if done.is_err() {
                    self.project.undo_stack.pop();
                }
                done.map(|n| Some(format!("{} points: {}", n, id.replace('_', " "))))
            }
            _ => return false,
        };
        match done {
            Ok(Some(said)) => {
                if matches!(id, "break_path" | "join_ends" | "set_start_point") {
                    self.forget_selection();
                }
                self.status_hint = said;
                true
            }
            // `reshape` has said why.
            Ok(None) => false,
            Err(e) => {
                self.status_hint = e;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_ui::path_ui::tests::{app, drag};

    fn open(a: &mut GlyphForgeApp, paths: &str) {
        for l in a.project.glyphs.get_mut("a").unwrap().layers.values_mut() {
            l.elements[0].contours = crate::contour_ops::parse_path(paths).unwrap();
        }
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
    }

    fn contours(a: &GlyphForgeApp, m: &str) -> Vec<Contour> {
        a.project.glyphs["a"].layers[m].all_contours().into_iter().cloned().collect()
    }

    fn node(contour_idx: usize, node_idx: usize) -> NodeRef {
        NodeRef { elem_idx: 0, contour_idx, node_idx }
    }

    fn click(a: &mut GlyphForgeApp, r: NodeRef) {
        a.pointer = a.last_canvas_transform.to_screen(a.node_at(r).unwrap());
        let tag = encode_node_tag(r);
        a.handle_action(InputAction::Press { tag });
        a.handle_action(InputAction::Click { tag });
    }

    fn press_canvas_at(a: &mut GlyphForgeApp, p: Pt) {
        a.pointer = a.last_canvas_transform.to_screen(p);
        let tag = WidgetTag(TAG_CANVAS_SURFACE);
        a.handle_action(InputAction::Press { tag });
        a.handle_action(InputAction::Click { tag });
    }

    #[test]
    fn shift_adds_and_a_double_click_takes_the_contour() {
        let mut a = app();
        open(&mut a, "M 0 0 L 100 0 L 100 100 Z M 200 0 L 300 0 L 300 100 Z");
        click(&mut a, node(0, 0));
        a.shift_held = true;
        click(&mut a, node(1, 1));
        assert_eq!(a.selected_nodes.len(), 2);
        click(&mut a, node(0, 0));
        assert_eq!((a.selected_nodes.clone(), a.project.undo_stack.len()), (vec![node(1, 1)], 0));
        // A marquee with Shift keeps what was picked.
        drag(&mut a, WidgetTag(TAG_CANVAS_SURFACE), Pt::new(-50.0, -50.0), Pt::new(50.0, 50.0));
        assert_eq!(a.selected_nodes.len(), 2, "{:?}", a.selected_nodes);
        a.shift_held = false;
        a.handle_action(InputAction::DoubleClick { tag: encode_node_tag(node(1, 0)) });
        assert_eq!(a.selected_nodes, (0..3).map(|i| node(1, i)).collect::<Vec<_>>());
        a.pointer = a.last_canvas_transform.to_screen(Pt::new(50.0, 0.0));
        a.shift_held = true;
        a.handle_action(InputAction::DoubleClick { tag: WidgetTag(TAG_CANVAS_SURFACE) });
        assert_eq!(a.selected_nodes.len(), 6);
    }

    #[test]
    fn the_box_scales_and_turns_the_selection() {
        let mut a = app();
        open(&mut a, "M 0 0 L 100 0 L 100 100 L 0 100 Z");
        a.selected_nodes = (0..4).map(|i| node(0, i)).collect();
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        let pad = PAD / a.last_canvas_transform.scale;
        // The top right square, pulled to double the size from the bottom left.
        let from = Pt::new(100.0 + pad, 100.0 + pad);
        drag(&mut a, WidgetTag(TAG_BOX + 7), from, Pt::new(from.x + 100.0, from.y + 100.0));
        let at = |a: &GlyphForgeApp| ops::bounds(a.drawn().unwrap(), &a.picks()).unwrap();
        let b = at(&a);
        assert!(b.0 == 0.0 && b.1 == 0.0 && (b.2 - 200.0).abs() <= 1.0 && (b.3 - 200.0).abs() <= 1.0, "{b:?}");
        assert!(a.turn.is_none() && a.project.undo() && at(&a) == (0.0, 0.0, 100.0, 100.0));
        // The knob above, taken a quarter turn round with Shift.
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        a.shift_held = true;
        drag(&mut a, WidgetTag(TAG_BOX + 8), Pt::new(50.0, 200.0), Pt::new(-100.0, 52.0));
        assert_eq!(at(&a), (0.0, 0.0, 100.0, 100.0));
        assert_eq!(contours(&a, "Regular")[0].nodes[0].pt, Pt::new(100.0, 0.0));
        assert_eq!(contours(&a, "Black")[0].nodes[0].pt, Pt::new(0.0, 0.0));
    }

    #[test]
    fn the_pen_goes_on_joins_and_closes_open_paths() {
        let mut a = app();
        open(&mut a, "M 0 0 L 100 0 M 300 0 L 400 0");
        a.tool = ActiveTool::PenPreview;
        // From the start of the first path: it is turned round in both masters.
        click(&mut a, node(0, 0));
        assert_eq!(contours(&a, "Black")[0].nodes[0].pt, Pt::new(100.0, 0.0));
        press_canvas_at(&mut a, Pt::new(0.0, 200.0));
        assert_eq!(contours(&a, "Regular")[0].nodes.len(), 3, "{}", a.status_hint);
        assert!(a.status_hint.contains("Black no longer interpolates"), "{}", a.status_hint);
        // Onto an end of the other path: one path.
        click(&mut a, node(1, 0));
        let c = contours(&a, "Regular");
        assert!(c.len() == 1 && c[0].nodes.len() == 5 && !c[0].closed, "{}", a.status_hint);
        // Its own start closes it.
        click(&mut a, node(0, 4));
        click(&mut a, node(0, 0));
        assert!(contours(&a, "Regular")[0].closed, "{}", a.status_hint);
    }

    #[test]
    fn ends_are_dragged_together_and_paths_broken_and_started_from_the_palette() {
        let mut a = app();
        open(&mut a, "M 0 0 L 100 0 L 100 100 L 0 100 Z");
        a.selected_nodes = vec![node(0, 2)];
        a.selected_node = Some(node(0, 2));
        assert!(a.run_command(crate::keymap::command("set_start_point").unwrap().run));
        assert_eq!(contours(&a, "Black")[0].nodes[0].pt, Pt::new(100.0, 100.0), "{}", a.status_hint);
        a.selected_node = Some(node(0, 0));
        a.selected_nodes = vec![node(0, 0)];
        assert!(a.path_step("break_path"));
        assert!(!contours(&a, "Black")[0].closed && contours(&a, "Black")[0].nodes.len() == 5);
        assert!(!a.path_step("join_ends") && a.status_hint.contains("two ends"));
        a.selected_nodes = vec![node(0, 0), node(0, 4)];
        assert!(a.path_step("join_ends"));
        assert!(contours(&a, "Regular")[0].closed && contours(&a, "Regular")[0].nodes.len() == 4, "{}", a.status_hint);
        // Two open ends dragged onto each other become one point.
        open(&mut a, "M 0 0 L 100 0 M 200 0 L 300 0");
        drag(&mut a, encode_node_tag(node(0, 1)), Pt::new(100.0, 0.0), Pt::new(200.0, 0.0));
        for m in ["Regular", "Black"] {
            let c = contours(&a, m);
            assert!(c.len() == 1 && c[0].nodes.len() == 3, "{m}: {c:?} {}", a.status_hint);
        }
    }

    #[test]
    fn points_line_up_from_the_palette() {
        let mut a = app();
        open(&mut a, "M 0 0 L 40 90 L 100 10 Z");
        a.selected_nodes = (0..3).map(|i| node(0, i)).collect();
        assert!(a.run_command(crate::keymap::command("align_top").unwrap().run));
        assert!(contours(&a, "Regular")[0].nodes.iter().all(|n| n.pt.y == 90.0));
        assert_eq!(contours(&a, "Black")[0].nodes[0].pt.y, 0.0);
        assert!(a.run_command(crate::keymap::command("distribute_horizontally").unwrap().run));
        assert_eq!(contours(&a, "Regular")[0].nodes[1].pt.x, 50.0);
    }

    #[test]
    fn a_group_does_not_drift_or_join_while_it_is_dragged() {
        let mut a = app();
        // A smooth point from a line into a curve, and a loose open path.
        open(&mut a, "M 0 0 L 100 0 C 200 0 300 100 300 200 M 500 0 L 600 0");
        for l in a.project.glyphs.get_mut("a").unwrap().layers.values_mut() {
            l.elements[0].contours[0].nodes[1].kind = NodeKind::Smooth;
        }
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        a.selected_nodes = vec![node(0, 2), node(1, 0)];
        let tag = encode_node_tag(node(0, 2));
        a.pointer = a.last_canvas_transform.to_screen(Pt::new(200.0, 0.0));
        a.handle_action(InputAction::Press { tag });
        for _ in 0..5 {
            let s = a.last_canvas_transform.to_screen(Pt::new(200.0, 80.0));
            a.handle_drag(tag, s.0, s.1);
        }
        a.handle_action(InputAction::Cancel { tag });
        let c = contours(&a, "Regular");
        assert!(c[0].nodes[2].pt.y.abs() < 0.5 && c[1].nodes[0].pt.dist(Pt::new(500.0, 80.0)) < 1.0, "{c:?}");
        // Both ends of a group dragged over another end stay loose.
        a.selected_nodes = vec![node(1, 0), node(1, 1)];
        let from = c[1].nodes[0].pt;
        drag(&mut a, encode_node_tag(node(1, 0)), from, Pt::new(0.0, 0.0));
        assert_eq!(contours(&a, "Regular").len(), 2, "{}", a.status_hint);
    }

    #[test]
    fn a_click_that_changes_nothing_keeps_what_can_be_redone() {
        let mut a = app();
        open(&mut a, "M 0 0 L 200 0 L 200 200 Z");
        a.selected_nodes = vec![node(0, 0), node(0, 1)];
        a.selected_node = Some(node(0, 0));
        assert!(a.path_step("align_middle") || a.path_step("align_left"));
        assert!(a.project.undo());
        click(&mut a, node(0, 2));
        press_canvas_at(&mut a, Pt::new(100.0, 0.0));
        assert!(a.project.redo(), "{}", a.status_hint);
    }

    #[test]
    fn the_pen_closes_in_every_master_and_not_a_bare_line() {
        let mut a = app();
        open(&mut a, "M 0 0 L 200 0");
        a.tool = ActiveTool::PenPreview;
        click(&mut a, node(0, 1));
        click(&mut a, node(0, 0));
        assert!(!contours(&a, "Regular")[0].closed);
        open(&mut a, "M 0 0 L 200 0 L 200 200");
        a.pen_active_contour = None;
        click(&mut a, node(0, 2));
        click(&mut a, node(0, 0));
        assert!(contours(&a, "Regular")[0].closed && contours(&a, "Black")[0].closed, "{}", a.status_hint);
    }

    #[test]
    fn a_locked_shape_takes_no_point_and_a_hidden_one_is_not_picked() {
        let mut a = app();
        open(&mut a, "M 0 0 L 200 0 L 200 200 Z");
        for l in a.project.glyphs.get_mut("a").unwrap().layers.values_mut() {
            l.elements[0].locked = true;
        }
        a.ctrl_held = true;
        press_canvas_at(&mut a, Pt::new(100.0, 0.0));
        assert_eq!((contours(&a, "Regular")[0].nodes.len(), a.project.undo_stack.len()), (3, 0), "{}", a.status_hint);
        for l in a.project.glyphs.get_mut("a").unwrap().layers.values_mut() {
            let mut hidden = l.elements[0].clone();
            hidden.visible = false;
            l.elements.insert(0, hidden);
        }
        a.build_scene(&mut Scene::new(), 1440.0, 900.0);
        a.ctrl_held = false;
        assert!(a.run_command(crate::keymap::command("select_all").unwrap().run));
        assert!(a.selected_nodes.iter().all(|r| r.elem_idx == 1), "{:?}", a.selected_nodes);
    }
}
