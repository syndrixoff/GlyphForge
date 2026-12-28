//! The **Colour** tool: colour layers of a glyph on the canvas, and the card with its layers
//! and the palettes of the font.

use super::*;
use crate::color_fonts::{self as cf, TEXT_COLOR};
use crate::color_paint::{apply, compose, invert, ramp_colors, Fill, Gradient, Ink, Part, Shape};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub const TAG_COLOR_SPLIT: u32 = 2220;
pub const TAG_COLOR_ADD: u32 = 2221;
pub const TAG_COLOR_UP: u32 = 2222;
pub const TAG_COLOR_DOWN: u32 = 2223;
pub const TAG_COLOR_DELETE: u32 = 2224;
pub const TAG_COLOR_OPEN: u32 = 2225;
pub const TAG_PALETTE_PREV: u32 = 2226;
pub const TAG_PALETTE_NEXT: u32 = 2227;
pub const TAG_PALETTE_ADD: u32 = 2228;
pub const TAG_PALETTE_DROP: u32 = 2229;
pub const TAG_COLOR_ROW_BASE: u32 = 2240;
/// Swatches; the first one is the text colour, the last one adds a colour.
pub const TAG_SWATCH_BASE: u32 = 2250;
pub const TAG_CHANNEL_BASE: u32 = 2270;
/// Solid, linear, radial and sweep.
pub const TAG_FILL_BASE: u32 = 2274;
pub const TAG_FILL_EXTEND: u32 = 2278;
pub const TAG_STOP_REMOVE: u32 = 2279;
pub const TAG_RAMP: u32 = 2280;
/// Handles of the gradient on the canvas.
pub const TAG_GRADIENT_BASE: u32 = 2290;
pub const TAG_STOP_BASE: u32 = 2300;
const STOPS: usize = 32;
/// Height of the part of the card that has the gradient.
pub const FILL_H: f32 = 58.0;
const ROWS: usize = 4;
const SWATCHES: usize = 9;

#[derive(Default)]
pub struct ColorUi {
    /// Picked layer of the active glyph, counted from the bottom.
    pub layer: Option<usize>,
    pub palette: usize,
    pub entry: usize,
    /// Slider tracks on screen: red, green, blue, opacity.
    tracks: Vec<Rect>,
    /// Picked colour of the picked gradient.
    stop: usize,
    /// Bar with the colours of the gradient.
    ramp: Option<Rect>,
    /// Pictures of glyphs with gradients.
    pictures: RefCell<HashMap<u64, Arc<[u8]>>>,
}

pub(super) fn rgba(c: [u8; 4]) -> Color {
    Color::rgba(c[0], c[1], c[2], c[3])
}

impl GlyphForgeApp {
    fn color_layers(&self) -> &[Part] {
        self.project.color.layers.get(&self.active_glyph).map_or(&[], |l| l)
    }

    /// The picked layer, painted as in the active master.
    fn picked_part(&self) -> Option<Part> {
        crate::instances::colors_at(&self.project, &self.active_glyph, &self.active_master)?.get(self.colors.layer?).cloned()
    }

    fn picked_gradient(&self) -> Option<Gradient> {
        self.picked_part()?.gradient().cloned()
    }

    fn picked_layer_mut(&mut self) -> Option<&mut Part> {
        self.project.color.layers.get_mut(&self.active_glyph)?.get_mut(self.colors.layer?)
    }

    /// Give the picked gradient other numbers, in the active master only.
    fn set_picked_gradient(&mut self, g: Gradient) -> Option<()> {
        let there = Part { fill: Fill::Gradient(g), ..self.picked_part()? };
        let (master, home) = (self.active_master.clone(), self.active_master == self.project.default_master_name());
        self.picked_layer_mut()?.set_master(&master, home, &there);
        Some(())
    }

    /// Change what the gradient has in common in every master: its colours and how it goes on.
    fn change_picked_gradient(&mut self, f: impl Fn(&mut Gradient)) {
        if let Some(p) = self.picked_layer_mut() {
            p.everywhere(|p| {
                if let Fill::Gradient(g) = &mut p.fill {
                    f(g);
                }
            });
        }
    }

    /// Does the picked paint differ between masters?
    fn paint_varies(&self) -> bool {
        self.colors.layer.and_then(|i| self.color_layers().get(i)).is_some_and(|p| !p.own.is_empty())
    }

    /// The outline of a layer where it is shown.
    fn part_outline(&self, part: &Part) -> Vec<Vec<Pt>> {
        let Some(l) = crate::instances::layer_at(&self.project, &part.glyph, &self.active_master) else { return Vec::new() };
        let contours = crate::ttf_compiler::resolved_layer_contours(&self.project, &l, &self.active_master, 0);
        let place = |p: Pt| apply(&part.place, (p.x, p.y));
        contours.iter().map(|c| flatten_contour(c, 12).into_iter().map(place).map(|(x, y)| Pt::new(x, y)).collect()).collect()
    }

    /// Run a colour action on the active glyph, with undo.
    fn color_action(&mut self, id: &str, text: &str) -> bool {
        self.project.push_undo();
        match crate::actions::run(&mut self.project, id, text, std::slice::from_ref(&self.active_glyph)) {
            Ok(m) => {
                self.status_hint = m;
                true
            }
            Err(e) => {
                self.project.undo_stack.pop();
                self.status_hint = e;
                false
            }
        }
    }

