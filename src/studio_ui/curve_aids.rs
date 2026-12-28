//! Help with curves on the canvas: tunni lines, the marks of the outline audit, and SVG artwork
//! brought in from a file.

use super::*;
use crate::audit::Mark;
use crate::contour_ops::{balance_segment, tension};

pub const TAG_SVG: u32 = 2360;
pub const TAG_TUNNI: u32 = 2361;
pub const TAG_AUDIT: u32 = 2362;
pub const TAG_AUDIT_FIX: u32 = 2363;
/// Balance points, one for each segment shown.
const TAG_TUNNI_POINT: u32 = 2370;
const TUNNIS: usize = 8;
const TAG_MARK: u32 = 2378;
const MARKS: usize = 22;

#[derive(Default)]
pub struct AidsUi {
    pub tunni: bool,
    pub audit: bool,
    /// The curve under the pointer, by the point it starts at.
    hover: Option<NodeRef>,
    shown: Vec<NodeRef>,
    drag: Option<Pull>,
    /// The layer the audit last looked at, and what it found.
    found: Option<(GlyphLayer, Vec<Mark>)>,
}

/// A tunni line being dragged.
struct Pull {
    at: NodeRef,
    /// The four points as they were, and where along the line it was taken.
    was: [Pt; 4],
    along: f32,
    from: Pt,
    moved: bool,
}

/// The nodes of the cubic curve that starts at node `i`.
fn curve(c: &Contour, i: usize) -> Option<[usize; 4]> {
    let n = c.nodes.len();
    let id = [i, (i + 1) % n, (i + 2) % n, (i + 3) % n];
    let fits = n > 3 && (c.closed || i + 3 < n) && c.nodes[i].is_on_curve() && c.nodes[id[3]].is_on_curve() && [id[1], id[2]].iter().all(|k| c.nodes[*k].kind == NodeKind::OffCurveCubic);
    fits.then_some(id)
}

fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    let d = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-6)).clamp(0.0, 1.0);
    ((p.0 - a.0 - d.0 * t).hypot(p.1 - a.1 - d.1 * t), t)
}

/// The handles after the line was pulled by `by`: both keep their direction and grow alike.
fn pulled(w: [Pt; 4], along: f32, by: Pt) -> [Pt; 2] {
    let (v0, v1) = (w[1].sub(w[0]), w[2].sub(w[3]));
    let mut way = v0.lerp(v1, along);
    // Where the handles of an S-curve cancel out, the longer one leads.
    if way.len() < v0.len().max(v1.len()) * 0.15 {
        way = if v0.len() > v1.len() { v0 } else { v1 };
    }
    let mut k = 1.0 + (by.x * way.x + by.y * way.y) / (way.x * way.x + way.y * way.y).max(1e-6);
    // Handles that meet do not grow past each other.
    let c = Contour::new(vec![Node::on(w[0].x, w[0].y, NodeKind::Corner), Node::off_cubic(w[1].x, w[1].y), Node::off_cubic(w[2].x, w[2].y), Node::on(w[3].x, w[3].y, NodeKind::Corner)], true);
    let most = tension(&c, 0).map_or(8.0, |(_, a, b)| 1.0 / a.max(b));
    k = k.clamp(0.05, most.max(1.0));
    [(w[0], v0), (w[3], v1)].map(|(p, v)| {
        let h = p.add(v.scale(k));
        // A level or upright handle ends on a whole unit.
        if v.x.abs() < 0.01 || v.y.abs() < 0.01 { Pt::new(if v.x.abs() < 0.01 { p.x } else { h.x.round() }, if v.y.abs() < 0.01 { p.y } else { h.y.round() }) } else { h }
    })
}

impl GlyphForgeApp {
    fn aid_layer(&self) -> Option<&GlyphLayer> {
        self.project.glyphs.get(&self.active_glyph)?.layers.get(&self.active_master)
    }

