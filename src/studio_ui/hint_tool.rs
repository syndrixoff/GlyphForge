//! The **Hints** tool: stem hints on the canvas, alignment zones along its left edge, and the
//! card in the inspector.

use super::*;
use crate::hints;
use crate::model::Hint;
use crate::tt_hinter::{BlueZone, FontHints};

pub const TAG_HINT_AUTO: u32 = 2200;
pub const TAG_HINT_KIND: u32 = 2201;
pub const TAG_HINT_DELETE: u32 = 2202;
pub const TAG_HINT_CLEAR: u32 = 2203;
pub const TAG_ZONE_MEASURE: u32 = 2204;
pub const TAG_ZONE_AUTO: u32 = 2205;
pub const TAG_HINT_ROW_BASE: u32 = 2210;
const ROWS: usize = 6;
/// Width of the strip for alignment zones, right of the ruler.
const STRIP: f32 = 92.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintPick {
    Hint(usize),
    Zone(usize),
}

#[derive(Debug, Clone, PartialEq)]
enum HintDrag {
    /// An edge of the picked hint; `true` for the upper one.
    Edge(bool),
    /// The whole picked hint: where it was taken and what it was.
    Whole(Pt, Hint),
    /// A new hint between two points.
    New(Pt, Pt),
    /// A line of the picked zone; `true` for the overshoot.
    Zone(bool),
}

#[derive(Default)]
pub struct HintUi {
    pub pick: Option<HintPick>,
    drag: Option<HintDrag>,
    /// Zones and stems of the font as measured, and what they were measured from.
    font: Option<(String, FontHints)>,
}

impl GlyphForgeApp {
    fn hint_font(&mut self) -> FontHints {
        let p = &self.project;
        let key = format!("{}|{}|{}|{}|{}", self.active_master, p.family_name, p.glyphs.len(), p.undo_stack.len(), hints::to_text(&p.hinting));
        if self.hint.font.as_ref().map(|f| &f.0) != Some(&key) {
            self.hint.font = Some((key, hints::font_hints(p, &self.active_master)));
        }
        self.hint.font.as_ref().map(|f| f.1.clone()).unwrap_or(FontHints { upm: 1000, zones: Vec::new(), std_stem: 0, std_v: 0, upright: 0, exact: false })
    }