    /// Draw a glyph with its colour layers; `false` when it has none.
    pub(super) fn fill_colored(&self, scene: &mut Scene, root: ElementId, glyph: &str, to_sx: &dyn Fn(f32) -> f32, to_sy: &dyn Fn(f32) -> f32, ink: Color) -> bool {
        let Some(layers) = crate::instances::colors_at(&self.project, glyph, &self.active_master) else {
            // Without layers a glyph shows its picture, if it has one that can be read.
            return !crate::color_fonts::strikes(&self.project.color, glyph).is_empty() && self.color_picture(scene, root, glyph, to_sx, to_sy, ink);
        };
        if layers.iter().any(|p| p.plain().is_none()) {
            self.color_picture(scene, root, glyph, to_sx, to_sy, ink);
            return true;
        }
        for p in layers.iter() {
            if let Some(l) = crate::instances::layer_at(&self.project, &p.glyph, &self.active_master) {
                self.fill_layer(scene, root, &l, to_sx, to_sy, self.project.color.rgba(self.colors.palette, p.plain().unwrap_or(TEXT_COLOR)).map_or(ink, rgba));
            }
        }
        true
    }

    /// Whether a glyph has no outline and is seen by its picture or colour layers alone.
    pub(super) fn only_picture(&self, glyph: &str, layer: &GlyphLayer) -> bool {
        layer.elements.iter().all(|e| e.contours.is_empty() && e.component_ref.is_none()) && crate::proof::color_bounds(&self.project, &self.active_master, glyph).is_some()
    }

    /// A small glyph in one colour, or its picture where it has nothing else.
    pub(super) fn fill_glyph(&self, scene: &mut Scene, root: ElementId, glyph: &str, layer: &GlyphLayer, to_sx: &dyn Fn(f32) -> f32, to_sy: &dyn Fn(f32) -> f32, ink: Color) {
        if !self.only_picture(glyph, layer) || !self.fill_colored(scene, root, glyph, to_sx, to_sy, ink) {
            self.fill_layer(scene, root, layer, to_sx, to_sy, ink);
        }
    }

    /// A glyph with gradients is painted to a picture, which is kept while nothing changes.
    fn color_picture(&self, scene: &mut Scene, root: ElementId, glyph: &str, to_sx: &dyn Fn(f32) -> f32, to_sy: &dyn Fn(f32) -> f32, ink: Color) -> bool {
        let Some(b) = crate::proof::color_bounds(&self.project, &self.active_master, glyph) else { return false };
        // Only what can be on screen.
        let (x0, y0) = (to_sx(b.0).floor().max(0.0), to_sy(b.3).floor().max(0.0));
        let (x1, y1) = (to_sx(b.2).ceil().min(4096.0), to_sy(b.1).ceil().min(2304.0));
        if x1 <= x0 || y1 <= y0 {
            return true; // off the screen
        }
        let k = (to_sx(1000.0) - to_sx(0.0)) / 1000.0;
        let to = [k, 0.0, 0.0, -k, to_sx(0.0) - x0, to_sy(0.0) - y0];
        let mut kept = self.colors.pictures.borrow_mut();
        let mut key = 0;
        let size = ((x1 - x0) as usize, (y1 - y0) as usize);
        let new = crate::proof::color_picture(&self.project, &self.active_master, glyph, self.colors.palette, [ink.r, ink.g, ink.b], &to, size, |k| {
            key = k;
            kept.contains_key(&k)
        });
        if let Some(px) = new {
            if kept.len() > 160 {
                kept.clear();
            }
            kept.insert(key, px.into());
        }
        let Some(px) = kept.get(&key) else { return false };
        scene.insert(Some(root), Rect::new(x0, y0, x1 - x0, y1 - y0), Primitive::ImageRgba { width: size.0 as u32, height: size.1 as u32, pixels: px.clone(), radius: 0.0 });
        true
    }

    /// Colour layers over the outline, and a line around the picked one.
    pub(super) fn draw_color_layers(&self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let t = self.last_canvas_transform;
        let (sx, sy) = (|v: f32| t.origin_x + v * t.scale, |v: f32| t.baseline_y - v * t.scale);
        self.fill_colored(scene, root, &self.active_glyph, &sx, &sy, th.glyph_stroke);
        for pts in self.picked_part().map(|p| self.part_outline(&p)).unwrap_or_default() {
            for k in 0..pts.len() {
                let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
                self.line(scene, root, sx(a.x), sy(a.y), sx(b.x), sy(b.y), th.accent, 2.2);
            }
        }
    }

    /// Handles of a gradient, in its own units, and what they are called.
    fn gradient_handles(&self, g: &Gradient) -> Vec<((f32, f32), &'static str)> {
        let unit = 1.0 / self.last_canvas_transform.scale.max(1e-4);
        match g.shape {
            Shape::Linear { from, to } => vec![(from, "First colour"), (to, "Last colour")],
            Shape::Radial { from, to, r1, .. } => {
                // The highlight starts in the middle: show it next to the centre, to have it at hand.
                let from = if from == to { (to.0 - 18.0 * unit, to.1 + 18.0 * unit) } else { from };
                vec![(to, "Centre"), ((to.0 + r1, to.1), "Size"), (from, "Highlight: where the first colour starts")]
            }
            Shape::Sweep { center, start, end } => {
                let at = |deg: f32, r: f32| (center.0 + r * unit * deg.to_radians().cos(), center.1 + r * unit * deg.to_radians().sin());
                vec![(center, "Centre"), (at(start, 60.0), "Angle of the first colour"), (at(end, 84.0), "Angle of the last colour")]
            }
        }
    }