    fn curve_at(&self, r: NodeRef) -> Option<[Pt; 4]> {
        let e = self.aid_layer()?.elements.get(r.elem_idx).filter(|e| e.visible && !e.locked)?;
        let c = e.contours.get(r.contour_idx)?;
        Some(curve(c, r.node_idx)?.map(|i| c.nodes[i].pt))
    }

    fn tunni_on(&self) -> bool {
        self.aids.tunni && self.tool == ActiveTool::Contour && self.tab == WorkspaceTab::GlyphStudio
    }

    /// The pointer moved with no button held. `true` when another curve has to show its line.
    pub fn hover_canvas(&mut self, x: f32, y: f32) -> bool {
        self.pointer = (x, y);
        if !self.tunni_on() {
            return false;
        }
        let t = self.last_canvas_transform;
        let mut best: Option<(f32, NodeRef)> = None;
        for (elem_idx, e) in self.aid_layer().into_iter().flat_map(|l| l.elements.iter().enumerate()) {
            for (contour_idx, c) in e.contours.iter().enumerate() {
                for node_idx in 0..c.nodes.len() {
                    let r = NodeRef { elem_idx, contour_idx, node_idx };
                    let Some([a, b, d, e]) = self.curve_at(r) else { continue };
                    let on = |u: f32| {
                        let (l, m, n) = (a.lerp(b, u), b.lerp(d, u), d.lerp(e, u));
                        t.to_screen(l.lerp(m, u).lerp(m.lerp(n, u), u))
                    };
                    let far = (0..16).map(|k| seg_dist((x, y), on(k as f32 / 16.0), on((k + 1) as f32 / 16.0)).0).fold(f32::MAX, f32::min);
                    if far < 9.0 && best.is_none_or(|b| far < b.0) {
                        best = Some((far, r));
                    }
                }
            }
        }
        // The line stays while the pointer is on its way to it.
        let stays = self.aids.hover.filter(|r| {
            self.curve_at(*r).is_some_and(|w| {
                let p = w.map(|p| t.to_screen(p));
                let (x0, x1) = p.iter().fold((f32::MAX, f32::MIN), |b, p| (b.0.min(p.0), b.1.max(p.0)));
                let (y0, y1) = p.iter().fold((f32::MAX, f32::MIN), |b, p| (b.0.min(p.1), b.1.max(p.1)));
                (x0 - 14.0..=x1 + 14.0).contains(&x) && (y0 - 14.0..=y1 + 14.0).contains(&y)
            })
        });
        let now = best.map(|b| b.1).or(stays);
        std::mem::replace(&mut self.aids.hover, now) != now
    }

    /// The curves of the selected points, then the one under the pointer.
    fn tunni_curves(&self) -> Vec<NodeRef> {
        if let Some(d) = &self.aids.drag {
            return vec![d.at];
        }
        let mut picked = self.selected_nodes.clone();
        picked.extend(self.selected_node);
        let mut out: Vec<NodeRef> = self.aids.hover.into_iter().collect();
        for p in picked {
            let Some(c) = self.aid_layer().and_then(|l| l.elements.get(p.elem_idx)?.contours.get(p.contour_idx)) else { continue };
            let n = c.nodes.len();
            for back in 0..4.min(n) {
                let r = NodeRef { node_idx: (p.node_idx + n - back) % n, ..p };
                if curve(c, r.node_idx).is_some_and(|id| id.contains(&p.node_idx)) && !out.contains(&r) {
                    out.push(r);
                }
            }
        }
        out.retain(|r| self.curve_at(*r).is_some());
        out.truncate(TUNNIS);
        out
    }

