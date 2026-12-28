//! Guides on the canvas: made on the rulers, picked, dragged and turned, and their card.

use super::*;
use crate::model::{Guide, GuideOrientation};
use min_engine::scene::ElementId;

/// X, Y and angle.
const TAG_FIELD: u32 = 400;
const TAG_LEVEL: u32 = 403;
const TAG_UPRIGHT: u32 = 404;
const TAG_ITALIC: u32 = 405;
/// Whole font, this master, this glyph.
const TAG_SCOPE: u32 = 406;
const TAG_LOCK: u32 = 409;
const TAG_DELETE: u32 = 410;
const TAG_CLOSE: u32 = 411;
pub const TAG_GUIDE_END: u32 = 420;

/// How far the knob that turns a guide is from its point, in pixels.
const KNOB: f32 = 72.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum At {
    Font(usize),
    Glyph(usize),
}

#[derive(Debug, Clone, Copy)]
struct Held {
    /// Pointer and guide when it was pressed, in font units.
    from: Pt,
    start: Pt,
    turning: bool,
    moved: bool,
    /// Made by this press, which is one undo step already.
    new: bool,
}

#[derive(Debug, Clone, Default)]
pub struct GuideUi {
    /// The picked guide, with the glyph and master it was picked in.
    pub(super) pick: Option<(At, String, String)>,
    held: Option<Held>,
    pub field: Option<(usize, String)>,
}

impl GlyphForgeApp {
    fn guide(&self, at: At) -> Option<&Guide> {
        match at {
            At::Font(i) => self.project.font_guides.get(i),
            At::Glyph(i) => self.project.glyphs.get(&self.active_glyph)?.layers.get(&self.active_master)?.guides.get(i),
        }
    }

    fn guide_mut(&mut self, at: At) -> Option<&mut Guide> {
        match at {
            At::Font(i) => self.project.font_guides.get_mut(i),
            At::Glyph(i) => self.project.glyphs.get_mut(&self.active_glyph)?.layers.get_mut(&self.active_master)?.guides.get_mut(i),
        }
    }