    pub(super) fn draw_gradient_handles(&mut self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        let Some((part, g)) = self.picked_part().and_then(|p| Some((p.gradient()?.clone(), p))).map(|(g, p)| (p, g)) else { return };
        let (t, m) = (self.last_canvas_transform, compose(&part.place, &g.warp));
        let at = |p: (f32, f32)| {
            let (x, y) = apply(&m, p);
            t.to_screen(Pt::new(x, y))
        };
        let handles = self.gradient_handles(&g);
        if let Shape::Radial { from, r0, to, r1 } = g.shape {
            for (c, r) in [(from, r0), (to, r1)].into_iter().filter(|c| c.1 > 0.0) {
                let ring: Vec<(f32, f32)> = (0..=72).map(|i| (i as f32 * 5.0).to_radians()).map(|a| at((c.0 + r * a.cos(), c.1 + r * a.sin()))).collect();
                for (k, w) in ring.windows(2).enumerate() {
                    self.line(scene, root, w[0].0, w[0].1, w[1].0, w[1].1, if k % 2 == 0 { th.glyph_stroke } else { th.surface_bg }, 1.4);
                }
            }
        }
        let first = at(handles[0].0);
        for (p, _) in &handles[1..] {
            let p = at(*p);
            self.line(scene, root, first.0, first.1, p.0, p.1, th.surface_bg, 3.2);
            self.line(scene, root, first.0, first.1, p.0, p.1, th.glyph_stroke, 1.4);
        }
        let ends = [g.stops.first(), g.stops.last()].map(|s| s.map(|s| self.project.color.rgba(self.colors.palette, s.1.entry).map_or(th.glyph_stroke, rgba)));
        // First and last colour by handle; the others are plain.
        let fills = match g.shape {
            Shape::Linear { .. } => [ends[0], ends[1], None],
            Shape::Radial { .. } => [None, ends[1], ends[0]],
            Shape::Sweep { .. } => [None, ends[0], ends[1]],
        };
        for (i, (p, tip)) in handles.iter().enumerate() {
            let ((x, y), tag) = (at(*p), TAG_GRADIENT_BASE + i as u32);
            let r = 7.0 + self.hover_amt(tag) * 2.0;
            let rect = Rect::new(x - 12.0, y - 12.0, 24.0, 24.0);
            scene.insert(Some(root), rect, Primitive::Circle { cx: 12.0, cy: 12.0, radius: r + 2.0, fill: th.surface_bg, stroke: None });
            let id = scene.insert(Some(root), rect, Primitive::Circle { cx: 12.0, cy: 12.0, radius: r, fill: fills[i].unwrap_or(th.surface_elev), stroke: Some((th.accent, 2.0)) });
            scene.set_interactive(id, WidgetTag(tag), true);
            self.tooltips.push((tag, rect, tip.to_string(), false));
        }
    }

    /// Mouse down on a gradient handle, a colour of the bar, or the bar itself.
    pub(super) fn press_paint(&mut self, tag: u32) {
        let handle = (TAG_GRADIENT_BASE..TAG_GRADIENT_BASE + 3).contains(&tag);
        let stop = (TAG_STOP_BASE..TAG_STOP_BASE + STOPS as u32).contains(&tag);
        if !(handle || stop || tag == TAG_RAMP) || self.picked_gradient().is_none() {
            return;
        }
        self.project.push_undo();
        if stop {
            self.pick_stop((tag - TAG_STOP_BASE) as usize);
        } else if tag == TAG_RAMP {
            let (at, entry) = (self.ramp_at(self.pointer.0), self.colors.entry as u16);
            let mut new = 0;
            if let Some(g) = self.picked_gradient().filter(|g| g.stops.len() < STOPS) {
                new = g.stops.partition_point(|s| s.0 <= at);
                self.change_picked_gradient(|g| {
                    // Between the same two colours in the other masters.
                    let low = new.checked_sub(1).and_then(|i| g.stops.get(i)).map_or(0.0, |s| s.0);
                    let high = g.stops.get(new).map_or(1.0, |s| s.0);
                    g.stops.insert(new.min(g.stops.len()), (at.clamp(low, high.max(low)), Ink::new(entry)));
                });
            }
            self.pick_stop(new);
        }
    }

