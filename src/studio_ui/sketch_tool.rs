//! The **Sketch** tool: a pencil and an eraser for the sketch layer behind the glyph.

use super::*;
use crate::model::Stroke;
use crate::sketch;
use std::cell::RefCell;

pub const TAG_SKETCH_DRAW: u32 = 2340;
pub const TAG_SKETCH_ERASE: u32 = 2341;
pub const TAG_SKETCH_FROM: u32 = 2342;
pub const TAG_SKETCH_TO: u32 = 2343;
pub const TAG_SKETCH_CLEAR: u32 = 2344;
pub const TAG_SKETCH_SHOW: u32 = 2345;
pub const TAG_SKETCH_DELETE: u32 = 2346;
/// Sliders: pencil width and smoothing.
pub const TAG_SKETCH_SLIDER: u32 = 2350;

pub struct SketchUi {
    pub erase: bool,
    pub hidden: bool,
    /// Picked line.
    pub pick: Option<usize>,
    /// Share of the em, 0 to 1 on a scale up to a fifth of it.
    width: f32,
    smooth: f32,
    /// The line being drawn, or the way of the eraser.
    points: Vec<Pt>,
    erased: bool,
    tracks: Vec<Rect>,
    /// The sketch as last shown and the shapes of its lines.
    shapes: RefCell<(Vec<Stroke>, Vec<Contour>)>,
}

impl Default for SketchUi {
    fn default() -> Self {
        Self { erase: false, hidden: false, pick: None, width: 0.2, smooth: 0.4, points: Vec::new(), erased: false, tracks: Vec::new(), shapes: Default::default() }
    }
}

