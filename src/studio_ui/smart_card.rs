//! The card for smart components: sliders for the axes of the glyph itself, with its drawings to
//! choose from, or for the axes of the components it uses.

use super::*;
use crate::smart::{home, GlyphAxis, Place};

/// Sliders, one for each axis shown.
pub const TAG_SMART: u32 = 1160;
const SLIDERS: usize = 8;
/// Drawings of the glyph, or its smart components.
const TAG_ROW: u32 = 1168;
const ROWS: usize = 8;
const TAG_DRAW_HERE: u32 = 1176;
const TAG_REMOVE: u32 = 1177;
const TAG_ALL: u32 = 1178;
const TAG_OPEN_PART: u32 = 1179;
const TAG_MORE_ROWS: u32 = 1180;
const TAG_MORE_AXES: u32 = 1181;
const TAG_SIDE: u32 = 1182;
const TAG_FOLD: u32 = 1183;
const W: f32 = 264.0;

#[derive(Default)]
pub struct SmartUi {
    folded: bool,
    /// The components of a glyph that has axes too.
    parts: bool,
    /// Sliders of a component change it in this master only.
    one: bool,
    /// Where the open master stood in the list when it was last seen there.
    master_at: usize,
    /// The glyph the rest is about.
    glyph: String,
    layer: String,
    /// Where the sliders of the glyph's own axes are.
    pub place: Place,
    /// Which smart component, counted among them.
    pick: usize,
    rows: usize,
    axes: usize,
    tracks: Vec<Rect>,
}