    fn ramp_at(&self, x: f32) -> f32 {
        self.colors.ramp.map_or(0.0, |r| (((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) * 100.0).round() / 100.0)
    }

    fn pick_stop(&mut self, i: usize) {
        self.colors.stop = i;
        let Some((at, ink)) = self.picked_gradient().and_then(|g| g.stops.get(i).copied()) else { return };
        if ink.entry != TEXT_COLOR {
            self.colors.entry = ink.entry as usize;
        }
        self.status_hint = format!("Gradient colour {} at {:.0}%: pick a swatch for it, or drag it", i + 1, at * 100.0);
    }

    pub(super) fn drag_paint(&mut self, tag: u32, x: f32, y: f32) -> bool {
        if tag == TAG_RAMP || (TAG_STOP_BASE..TAG_STOP_BASE + STOPS as u32).contains(&tag) {
            let (at, i) = (self.ramp_at(x), self.colors.stop);
            let Some(mut g) = self.picked_gradient().filter(|g| i < g.stops.len()) else { return false };
            if self.paint_varies() || self.active_master != self.project.default_master_name() {
                // The order of the colours is the same in every master.
                let low = i.checked_sub(1).map_or(0.0, |k| g.stops[k].0);
                let high = g.stops.get(i + 1).map_or(1.0, |s| s.0);
                g.stops[i].0 = at.clamp(low, high);
                self.set_picked_gradient(g);
                self.pick_stop(i);
                return true;
            }
            // Dragging past another colour changes their order.
            let ink = g.stops.remove(i).1;
            let new = g.stops.partition_point(|s| s.0 < at || (s.0 == at && i > 0));
            g.stops.insert(new, (at, ink));
            self.set_picked_gradient(g);
            self.pick_stop(new);
            return true;
        }
        if !(TAG_GRADIENT_BASE..TAG_GRADIENT_BASE + 3).contains(&tag) {
            return false;
        }
        let at = self.last_canvas_transform.to_font(x, y);
        let near = 10.0 / self.last_canvas_transform.scale.max(1e-4);
        let Some(place) = self.picked_part().map(|p| p.place) else { return false };
        let Some(mut g) = self.picked_gradient() else { return false };
        let Some(back) = invert(&compose(&place, &g.warp)) else { return false };
        let p = apply(&back, (at.x, at.y));
        let p = (p.0.round(), p.1.round());
        let angle = |c: (f32, f32)| ((p.1 - c.1).atan2(p.0 - c.0).to_degrees().rem_euclid(360.0)).round();
        match (&mut g.shape, tag - TAG_GRADIENT_BASE) {
            (Shape::Linear { from, .. }, 0) => *from = p,
            (Shape::Linear { to, .. }, _) => *to = p,
            (Shape::Radial { from, to, .. }, 0) => {
                (from.0, from.1) = (from.0 + p.0 - to.0, from.1 + p.1 - to.1);
                *to = p;
            }
            (Shape::Radial { to, r1, .. }, 1) => *r1 = (p.0 - to.0).hypot(p.1 - to.1).round().max(1.0),
            (Shape::Radial { from, to, .. }, _) => *from = if (p.0 - to.0).hypot(p.1 - to.1) < near { *to } else { p },
            (Shape::Sweep { center, .. }, 0) => *center = p,
            (Shape::Sweep { center, start, .. }, 1) => *start = angle(*center),
            (Shape::Sweep { center, end, .. }, _) => *end = Some(angle(*center)).filter(|a| *a > 0.0).unwrap_or(360.0),
        }
        self.set_picked_gradient(g);
        self.status_hint = g_text(self.picked_gradient().as_ref());
        if self.project.masters.len() > 1 {
            self.status_hint += &if self.active_master == self.project.default_master_name() { " in every master without its own".to_string() } else { format!(" in {} only", self.active_master) };
        }
        true
    }

    /// Kind of paint, what follows the last colour, and removing a colour.
    pub(super) fn fill_button(&mut self, tag: u32) {
        let Some((i, part)) = self.colors.layer.and_then(|i| Some((i, self.color_layers().get(i)?.clone()))) else {
            self.status_hint = "Pick a colour layer first".into();
            return;
        };
        if tag == TAG_FILL_EXTEND || tag == TAG_STOP_REMOVE {
            let at = self.colors.stop;
            if part.gradient().is_none_or(|g| tag == TAG_STOP_REMOVE && g.stops.len() < 3) {
                self.status_hint = if part.gradient().is_some() { "A gradient needs two colours" } else { "This layer has one colour: make it a gradient first" }.into();
                return;
            }
            self.project.push_undo();
            let Some(g) = part.gradient() else { return };
            if tag == TAG_FILL_EXTEND {
                let next = g.extend.next();
                self.change_picked_gradient(|g| g.extend = next);
                let what = ["the last colour goes on", "it repeats", "it runs back and forth"][next as usize];
                self.status_hint = format!("After the gradient ends, {}", what);
            } else {
                self.change_picked_gradient(|g| {
                    g.stops.remove(at.min(g.stops.len() - 1));
                });
                self.pick_stop(at.saturating_sub(1));
            }
            return;
        }
        let kind = (tag - TAG_FILL_BASE) as usize;
        let inks = part.fill.inks();
        if kind == 0 {
            self.color_action("color_set", &format!("{} {}", i, inks[0].text()));
            return;
        }
        let colors = match part.gradient() {
            Some(g) => {
                let stops: Vec<String> = g.stops.iter().map(|(at, ink)| format!("{}@{}", ink.text(), at)).collect();
                format!("{} extend={}", stops.join(" "), g.extend.name())
            }
            // To the next colour of the palette.
            None => {
                let n = self.project.color.entries();
                let next = (0..n).cycle().skip(if inks[0].entry == TEXT_COLOR { 0 } else { inks[0].entry as usize + 1 }).take(n).find(|e| *e != inks[0].entry as usize);
                format!("{} {}", inks[0].text(), next.map_or("#ffffff".to_string(), |e| e.to_string()))
            }
        };
        if self.color_action("color_gradient", &format!("{} {} {}", i, ["", "linear", "radial", "sweep"][kind], colors)) {
            self.pick_stop(0);
            self.status_hint = "Drag the handles on the glyph, and the colours on the bar".into();
        }
    }

    /// Pick the topmost colour layer under the mouse.
    pub(super) fn press_color(&mut self, x: f32, y: f32) -> bool {
        let at = self.last_canvas_transform.to_font(x, y);
        let holds = |part: &Part| {
            let mut wind = 0;
            for pts in self.part_outline(part) {
                for k in 0..pts.len() {
                    let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
                    if (a.y > at.y) != (b.y > at.y) && at.x < a.x + (b.x - a.x) * (at.y - a.y) / (b.y - a.y) {
                        wind += if b.y > a.y { 1 } else { -1 };
                    }
                }
            }
            wind != 0
        };
        let hit = self.color_layers().iter().rposition(holds);
        self.pick_layer(hit);
        true
    }

    fn pick_layer(&mut self, layer: Option<usize>) {
        self.colors.layer = layer;
        self.colors.stop = 0;
        if let Some(p) = self.picked_part() {
            if let Some(e) = p.fill.inks().first().map(|i| i.entry).filter(|e| *e != TEXT_COLOR) {
                self.colors.entry = e as usize;
            }
            self.status_hint = format!("Colour layer {}: {}", layer.unwrap_or(0), p.glyph);
        }
    }

    pub(super) fn delete_color_layer(&mut self) -> bool {
        let Some(i) = self.colors.layer.take() else { return false };
        self.color_action("color_remove", &i.to_string())
    }

    pub(super) fn move_color_layer(&mut self, up: bool) -> bool {
        let Some(i) = self.colors.layer else { return false };
        let to = if up { i + 1 } else { i.wrapping_sub(1) };
        if to < self.color_layers().len() && self.color_action("color_move", &format!("{} {}", i, to)) {
            self.colors.layer = Some(to);
        }
        true
    }

    fn swatch_start(&self) -> usize {
        self.colors.entry.saturating_sub(SWATCHES - 2)
    }

    pub(super) fn color_button(&mut self, tag: u32) {
        let palettes = self.project.color.palettes.len();
        match tag {
            TAG_COLOR_SPLIT => {
                if self.color_action("color_split", "") {
                    self.pick_layer(Some(0));
                    self.status_hint = format!("{} colour layers made", self.color_layers().len());
                }
            }
            TAG_COLOR_ADD => {
                self.project.push_undo();
                if self.project.color.palettes.is_empty() {
                    let _ = crate::actions::run(&mut self.project, "palette_add", "", &[]);
                }
                let e = self.colors.entry.min(self.project.color.entries().saturating_sub(1)) as u16;
                match cf::add_own_layer(&mut self.project, &self.active_glyph, e) {
                    Ok(name) => {
                        self.pick_layer(Some(self.color_layers().len() - 1));
                        self.status_hint = format!("Added layer {}: open it to draw its shape", name);
                    }
                    Err(e) => {
                        self.project.undo();
                        self.status_hint = e;
                    }
                }
            }
            TAG_COLOR_UP | TAG_COLOR_DOWN => {
                if !self.move_color_layer(tag == TAG_COLOR_UP) {
                    self.status_hint = "Pick a colour layer first".into();
                }
            }
            TAG_COLOR_DELETE => {
                if !self.delete_color_layer() {
                    self.status_hint = "Pick a colour layer first".into();
                }
            }
            TAG_COLOR_OPEN => match self.picked_part().map(|p| p.glyph.clone()) {
                Some(g) => {
                    self.active_glyph = g.clone();
                    self.colors.layer = None;
                    self.tool = ActiveTool::Contour;
                    self.status_hint = format!("Editing {}", g);
                }
                None => self.status_hint = "Pick a colour layer first".into(),
            },
            TAG_PALETTE_PREV => self.colors.palette = self.colors.palette.min(palettes).saturating_sub(1),
            TAG_PALETTE_NEXT => self.colors.palette = (self.colors.palette + 1).min(palettes.saturating_sub(1)),
            TAG_PALETTE_ADD => {
                if self.color_action("palette_add", "") {
                    self.colors.palette = self.project.color.palettes.len() - 1;
                }
            }
            TAG_PALETTE_DROP => {
                if self.color_action("palette_remove", &self.colors.palette.to_string()) {
                    self.colors.palette = self.colors.palette.saturating_sub(1);
                }
            }
            t if (TAG_COLOR_ROW_BASE..TAG_COLOR_ROW_BASE + ROWS as u32).contains(&t) => {
                self.pick_layer(Some(self.layer_rows().0.saturating_sub((t - TAG_COLOR_ROW_BASE) as usize)));
            }
            t => {
                // A swatch: give its colour to the picked layer.
                let slot = (t - TAG_SWATCH_BASE) as usize;
                if slot > 0 {
                    let entry = self.swatch_start() + slot - 1;
                    if entry >= self.project.color.entries() {
                        let from = self.project.color.rgba(self.colors.palette, self.colors.entry as u16).unwrap_or([62, 99, 221, 255]);
                        self.project.push_undo();
                        match self.project.color.add_entry(from) {
                            Ok(e) => (self.colors.entry, self.status_hint) = (e as usize, "Colour added: set it with the sliders".into()),
                            Err(e) => self.status_hint = e,
                        }
                    } else {
                        self.colors.entry = entry;
                    }
                }
                let (stop, entry) = (self.colors.stop, if slot == 0 { TEXT_COLOR } else { self.colors.entry as u16 });
                if self.picked_gradient().is_some_and(|g| stop < g.stops.len()) {
                    self.project.push_undo();
                    self.change_picked_gradient(|g| g.stops[stop].1 = Ink::new(entry));
                } else if let Some(i) = self.colors.layer {
                    let word = if slot == 0 { "text".to_string() } else { self.colors.entry.to_string() };
                    self.color_action("color_set", &format!("{} {}", i, word));
                }
            }
        }
    }

    /// Set red, green, blue or opacity of the picked palette colour from the mouse.
    pub(super) fn slide_channel(&mut self, i: usize, x: f32) -> bool {
        let Some(r) = self.colors.tracks.get(i) else { return false };
        let v = (((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) * 255.0).round() as u8;
        let (pal, entry) = (self.colors.palette, self.colors.entry);
        let Some(mut c) = self.project.color.rgba(pal, entry as u16) else { return false };
        c[i] = v;
        if let Err(e) = self.project.color.set_entry(pal, entry, c) {
            self.status_hint = e;
            return false;
        }
        self.status_hint = format!("Colour {} is {}", entry, cf::hex_text(c));
        true
    }

    /// Topmost layer in the card and how many rows are shown.
    fn layer_rows(&self) -> (usize, usize) {
        let n = self.color_layers().len();
        let top = self.colors.layer.map_or(n, |i| (i + ROWS).min(n)).max(ROWS.min(n));
        (top.saturating_sub(1), n.min(ROWS))
    }

    fn draw_ramp(&self, scene: &mut Scene, root: ElementId, r: Rect, g: &Gradient, radius: f32, th: StudioTheme) {
        let (w, h, ink) = (r.w.max(1.0) as usize, r.h.max(1.0) as usize, th.glyph_stroke);
        let row = ramp_colors(g, &self.project.color, self.colors.palette, [ink.r, ink.g, ink.b], w);
        let pixels: Vec<u8> = (0..h).flat_map(|_| row.iter().flatten().copied()).collect();
        scene.insert(Some(root), r, Primitive::ImageRgba { width: w as u32, height: h as u32, pixels: pixels.into(), radius });
    }

    /// How the picked layer is painted: the kind, and the colours of a gradient.
    fn build_fill_row(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        self.colors.ramp = None;
        self.line(scene, root, r.x + 12.0, r.y + 2.0, r.x + r.w - 12.0, r.y + 2.0, th.border_subtle, 1.0);
        self.text(scene, root, Rect::new(r.x + 12.0, r.y + 10.0, 60.0, 16.0), "PAINT", 10.5, th.text_muted, TextAlign::Left);
        let gradient = self.picked_gradient();
        let kind = self.picked_part().map(|_| gradient.as_ref().map_or(0, |g| match g.shape {
            Shape::Linear { .. } => 1,
            Shape::Radial { .. } => 2,
            Shape::Sweep { .. } => 3,
        }));
        let mut bx = r.x + r.w - 8.0;
        for (tag, icon, tip) in [
            (TAG_STOP_REMOVE, Icon::Minus, "Remove the picked colour of the gradient"),
            (TAG_FILL_EXTEND, Icon::Repeat, "After the end: go on, repeat, or run back"),
            (TAG_FILL_BASE + 3, Icon::PaintSweep, "Gradient around a point"),
            (TAG_FILL_BASE + 2, Icon::PaintRadial, "Round gradient"),
            (TAG_FILL_BASE + 1, Icon::PaintLinear, "Straight gradient"),
            (TAG_FILL_BASE, Icon::PaintSolid, "One colour"),
        ] {
            bx -= 27.0;
            let b = Rect::new(bx, r.y + 5.0, 26.0, 26.0);
            let on = kind == Some(tag.wrapping_sub(TAG_FILL_BASE)) || (tag == TAG_FILL_EXTEND && gradient.as_ref().is_some_and(|g| g.extend != crate::color_paint::Extend::Pad));
            if on {
                scene.insert(Some(root), b, Primitive::Rect { fill: th.accent_soft, radius: 9.0, border_color: Some(th.accent_border), border_width: 1.0 });
            }
            self.icon_button(scene, root, b, tag, icon, tip, th, if on { th.accent } else { th.text_secondary }, false);
        }
        let bar = Rect::new(r.x + 20.0, r.y + 37.0, (r.w - 40.0).floor(), 12.0);
        let Some(g) = gradient else {
            let note = if kind.is_some() { "One colour: choose a gradient above" } else { "Pick a layer to paint it" };
            self.text(scene, root, Rect::new(r.x + 12.0, r.y + 34.0, r.w - 24.0, 18.0), note, 11.0, th.text_secondary, TextAlign::Left);
            return;
        };
        self.colors.ramp = Some(bar);
        self.draw_ramp(scene, root, bar, &g, 6.0, th);
        let id = scene.insert(Some(root), bar, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 6.0, border_color: Some(th.border_strong), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(TAG_RAMP), true);
        self.tooltips.push((TAG_RAMP, bar, "Click to add a colour".into(), false));
        for (i, (at, ink)) in g.stops.iter().take(STOPS).enumerate() {
            let tag = TAG_STOP_BASE + i as u32;
            let (x, on) = (bar.x + bar.w * at, i == self.colors.stop);
            let rect = Rect::new(x - 10.0, bar.y - 4.0, 20.0, 20.0);
            let fill = self.project.color.rgba(self.colors.palette, ink.entry).map_or(th.glyph_stroke, rgba);
            let radius = if on { 8.0 } else { 6.5 } + self.hover_amt(tag);
            let id = scene.insert(Some(root), rect, Primitive::Circle { cx: 10.0, cy: 10.0, radius, fill, stroke: Some((if on { th.accent } else { th.surface_elev }, 2.4)) });
            scene.set_interactive(id, WidgetTag(tag), true);
            self.tooltips.push((tag, rect, format!("{:.0}%", at * 100.0), false));
        }
    }

    pub(super) fn build_color_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 16.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        self.text(scene, root, Rect::new(r.x + 12.0, r.y + 10.0, 110.0, 16.0), "COLOUR LAYERS", 10.5, th.text_muted, TextAlign::Left);
        let mut bx = r.x + r.w - 8.0;
        for (tag, icon, tip) in [
            (TAG_COLOR_DELETE, Icon::Minus, "Remove the picked layer (Delete)"),
            (TAG_COLOR_DOWN, Icon::ChevronDown, "Move the layer down"),
            (TAG_COLOR_UP, Icon::ChevronUp, "Move the layer up"),
            (TAG_COLOR_OPEN, Icon::Pen, "Open the layer to draw its shape"),
            (TAG_COLOR_ADD, Icon::Plus, "Add a layer from this glyph's shape"),
            (TAG_COLOR_SPLIT, Icon::Layers, "Split every shape into a colour layer"),
        ] {
            bx -= 27.0;
            self.icon_button(scene, root, Rect::new(bx, r.y + 5.0, 26.0, 26.0), tag, icon, tip, th, th.text_secondary, false);
        }
        let layers = self.color_layers().to_vec();
        let (top, shown) = self.layer_rows();
        for slot in 0..shown {
            let i = top - slot;
            let tag = TAG_COLOR_ROW_BASE + slot as u32;
            let row = Rect::new(r.x + 6.0, r.y + 34.0 + slot as f32 * 23.0, r.w - 12.0, 21.0);
            let (on, hv) = (self.colors.layer == Some(i), self.hover_amt(tag));
            let id = scene.insert(
                Some(root),
                row,
                Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) }, radius: 9.0, border_color: on.then_some(th.accent_border), border_width: 1.0 },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            let first = layers[i].fill.inks()[0];
            let c = self.project.color.rgba(self.colors.palette, first.entry).map(|c| [c[0], c[1], c[2], (c[3] as f32 * first.alpha).round() as u8]);
            let chip = Rect::new(row.x + 8.0, row.y + 4.0, 20.0, 13.0);
            let mut what = c.map_or("text colour".into(), cf::hex_text);
            if let Some(g) = layers[i].gradient() {
                self.draw_ramp(scene, root, chip, g, 5.0, th);
                what = g_text(Some(g)).split(' ').next().unwrap_or("").to_string();
            }
            let fill = if layers[i].gradient().is_some() { Color::rgba(0, 0, 0, 0) } else { c.map_or(th.glyph_stroke, rgba) };
            scene.insert(Some(root), chip, Primitive::Rect { fill, radius: 5.0, border_color: Some(th.border_strong), border_width: 1.0 });
            let name: String = layers[i].glyph.chars().take(22).collect();
            self.text(scene, root, Rect::new(row.x + 36.0, row.y, 140.0, row.h), &name, 11.0, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(row.x + 166.0, row.y, row.w - 176.0, row.h), &what, 10.0, th.text_secondary, TextAlign::Right);
        }
        if layers.is_empty() {
            let kept = self.project.color.raw.contains_key("COLR");
            let notes = if kept { ["These colour layers use rare effects. They", "are kept as they are and cannot be edited."] } else { ["No colour layers yet: split the shapes", "of the glyph, or add a layer."] };
            for (i, n) in notes.into_iter().enumerate() {
                self.text(scene, root, Rect::new(r.x + 12.0, r.y + 42.0 + i as f32 * 18.0, r.w - 24.0, 18.0), n, 11.0, th.text_secondary, TextAlign::Left);
            }
        }