    fn own_hints(&self) -> &[Hint] {
        self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)).map_or(&[], |l| &l.hints)
    }

    /// The hints of the glyph and whether they were set by hand.
    fn shown_hints(&mut self) -> (Vec<Hint>, bool) {
        if !self.own_hints().is_empty() {
            return (self.own_hints().to_vec(), true);
        }
        let font = self.hint_font();
        let layer = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master));
        (layer.map(|l| hints::automatic(&self.project, l, &self.active_master, &font)).unwrap_or_default(), false)
    }

    /// Before the first change the automatic hints become the glyph's own.
    fn take_over_hints(&mut self) {
        let (list, own) = self.shown_hints();
        if !own {
            if let Some(l) = self.active_layer_mut() {
                l.hints = list;
            }
        }
    }

    fn master_zones(&mut self) -> Vec<BlueZone> {
        match self.project.hinting.get(&self.active_master).filter(|s| !s.zones.is_empty()) {
            Some(s) => s.zones.clone(),
            None => self.hint_font().zones,
        }
    }

    /// Move a coordinate to the nearest outline point within a few pixels, else to a whole unit.
    fn snap_hint(&self, v: f32, vertical: bool) -> f32 {
        let reach = 8.0 / self.last_canvas_transform.scale.abs().max(1e-5);
        let Some(l) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)) else { return v.round() };
        let g = hints::outline(&self.project, Vec::new(), l, &self.active_master, 1000.0);
        let near = g.contours.iter().flatten().map(|p| if vertical { p.0 } else { p.1 } as f32).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
        near.filter(|n| self.snapping_enabled && (n - v).abs() <= reach).unwrap_or_else(|| v.round())
    }

    pub(super) fn press_hint(&mut self, x: f32, y: f32) -> bool {
        let t = self.last_canvas_transform;
        let at = t.to_font(x, y);
        let reach = 6.0 / t.scale.abs().max(1e-5);
        if x < self.canvas_origin.0 + RULER + STRIP {
            // The strip on the left: alignment zones.
            let zones = self.master_zones();
            let line = |z: &BlueZone, shoot: bool| ((if shoot { z.shoot } else { z.flat }) as f32 - at.y).abs();
            let hit = (0..zones.len()).flat_map(|i| [(i, false), (i, true)]).filter(|(i, s)| line(&zones[*i], *s) <= reach).min_by(|a, b| line(&zones[a.0], a.1).total_cmp(&line(&zones[b.0], b.1)));
            self.project.push_undo();
            let s = self.project.hinting.entry(self.active_master.clone()).or_default();
            if s.zones.is_empty() {
                s.zones = zones;
            }
            let (i, shoot) = hit.unwrap_or_else(|| {
                let v = at.y.round() as i16;
                s.zones.push(BlueZone { flat: v, shoot: v, top: v > 0 });
                (s.zones.len() - 1, true)
            });
            self.hint.pick = Some(HintPick::Zone(i));
            self.hint.drag = Some(HintDrag::Zone(shoot));
            self.status_hint = "Zone: drag the flat line or the overshoot; Delete removes it".into();
            return true;
        }
        let (list, _) = self.shown_hints();
        let across = |h: &Hint| if h.is_vertical { at.x } else { at.y };
        let edge = |h: &Hint, upper: bool| (if upper { h.edges().1 } else { h.edges().0 }).map_or(f32::MAX, |e| (e - across(h)).abs());
        let hit = (0..list.len()).flat_map(|i| [(i, false), (i, true)]).filter(|(i, u)| edge(&list[*i], *u) <= reach).min_by(|a, b| {
            // An edge shared by two hints belongs to the picked one.
            let rank = |x: &(usize, bool)| edge(&list[x.0], x.1) - if self.hint.pick == Some(HintPick::Hint(x.0)) { 0.01 } else { 0.0 };
            rank(a).total_cmp(&rank(b))
        });
        if let Some((i, upper)) = hit {
            self.project.push_undo();
            self.take_over_hints();
            self.hint.pick = Some(HintPick::Hint(i));
            self.hint.drag = Some(HintDrag::Edge(upper));
            self.status_hint = format!("Hint {}", list[i].text());
            return true;
        }
        if let Some(HintPick::Hint(i)) = self.hint.pick {
            if let Some(h) = list.get(i).filter(|h| matches!(h.edges(), (Some(a), Some(b)) if (a..=b).contains(&across(h)))) {
                self.project.push_undo();
                self.take_over_hints();
                self.hint.drag = Some(HintDrag::Whole(at, h.clone()));
                return true;
            }
        }
        self.hint.drag = Some(HintDrag::New(at, at));
        true
    }

    pub(super) fn drag_hint(&mut self, x: f32, y: f32) -> bool {
        let at = self.last_canvas_transform.to_font(x, y);
        let Some(drag) = self.hint.drag.clone() else { return false };
        match drag {
            HintDrag::New(a, _) => {
                let vertical = (at.x - a.x).abs() > (at.y - a.y).abs();
                let (p, q) = if vertical { (a.x, at.x) } else { (a.y, at.y) };
                self.status_hint = format!("New {} hint, {:.0} thick", if vertical { "vertical" } else { "horizontal" }, (self.snap_hint(p, vertical) - self.snap_hint(q, vertical)).abs());
                self.hint.drag = Some(HintDrag::New(a, at));
            }
            HintDrag::Zone(shoot) => {
                let v = at.y.round().clamp(-16000.0, 16000.0) as i16;
                let Some(HintPick::Zone(i)) = self.hint.pick else { return false };
                let Some(z) = self.project.hinting.get_mut(&self.active_master).and_then(|s| s.zones.get_mut(i)) else { return false };
                if shoot {
                    z.shoot = v;
                } else {
                    (z.shoot, z.flat) = (z.shoot.saturating_add(v - z.flat), v);
                }
                if z.shoot != z.flat {
                    z.top = z.shoot > z.flat;
                }
                self.status_hint = format!("Zone {}", hints::zone_text(z));
            }
            HintDrag::Edge(_) | HintDrag::Whole(..) => {
                let Some(HintPick::Hint(i)) = self.hint.pick else { return false };
                let Some(mut h) = self.own_hints().get(i).cloned() else { return false };
                let v = if h.is_vertical { at.x } else { at.y };
                match drag {
                    HintDrag::Edge(upper) => h.set_edge(upper, self.snap_hint(v, h.is_vertical)),
                    HintDrag::Whole(from, start) => {
                        let by = v - if h.is_vertical { from.x } else { from.y };
                        let lo = self.snap_hint(start.position + by, h.is_vertical);
                        h = Hint::new(h.is_vertical, lo, start.width);
                    }
                    _ => {}
                }
                self.status_hint = format!("Hint {}", h.text());
                if let Some(slot) = self.active_layer_mut().and_then(|l| l.hints.get_mut(i)) {
                    *slot = h;
                }
            }
        }
        true
    }

    pub(super) fn drop_hint(&mut self) -> bool {
        let Some(drag) = self.hint.drag.take() else { return false };
        match drag {
            HintDrag::New(a, b) => {
                let vertical = (b.x - a.x).abs() > (b.y - a.y).abs();
                let (p, q) = if vertical { (a.x, b.x) } else { (a.y, b.y) };
                if (p - q).abs() * self.last_canvas_transform.scale < 5.0 {
                    // A click: pick the thinnest hint under it.
                    let (list, _) = self.shown_hints();
                    let holds = |h: &Hint| matches!(h.edges(), (Some(lo), Some(hi)) if (lo..=hi).contains(&if h.is_vertical { a.x } else { a.y }));
                    self.hint.pick = (0..list.len()).filter(|&i| holds(&list[i])).min_by(|&i, &j| list[i].width.total_cmp(&list[j].width)).map(HintPick::Hint);
                    return true;
                }
                let (p, q) = (self.snap_hint(p, vertical), self.snap_hint(q, vertical));
                if p == q {
                    return true;
                }
                self.project.push_undo();
                self.take_over_hints();
                let h = Hint::new(vertical, p.min(q), (p - q).abs());
                self.status_hint = format!("Added hint {}", h.text());
                let Some(l) = self.active_layer_mut() else { return true };
                let i = l.hints.iter().position(|x| *x == h).unwrap_or_else(|| {
                    l.hints.push(h);
                    l.hints.len() - 1
                });
                self.hint.pick = Some(HintPick::Hint(i));
            }
            HintDrag::Zone(_) => {
                let Some(s) = self.project.hinting.get_mut(&self.active_master) else { return true };
                match hints::check_zones(s.zones.clone()) {
                    Ok(z) => {
                        let held = match self.hint.pick {
                            Some(HintPick::Zone(i)) => s.zones.get(i).cloned(),
                            _ => None,
                        };
                        self.hint.pick = held.and_then(|h| z.iter().position(|x| *x == h)).map(HintPick::Zone);
                        s.zones = z;
                    }
                    Err(e) => {
                        self.project.undo();
                        self.hint.pick = None;
                        self.status_hint = format!("Zone put back: {}", e);
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Delete the picked hint or zone.
    pub(super) fn delete_hint(&mut self) -> bool {
        let Some(pick) = self.hint.pick.take() else { return false };
        self.project.push_undo();
        match pick {
            HintPick::Hint(i) => {
                self.take_over_hints();
                if let Some(l) = self.active_layer_mut().filter(|l| i < l.hints.len()) {
                    l.hints.remove(i);
                }
                self.status_hint = if self.own_hints().is_empty() { "No hints left: automatic again".into() } else { "Hint deleted".into() };
            }
            HintPick::Zone(i) => {
                let zones = self.master_zones();
                let s = self.project.hinting.entry(self.active_master.clone()).or_default();
                s.zones = zones;
                if i < s.zones.len() {
                    s.zones.remove(i);
                }
                self.project.hinting.retain(|_, s| !s.is_empty());
                self.status_hint = "Zone deleted".into();
            }
        }
        true
    }

    pub(super) fn nudge_hint(&mut self, dx: f32, dy: f32) -> bool {
        let Some(HintPick::Hint(i)) = self.hint.pick else { return false };
        self.project.push_undo();
        self.take_over_hints();
        if let Some(h) = self.active_layer_mut().and_then(|l| l.hints.get_mut(i)) {
            h.position += if h.is_vertical { dx } else { dy };
            let text = h.text();
            self.status_hint = format!("Hint {}", text);
        }
        true
    }

    pub(super) fn hint_button(&mut self, tag: u32) {
        let glyph = [self.active_glyph.clone()];
        let master = self.active_master.clone();
        let (id, text) = match tag {
            TAG_HINT_AUTO => ("autohint", master),
            TAG_HINT_CLEAR => ("clear_hints", master),
            TAG_ZONE_MEASURE => ("zones", format!("{} measure", master)),
            TAG_ZONE_AUTO => ("zones", format!("{} auto", master)),
            TAG_HINT_DELETE => {
                if !self.delete_hint() {
                    self.status_hint = "Pick a hint or a zone first".into();
                }
                return;
            }
            TAG_HINT_KIND => {
                let Some(HintPick::Hint(i)) = self.hint.pick else {
                    self.status_hint = "Pick a hint first".into();
                    return;
                };
                self.project.push_undo();
                self.take_over_hints();
                let std = self.hint_font().std_stem.max(20) as f32;
                if let Some(h) = self.active_layer_mut().and_then(|l| l.hints.get_mut(i)) {
                    // Stem, then only its top edge, then only the bottom one, then a stem again.
                    *h = match h.edges() {
                        (Some(_), Some(hi)) => Hint::edge(h.is_vertical, hi, true),
                        (None, Some(hi)) => Hint::edge(h.is_vertical, hi, false),
                        (lo, _) => Hint::new(h.is_vertical, lo.unwrap_or(0.0), std),
                    };
                    let text = h.text();
                    self.status_hint = format!("Hint {}", text);
                }
                return;
            }
            t => {
                self.hint.pick = Some(HintPick::Hint(self.hint_row_start() + (t - TAG_HINT_ROW_BASE) as usize));
                return;
            }
        };
        self.project.push_undo();
        self.hint.pick = None;
        self.status_hint = crate::actions::run(&mut self.project, id, &text, &glyph).unwrap_or_else(|e| e);
    }

    /// First hint in the card: the picked one stays in view.
    fn hint_row_start(&self) -> usize {
        match self.hint.pick {
            Some(HintPick::Hint(i)) => (i + 1).saturating_sub(ROWS),
            _ => 0,
        }
    }

    pub(super) fn draw_hints(&mut self, scene: &mut Scene, root: ElementId, area: Rect, th: StudioTheme) {
        let t = self.last_canvas_transform;
        let (sx, sy) = (|v: f32| t.origin_x + v * t.scale, |v: f32| t.baseline_y - v * t.scale);
        let (left, top) = (area.x + RULER, area.y + RULER);
        let (right, bottom) = (area.x + area.w, area.y + area.h);
        let mut plate = |r: Rect, fill: Color| {
            let (x0, y0) = (r.x.max(left), r.y.max(top));
            let (x1, y1) = ((r.x + r.w).min(right), (r.y + r.h).min(bottom));
            if x1 > x0 && y1 > y0 {
                scene.insert(Some(root), Rect::new(x0, y0, x1 - x0, y1 - y0), Primitive::Rect { fill, radius: 0.0, border_color: None, border_width: 0.0 });
            }
        };
        // Alignment zones: a faint band over the whole canvas, strong in the strip.
        plate(Rect::new(left, top, STRIP, bottom - top), th.sigma.mul_alpha(0.06));
        let zones = self.master_zones();
        let by_hand = self.project.hinting.get(&self.active_master).is_some_and(|s| !s.zones.is_empty());
        let mut labels: Vec<(Rect, String, Color, TextAlign)> = Vec::new();
        let mut lines: Vec<(f32, f32, f32, f32, Color, f32)> = Vec::new();
        for (i, z) in zones.iter().enumerate() {
            let (a, b) = (sy(z.flat.max(z.shoot) as f32), sy(z.flat.min(z.shoot) as f32));
            let held = self.hint.pick == Some(HintPick::Zone(i));
            let k = if held { 2.0 } else if by_hand { 1.0 } else { 0.6 };
            plate(Rect::new(left, a, right - left, (b - a).max(1.0)), th.sigma.mul_alpha(0.07 * k));
            plate(Rect::new(left, a, STRIP, (b - a).max(1.0)), th.sigma.mul_alpha(0.28 * k));
            for (v, w) in [(z.flat, 1.8), (z.shoot, 0.9)] {
                let y = sy(v as f32);
                if (top..bottom).contains(&y) {
                    lines.push((left, y, left + STRIP, y, th.sigma.mul_alpha((0.55 * k).min(1.0)), w));
                }
            }
            // The label stands on the free side of the zone.
            let y = if z.top { a - 15.0 } else { b + 1.0 };
            if y > top && y < bottom - 90.0 {
                labels.push((Rect::new(left + 5.0, y, STRIP - 6.0, 14.0), format!("{}  {}", z.flat, z.shoot), if held { th.accent } else { th.sigma }, TextAlign::Left));
            }
        }
        // Stem hints
        let (list, own) = self.shown_hints();
        let live = {
            let layer = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master));
            let g = layer.map(|l| hints::outline(&self.project, Vec::new(), l, &self.active_master, 1000.0));
            let upm = self.hint_font().upm as f32;
            list.iter().map(|h| g.as_ref().is_some_and(|g| h.is_live(&g.contours, upm))).collect::<Vec<bool>>()
        };
        let mut show = |h: &Hint, col: Color, held: bool, strong: f32| {
            let (lo, hi) = h.edges();
            let inner = left + STRIP;
            if let (Some(lo), Some(hi)) = (lo, hi) {
                let r = if h.is_vertical { Rect::new(sx(lo), top, sx(hi) - sx(lo), bottom - top) } else { Rect::new(inner, sy(hi), right - inner, sy(lo) - sy(hi)) };
                plate(r, col.mul_alpha(if held { 0.26 } else { 0.13 * strong }));
            }
            for (e, upper) in [(lo, false), (hi, true)] {
                let Some(e) = e else { continue };
                let w = if held { 2.0 } else { 1.2 };
                let c = col.mul_alpha(if held { 1.0 } else { 0.7 * strong });
                if h.is_vertical {
                    let x = sx(e);
                    if (inner..right).contains(&x) {
                        lines.push((x, top, x, bottom, c, w));
                    }
                } else {
                    let y = sy(e);
                    if (top..bottom).contains(&y) {
                        lines.push((inner, y, right, y, c, w));
                    }
                }
                if h.is_edge() || held {
                    // Edge hints say which side the ink is on; the picked one shows numbers.
                    let word = match (h.is_edge(), h.is_vertical, upper) {
                        (true, false, true) => format!("top edge {:.0}", e),
                        (true, false, false) => format!("bottom edge {:.0}", e),
                        (true, true, true) => format!("right edge {:.0}", e),
                        (true, true, false) => format!("left edge {:.0}", e),
                        _ => format!("{:.0}", e),
                    };
                    let r = if h.is_vertical { Rect::new(if upper { sx(e) + 4.0 } else { sx(e) - 84.0 }, top + 44.0, 80.0, 14.0) } else { Rect::new(right - 100.0, if upper { sy(e) - 16.0 } else { sy(e) + 2.0 }, 90.0, 14.0) };
                    labels.push((r, word, c, if h.is_vertical && upper { TextAlign::Left } else { TextAlign::Right }));
                }
            }
        };
        for (i, h) in list.iter().enumerate() {
            let col = if !live[i] { th.err } else if h.is_vertical { th.ok } else { th.accent };
            show(h, col, self.hint.pick == Some(HintPick::Hint(i)), if own { 1.0 } else { 0.5 });
        }
        if let Some(HintDrag::New(a, b)) = self.hint.drag {
            let vertical = (b.x - a.x).abs() > (b.y - a.y).abs();
            let (p, q) = if vertical { (a.x, b.x) } else { (a.y, b.y) };
            let (p, q) = (self.snap_hint(p, vertical), self.snap_hint(q, vertical));
            if p != q {
                show(&Hint::new(vertical, p.min(q), (p - q).abs()), th.warn, true, 1.0);
            }
        }
        for (x0, y0, x1, y1, c, w) in lines {
            self.line(scene, root, x0, y0, x1, y1, c, w);
        }
        for (r, text, c, align) in labels {
            self.text(scene, root, r, &text, 9.5, c, align);
        }
    }

    pub(super) fn build_hint_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 16.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        let (list, own) = self.shown_hints();
        self.text(scene, root, Rect::new(r.x + 12.0, r.y + 10.0, 130.0, 16.0), "STEM HINTS", 10.5, th.text_muted, TextAlign::Left);
        let state = if own { "set by hand" } else { "automatic" };
        self.text(scene, root, Rect::new(r.x + 90.0, r.y + 10.0, 80.0, 16.0), state, 10.5, if own { th.accent } else { th.text_secondary }, TextAlign::Left);
        let mut bx = r.x + r.w - 10.0;
        for (tag, icon, tip) in [
            (TAG_HINT_CLEAR, Icon::Undo, "Back to automatic hints"),
            (TAG_HINT_DELETE, Icon::Minus, "Delete the picked hint or zone (Delete)"),
            (TAG_HINT_KIND, Icon::Stem, "Stem, top edge or bottom edge"),
            (TAG_HINT_AUTO, Icon::Play, "Write the automatic hints for editing"),
        ] {
            bx -= 28.0;
            self.icon_button(scene, root, Rect::new(bx, r.y + 5.0, 26.0, 26.0), tag, icon, tip, th, th.text_secondary, false);
        }
        let first = self.hint_row_start();
        for (slot, h) in list.iter().skip(first).take(ROWS).enumerate() {
            let tag = TAG_HINT_ROW_BASE + slot as u32;
            let row = Rect::new(r.x + 6.0, r.y + 34.0 + slot as f32 * 23.0, r.w - 12.0, 21.0);
            let (on, hv) = (self.hint.pick == Some(HintPick::Hint(first + slot)), self.hover_amt(tag));
            let id = scene.insert(
                Some(root),
                row,
                Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) }, radius: 9.0, border_color: on.then_some(th.accent_border), border_width: 1.0 },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            let n = |v: f32| format!("{}", (v * 10.0).round() / 10.0);
            let (kind, value) = match (h.edges(), h.is_vertical) {
                ((Some(a), Some(b)), v) => (if v { "Vertical stem" } else { "Horizontal stem" }, format!("{} to {}  ·  {}", n(a), n(b), n(b - a))),
                ((None, b), v) => (if v { "Right edge" } else { "Top edge" }, n(b.unwrap_or(0.0))),
                ((a, _), v) => (if v { "Left edge" } else { "Bottom edge" }, n(a.unwrap_or(0.0))),
            };
            self.text(scene, root, Rect::new(row.x + 10.0, row.y, 110.0, row.h), kind, 11.0, if h.is_vertical { th.ok } else { th.accent }, TextAlign::Left);
            self.text(scene, root, Rect::new(row.x + 116.0, row.y, row.w - 126.0, row.h), &value, 11.0, th.text_primary, TextAlign::Right);
        }
        if list.is_empty() {
            self.text(scene, root, Rect::new(r.x + 12.0, r.y + 40.0, r.w - 24.0, 18.0), "Drag across a stem to add a hint", 11.0, th.text_secondary, TextAlign::Left);
        } else if list.len() > first + ROWS {
            self.text(scene, root, Rect::new(r.x + 12.0, r.y + 171.0, r.w - 24.0, 14.0), &format!("{} more", list.len() - first - ROWS), 9.5, th.text_muted, TextAlign::Left);
        }

        // Alignment zones and standard stems of the master
        let zy = r.y + 190.0;
        self.line(scene, root, r.x + 12.0, zy, r.x + r.w - 12.0, zy, th.border_subtle, 1.0);
        let by_hand = self.project.hinting.get(&self.active_master).is_some_and(|s| !s.zones.is_empty());
        self.text(scene, root, Rect::new(r.x + 12.0, zy + 8.0, 130.0, 16.0), "ALIGNMENT ZONES", 10.5, th.text_muted, TextAlign::Left);
        self.text(scene, root, Rect::new(r.x + 124.0, zy + 8.0, 80.0, 16.0), if by_hand { "set by hand" } else { "automatic" }, 10.5, if by_hand { th.accent } else { th.text_secondary }, TextAlign::Left);
        self.icon_button(scene, root, Rect::new(r.x + r.w - 38.0, zy + 3.0, 26.0, 26.0), TAG_ZONE_AUTO, Icon::Undo, "Back to automatic zones", th, th.text_secondary, false);
        self.icon_button(scene, root, Rect::new(r.x + r.w - 66.0, zy + 3.0, 26.0, 26.0), TAG_ZONE_MEASURE, Icon::Play, "Write the measured zones for editing", th, th.text_secondary, false);
        let zones: Vec<String> = self.master_zones().iter().map(hints::zone_text).collect();
        for (i, part) in zones.chunks(4).take(2).enumerate() {
            self.text(scene, root, Rect::new(r.x + 12.0, zy + 30.0 + i as f32 * 16.0, r.w - 24.0, 16.0), &part.join("   "), 10.5, th.sigma, TextAlign::Left);
        }
        let f = self.hint_font();
        let v = if f.std_v > 0 { f.std_v.to_string() } else { "automatic".into() };
        self.text(scene, root, Rect::new(r.x + 12.0, zy + 66.0, r.w - 24.0, 16.0), &format!("Standard stems: {} horizontal, {} vertical", f.std_stem, v), 10.5, th.text_secondary, TextAlign::Left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_and_zones_are_drawn_dragged_and_deleted() {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        a.tool = ActiveTool::Hints;
        a.active_glyph = "A".into();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let cv = WidgetTag(TAG_CANVAS_SURFACE);
        let sweep = |a: &mut GlyphForgeApp, from: (f32, f32), to: (f32, f32)| {
            a.pointer = from;
            a.handle_action(InputAction::Press { tag: cv });
            a.pointer = to;
            assert!(a.handle_drag(cv, to.0, to.1));
            a.handle_action(InputAction::Cancel { tag: cv });
        };
        a.project.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().hints = vec![Hint::new(true, 5000.0, 10.0)];
        a.snapping_enabled = false;
        let t = a.last_canvas_transform;
        sweep(&mut a, t.to_screen(Pt::new(300.0, 210.0)), t.to_screen(Pt::new(310.0, 330.0)));
        assert_eq!(a.own_hints()[1], Hint::new(false, 210.0, 120.0));
        // Take the upper edge and pull it up.
        sweep(&mut a, t.to_screen(Pt::new(300.0, 330.0)), t.to_screen(Pt::new(300.0, 350.0)));
        assert_eq!(a.own_hints()[1], Hint::new(false, 210.0, 140.0));
        assert!(a.handle_nav_key("up"));
        assert_eq!(a.own_hints()[1].position, 220.0 - 9.0);
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_HINT_KIND) });
        assert_eq!(a.own_hints()[1], Hint::edge(false, 351.0, true));
        assert!(a.handle_nav_key("delete"));
        assert_eq!(a.own_hints().len(), 1);
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_HINT_CLEAR) });
        assert!(a.own_hints().is_empty());

        // A new zone in the strip on the left.
        let x = a.canvas_origin.0 + RULER + 20.0;
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_ZONE_MEASURE) });
        a.project.hinting.insert("Regular".into(), Default::default());
        a.project.hinting.get_mut("Regular").unwrap().zones = vec![hints::parse_zone("0,-10").unwrap()];
        sweep(&mut a, (x, t.to_screen(Pt::new(0.0, 400.0)).1), (x, t.to_screen(Pt::new(0.0, 412.0)).1));
        assert_eq!(a.project.hinting["Regular"].zones_text(), "0,-10 400,412");
        // Dropping it on another zone puts it back.
        sweep(&mut a, (x, t.to_screen(Pt::new(0.0, 400.0)).1), (x, t.to_screen(Pt::new(0.0, -5.0)).1));
        assert_eq!(a.project.hinting["Regular"].zones_text(), "0,-10 400,412");
        a.build_scene(&mut scene, 1440.0, 900.0);
    }
}