    pub(super) fn draw_tunni(&mut self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        self.aids.shown.clear();
        if !self.tunni_on() || self.dragging_node.is_some() {
            return;
        }
        let t = self.last_canvas_transform;
        for r in self.tunni_curves() {
            let Some(w) = self.curve_at(r) else { continue };
            let (a, b) = (t.to_screen(w[1]), t.to_screen(w[2]));
            if (a.0 - b.0).hypot(a.1 - b.1) < 14.0 || w[0].dist(w[1]) < 0.5 || w[2].dist(w[3]) < 0.5 {
                continue;
            }
            let tag = TAG_TUNNI_POINT + self.aids.shown.len() as u32;
            self.aids.shown.push(r);
            self.line(scene, root, a.0, a.1, b.0, b.1, th.sigma, 1.8);
            let (x, y) = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
            let size = 11.0 + 3.0 * self.hover_amt(tag);
            let shape = self.aid_layer().and_then(|l| tension(l.elements.get(r.elem_idx)?.contours.get(r.contour_idx)?, r.node_idx));
            let even = shape.is_some_and(|(_, a, b)| (a - b).abs() < 0.005);
            let id = scene.insert(Some(root), Rect::new(x - size * 0.5, y - size * 0.5, size, size), Primitive::Rect { fill: if even { th.sigma } else { th.canvas_bg }, radius: size * 0.5, border_color: Some(th.sigma), border_width: 1.8 });
            scene.set_interactive(id, WidgetTag(tag), true);
            let tip = match shape {
                Some((_, a, b)) => format!("Handles at {:.0}% and {:.0}%: drag for both, click to balance", a * 100.0, b * 100.0),
                None => "Drag to change both handles".to_string(),
            };
            self.tooltips.push((tag, Rect::new(x - 7.0, y - 7.0, 14.0, 14.0), tip, false));
        }
    }

    fn start_pull(&mut self, at: NodeRef, along: f32, x: f32, y: f32) -> bool {
        let Some(was) = self.curve_at(at) else { return false };
        self.aids.drag = Some(Pull { at, was, along, from: self.last_canvas_transform.to_font(x, y), moved: false });
        true
    }

    /// A press on the canvas takes the tunni line that lies there.
    pub(super) fn press_tunni(&mut self, x: f32, y: f32) -> bool {
        if !self.tunni_on() || x < self.canvas_origin.0 + RULER || y < self.canvas_origin.1 + RULER {
            return false;
        }
        let t = self.last_canvas_transform;
        let hit = self.aids.shown.iter().filter_map(|r| {
            let w = self.curve_at(*r)?;
            let (far, along) = seg_dist((x, y), t.to_screen(w[1]), t.to_screen(w[2]));
            (far <= 6.0).then_some((*r, along, far))
        });
        let Some((r, along, _)) = hit.min_by(|a, b| a.2.total_cmp(&b.2)) else { return false };
        self.start_pull(r, along, x, y)
    }

    pub(super) fn press_aid(&mut self, tag: u32) {
        if (TAG_TUNNI_POINT..TAG_TUNNI_POINT + TUNNIS as u32).contains(&tag) {
            if let Some(&r) = self.aids.shown.get((tag - TAG_TUNNI_POINT) as usize) {
                self.start_pull(r, 0.5, self.pointer.0, self.pointer.1);
            }
        }
    }

    pub(super) fn drag_tunni(&mut self, x: f32, y: f32) -> bool {
        let Some(d) = &mut self.aids.drag else { return false };
        let by = self.last_canvas_transform.to_font(x, y).sub(d.from);
        // A click may shake a little.
        if !d.moved && by.len() * self.last_canvas_transform.scale < 3.0 {
            return true;
        }
        let first = !std::mem::replace(&mut d.moved, true);
        let (r, to) = (d.at, pulled(d.was, d.along, by));
        if first {
            self.project.push_undo();
        }
        let Some(c) = self.active_layer_mut().and_then(|l| l.elements.get_mut(r.elem_idx)?.contours.get_mut(r.contour_idx)) else { return false };
        let Some(id) = curve(c, r.node_idx) else { return false };
        (c.nodes[id[1]].pt, c.nodes[id[2]].pt) = (to[0], to[1]);
        self.status_hint = match tension(c, r.node_idx) {
            Some((_, a, b)) => format!("Handles at {:.0}% and {:.0}% of the way to where they meet", a * 100.0, b * 100.0),
            None => "Both handles changed alike".into(),
        };
        true
    }