        // Palettes of the font
        self.build_fill_row(scene, root, Rect::new(r.x, r.y + 130.0, r.w, FILL_H), th);
        let py = r.y + 132.0 + FILL_H;
        self.line(scene, root, r.x + 12.0, py, r.x + r.w - 12.0, py, th.border_subtle, 1.0);
        let count = self.project.color.palettes.len();
        self.colors.palette = self.colors.palette.min(count.saturating_sub(1));
        self.colors.entry = self.colors.entry.min(self.project.color.entries().saturating_sub(1));
        let title = if count == 0 { "NO PALETTE".to_string() } else { format!("PALETTE {} OF {}", self.colors.palette + 1, count) };
        self.text(scene, root, Rect::new(r.x + 12.0, py + 8.0, 130.0, 16.0), &title, 10.5, th.text_muted, TextAlign::Left);
        let mut bx = r.x + r.w - 8.0;
        for (tag, icon, tip) in [
            (TAG_PALETTE_DROP, Icon::Minus, "Remove this palette"),
            (TAG_PALETTE_ADD, Icon::Plus, "Add a palette, for example for dark mode"),
            (TAG_PALETTE_NEXT, Icon::ChevronRight, "Next palette"),
            (TAG_PALETTE_PREV, Icon::ChevronLeft, "Previous palette"),
        ] {
            bx -= 27.0;
            self.icon_button(scene, root, Rect::new(bx, py + 3.0, 26.0, 26.0), tag, icon, tip, th, th.text_secondary, false);
        }
        let entries = self.project.color.entries();
        let (first, sw) = (self.swatch_start(), (r.w - 24.0) / (SWATCHES + 1) as f32);
        for slot in 0..=SWATCHES {
            let entry = (first + slot).wrapping_sub(1);
            if slot > 0 && entry > entries {
                break;
            }
            let tag = TAG_SWATCH_BASE + slot as u32;
            let hv = self.hover_amt(tag);
            let b = Rect::new(r.x + 12.0 + slot as f32 * sw + 1.0, py + 33.0, sw - 4.0, sw - 4.0);
            let color = if slot == 0 { Some(th.glyph_stroke) } else { self.project.color.rgba(self.colors.palette, entry as u16).map(rgba) };
            let on = slot > 0 && entry == self.colors.entry && entries > 0;
            let id = scene.insert(
                Some(root),
                b,
                Primitive::Rect { fill: color.unwrap_or(th.surface_elev), radius: 8.0, border_color: Some(if on { th.accent } else { th.border_strong.lerp(th.accent, hv) }), border_width: if on { 2.4 } else { 1.0 } },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            if color.is_none() {
                draw_icon(scene, root, Icon::Plus, b, 13.0, th.text_secondary, 1.6);
            }
            let tip = match (slot, color) {
                (0, _) => "Text colour".to_string(),
                (_, None) => "Add a colour".to_string(),
                _ => format!("Colour {}", entry),
            };
            self.tooltips.push((tag, b, tip, false));
        }
        // Sliders of the picked colour
        self.colors.tracks.clear();
        let Some(c) = self.project.color.rgba(self.colors.palette, self.colors.entry as u16) else { return };
        for (i, (name, col)) in [("Red", th.err), ("Green", th.ok), ("Blue", th.accent), ("Opacity", th.text_secondary)].into_iter().enumerate() {
            let y = py + 63.0 + i as f32 * 21.0;
            let track = Rect::new(r.x + 66.0, y, r.w - 116.0, 20.0);
            self.colors.tracks.push(track);
            let tag = TAG_CHANNEL_BASE + i as u32;
            let hv = self.hover_amt(tag);
            let at = track.x + track.w * c[i] as f32 / 255.0;
            self.text(scene, root, Rect::new(r.x + 12.0, y, 52.0, 20.0), name, 10.5, th.text_secondary, TextAlign::Left);
            let value = if i == 3 { format!("{:.0}%", c[3] as f32 / 2.55) } else { c[i].to_string() };
            self.text(scene, root, Rect::new(r.x + r.w - 48.0, y, 36.0, 20.0), &value, 10.5, th.text_primary, TextAlign::Right);
            let bar = |w: f32, fill: Color| (Rect::new(track.x, y + 8.0, w.max(1.0), 4.0), Primitive::Rect { fill, radius: 2.0, border_color: None, border_width: 0.0 });
            for (rect, p) in [bar(track.w, th.recessed_bg), bar(at - track.x, col)] {
                scene.insert(Some(root), rect, p);
            }
            scene.insert(Some(root), Rect::new(at - 8.0, y + 2.0, 16.0, 16.0), Primitive::Circle { cx: 8.0, cy: 8.0, radius: 5.5 + hv, fill: th.surface_elev, stroke: Some((col, 2.0)) });
            let hit = scene.insert(Some(root), track, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 0.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(hit, WidgetTag(tag), true);
        }
    }
}

fn g_text(g: Option<&Gradient>) -> String {
    g.map(|g| Fill::Gradient(g.clone()).text()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_layers_are_split_picked_painted_and_moved() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        let shapes = vec![Contour::rect(0.0, 0.0, 200.0, 700.0), Contour::rect(300.0, 0.0, 500.0, 700.0)];
        for l in a.project.glyphs.get_mut("A").unwrap().layers.values_mut() {
            l.elements = vec![Element::outline("o", shapes.clone())];
        }
        (a.tool, a.active_glyph) = (ActiveTool::Colour, "A".into());
        a.build_scene(&mut scene, 1440.0, 900.0);
        let click = |a: &mut GlyphForgeApp, tag: u32| {
            a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
        };
        click(&mut a, TAG_COLOR_SPLIT);
        assert_eq!(a.color_layers().len(), 2);
        a.build_scene(&mut scene, 1440.0, 900.0);
        a.pointer = a.last_canvas_transform.to_screen(Pt::new(400.0, 300.0));
        a.handle_action(InputAction::Press { tag: WidgetTag(TAG_CANVAS_SURFACE) });
        assert_eq!((a.colors.layer, a.colors.entry), (Some(1), 1));
        click(&mut a, TAG_SWATCH_BASE + 4);
        assert_eq!(a.color_layers()[1].plain(), Some(3));
        // Red all the way up in one drag, one undo step.
        let r = a.colors.tracks[0];
        let steps = a.project.undo_stack.len();
        a.pointer = (r.x, r.y);
        a.handle_action(InputAction::Press { tag: WidgetTag(TAG_CHANNEL_BASE) });
        assert!(a.handle_drag(WidgetTag(TAG_CHANNEL_BASE), r.x + r.w, r.y));
        assert_eq!(a.project.color.rgba(0, 3).unwrap()[0], 255);
        assert_eq!(a.project.undo_stack.len(), steps + 1);
        assert!(a.handle_nav_key("down"));
        assert_eq!((a.color_layers()[0].plain(), a.colors.layer), (Some(3), Some(0)));
        click(&mut a, TAG_SWATCH_BASE);
        assert_eq!(a.color_layers()[0].plain(), Some(TEXT_COLOR));
        // A gradient: made, its end dragged on the canvas, a colour added on the bar and moved.
        click(&mut a, TAG_SWATCH_BASE + 2);
        click(&mut a, TAG_FILL_BASE + 1);
        a.build_scene(&mut scene, 1440.0, 900.0);
        let drag = |a: &mut GlyphForgeApp, tag: u32, from: (f32, f32), to: (f32, f32)| {
            a.pointer = from;
            a.handle_action(InputAction::Press { tag: WidgetTag(tag) });
            assert!(a.handle_drag(WidgetTag(tag), to.0, to.1));
        };
        let t = a.last_canvas_transform;
        drag(&mut a, TAG_GRADIENT_BASE + 1, t.to_screen(Pt::new(400.0, 700.0)), t.to_screen(Pt::new(500.0, 350.0)));
        assert_eq!(g_text(a.picked_gradient().as_ref()), "linear from=400,0 to=500,350 1@0 2@1");
        // In another master the same handle changes that master only.
        let home = std::mem::replace(&mut a.active_master, "Black".into());
        drag(&mut a, TAG_GRADIENT_BASE + 1, t.to_screen(Pt::new(500.0, 350.0)), t.to_screen(Pt::new(450.0, 700.0)));
        assert_eq!(g_text(a.picked_gradient().as_ref()), "linear from=400,0 to=450,700 1@0 2@1");
        a.active_master = home;
        assert_eq!(g_text(a.picked_gradient().as_ref()), "linear from=400,0 to=500,350 1@0 2@1");
        a.picked_layer_mut().unwrap().own.clear();
        let bar = a.colors.ramp.unwrap();
        drag(&mut a, TAG_RAMP, (bar.x + bar.w * 0.25, bar.y), (bar.x + bar.w * 0.5, bar.y));
        click(&mut a, TAG_SWATCH_BASE + 5);
        assert_eq!((g_text(a.picked_gradient().as_ref()).as_str(), a.colors.stop), ("linear from=400,0 to=500,350 1@0 4@0.5 2@1", 1));
        click(&mut a, TAG_FILL_EXTEND);
        click(&mut a, TAG_FILL_BASE + 2);
        click(&mut a, TAG_STOP_REMOVE);
        assert_eq!(g_text(a.picked_gradient().as_ref()), "radial from=400,350 r0=0 to=400,350 r1=350 extend=repeat 4@0.5 2@1");
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.colors.pictures.borrow().len(), 2, "one per state shown");
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.colors.pictures.borrow().len(), 2, "the picture is kept");
        click(&mut a, TAG_FILL_BASE);
        assert_eq!(a.color_layers()[0].plain(), Some(4));
        assert!(a.handle_nav_key("delete"));
        assert_eq!(a.color_layers().len(), 1);
        click(&mut a, TAG_COLOR_ADD);
        a.build_scene(&mut scene, 1440.0, 900.0);
        click(&mut a, TAG_COLOR_OPEN);
        assert!(a.active_glyph.starts_with("A.color"));
    }
}