impl GlyphForgeApp {
    /// Smart components of the drawing: the element and the glyph it uses.
    fn smart_parts(&self) -> Vec<(usize, String)> {
        let Some(l) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)) else { return Vec::new() };
        let has = |r: &String| self.project.glyphs.get(r).is_some_and(|g| !g.smart.axes.is_empty());
        l.elements.iter().enumerate().filter_map(|(i, e)| e.component_ref.clone().filter(has).map(|r| (i, r))).collect()
    }

    /// Go back to the master where a drawing on glyph axes cannot be shown, and keep the card in
    /// step with the glyph.
    pub(super) fn settle_smart(&mut self) {
        let of = home(&self.project, &self.active_master).to_string();
        // A master that was renamed or removed, also by undo: the one in its place is open now.
        match self.project.masters.iter().position(|m| m.name == of) {
            Some(i) => self.smart.master_at = i,
            None => {
                let i = self.smart.master_at.min(self.project.masters.len().saturating_sub(1));
                if let Some(m) = self.project.masters.get(i) {
                    self.active_master = m.name.clone();
                    self.selected_node = None;
                    self.selected_nodes.clear();
                }
            }
        }
        let of = home(&self.project, &self.active_master).to_string();
        if of != self.active_master {
            let there = self.project.glyphs.get(&self.active_glyph).is_some_and(|g| g.layers.contains_key(&self.active_master));
            let whole = matches!(self.tool, ActiveTool::Kerning | ActiveTool::Hints | ActiveTool::Colour | ActiveTool::Instructions);
            if !there || whole || self.tab != WorkspaceTab::GlyphStudio {
                self.active_master = of;
                self.selected_node = None;
                self.selected_nodes.clear();
            }
        }
        let new = self.smart.glyph != self.active_glyph;
        if new {
            self.smart = SmartUi { folded: self.smart.folded, one: self.smart.one, master_at: self.smart.master_at, glyph: self.active_glyph.clone(), ..Default::default() };
        }
        let Some(g) = self.project.glyphs.get(&self.active_glyph) else { return };
        if new || self.smart.layer != self.active_master {
            self.smart.place = g.smart.places.get(&self.active_master).cloned().unwrap_or_default();
            self.smart.layer = self.active_master.clone();
        }
        self.smart.place = g.smart.full(&self.smart.place);
        if g.smart.axes.is_empty() {
            self.smart.parts = true;
        }
        self.smart.pick = self.smart.pick.min(self.smart_parts().len().saturating_sub(1));
    }

    /// The axes the sliders are for, with their values.
    fn smart_axes(&self) -> Vec<(GlyphAxis, f32)> {
        let Some(g) = self.project.glyphs.get(&self.active_glyph) else { return Vec::new() };
        let (axes, at) = if self.smart.parts {
            let Some((i, part)) = self.smart_parts().into_iter().nth(self.smart.pick) else { return Vec::new() };
            (&self.project.glyphs[&part].smart, g.layers[&self.active_master].elements[i].location.clone())
        } else {
            (&g.smart, self.smart.place.clone())
        };
        let at = axes.full(&at);
        axes.axes.iter().map(|a| (a.clone(), at[&a.name])).collect()
    }

    fn act_smart(&mut self, id: &str, input: &str) {
        self.project.push_undo();
        let done = crate::actions::run(&mut self.project, id, input, std::slice::from_ref(&self.active_glyph));
        self.status_hint = done.unwrap_or_else(|e| {
            self.project.undo_stack.pop();
            e
        });
    }

    fn show_layer(&mut self, key: String) {
        self.active_master = key;
        self.selected_node = None;
        self.selected_nodes.clear();
        self.pen_active_contour = None;
        self.status_hint = format!("Drawing {}", self.active_master);
    }

    /// The drawings of the glyph in this master: the master itself first.
    fn smart_drawings(&self) -> Vec<String> {
        let of = home(&self.project, &self.active_master);
        let places = self.project.glyphs.get(&self.active_glyph).into_iter().flat_map(|g| g.smart.places.keys());
        std::iter::once(of.to_string()).chain(places.filter(|k| home(&self.project, k) == of).cloned()).collect()
    }

    pub(super) fn smart_click(&mut self, tag: u32) {
        let i = (tag.saturating_sub(TAG_ROW)) as usize + self.smart.rows * ROWS;
        match tag {
            TAG_ROW..TAG_DRAW_HERE if self.smart.parts => {
                if let Some((_, part)) = self.smart_parts().get(i) {
                    self.status_hint = format!("Sliders set the component of {}", part);
                    (self.smart.pick, self.smart.axes) = (i, 0);
                }
            }
            TAG_ROW..TAG_DRAW_HERE => {
                if let Some(key) = self.smart_drawings().get(i).cloned() {
                    self.show_layer(key);
                }
            }
            TAG_DRAW_HERE => {
                let at = self.smart.place.clone();
                self.act_smart("glyph_place", &crate::smart::place_text(&at));
                let of = home(&self.project, &self.active_master).to_string();
                let key = self.project.glyphs.get(&self.active_glyph).map(|g| g.smart.key(&of, &at));
                if let Some(key) = key.filter(|k| *k != of && self.project.glyphs[&self.active_glyph].layers.contains_key(k)) {
                    let said = std::mem::take(&mut self.status_hint);
                    self.show_layer(key);
                    self.status_hint = said;
                }
            }
            TAG_REMOVE => {
                let at = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.smart.places.get(&self.active_master)).cloned();
                match at {
                    Some(at) => self.act_smart("remove_glyph_place", &crate::smart::place_text(&at)),
                    None => self.status_hint = "Choose a drawing on the axes first; that of the master stays".into(),
                }
            }
            TAG_ALL => self.smart.one = !self.smart.one,
            TAG_OPEN_PART => {
                if let Some((_, part)) = self.smart_parts().into_iter().nth(self.smart.pick) {
                    self.show_layer(home(&self.project, &self.active_master).to_string());
                    self.status_hint = format!("Opened {}", part);
                    self.active_glyph = part;
                }
            }
            TAG_MORE_ROWS => {
                let n = if self.smart.parts { self.smart_parts().len() } else { self.smart_drawings().len() };
                self.smart.rows = (self.smart.rows + 1) % n.div_ceil(ROWS).max(1);
            }
            TAG_MORE_AXES => self.smart.axes = (self.smart.axes + 1) % self.smart_axes().len().div_ceil(SLIDERS).max(1),
            TAG_SIDE => (self.smart.parts, self.smart.rows, self.smart.axes) = (!self.smart.parts, 0, 0),
            TAG_FOLD => self.smart.folded = !self.smart.folded,
            _ => {}
        }
    }

    pub(super) fn press_smart(&mut self, tag: u32) {
        if (TAG_SMART..TAG_ROW).contains(&tag) {
            if self.smart.parts {
                self.project.push_undo();
            }
            self.drag_smart(tag, self.pointer.0);
        }
    }

    pub(super) fn drag_smart(&mut self, tag: u32, x: f32) -> bool {
        let Some(i) = tag.checked_sub(TAG_SMART).filter(|i| *i < SLIDERS as u32) else { return false };
        let Some(r) = self.smart.tracks.get(i as usize).copied() else { return false };
        let Some((a, _)) = self.smart_axes().into_iter().nth(self.smart.axes * SLIDERS + i as usize) else { return false };
        let v = a.min + (a.max - a.min) * ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        // Whole numbers, or hundredths on a short axis.
        let v = if a.max - a.min >= 20.0 { v.round() } else { (v * 100.0).round() / 100.0 }.clamp(a.min, a.max);
        self.status_hint = format!("{} = {}", a.name, v);
        if !self.smart.parts {
            self.smart.place.insert(a.name, v);
            return true;
        }
        let Some((at, part)) = self.smart_parts().into_iter().nth(self.smart.pick) else { return false };
        let (glyph, layer, one) = (self.active_glyph.clone(), self.active_master.clone(), self.smart.one);
        let Some(g) = self.project.glyphs.get_mut(&glyph) else { return false };
        // The same component in the other layers: by its count among those of the same glyph.
        let same = |e: &Element| e.component_ref.as_deref() == Some(part.as_str());
        let nth = g.layers.get(&layer).map_or(0, |l| l.elements[..at].iter().filter(|e| same(e)).count());
        for (_, l) in g.layers.iter_mut().filter(|(k, _)| !one || **k == layer) {
            if let Some(e) = l.elements.iter_mut().filter(|e| same(e)).nth(nth) {
                e.location.insert(a.name.clone(), v);
            }
        }
        crate::smart::fill(&mut self.project, &glyph);
        true
    }

    /// The shape between the drawings, as lines over the canvas.
    fn draw_smart_shape(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let Some(g) = self.project.glyphs.get(&self.active_glyph).filter(|_| !self.smart.parts) else { return };
        let own = g.smart.places.get(&self.active_master).cloned().unwrap_or(g.smart.default_place());
        let Some(m) = self.project.master(&self.active_master).filter(|_| self.smart.place != own) else { return };
        let t = self.last_canvas_transform;
        for c in crate::smart::outline_at(&self.project, g, &m.name, &m.location, &self.smart.place) {
            let p = flatten_contour(&c, 12);
            for i in 0..p.len() {
                let ((ax, ay), (bx, by)) = (t.to_screen(p[i]), t.to_screen(p[(i + 1) % p.len()]));
                self.line(scene, root, ax, ay, bx, by, th.sigma, 1.8);
            }
        }
    }

    fn smart_chip(&self, scene: &mut Scene, root: ElementId, r: Rect, tag: u32, label: &str, on: bool, th: StudioTheme) {
        let hv = self.hover_amt(tag);
        let fill = if on { th.accent_soft } else { th.surface_elev.lerp(th.accent_soft, hv) };
        let id = scene.insert(Some(root), r, Primitive::Rect { fill, radius: 10.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(tag), true);
        self.text(scene, root, Rect::new(r.x + 10.0, r.y, r.w - 20.0, r.h), label, 11.0, th.text_primary, TextAlign::Left);
    }

    pub(super) fn build_smart_card(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, th: StudioTheme) {
        self.smart.tracks.clear();
        let axes = self.smart_axes();
        let own = self.project.glyphs.get(&self.active_glyph).is_some_and(|g| !g.smart.axes.is_empty());
        let parts = self.smart_parts();
        if !own && parts.is_empty() {
            return;
        }
        if !self.smart.folded {
            self.draw_smart_shape(scene, root, th);
        }
        let short = |t: &str, n: usize| if t.chars().count() > n { t.chars().take(n - 1).chain(['…']).collect() } else { t.to_string() };
        let of = home(&self.project, &self.active_master).to_string();
        let rows: Vec<(String, bool)> = if self.smart.parts {
            parts.iter().enumerate().map(|(i, (e, r))| (format!("{}  {}", e + 1, r), i == self.smart.pick)).collect()
        } else {
            let name = |k: &String| if *k == of { format!("{}, as the master", of) } else { k[of.len()..].trim_start_matches(" @ ").to_string() };
            self.smart_drawings().iter().map(|k| (name(k), *k == self.active_master)).collect()
        };
        let pages = (rows.len().div_ceil(ROWS).max(1), axes.len().div_ceil(SLIDERS).max(1));
        (self.smart.rows, self.smart.axes) = (self.smart.rows.min(pages.0 - 1), self.smart.axes.min(pages.1 - 1));
        let rows: Vec<_> = rows.into_iter().skip(self.smart.rows * ROWS).take(ROWS).collect();
        let axes: Vec<_> = axes.into_iter().skip(self.smart.axes * SLIDERS).take(SLIDERS).collect();
        let both = own && !parts.is_empty();
        let more = |n: usize| if n > 1 { 26.0 } else { 0.0 };
        let h = if self.smart.folded { 34.0 } else { 38.0 + rows.len() as f32 * 28.0 + more(pages.0) + 4.0 + axes.len() as f32 * 26.0 + more(pages.1) + 38.0 };
        let id = self.glass(scene, root, Rect::new(x, y, W, h), 16.0, th.border_strong, th);
        scene.set_interactive(id, WidgetTag(TAG_TITLEBAR_DRAG + 9), false);
        self.text(scene, root, Rect::new(x + 14.0, y + 8.0, 130.0, 18.0), if self.smart.parts { "SMART COMPONENTS" } else { "GLYPH AXES" }, 10.5, th.text_muted, TextAlign::Left);
        let (icon, tip) = if self.smart.folded { (Icon::ChevronDown, "Show the sliders") } else { (Icon::ChevronUp, "Fold the card") };
        self.icon_button(scene, root, Rect::new(x + W - 34.0, y + 4.0, 26.0, 26.0), TAG_FOLD, icon, tip, th, th.text_secondary, false);
        if self.smart.folded {
            return;
        }
        if both {
            self.smart_chip(scene, root, Rect::new(x + W - 108.0, y + 6.0, 70.0, 22.0), TAG_SIDE, if self.smart.parts { "Own axes" } else { "Parts" }, false, th);
        }
        let mut cy = y + 36.0;
        for (i, (label, on)) in rows.iter().enumerate() {
            self.smart_chip(scene, root, Rect::new(x + 8.0, cy, W - 16.0, 25.0), TAG_ROW + i as u32, &short(label, 36), *on, th);
            cy += 28.0;
        }
        if pages.0 > 1 {
            self.smart_chip(scene, root, Rect::new(x + 8.0, cy, W - 16.0, 22.0), TAG_MORE_ROWS, &format!("More  ({}/{})", self.smart.rows + 1, pages.0), false, th);
            cy += 26.0;
        }
        cy += 4.0;
        for (i, (a, v)) in axes.iter().enumerate() {
            let track = Rect::new(x + 104.0, cy, W - 164.0, 22.0);
            self.smart.tracks.push(track);
            let tag = TAG_SMART + i as u32;
            let at = track.x + track.w * ((v - a.min) / (a.max - a.min).max(1e-6)).clamp(0.0, 1.0);
            self.text(scene, root, Rect::new(x + 14.0, cy, 86.0, 22.0), &short(&a.name, 14), 11.0, th.text_secondary, TextAlign::Left);
            let value = format!("{:.2}", v);
            self.text(scene, root, Rect::new(x + W - 54.0, cy, 42.0, 22.0), value.trim_end_matches('0').trim_end_matches('.'), 11.0, th.text_primary, TextAlign::Right);
            for (w, fill) in [(track.w, th.recessed_bg), (at - track.x, th.sigma)] {
                scene.insert(Some(root), Rect::new(track.x, cy + 9.0, w.max(1.0), 4.0), Primitive::Rect { fill, radius: 2.0, border_color: None, border_width: 0.0 });
            }
            let hv = self.hover_amt(tag);
            scene.insert(Some(root), Rect::new(at - 9.0, cy + 2.0, 18.0, 18.0), Primitive::Circle { cx: 9.0, cy: 9.0, radius: 6.0 + hv, fill: th.surface_elev, stroke: Some((th.sigma, 2.0)) });
            let hit = scene.insert(Some(root), track, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 0.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(hit, WidgetTag(tag), true);
            cy += 26.0;
        }
        if pages.1 > 1 {
            self.smart_chip(scene, root, Rect::new(x + 8.0, cy, W - 16.0, 22.0), TAG_MORE_AXES, &format!("More axes  ({}/{})", self.smart.axes + 1, pages.1), false, th);
            cy += 26.0;
        }
        let half = (W - 22.0) / 2.0;
        let [left, right] = [x + 8.0, x + 14.0 + half].map(|at| Rect::new(at, cy + 4.0, half, 26.0));
        if self.smart.parts {
            self.smart_chip(scene, root, left, TAG_ALL, if self.smart.one { "This drawing" } else { "All masters" }, !self.smart.one, th);
            self.smart_chip(scene, root, right, TAG_OPEN_PART, "Open its glyph", false, th);
        } else {
            self.smart_chip(scene, root, left, TAG_DRAW_HERE, "Draw at this place", false, th);
            self.smart_chip(scene, root, right, TAG_REMOVE, "Remove drawing", false, th);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart::tests::{font, right};

    #[test]
    fn sliders_place_components_and_show_the_shape_between_drawings() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        a.project = font();
        (a.active_glyph, a.active_master) = ("n".into(), "Regular".into());
        a.build_scene(&mut scene, 1440.0, 900.0);
        let click = |a: &mut GlyphForgeApp, scene: &mut Scene, tag: u32| {
            a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
            a.build_scene(scene, 1440.0, 900.0);
        };
        // The second component, in every master, then in this one.
        click(&mut a, &mut scene, TAG_ROW + 1);
        let steps = a.project.undo_stack.len();
        let slide = |a: &mut GlyphForgeApp, part: f32| {
            let r = a.smart.tracks[0];
            a.pointer = (r.x, r.y + 5.0);
            a.handle_action(InputAction::Press { tag: WidgetTag(TAG_SMART) });
            assert!(a.handle_drag(WidgetTag(TAG_SMART), r.x + r.w * part, r.y));
        };
        slide(&mut a, 1.0);
        assert_eq!((right(&a.project, "n", "Regular"), right(&a.project, "n", "Black")), (800.0, 1100.0));
        assert_eq!(a.project.undo_stack.len(), steps + 1);
        click(&mut a, &mut scene, TAG_ALL);
        slide(&mut a, 0.0);
        assert_eq!((right(&a.project, "n", "Regular"), right(&a.project, "n", "Black")), (500.0, 1100.0));
        // The first one kept its value.
        assert_eq!(a.project.glyphs["n"].layers["Regular"].elements[0].location["Bar_Width"], 50.0);
        // Open the part: its own drawings, and a new one where the slider is.
        click(&mut a, &mut scene, TAG_OPEN_PART);
        assert_eq!((a.active_glyph.as_str(), a.smart.parts), ("part", false));
        slide(&mut a, 0.5);
        click(&mut a, &mut scene, TAG_DRAW_HERE);
        assert_eq!(a.active_master, "Regular @ Bar_Width=50", "{}", a.status_hint);
        assert_eq!(right(&a.project, "part", "Regular @ Bar_Width=50"), 250.0);
        click(&mut a, &mut scene, TAG_REMOVE);
        assert_eq!((a.active_master.as_str(), a.project.glyphs["part"].smart.places.len()), ("Regular", 3));
        // Another glyph or tab goes back to the master.
        click(&mut a, &mut scene, TAG_ROW + 1);
        assert_eq!(a.active_master, "Regular @ Bar_Width=100");
        a.active_glyph = "n".into();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.active_master, "Regular");
    }
}