    /// The guides on the canvas. Metric lines are drawn on their own.
    fn guides_here(&self) -> Vec<(At, Guide)> {
        let font = self.project.font_guides.iter().enumerate().filter(|(_, g)| g.tag.as_deref() != Some("metrics") && g.shows_in(&self.active_master));
        let own = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master));
        let own = own.into_iter().flat_map(|l| l.guides.iter().enumerate());
        font.map(|(i, g)| (At::Font(i), g.clone())).chain(own.map(|(i, g)| (At::Glyph(i), g.clone()))).collect()
    }

    /// The picked guide while it is there and nothing else was picked after it.
    fn guide_pick(&self) -> Option<At> {
        let (at, glyph, master) = self.guides.pick.as_ref()?;
        if self.tab != WorkspaceTab::GlyphStudio || self.selected_node.is_some() || !self.selected_nodes.is_empty() || self.chosen_part().is_some() {
            return None;
        }
        let here = *master == self.active_master && (*glyph == self.active_glyph || matches!(at, At::Font(_)));
        self.guide(*at).filter(|g| here && g.tag.as_deref() != Some("metrics") && g.shows_in(master)).map(|_| *at)
    }

    pub(super) fn guide_picked(&self) -> bool {
        self.guide_pick().is_some()
    }

    fn pick_guide(&mut self, at: Option<At>) {
        self.guides.field = None;
        self.guides.pick = at.map(|a| (a, self.active_glyph.clone(), self.active_master.clone()));
        if at.is_some() {
            self.pick_part(None);
            (self.parts.open, self.live.open, self.selected_node, self.shell.coord) = (false, false, None, None);
            self.selected_nodes.clear();
        }
    }

    /// The knob that turns a guide, in the window.
    fn guide_knob(&self, g: &Guide) -> (f32, f32) {
        let ((x, y), d) = (self.last_canvas_transform.to_screen(g.origin), g.along());
        (x + d.x * KNOB, y - d.y * KNOB)
    }

    pub(super) fn holds_guide(&self) -> bool {
        self.guides.held.is_some()
    }

    /// A press on a ruler makes a guide; with the Contour tool a press on a guide picks it up.
    pub(super) fn press_guide(&mut self, x: f32, y: f32) -> bool {
        let t = self.last_canvas_transform;
        let at = t.to_font(x, y);
        let (ox, oy) = self.canvas_origin;
        let angle = if y < oy + RULER {
            0.0
        } else if x < ox + RULER {
            90.0
        } else {
            let picked = self.guide_pick().and_then(|p| self.guide(p).cloned());
            if let Some(g) = picked.filter(|g| !g.locked) {
                let (kx, ky) = self.guide_knob(&g);
                if (kx - x).hypot(ky - y) <= 9.0 {
                    self.guides.held = Some(Held { from: at, start: g.origin, turning: true, moved: false, new: false });
                    return true;
                }
            }
            self.pick_guide(None);
            if self.tool != ActiveTool::Contour {
                return false;
            }
            let off = |g: &Guide| g.nearest(at).dist(at) * t.scale.abs();
            let hit = self.guides_here().into_iter().filter(|(_, g)| off(g) <= 4.0).min_by(|a, b| off(&a.1).total_cmp(&off(&b.1)));
            let Some((which, g)) = hit else { return false };
            self.pick_guide(Some(which));
            self.guides.held = (!g.locked).then_some(Held { from: at, start: g.origin, turning: false, moved: false, new: false });
            self.status_hint = if g.locked { "This guide is locked".into() } else { "Guide: drag it, turn it at its knob, or drop it on a ruler to remove it".into() };
            return true;
        };
        self.project.push_undo();
        let at = Pt::new(at.x.round(), at.y.round());
        self.project.font_guides.push(Guide { is_font_guide: true, ..Guide::line("", at, angle) });
        self.pick_guide(Some(At::Font(self.project.font_guides.len() - 1)));
        self.guides.held = Some(Held { from: at, start: at, turning: false, moved: true, new: true });
        self.status_hint = "Guide: drag it into place; drop it on a ruler to remove it".into();
        true
    }

    pub(super) fn drag_guide(&mut self, x: f32, y: f32) -> bool {
        let (Some(mut held), Some(at)) = (self.guides.held, self.guide_pick()) else { return false };
        let t = self.last_canvas_transform;
        let p = t.to_font(x, y);
        if !held.moved {
            if p.dist(held.from) * t.scale.abs() < 3.0 {
                return true; // still a click
            }
            self.project.push_undo();
            held.moved = true;
        }
        self.guides.held = Some(held);
        let shift = self.shift_held;
        let Some(g) = self.guide_mut(at) else { return false };
        if held.turning {
            let d = p.sub(g.origin);
            if d.len() * t.scale.abs() > 4.0 {
                let a = d.y.atan2(d.x).to_degrees();
                let step = if shift { 15.0 } else { 0.5 };
                g.turn((a / step).round() * step);
            }
            self.status_hint = format!("Guide at {}°", g.angle_deg);
            return true;
        }
        let to = held.start.add(p.sub(held.from));
        g.origin = Pt::new(to.x.round(), to.y.round());
        self.status_hint = match g.orientation {
            GuideOrientation::Horizontal => format!("Guide at y {:.0}", g.origin.y),
            GuideOrientation::Vertical => format!("Guide at x {:.0}", g.origin.x),
            GuideOrientation::Diagonal => format!("Guide through ({:.0}, {:.0})", g.origin.x, g.origin.y),
        };
        true
    }

    /// Let go of the guide; on the ruler it came from it goes away.
    pub(super) fn drop_guide(&mut self) -> bool {
        let Some(held) = self.guides.held.take() else { return false };
        let ((x, y), (ox, oy)) = (self.pointer, self.canvas_origin);
        let Some(at) = self.guide_pick().filter(|_| held.moved && !held.turning) else { return true };
        let (top, left) = (y < oy + RULER, x < ox + RULER);
        let out = self.guide(at).is_some_and(|g| match g.orientation {
            GuideOrientation::Horizontal => top,
            GuideOrientation::Vertical => left,
            GuideOrientation::Diagonal => top || left,
        });
        if out {
            self.take_guide(at);
            if held.new {
                // Never put down: nothing to undo.
                self.project.undo_stack.pop();
            }
            self.status_hint = "Guide removed".into();
        }
        true
    }

    fn take_guide(&mut self, at: At) -> Option<Guide> {
        self.pick_guide(None);
        match at {
            At::Font(i) => (i < self.project.font_guides.len()).then(|| self.project.font_guides.remove(i)),
            At::Glyph(i) => {
                let l = self.active_layer_mut()?;
                (i < l.guides.len()).then(|| l.guides.remove(i))
            }
        }
    }

    fn change_guide(&mut self, f: impl FnOnce(&mut Guide)) {
        let Some(at) = self.guide_pick() else { return };
        self.project.push_undo();
        if let Some(g) = self.guide_mut(at) {
            f(g);
        }
    }

    pub(super) fn guide_key(&mut self, key: &str) -> Option<bool> {
        if self.shell.palette.is_some() {
            return None;
        }
        let at = self.guide_pick()?;
        if let Some((which, text)) = self.guides.field.clone() {
            match key {
                "escape" => self.guides.field = None,
                "enter" => match text.trim().trim_end_matches('°').parse::<f32>() {
                    Ok(v) if v.is_finite() && v.abs() < 1e6 => {
                        self.guides.field = None;
                        self.change_guide(|g| match which {
                            0 => g.origin.x = v,
                            1 => g.origin.y = v,
                            _ => g.turn(v),
                        });
                    }
                    _ => self.status_hint = "Type a number".into(),
                },
                _ => return None,
            }
            return Some(true);
        }
        let step = match key {
            "left" => Pt::new(-1.0, 0.0),
            "right" => Pt::new(1.0, 0.0),
            "up" => Pt::new(0.0, 1.0),
            "down" => Pt::new(0.0, -1.0),
            "escape" => {
                self.pick_guide(None);
                return Some(true);
            }
            "delete" => {
                if self.guide(at).is_some_and(|g| g.locked) {
                    self.status_hint = "This guide is locked".into();
                } else {
                    self.project.push_undo();
                    self.take_guide(at);
                    self.status_hint = "Guide removed".into();
                }
                return Some(true);
            }
            _ => return None,
        };
        if self.guide(at).is_some_and(|g| !g.locked) {
            let by = if self.shift_held { 10.0 } else { 1.0 };
            self.change_guide(|g| g.origin = g.origin.add(step.scale(by)));
        }
        Some(true)
    }

    pub(super) fn guide_click(&mut self, tag: u32) {
        let Some(at) = self.guide_pick() else { return };
        let Some(g) = self.guide(at).cloned() else { return };
        self.guides.field = None;
        match tag {
            t if t < TAG_LEVEL && !g.locked => {
                let which = (t - TAG_FIELD) as usize;
                let now = [g.origin.x, g.origin.y, g.angle_deg][which];
                (self.guides.field, self.caret_back) = (Some((which, format!("{now}"))), 0);
            }
            TAG_LEVEL | TAG_UPRIGHT | TAG_ITALIC if !g.locked => {
                let slant = self.project.master(&self.active_master).map_or(0.0, |m| m.metrics.italic_angle);
                self.change_guide(|g| g.turn(match tag {
                    TAG_LEVEL => 0.0,
                    TAG_UPRIGHT => 90.0,
                    _ => 90.0 + slant,
                }));
            }
            t if (TAG_SCOPE..TAG_LOCK).contains(&t) => self.move_guide(at, t - TAG_SCOPE),
            TAG_LOCK => self.change_guide(|g| g.locked = !g.locked),
            TAG_DELETE => drop(self.guide_key("delete")),
            TAG_CLOSE => self.pick_guide(None),
            _ => self.status_hint = "This guide is locked".into(),
        }
    }

    fn guide_scope(&self, at: At) -> u32 {
        match at {
            At::Glyph(_) => 2,
            At::Font(_) => u32::from(self.guide(at).is_some_and(|g| g.master.is_some())),
        }
    }

    fn move_guide(&mut self, at: At, scope: u32) {
        if self.guide_scope(at) == scope {
            return;
        }
        if scope == 2 && self.active_layer_mut().is_none() {
            self.status_hint = format!("{} is not drawn in {} yet", self.active_glyph, self.active_master);
            return;
        }
        self.project.push_undo();
        let Some(mut g) = self.take_guide(at) else { return };
        // The two places of a UFO write a guide differently.
        g.source.clear();
        (g.is_font_guide, g.master) = (scope < 2, (scope == 1).then(|| self.active_master.clone()));
        let to = match self.active_layer_mut().filter(|_| scope == 2) {
            Some(l) => {
                l.guides.push(g);
                At::Glyph(l.guides.len() - 1)
            }
            None => {
                self.project.font_guides.push(g);
                At::Font(self.project.font_guides.len() - 1)
            }
        };
        self.pick_guide(Some(to));
    }

    /// The point on a slanted guide next to `p`, when it is within `reach`.
    pub(super) fn slanted_guide(&self, p: Pt, reach: f32) -> Option<Pt> {
        self.guides_here()
            .into_iter()
            .filter(|(_, g)| g.orientation == GuideOrientation::Diagonal)
            .map(|(_, g)| g.nearest(p))
            .filter(|q| q.dist(p) <= reach)
            .min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)))
    }

    pub(super) fn draw_guides(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        let t = self.last_canvas_transform;
        let picked = self.guide_pick();
        for (at, g) in self.guides_here() {
            let on = picked == Some(at);
            let (sx, sy) = t.to_screen(g.origin);
            let col = if on { th.accent } else { th.sigma.mul_alpha(if g.locked { 0.45 } else { 0.75 }) };
            let (dx, dy) = (g.along().x, -g.along().y);
            // Clip the line to the canvas.
            let (mut lo, mut hi) = (-1e6f32, 1e6f32);
            for (p, d, a, b) in [(sx, dx, r.x, r.x + r.w), (sy, dy, r.y, r.y + r.h)] {
                if d.abs() < 1e-6 {
                    if p < a || p > b {
                        hi = lo;
                    }
                } else {
                    let (u, v) = ((a - p) / d, (b - p) / d);
                    lo = lo.max(u.min(v));
                    hi = hi.min(u.max(v));
                }
            }
            if lo >= hi {
                continue;
            }
            self.line(scene, root, sx + dx * lo, sy + dy * lo, sx + dx * hi, sy + dy * hi, col, if on { 1.6 } else { 1.0 });
            let inside = |x: f32, y: f32| x > r.x + RULER && x < r.x + r.w && y > r.y + RULER && y < r.y + r.h;
            if on && !g.locked {
                let (kx, ky) = self.guide_knob(&g);
                for (x, y, half, fill) in [(sx, sy, 4.0, th.accent), (kx, ky, 6.5, th.surface_bg)] {
                    if inside(x, y) {
                        scene.insert(Some(root), Rect::new(x - half, y - half, 2.0 * half, 2.0 * half), Primitive::Rect { fill, radius: half, border_color: Some(th.accent), border_width: 1.6 });
                    }
                }
            }
            if !g.name.is_empty() && inside(sx, sy) {
                self.text(scene, root, Rect::new(sx + 8.0, sy - 16.0, 160.0, 14.0), &g.name, 9.5, col, TextAlign::Left);
            }
        }
    }

    pub(super) fn build_guide_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        let Some(at) = self.guide_pick() else { return };
        let Some(g) = self.guide(at).cloned() else { return };
        self.card(scene, root, r, "GUIDE", th);
        self.button(scene, root, Rect::new(r.x + r.w - 76.0, r.y + 6.0, 64.0, 20.0), TAG_CLOSE, "Close", th.accent, th);
        let (x, w) = (r.x + 12.0, r.w - 24.0);
        let third = (w - 12.0) / 3.0;
        let slot = |i: usize, y: f32| Rect::new(x + i as f32 * (third + 6.0), y, third, 26.0);
        let mut y = r.y + 34.0;
        for (i, (name, v)) in [("X", g.origin.x), ("Y", g.origin.y), ("°", g.angle_deg)].into_iter().enumerate() {
            let f = slot(i, y);
            let typing = self.guides.field.as_ref().filter(|c| c.0 == i).map(|c| self.field_view(&c.1, 7));
            let id = scene.insert(Some(root), f, Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: Some(if typing.is_some() { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_FIELD + i as u32), true);
            self.text(scene, root, Rect::new(f.x + 7.0, f.y, 12.0, f.h), name, 9.5, th.text_muted, TextAlign::Left);
            let shown = typing.unwrap_or_else(|| format!("{}", (v * 100.0).round() / 100.0));
            self.text(scene, root, Rect::new(f.x + 16.0, f.y, f.w - 20.0, f.h), &shown, 11.5, th.text_primary, TextAlign::Center);
        }
        y += 34.0;
        for (i, name) in ["Level", "Upright", "Italic"].into_iter().enumerate() {
            self.button(scene, root, slot(i, y), TAG_LEVEL + i as u32, name, th.text_primary, th);
        }
        y += 36.0;
        self.text(scene, root, Rect::new(x, y, w, 18.0), "Shows in", 10.5, th.text_muted, TextAlign::Left);
        y += 20.0;
        let scope = self.guide_scope(at) as usize;
        for (i, name) in ["Whole font", "This master", "This glyph"].into_iter().enumerate() {
            let f = slot(i, y);
            let on = i == scope;
            let id = scene.insert(Some(root), f, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 10.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_SCOPE + i as u32), true);
            self.text(scene, root, f, name, 10.5, if on { th.accent } else { th.text_primary }, TextAlign::Center);
        }
        y += 36.0;
        let half = (w - 6.0) / 2.0;
        self.button(scene, root, Rect::new(x, y, half, 26.0), TAG_LOCK, if g.locked { "Unlock" } else { "Lock" }, th.accent, th);
        self.button(scene, root, Rect::new(x + half + 6.0, y, half, 26.0), TAG_DELETE, "Delete", th.accent, th);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (GlyphForgeApp, Scene) {
        let mut a = GlyphForgeApp::new();
        a.project.font_guides.clear();
        a.tool = ActiveTool::Contour;
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        (a, scene)
    }

    fn drag(a: &mut GlyphForgeApp, from: (f32, f32), to: (f32, f32)) {
        let cv = WidgetTag(TAG_CANVAS_SURFACE);
        a.pointer = from;
        a.handle_action(InputAction::Press { tag: cv });
        a.handle_drag(cv, to.0, to.1);
        a.pointer = to;
        a.handle_action(InputAction::Cancel { tag: cv });
    }

    fn click(a: &mut GlyphForgeApp, tag: u32) {
        a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
    }

    fn type_in(a: &mut GlyphForgeApp, tag: u32, text: &str) {
        click(a, tag);
        while a.text_field().is_some_and(|f| !f.is_empty()) {
            a.handle_backspace();
        }
        for c in text.chars() {
            a.handle_text(c);
        }
        a.handle_nav_key("enter");
    }

    #[test]
    fn a_guide_is_turned_typed_moved_to_the_glyph_and_deleted() {
        let (mut a, _) = app();
        let t = a.last_canvas_transform;
        let (ox, oy) = a.canvas_origin;
        let far = t.to_screen(Pt::new(1700.0, 900.0));
        drag(&mut a, (far.0, oy + 5.0), far);
        assert_eq!(a.project.font_guides[0].origin, Pt::new(1700.0, 900.0));
        let steps = a.project.undo_stack.len();
        // By the knob to 45 degrees, in steps with Shift.
        let knob = a.guide_knob(&a.project.font_guides[0].clone());
        a.shift_held = true;
        drag(&mut a, knob, (far.0 + 60.0, far.1 - 57.0));
        a.shift_held = false;
        assert_eq!((a.project.font_guides[0].angle_deg, a.project.undo_stack.len()), (45.0, steps + 1));
        type_in(&mut a, TAG_FIELD + 2, "-12");
        type_in(&mut a, TAG_FIELD, "1650.5");
        assert_eq!((a.project.font_guides[0].angle_deg, a.project.font_guides[0].origin.x), (168.0, 1650.5));
        a.handle_nav_key("up");
        assert_eq!(a.project.font_guides[0].origin.y, 901.0);
        click(&mut a, TAG_SCOPE + 1);
        assert_eq!(a.project.font_guides[0].master.as_ref(), Some(&a.active_master));
        click(&mut a, TAG_SCOPE + 2);
        let own = |a: &GlyphForgeApp| a.project.glyphs[&a.active_glyph].layers[&a.active_master].guides.clone();
        assert!(a.project.font_guides.is_empty() && own(&a)[0].master.is_none());
        // A locked one stays.
        click(&mut a, TAG_LOCK);
        a.handle_nav_key("delete");
        a.handle_nav_key("up");
        assert_eq!((own(&a).len(), own(&a)[0].origin.y), (1, 901.0));
        click(&mut a, TAG_LOCK);
        a.handle_nav_key("delete");
        assert!(own(&a).is_empty());
        assert!(a.handle_shortcut(true, false, "z") && own(&a).len() == 1);
        let _ = ox;
    }

    #[test]
    fn points_snap_to_a_slanted_guide_and_a_click_on_it_picks_it() {
        let (mut a, mut scene) = app();
        a.project.font_guides.push(Guide::line("lean", Pt::new(1700.0, 0.0), 45.0));
        let on = a.snap_pt(Pt::new(1902.0, 200.0));
        assert!((on.x - 1901.0).abs() < 0.6 && (on.y - 201.0).abs() < 0.6, "{on:?}");
        let steps = a.project.undo_stack.len();
        let at = a.last_canvas_transform.to_screen(Pt::new(1900.0, 200.0));
        drag(&mut a, at, at);
        assert!(a.guide_picked() && a.project.undo_stack.len() == steps);
        scene.clear();
        a.build_scene(&mut scene, 1440.0, 900.0);
        for tag in TAG_FIELD..=TAG_CLOSE {
            assert!(scene.find_tag(WidgetTag(tag)).is_some(), "{tag}");
        }
        // Another glyph keeps the guide of the font; the arrows move points once one is picked.
        a.selected_node = Some(NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 });
        assert!(!a.guide_picked());
    }
}