    /// The button was let go. `true` when a tunni line was held.
    pub(super) fn drop_tunni(&mut self) -> bool {
        self.aids.drag.take().is_some()
    }

    fn balance_curve(&mut self, r: NodeRef) {
        self.project.push_undo();
        let c = self.active_layer_mut().and_then(|l| l.elements.get_mut(r.elem_idx)?.contours.get_mut(r.contour_idx));
        let (meet, done) = c.map_or((false, false), |c| (tension(c, r.node_idx).is_some(), balance_segment(c, r.node_idx)));
        if !done {
            self.project.undo_stack.pop();
        }
        self.status_hint = match (done, meet) {
            (true, _) => "Handles balanced",
            (_, true) => "The handles are balanced already",
            _ => "These handles do not point at each other, so there is nothing to balance",
        }
        .into();
    }

    /// What the audit says about the glyph on the canvas; looked up again only after a change.
    pub(super) fn audit_marks(&mut self) -> &[Mark] {
        let now = self.aid_layer().cloned();
        if let Some(now) = now.filter(|now| self.aids.found.as_ref().is_none_or(|f| f.0 != *now)) {
            let found = crate::audit::marks(&now);
            self.aids.found = Some((now, found));
        }
        let there = self.aid_layer().is_some();
        self.aids.found.as_ref().filter(|_| there).map_or(&[], |f| &f.1)
    }

    pub(super) fn draw_audit(&mut self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        if !self.aids.audit || self.dragging_node.is_some() || self.aids.drag.is_some() {
            return;
        }
        let t = self.last_canvas_transform;
        let marks = self.audit_marks().to_vec();
        for (i, m) in marks.iter().enumerate() {
            let col = if m.safe { th.warn } else { th.err };
            let (x, y) = t.to_screen(m.at);
            scene.insert(Some(root), Rect::new(x - 11.0, y - 11.0, 22.0, 22.0), Primitive::Rect { fill: col.mul_alpha(0.10), radius: 11.0, border_color: Some(col), border_width: 1.6 });
            if i >= MARKS {
                continue; // still shown, but without a flag to press
            }
            // The flag stands beside the place, so that the point itself can be taken.
            let before = marks[..i].iter().filter(|o| o.at.dist(m.at) * t.scale < 12.0).count() as f32;
            let tag = TAG_MARK + i as u32;
            let flag = Rect::new(x + 9.0 + before * 17.0, y - 24.0, 15.0, 15.0);
            let id = scene.insert(Some(root), flag, Primitive::Rect { fill: col, radius: 7.5, border_color: Some(th.canvas_bg), border_width: 1.5 });
            scene.set_interactive(id, WidgetTag(tag), true);
            self.text(scene, root, flag, if m.safe { "+" } else { "!" }, 10.0, th.canvas_bg, TextAlign::Center);
            self.tooltips.push((tag, flag, format!("{}{}", m.message, if m.safe { " (safe to fix)" } else { "" }), false));
        }
    }