impl GlyphForgeApp {
    fn sketch_lines(&self) -> &[Stroke] {
        self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)).map_or(&[], |l| &l.sketch)
    }

    fn em(&self) -> f32 {
        self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm)
    }

    fn pencil_width(&self) -> f32 {
        (self.sketch.width * self.em() / 5.0).round()
    }

    /// The sketch behind the glyph.
    pub(super) fn draw_sketch(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let active = self.tool == ActiveTool::Sketch;
        if self.sketch.hidden && !active {
            return;
        }
        let t = self.last_canvas_transform;
        let (sx, sy) = (|v: f32| t.origin_x + v * t.scale, |v: f32| t.baseline_y - v * t.scale);
        let lines = self.sketch_lines();
        if !lines.is_empty() {
            let mut kept = self.sketch.shapes.borrow_mut();
            if kept.0 != lines {
                *kept = (lines.to_vec(), lines.iter().filter(|s| s.width > 0.0).flat_map(sketch::shape).collect());
            }
            if !kept.1.is_empty() {
                let l = GlyphLayer::new(self.active_master.clone(), 0.0, vec![Element::outline("Sketch", kept.1.clone())]);
                self.fill_layer(scene, root, &l, &sx, &sy, th.sigma.mul_alpha(if active { 0.38 } else { 0.18 }));
            }
        }
        for (i, s) in lines.iter().enumerate() {
            let on = active && self.sketch.pick == Some(i);
            // Wide lines need no middle line unless one works on them.
            if active || s.width <= 0.0 {
                let (col, w) = if on { (th.accent, 2.6) } else { (th.sigma.mul_alpha(if active { 0.9 } else { 0.45 }), 1.3) };
                for p in flatten_contour(&s.line, 12).windows(2) {
                    self.line(scene, root, sx(p[0].x), sy(p[0].y), sx(p[1].x), sy(p[1].y), col, w);
                }
            }
        }
        if active && !self.sketch.erase {
            let w = (self.pencil_width() * t.scale).max(1.6);
            for p in self.sketch.points.windows(2) {
                self.line(scene, root, sx(p[0].x), sy(p[0].y), sx(p[1].x), sy(p[1].y), th.sigma, w);
            }
        }
    }

    pub(super) fn press_sketch(&mut self, x: f32, y: f32) -> bool {
        self.sketch.points = vec![self.last_canvas_transform.to_font(x, y)];
        self.sketch.erased = false;
        if self.sketch.erase {
            self.erase_sketch(self.sketch.points[0]);
        }
        true
    }

    pub(super) fn drag_sketch(&mut self, x: f32, y: f32) -> bool {
        let at = self.last_canvas_transform.to_font(x, y);
        let Some(last) = self.sketch.points.last().copied() else { return false };
        if self.sketch.erase {
            // Fast moves skip no line.
            let steps = (last.dist(at) * self.last_canvas_transform.scale / 4.0).ceil().clamp(1.0, 200.0) as usize;
            (1..=steps).for_each(|i| self.erase_sketch(last.lerp(at, i as f32 / steps as f32)));
            self.sketch.points = vec![at];
        } else if last.dist(at) * self.last_canvas_transform.scale >= 1.5 {
            self.sketch.points.push(at);
        }
        true
    }

    fn erase_sketch(&mut self, at: Pt) {
        let reach = 6.0 / self.last_canvas_transform.scale.max(1e-4);
        while let Some((i, _)) = sketch::nearest(self.sketch_lines(), at).filter(|n| n.1 <= reach) {
            if !std::mem::replace(&mut self.sketch.erased, true) {
                self.project.push_undo();
            }
            self.sketch.pick = None;
            let Some(l) = self.active_layer_mut() else { return };
            l.sketch.remove(i);
            self.status_hint = "Erased a sketch line".into();
        }
    }

    /// The pencil is lifted: keep the line, or pick one after a click.
    pub(super) fn drop_sketch(&mut self) -> bool {
        let points = std::mem::take(&mut self.sketch.points);
        let Some(first) = points.first().copied() else { return false };
        if self.sketch.erase {
            return true;
        }
        let long: f32 = points.windows(2).map(|w| w[0].dist(w[1])).sum::<f32>() * self.last_canvas_transform.scale;
        if long < 5.0 {
            let reach = 8.0 / self.last_canvas_transform.scale.max(1e-4);
            self.sketch.pick = sketch::nearest(self.sketch_lines(), first).filter(|n| n.1 <= reach).map(|n| n.0);
            self.status_hint = if self.sketch.pick.is_some() { "Sketch line picked: change its width, or delete it" } else { "Drag to draw a line" }.into();
            return true;
        }
        let width = self.pencil_width();
        if let Some(line) = sketch::freehand(&points, self.sketch.smooth * 100.0, self.em()) {
            self.project.push_undo();
            self.status_hint = format!("Sketch line with {} nodes{}", line.nodes.iter().filter(|n| n.is_on_curve()).count(), if line.closed { ", closed" } else { "" });
            if let Some(l) = self.active_layer_mut() {
                l.sketch.push(Stroke { line, width });
            }
            self.sketch.pick = None;
        }
        true
    }

    pub(super) fn delete_sketch_line(&mut self) -> bool {
        let Some(i) = self.sketch.pick.take().filter(|i| *i < self.sketch_lines().len()) else { return false };
        self.project.push_undo();
        if let Some(l) = self.active_layer_mut() {
            l.sketch.remove(i);
        }
        self.status_hint = "Removed the sketch line".into();
        true
    }

    pub(super) fn sketch_button(&mut self, tag: u32) {
        let id = match tag {
            TAG_SKETCH_DRAW | TAG_SKETCH_ERASE => {
                self.sketch.erase = tag == TAG_SKETCH_ERASE;
                self.status_hint = if self.sketch.erase { "Drag over sketch lines to erase them" } else { "Drag to draw a line" }.into();
                return;
            }
            TAG_SKETCH_SHOW => {
                self.sketch.hidden = !self.sketch.hidden;
                self.status_hint = format!("Sketch {} the other tools", if self.sketch.hidden { "hidden from" } else { "shown with" });
                return;
            }
            TAG_SKETCH_DELETE => {
                if !self.delete_sketch_line() {
                    self.status_hint = "Click a sketch line first".into();
                }
                return;
            }
            TAG_SKETCH_FROM => "sketch_from_outline",
            TAG_SKETCH_TO => "sketch_to_outline",
            TAG_SKETCH_CLEAR => "sketch_clear",
            _ => return,
        };
        self.project.push_undo();
        let master = format!("in={}", self.active_master.replace(' ', "_"));
        self.status_hint = match crate::actions::run(&mut self.project, id, &master, std::slice::from_ref(&self.active_glyph)) {
            Ok(m) => m,
            Err(e) => {
                self.project.undo_stack.pop();
                e
            }
        };
        self.sketch.pick = None;
    }

    pub(super) fn press_sketch_slider(&mut self, tag: u32) {
        if (TAG_SKETCH_SLIDER..TAG_SKETCH_SLIDER + 2).contains(&tag) {
            if tag == TAG_SKETCH_SLIDER && self.sketch.pick.is_some() {
                self.project.push_undo();
            }
            self.drag_sketch_slider(tag, self.pointer.0);
        }
    }

    pub(super) fn drag_sketch_slider(&mut self, tag: u32, x: f32) -> bool {
        let Some(r) = tag.checked_sub(TAG_SKETCH_SLIDER).and_then(|i| self.sketch.tracks.get(i as usize)).copied() else { return false };
        let v = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        if tag > TAG_SKETCH_SLIDER {
            self.sketch.smooth = v;
            return true;
        }
        self.sketch.width = v;
        let (width, pick) = (self.pencil_width(), self.sketch.pick);
        if let Some(s) = pick.and_then(|i| self.active_layer_mut()?.sketch.get_mut(i)) {
            s.width = width;
        }
        true
    }

    pub(super) fn build_sketch_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 16.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        self.text(scene, root, Rect::new(r.x + 12.0, r.y + 10.0, 110.0, 16.0), "SKETCH", 10.5, th.text_muted, TextAlign::Left);
        let mut bx = r.x + r.w - 8.0;
        for (tag, icon, tip, on) in [
            (TAG_SKETCH_CLEAR, Icon::Close, "Remove the whole sketch", false),
            (TAG_SKETCH_DELETE, Icon::Minus, "Remove the picked line (Delete)", false),
            (TAG_SKETCH_SHOW, Icon::Eye, "Show the sketch behind the glyph with the other tools", !self.sketch.hidden),
            (TAG_SKETCH_ERASE, Icon::Cleaner, "Eraser: drag over lines", self.sketch.erase),
            (TAG_SKETCH_DRAW, Icon::Pencil, "Pencil: drag to draw, click a line to pick it", !self.sketch.erase),
        ] {
            bx -= 29.0;
            let b = Rect::new(bx, r.y + 5.0, 27.0, 27.0);
            if on {
                scene.insert(Some(root), b, Primitive::Rect { fill: th.accent_soft, radius: 10.0, border_color: Some(th.accent_border), border_width: 1.0 });
            }
            self.icon_button(scene, root, b, tag, icon, tip, th, if on { th.accent } else { th.text_secondary }, false);
        }
        self.sketch.tracks.clear();
        let picked = self.sketch.pick.and_then(|i| self.sketch_lines().get(i)).map(|s| s.width);
        let width = picked.unwrap_or(self.pencil_width());
        let sliders = [
            ("Width", (width * 5.0 / self.em()).clamp(0.0, 1.0), if width > 0.0 { format!("{:.0}", width) } else { "line".into() }),
            ("Smooth", self.sketch.smooth, format!("{:.0}%", self.sketch.smooth * 100.0)),
        ];
        for (i, (name, v, value)) in sliders.into_iter().enumerate() {
            let y = r.y + 44.0 + i as f32 * 26.0;
            let track = Rect::new(r.x + 70.0, y, r.w - 124.0, 22.0);
            self.sketch.tracks.push(track);
            let tag = TAG_SKETCH_SLIDER + i as u32;
            let (hv, at) = (self.hover_amt(tag), track.x + track.w * v);
            self.text(scene, root, Rect::new(r.x + 12.0, y, 56.0, 22.0), name, 11.0, th.text_secondary, TextAlign::Left);
            self.text(scene, root, Rect::new(r.x + r.w - 50.0, y, 38.0, 22.0), &value, 11.0, th.text_primary, TextAlign::Right);
            for (w, fill) in [(track.w, th.recessed_bg), (at - track.x, th.sigma)] {
                scene.insert(Some(root), Rect::new(track.x, y + 9.0, w.max(1.0), 4.0), Primitive::Rect { fill, radius: 2.0, border_color: None, border_width: 0.0 });
            }
            scene.insert(Some(root), Rect::new(at - 9.0, y + 2.0, 18.0, 18.0), Primitive::Circle { cx: 9.0, cy: 9.0, radius: 6.0 + hv, fill: th.surface_elev, stroke: Some((th.sigma, 2.0)) });
            let hit = scene.insert(Some(root), track, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 0.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(hit, WidgetTag(tag), true);
        }
        let n = self.sketch_lines().len();
        let notes = match (n, picked) {
            (0, _) => ["Draw behind the glyph: a sketch is saved".to_string(), "with the project, but never exported.".to_string()],
            (_, Some(_)) => [format!("Line picked, {} in the sketch.", n), "Set its width, or press Delete.".to_string()],
            _ => [format!("{} line{} in the sketch.", n, if n == 1 { "" } else { "s" }), "Click one to pick it.".to_string()],
        };
        for (i, t) in notes.iter().enumerate() {
            self.text(scene, root, Rect::new(r.x + 12.0, r.y + 106.0 + i as f32 * 18.0, r.w - 24.0, 18.0), t, 11.0, th.text_secondary, TextAlign::Left);
        }
        for (i, (tag, icon, label, tip)) in [
            (TAG_SKETCH_FROM, Icon::Glyph, "Copy the outline here", "Thin lines to draw over"),
            (TAG_SKETCH_TO, Icon::Pen, "Turn into outlines", "Lines become shapes of their width; closed thin lines are filled"),
        ].into_iter().enumerate() {
            let b = Rect::new(r.x + 12.0, r.y + 156.0 + i as f32 * 42.0, r.w - 24.0, 34.0);
            let hv = self.hover_amt(tag);
            let id = scene.insert(Some(root), b, Primitive::Rect { fill: th.surface_elev.lerp(th.accent_soft, hv), radius: 13.0, border_color: Some(th.border_subtle.lerp(th.accent_border, hv)), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            draw_icon(scene, root, icon, Rect::new(b.x + 10.0, b.y, 20.0, b.h), 15.0, th.accent, 1.6);
            self.text(scene, root, Rect::new(b.x + 38.0, b.y, b.w - 48.0, b.h), label, 11.5, th.text_primary, TextAlign::Left);
            self.tooltips.push((tag, b, tip.to_string(), false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_drawn_picked_widened_turned_into_a_shape_and_erased() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        (a.tool, a.active_glyph) = (ActiveTool::Sketch, "A".into());
        a.build_scene(&mut scene, 1440.0, 900.0);
        let t = a.last_canvas_transform;
        let draw = |a: &mut GlyphForgeApp, from: Pt, to: Pt| {
            a.pointer = t.to_screen(from);
            a.handle_action(InputAction::Press { tag: WidgetTag(TAG_CANVAS_SURFACE) });
            for i in 1..=20 {
                let (x, y) = t.to_screen(from.lerp(to, i as f32 / 20.0));
                assert!(a.handle_drag(WidgetTag(TAG_CANVAS_SURFACE), x, y));
            }
            a.finish_canvas_gesture();
        };
        let nodes = |a: &GlyphForgeApp| a.project.glyphs["A"].layers[&a.active_master].elements.len();
        let (before, steps) = (nodes(&a), a.project.undo_stack.len());
        draw(&mut a, Pt::new(100.0, 100.0), Pt::new(700.0, 900.0));
        draw(&mut a, Pt::new(100.0, 900.0), Pt::new(700.0, 900.0));
        assert_eq!((a.sketch_lines().len(), a.project.undo_stack.len()), (2, steps + 2));
        assert_eq!(a.sketch_lines()[0].line.nodes.len(), 2);
        a.build_scene(&mut scene, 1440.0, 900.0);
        // A click picks a line, the slider sets its width.
        a.pointer = t.to_screen(Pt::new(200.0, 900.0));
        a.handle_action(InputAction::Press { tag: WidgetTag(TAG_CANVAS_SURFACE) });
        a.finish_canvas_gesture();
        assert_eq!(a.sketch.pick, Some(1));
        let r = a.sketch.tracks[0];
        a.pointer = (r.x, r.y);
        a.handle_action(InputAction::Press { tag: WidgetTag(TAG_SKETCH_SLIDER) });
        assert_eq!(a.sketch_lines()[1].width, 0.0);
        assert!(a.handle_drag(WidgetTag(TAG_SKETCH_SLIDER), r.x + r.w * 0.5, r.y));
        assert_eq!(a.sketch_lines()[1].width, (a.em() / 10.0).round());
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_SKETCH_TO) });
        assert_eq!(nodes(&a), before + 1, "{}", a.status_hint);
        // Delete the picked line, erase the other.
        a.sketch.pick = Some(1);
        assert!(a.handle_nav_key("delete"));
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_SKETCH_ERASE) });
        draw(&mut a, Pt::new(100.0, 700.0), Pt::new(700.0, 200.0));
        assert!(a.sketch_lines().is_empty());
        a.project.undo();
        assert_eq!(a.sketch_lines().len(), 1);
    }
}