    pub(super) fn aid_click(&mut self, tag: u32) {
        match tag {
            TAG_SVG => self.svg_button(),
            TAG_TUNNI => {
                self.aids.tunni = !self.aids.tunni;
                self.aids.hover = None;
                if self.aids.tunni {
                    self.tool = ActiveTool::Contour;
                }
                self.status_hint = if self.aids.tunni { "Tunni lines: point at a curve or select its points, then drag the line; click its dot to balance" } else { "Tunni lines off" }.into();
            }
            TAG_AUDIT => {
                self.aids.audit = !self.aids.audit;
                let n = if self.aids.audit { self.audit_marks().len() } else { 0 };
                self.status_hint = if self.aids.audit { format!("Outline audit: {} finding(s)", n) } else { "Outline audit marks off".into() };
            }
            TAG_AUDIT_FIX => self.run_quick("audit_fix"),
            t if (TAG_TUNNI_POINT..TAG_TUNNI_POINT + TUNNIS as u32).contains(&t) => {
                if let Some(d) = self.aids.drag.take().filter(|d| !d.moved) {
                    self.balance_curve(d.at);
                }
            }
            t if (TAG_MARK..TAG_MARK + MARKS as u32).contains(&t) => {
                let Some(m) = self.audit_marks().get((t - TAG_MARK) as usize).cloned() else { return };
                // The contour is counted over the visible elements.
                let mut left = m.contour;
                let at = self.aid_layer().and_then(|l| {
                    l.elements.iter().enumerate().filter(|(_, e)| e.visible).find_map(|(i, e)| {
                        let here = left < e.contours.len();
                        if !here {
                            left -= e.contours.len();
                        }
                        here.then_some((i, left))
                    })
                });
                if let Some((elem_idx, contour_idx)) = at {
                    let r = NodeRef { elem_idx, contour_idx, node_idx: m.node };
                    (self.selected_node, self.selected_nodes) = (Some(r), vec![r]);
                }
                self.status_hint = format!("{} at {:.0}, {:.0}", m.message, m.at.x, m.at.y);
            }
            _ => {}
        }
    }

    fn svg_button(&mut self) {
        let Some(path) = std::env::var("GLYPHFORGE_SVG_PATH").ok().or_else(|| pick_native_open_path("Vector Artwork — GlyphForge", "Vector artwork | *.svg *.pdf *.ai *.eps")) else {
            self.status_hint = "No artwork file chosen".into();
            return;
        };
        let _ = self.import_svg_path(&path);
    }

    /// Add the shapes of an SVG file to the glyph on the canvas, as high as a capital.
    pub fn import_svg_path(&mut self, path: &str) -> Result<String, String> {
        let top = self.project.master(&self.active_master).map_or(700.0, |m| m.metrics.cap_height).max(1.0);
        self.project.push_undo();
        let done = crate::vector_import::import(&mut self.project, &self.active_glyph, None, path, crate::svg_import::Fit::Ink(top), 0.0);
        self.status_hint = match &done {
            Ok(said) => said.replace('\n', "  ·  "),
            Err(e) => {
                self.project.undo_stack.pop();
                format!("Artwork: {}", e)
            }
        };
        (self.selected_node, self.selected_nodes, self.pen_active_contour) = (None, Vec::new(), None);
        if done.is_ok() {
            self.tab = WorkspaceTab::GlyphStudio;
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A glyph with one arch whose handles are uneven.
    fn app() -> (GlyphForgeApp, Scene) {
        let mut a = GlyphForgeApp::new();
        let c = crate::contour_ops::parse_path("M 200 200 C 200 500 500 1000 900 1000 L 900 200 Z").unwrap();
        for l in a.project.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.elements = vec![Element::outline("o", c.clone())];
        }
        a.tool = ActiveTool::Contour;
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        (a, scene)
    }

    fn handles(a: &GlyphForgeApp) -> (Pt, Pt) {
        let n = &a.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes;
        (n[1].pt, n[2].pt)
    }

    #[test]
    fn a_tunni_line_shows_on_hover_drags_both_handles_and_its_dot_balances() {
        let (mut a, mut scene) = app();
        let dot = WidgetTag(TAG_TUNNI_POINT);
        let mid = |a: &GlyphForgeApp| a.last_canvas_transform.to_screen(Pt::new(400.0, 800.0));
        let on_curve = a.last_canvas_transform.to_screen(Pt::new(399.0, 725.0));
        assert!(!a.hover_canvas(on_curve.0, on_curve.1), "off until it is asked for");
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_TUNNI) });
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(scene.find_tag(dot).is_none());
        assert!(a.hover_canvas(on_curve.0, on_curve.1));
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(scene.find_tag(dot).is_some());

        // Taken away from its middle, beside the dot.
        let from = a.last_canvas_transform.to_screen(Pt::new(260.0, 600.0));
        a.pointer = from;
        let cv = WidgetTag(TAG_CANVAS_SURFACE);
        a.handle_action(InputAction::Press { tag: cv });
        assert!(a.handle_drag(cv, from.0, from.1 - 100.0 * a.last_canvas_transform.scale));
        a.handle_action(InputAction::Click { tag: cv });
        let (h, k) = handles(&a);
        assert!(h.x == 200.0 && k.y == 1000.0 && h.y > 505.0 && k.x < 495.0, "{h:?} {k:?}");
        let (r, s) = ((h.y - 200.0) / 300.0, (900.0 - k.x) / 400.0);
        assert!((r - s).abs() < 0.01, "both by the same share: {r} {s}");
        assert!(a.marquee.is_none() && a.project.undo());
        assert_eq!(handles(&a), (Pt::new(200.0, 500.0), Pt::new(500.0, 1000.0)));

        // A click on the dot balances; 300 of 800 and 400 of 700 become the same share.
        a.build_scene(&mut scene, 1440.0, 900.0);
        a.pointer = mid(&a);
        a.handle_action(InputAction::Press { tag: dot });
        a.handle_action(InputAction::Click { tag: dot });
        let (h, k) = handles(&a);
        assert!(((h.y - 200.0) / 800.0 - (900.0 - k.x) / 700.0).abs() < 1e-3, "{h:?} {k:?}");
        // Pulled far out, the handles stop where they meet.
        let w = [Pt::new(0.0, 0.0), Pt::new(0.0, 50.0), Pt::new(50.0, 100.0), Pt::new(100.0, 100.0)];
        assert_eq!(pulled(w, 0.5, Pt::new(-900.0, 900.0)), [Pt::new(0.0, 100.0), Pt::new(0.0, 100.0)]);
    }

    #[test]
    fn audit_marks_select_their_point_and_are_fixed_by_a_button() {
        let (mut a, mut scene) = app();
        let c = crate::contour_ops::parse_path("M 200 200 C 200 900 900 900 900 200 L 500 200 Z").unwrap();
        for l in a.project.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.elements = vec![Element::outline("o", c.clone())];
        }
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(scene.find_tag(WidgetTag(TAG_MARK)).is_none());
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_AUDIT) });
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(scene.find_tag(WidgetTag(TAG_MARK + 1)).is_some() && scene.find_tag(WidgetTag(TAG_MARK + 2)).is_none());
        let line = a.audit_marks().iter().position(|m| m.code == "COLLINEAR").unwrap();
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_MARK + line as u32) });
        let picked = a.selected_node.unwrap();
        assert_eq!(a.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[picked.node_idx].pt, Pt::new(500.0, 200.0));
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_AUDIT_FIX) });
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(scene.find_tag(WidgetTag(TAG_MARK)).is_none(), "{}", a.status_hint);
        assert!(a.project.undo());
        assert_eq!(a.audit_marks().len(), 2);
    }

    #[test]
    fn an_opened_svg_goes_into_the_glyph() {
        let (mut a, _) = app();
        let path = std::env::temp_dir().join(format!("glyphforge-ui-svg-{}.svg", std::process::id()));
        std::fs::write(&path, "<svg viewBox='0 0 10 10'><rect width='5' height='5'/><text>x</text></svg>").unwrap();
        let glyphs = a.project.glyphs.len();
        let done = a.open_project_path(&path.to_string_lossy());
        let _ = std::fs::remove_file(&path);
        assert!(done.is_ok() && a.project.glyphs.len() == glyphs && a.status_hint.contains("text"), "{}", a.status_hint);
        assert_eq!(a.project.glyphs["A"].layers["Regular"].all_contours().len(), 2);
        assert!(a.project.undo() && a.project.glyphs["A"].layers["Regular"].all_contours().len() == 1);
    }
}
