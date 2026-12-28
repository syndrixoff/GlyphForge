//! Anchors and components on the canvas: shown, picked, dragged, nudged and deleted, with the
//! marks that hang from an anchor drawn there, and a card to add and rename them.

use super::*;
use crate::parts;
use min_engine::scene::ElementId;

/// Anchors on the canvas.
pub const TAG_ANCHOR: u32 = 550;
const ANCHORS: usize = 20;
/// Opens and closes the card.
pub const TAG_PARTS: u32 = 570;
const TAG_ADD_ANCHOR: u32 = 571;
const TAG_ADD_COMPONENT: u32 = 572;
const TAG_RENAME: u32 = 573;
const TAG_DELETE: u32 = 574;
const TAG_PREV: u32 = 575;
const TAG_NEXT: u32 = 576;
const TAG_MARKS: u32 = 577;
const TAG_KEEP: u32 = 578;
const TAG_OPEN: u32 = 579;
const TAG_PAGE: u32 = 580;
const TAG_ROW: u32 = 581;
const ROWS: usize = 7;
pub const TAG_PARTS_END: u32 = TAG_ROW + ROWS as u32;

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Anchor(String),
    /// Element of the layer.
    Component(usize),
}

/// What is being typed in the card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    Anchor,
    Component,
    Rename,
}

#[derive(Debug, Clone)]
struct Drag {
    part: Part,
    /// Pointer and the part when it was pressed, in font units.
    from: Pt,
    start: Pt,
    moved: bool,
}

/// Which marks a picked anchor shows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Marks {
    #[default]
    One,
    All,
    None,
}

/// At most this many marks are drawn at once.
const CLOUD: usize = 80;

#[derive(Debug, Clone, Default)]
pub struct PartsUi {
    pub open: bool,
    /// The picked anchor or component and the glyph it belongs to.
    pick: Option<(String, Part)>,
    pub field: Option<(Field, String)>,
    drag: Option<Drag>,
    /// Which of the marks (or letters) is shown.
    preview: usize,
    marks: Marks,
    page: usize,
}

pub(super) fn is_anchor(tag: u32) -> bool {
    (TAG_ANCHOR..TAG_ANCHOR + ANCHORS as u32).contains(&tag)
}

/// Whether `pt` is inside the outlines, or within `near` of one.
pub(super) fn hits(contours: &[Contour], pt: Pt, near: f32) -> bool {
    let mut wind = 0;
    for c in contours {
        let p = flatten_contour(c, 10);
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let d = b.sub(a);
            let len = d.x * d.x + d.y * d.y;
            let t = if len > 0.0 { (((pt.x - a.x) * d.x + (pt.y - a.y) * d.y) / len).clamp(0.0, 1.0) } else { 0.0 };
            if pt.dist(a.add(d.scale(t))) <= near {
                return true;
            }
            let side = d.x * (pt.y - a.y) - (pt.x - a.x) * d.y;
            if a.y <= pt.y && b.y > pt.y && side > 0.0 {
                wind += 1;
            } else if a.y > pt.y && b.y <= pt.y && side < 0.0 {
                wind -= 1;
            }
        }
    }
    wind != 0
}

impl GlyphForgeApp {
    fn parts_layer(&self) -> Option<&GlyphLayer> {
        self.project.glyphs.get(&self.active_glyph)?.layers.get(&self.active_master)
    }

    /// Tools with marks of their own on the canvas.
    fn parts_hidden(&self) -> bool {
        matches!(self.tool, ActiveTool::Hints | ActiveTool::Colour | ActiveTool::Sketch | ActiveTool::Instructions)
    }

    /// The picked anchor or component, if it is still there, on screen, and no points were
    /// picked after it: keys go to what was picked last.
    pub fn chosen_part(&self) -> Option<Part> {
        let (glyph, part) = self.parts.pick.as_ref()?;
        if self.parts_hidden() || self.selected_node.is_some() || !self.selected_nodes.is_empty() {
            return None;
        }
        let l = self.parts_layer().filter(|_| *glyph == self.active_glyph)?;
        let there = match part {
            Part::Anchor(n) => l.anchors.iter().any(|a| a.name == *n),
            Part::Component(i) => l.elements.get(*i).is_some_and(|e| e.component_ref.is_some()),
        };
        there.then(|| part.clone())
    }

    pub fn pick_part(&mut self, part: Option<Part>) {
        self.parts.pick = part.map(|p| (self.active_glyph.clone(), p));
        self.parts.field = None;
        if self.parts.pick.is_some() {
            if !self.shapes.open {
                (self.parts.open, self.live.open) = (true, false);
            }
            self.selected_node = None;
            self.selected_nodes.clear();
        }
    }

    pub(super) fn part_at(&self, part: &Part) -> Option<Pt> {
        let l = self.parts_layer()?;
        match part {
            Part::Anchor(n) => l.anchors.iter().find(|a| a.name == *n).map(|a| a.pt),
            Part::Component(i) => l.elements.get(*i).map(|e| e.offset),
        }
    }

    fn component_contours(&self, i: usize) -> Vec<Contour> {
        let Some(l) = self.parts_layer() else { return Vec::new() };
        let Some(e) = l.elements.get(i).filter(|e| e.component_ref.is_some() && e.visible) else { return Vec::new() };
        let one = GlyphLayer::new(l.master_name.clone(), 0.0, vec![e.clone()]);
        crate::ttf_compiler::resolved_layer_contours(&self.project, &one, &l.master_name, 0)
    }

    /// An anchor was pressed.
    pub(super) fn press_anchor(&mut self, tag: u32) {
        let Some(i) = tag.checked_sub(TAG_ANCHOR).map(|i| i as usize).filter(|i| *i < ANCHORS) else { return };
        let Some(a) = self.parts_layer().and_then(|l| l.anchors.get(i)).cloned() else { return };
        let part = Part::Anchor(a.name.clone());
        self.pick_part(Some(part.clone()));
        let from = self.last_canvas_transform.to_font(self.pointer.0, self.pointer.1);
        self.parts.drag = Some(Drag { part, from, start: a.pt, moved: false });
        self.start_anchor_suggest(&a.name);
        self.status_hint = format!("Anchor `{}` at ({:.0}, {:.0}): drag it, or nudge it with the arrows", a.name, a.pt.x, a.pt.y);
    }

    /// Where the anchor being dragged is.
    pub(super) fn held_anchor(&self) -> Option<Pt> {
        let d = self.parts.drag.as_ref().filter(|d| d.moved && matches!(d.part, Part::Anchor(_)))?;
        self.part_at(&d.part)
    }

    /// Pick the component under the pointer. `true`: the press is its.
    pub(super) fn press_component(&mut self, x: f32, y: f32) -> bool {
        let pt = self.last_canvas_transform.to_font(x, y);
        let near = 6.0 / self.last_canvas_transform.scale.max(1e-3);
        let count = self.parts_layer().map_or(0, |l| l.elements.len());
        let Some(i) = (0..count).rev().find(|&i| hits(&self.component_contours(i), pt, near)) else {
            self.pick_part(None);
            return false;
        };
        let part = Part::Component(i);
        self.pick_part(Some(part.clone()));
        let Some(l) = self.parts_layer() else { return false };
        let (name, start, locked) = (parts::name_of(l, i).unwrap_or_default(), l.elements[i].offset, l.elements[i].locked);
        self.parts.drag = (!locked).then_some(Drag { part, from: pt, start, moved: false });
        self.status_hint = if locked { format!("Component {} is locked", name) } else { format!("Component {}: drag it, or nudge it with the arrows", name) };
        true
    }

    /// Put the picked part at `to`, in the master on screen.
    fn place_part(&mut self, part: &Part, to: Pt) {
        let (glyph, master) = (self.active_glyph.clone(), self.active_master.clone());
        match part {
            Part::Anchor(n) => {
                let layer = self.project.glyphs.get_mut(&glyph).and_then(|g| g.layers.get_mut(&master));
                if let Some(a) = layer.and_then(|l| l.anchors.iter_mut().find(|a| a.name == *n)) {
                    a.pt = to;
                    self.status_hint = format!("Anchor `{}` at ({:.0}, {:.0})", n, to.x, to.y);
                }
            }
            Part::Component(i) => {
                let Some(name) = self.parts_layer().and_then(|l| parts::name_of(l, *i)) else { return };
                if let Err(e) = parts::move_component(&mut self.project, &glyph, &name, to, true, Some(&master)) {
                    self.status_hint = e;
                    return;
                }
                let free = self.parts_layer().is_some_and(|l| l.elements[*i].free);
                let tail = if free { "; off its anchor, it no longer follows it" } else { "" };
                self.status_hint = format!("Component {} at ({:.0}, {:.0}){}", name, to.x, to.y, tail);
            }
        }
    }

    /// The pointer moved with an anchor or component held.
    pub(super) fn drag_part(&mut self, x: f32, y: f32) -> bool {
        let Some(mut d) = self.parts.drag.clone() else { return false };
        let at = self.last_canvas_transform.to_font(x, y);
        let px = 1.0 / self.last_canvas_transform.scale.max(1e-3);
        let mut by = at.sub(d.from);
        if !d.moved && by.len() < 3.0 * px {
            return true; // still a click
        }
        if self.shift_held {
            by = if by.x.abs() >= by.y.abs() { Pt::new(by.x, 0.0) } else { Pt::new(0.0, by.y) };
        }
        if !d.moved {
            self.project.push_undo();
            d.moved = true;
        }
        let raw = d.start.add(by);
        let (mut to, mark) = self.snap_to(raw, &[]);
        if matches!(d.part, Part::Anchor(_)) {
            to = self.suggest_snap(raw, to, mark).0;
        }
        to = Pt::new(to.x.round(), to.y.round());
        if self.shift_held {
            // The other way it stays where it was.
            let along_x = by.y == 0.0;
            self.suggest_only(along_x);
            to = if along_x { Pt::new(to.x, d.start.y) } else { Pt::new(d.start.x, to.y) };
        }
        // A component snaps to the anchors it can hang from.
        if let (Part::Component(i), true, Some(l)) = (&d.part, self.snapping_enabled, self.parts_layer()) {
            let free_at = d.start.add(by);
            let spot = crate::align::places(&self.project, l, &self.active_master, *i).into_iter().find(|s| free_at.dist(s.1) <= 10.0 * px);
            if let Some((_, s)) = spot {
                to = Pt::new(s.x.round(), s.y.round());
            }
        }
        self.place_part(&d.part, to);
        self.parts.drag = Some(d);
        true
    }

    /// The pointer was let go. `true` when a part was held.
    pub(super) fn drop_part(&mut self) -> bool {
        self.near.shown.clear();
        self.parts.drag.take().is_some()
    }

    pub(super) fn nudge_part(&mut self, dx: f32, dy: f32) -> bool {
        let Some(part) = self.chosen_part() else { return false };
        let Some(at) = self.part_at(&part) else { return false };
        self.project.push_undo();
        self.place_part(&part, at.add(Pt::new(dx, dy)));
        true
    }

    /// A change to the font from the card or a key, with undo and linked glyphs.
    pub(super) fn part_edit(&mut self, done: impl FnOnce(&mut FontProject, &str) -> Result<String, String>) -> bool {
        let redo = self.project.redo_stack.clone();
        self.project.push_undo();
        let glyph = self.active_glyph.clone();
        match done(&mut self.project, &glyph) {
            Ok(said) => {
                self.status_hint = said;
                true
            }
            Err(e) => {
                self.project.undo_stack.pop();
                self.project.redo_stack = redo;
                self.status_hint = e;
                false
            }
        }
    }

    pub(super) fn delete_part(&mut self) -> bool {
        let done = match self.chosen_part() {
            Some(Part::Anchor(n)) => self.part_edit(|p, g| parts::remove_anchor(p, g, &n).map(|_| format!("Anchor `{}` deleted", n))),
            Some(Part::Component(i)) => {
                let Some(n) = self.parts_layer().and_then(|l| parts::name_of(l, i)) else { return false };
                self.part_edit(|p, g| parts::remove_component(p, g, &n).map(|_| format!("Component {} deleted", n)))
            }
            None => return false,
        };
        if done {
            self.parts.pick = None;
        }
        true
    }

    /// Enter in a field of the card.
    fn commit_part_field(&mut self) {
        let Some((field, text)) = self.parts.field.take() else { return };
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some(&name) = words.first() else { return };
        let at = match (words.get(1).map(|w| w.parse::<f32>()), words.get(2).map(|w| w.parse::<f32>())) {
            (None, _) => None,
            (Some(Ok(x)), Some(Ok(y))) if x.abs() < 1e6 && y.abs() < 1e6 => Some(Pt::new(x, y)),
            _ => {
                self.status_hint = "Type a name, or a name with x and y".into();
                return;
            }
        };
        let name = name.to_string();
        match field {
            Field::Anchor => {
                if self.parts_layer().is_some_and(|l| l.anchors.iter().any(|a| a.name == name)) {
                    self.status_hint = format!("There is an anchor `{}` already", name);
                    return self.pick_part(Some(Part::Anchor(name)));
                }
                // Without a place it goes where it fits.
                let input = at.map_or(name.clone(), |at| format!("{} {} {}", name, at.x, at.y));
                if self.part_edit(|p, g| crate::actions::run(p, "set_anchor", &input, &[g.to_string()])) {
                    self.pick_part(Some(Part::Anchor(name)));
                }
            }
            Field::Component => {
                if self.part_edit(|p, g| parts::add_component(p, g, &name, at).map(|_| format!("Component {} added", name))) {
                    let last = self.parts_layer().map_or(0, |l| l.elements.len().saturating_sub(1));
                    self.pick_part(Some(Part::Component(last)));
                }
            }
            Field::Rename => {
                let Some(Part::Anchor(old)) = self.chosen_part() else { return };
                if self.part_edit(|p, g| parts::rename_anchor(p, g, &old, &name).map(|_| format!("Anchor `{}` is now `{}`", old, name))) {
                    self.pick_part(Some(Part::Anchor(name)));
                }
            }
        }
    }

    /// Enter and Escape while a field of the card is open.
    pub(super) fn parts_key(&mut self, key: &str) -> Option<bool> {
        self.parts.field.as_ref()?;
        match key {
            "enter" => self.commit_part_field(),
            "escape" => self.parts.field = None,
            _ => return None,
        }
        Some(true)
    }

    /// Every anchor and component of the layer, as the rows of the card.
    fn part_rows(&self) -> Vec<(Part, String)> {
        let Some(l) = self.parts_layer() else { return Vec::new() };
        let anchors = l.anchors.iter().map(|a| (Part::Anchor(a.name.clone()), format!("Anchor {}   {:.0}, {:.0}", a.name, a.pt.x, a.pt.y)));
        let components = (0..l.elements.len()).filter_map(|i| {
            let name = parts::name_of(l, i)?;
            let e = &l.elements[i];
            Some((Part::Component(i), format!("{}   {:.0}, {:.0}", name, e.offset.x, e.offset.y)))
        });
        anchors.chain(components).collect()
    }

    /// The marks an anchor takes, or the letters a mark's anchor hangs on: glyph and place.
    fn attached(&self, anchor: &str) -> Vec<(String, Pt)> {
        let Some(at) = self.parts_layer().and_then(|l| l.anchors.iter().find(|a| a.name == anchor)).map(|a| a.pt) else { return Vec::new() };
        let found = match anchor.strip_prefix('_') {
            Some(class) => parts::bases_for(&self.project, class, &self.active_master).into_iter().map(|(n, p)| (n, p.sub(at))).collect(),
            None => parts::marks_for(&self.project, parts::class_of(anchor), &self.active_master).into_iter().map(|(n, p)| (n, at.sub(p))).collect::<Vec<_>>(),
        };
        found.into_iter().filter(|f| f.0 != self.active_glyph).collect()
    }

    pub(super) fn parts_click(&mut self, tag: u32) {
        let picked = self.chosen_part();
        match tag {
            TAG_PARTS => {
                (self.parts.open, self.live.open, self.shapes.open) = (!self.parts.open, false, false);
                (self.parts.pick, self.parts.field) = (None, None);
                // The tool that picks components on the canvas.
                if self.parts.open {
                    self.tool = ActiveTool::Contour;
                }
            }
            TAG_ADD_ANCHOR => (self.parts.field, self.caret_back) = (Some((Field::Anchor, String::new())), 0),
            TAG_ADD_COMPONENT => (self.parts.field, self.caret_back) = (Some((Field::Component, String::new())), 0),
            TAG_RENAME => {
                if let Some(Part::Anchor(n)) = picked {
                    (self.parts.field, self.caret_back) = (Some((Field::Rename, n)), 0);
                }
            }
            TAG_DELETE => {
                self.delete_part();
            }
            TAG_PREV => self.parts.preview = self.parts.preview.wrapping_sub(1),
            TAG_NEXT => self.parts.preview = self.parts.preview.wrapping_add(1),
            TAG_MARKS => {
                self.parts.marks = match self.parts.marks {
                    Marks::One => Marks::All,
                    Marks::All => Marks::None,
                    Marks::None => Marks::One,
                }
            }
            TAG_KEEP => {
                let Some(Part::Component(i)) = picked else { return };
                let Some(l) = self.parts_layer() else { return };
                let (Some(n), free) = (parts::name_of(l, i), l.elements[i].free) else { return };
                let input = format!("{} {}", if free { "on" } else { "off" }, n);
                self.part_edit(|p, g| crate::actions::run(p, "component_align", &input, &[g.to_string()]));
            }
            TAG_OPEN => {
                let Some(Part::Component(i)) = picked else { return };
                if let Some(base) = self.parts_layer().and_then(|l| l.elements[i].component_ref.clone()).filter(|b| self.project.glyphs.contains_key(b)) {
                    self.parts.pick = None;
                    self.show_glyph(base);
                }
            }
            TAG_PAGE => self.parts.page = self.parts.page.wrapping_add(1),
            t if (TAG_ROW..TAG_PARTS_END).contains(&t) => {
                let rows = self.part_rows();
                let first = self.parts.page % rows.len().div_ceil(ROWS).max(1) * ROWS;
                if let Some((part, _)) = rows.get(first + (t - TAG_ROW) as usize) {
                    self.pick_part(Some(part.clone()));
                }
            }
            _ => {}
        }
    }

    pub(super) fn build_parts_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        self.card(scene, root, r, "ANCHORS AND PARTS", th);
        self.button(scene, root, Rect::new(r.x + r.w - 76.0, r.y + 6.0, 64.0, 20.0), TAG_PARTS, "Close", th.accent, th);
        let (x, w) = (r.x + 12.0, r.w - 24.0);
        let half = (w - 6.0) / 2.0;
        let mut y = r.y + 32.0;
        match self.parts.field.clone() {
            Some((field, text)) => {
                let what = match field {
                    Field::Anchor => "New anchor",
                    Field::Component => "Glyph to add",
                    Field::Rename => "New name",
                };
                scene.insert(Some(root), Rect::new(x, y, w, 26.0), Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: Some(th.accent_border), border_width: 1.0 });
                self.text(scene, root, Rect::new(x + 8.0, y, 90.0, 26.0), what, 10.0, th.text_muted, TextAlign::Left);
                let shown = self.field_view(&text, ((w - 110.0) / 7.0) as usize);
                self.text(scene, root, Rect::new(x + 100.0, y, w - 108.0, 26.0), &shown, 11.5, th.text_primary, TextAlign::Left);
            }
            None => {
                self.button(scene, root, Rect::new(x, y, half, 26.0), TAG_ADD_ANCHOR, "+ Anchor", th.text_primary, th);
                self.button(scene, root, Rect::new(x + half + 6.0, y, half, 26.0), TAG_ADD_COMPONENT, "+ Component", th.text_primary, th);
            }
        }
        y += 34.0;
        let picked = self.chosen_part();
        let rows = self.part_rows();
        if rows.is_empty() {
            self.text(scene, root, Rect::new(x, y, w, 18.0), "No anchors or components yet.", 10.5, th.text_muted, TextAlign::Left);
            return;
        }
        let first = self.parts.page % rows.len().div_ceil(ROWS).max(1) * ROWS;
        for (i, (part, label)) in rows.iter().enumerate().skip(first).take(ROWS) {
            let at = Rect::new(x, y, w, 22.0);
            let on = picked.as_ref() == Some(part);
            let id = scene.insert(Some(root), at, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 8.0, border_color: on.then_some(th.accent_border), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_ROW + (i - first) as u32), true);
            let short: String = label.chars().take((w / 6.4) as usize).collect();
            self.text(scene, root, Rect::new(at.x + 8.0, at.y, at.w - 16.0, at.h), &short, 10.5, th.text_primary, TextAlign::Left);
            y += 25.0;
        }
        if rows.len() > ROWS {
            let label = format!("{} to {} of {}: next", first + 1, (first + ROWS).min(rows.len()), rows.len());
            self.button(scene, root, Rect::new(x, y, w, 20.0), TAG_PAGE, &label, th.accent, th);
            y += 24.0;
        }
        y += 6.0;
        if picked.is_some() {
            self.build_part_place(scene, root, x, y, w, th);
            y += 34.0;
        }
        match picked {
            Some(Part::Anchor(name)) => {
                self.button(scene, root, Rect::new(x, y, half, 24.0), TAG_RENAME, "Rename", th.accent, th);
                self.button(scene, root, Rect::new(x + half + 6.0, y, half, 24.0), TAG_DELETE, "Delete", th.accent, th);
                y += 32.0;
                let found = self.attached(&name);
                let said = match found.len() {
                    0 if name.starts_with('_') => "No letter has an anchor for it".to_string(),
                    0 => "No mark hangs here".to_string(),
                    n => {
                        let k = self.parts.preview % n;
                        format!("{} {} ({} of {})", if name.starts_with('_') { "On" } else { "Takes" }, found[k].0, k + 1, n)
                    }
                };
                self.text(scene, root, Rect::new(x, y, w, 18.0), &said, 11.0, th.text_secondary, TextAlign::Left);
                y += 22.0;
                if !found.is_empty() {
                    let third = (w - 12.0) / 3.0;
                    let marks = match self.parts.marks {
                        Marks::One => "Show all",
                        Marks::All => "Hide",
                        Marks::None => "Show one",
                    };
                    for (i, (label, tag)) in [("Previous", TAG_PREV), ("Next", TAG_NEXT), (marks, TAG_MARKS)].into_iter().enumerate() {
                        self.button(scene, root, Rect::new(x + i as f32 * (third + 6.0), y, third, 24.0), tag, label, th.text_primary, th);
                    }
                }
            }
            Some(Part::Component(i)) => {
                let Some(l) = self.parts_layer() else { return };
                let e = &l.elements[i];
                let spots = crate::align::places(&self.project, l, &self.active_master, i);
                let on = spots.iter().find(|s| (s.1.x - e.offset.x).abs() <= 1.0 && (s.1.y - e.offset.y).abs() <= 1.0);
                let (said, keep) = match on {
                    _ if e.free => ("Placed by hand".to_string(), Some("Keep on anchor")),
                    Some(s) => (format!("Follows the anchor `{}`", s.0), Some("Set free")),
                    None if spots.is_empty() => ("No anchor to hang from".to_string(), None),
                    None => ("Placed by hand".to_string(), None),
                };
                self.text(scene, root, Rect::new(x, y, w, 18.0), &said, 11.0, th.text_secondary, TextAlign::Left);
                y += 22.0;
                if let Some(keep) = keep {
                    self.button(scene, root, Rect::new(x, y, w, 24.0), TAG_KEEP, keep, th.accent, th);
                    y += 30.0;
                }
                self.button(scene, root, Rect::new(x, y, half, 24.0), TAG_OPEN, "Open glyph", th.accent, th);
                self.button(scene, root, Rect::new(x + half + 6.0, y, half, 24.0), TAG_DELETE, "Delete", th.accent, th);
            }
            None => self.text(scene, root, Rect::new(x, y, w, 18.0), "Click one here or on the canvas.", 10.5, th.text_muted, TextAlign::Left),
        }
    }

    /// The picked component, the marks on the picked anchor, and the anchors.
    pub(super) fn draw_parts(&mut self, scene: &mut Scene, root: ElementId, th: StudioTheme) {
        if self.parts_hidden() {
            return;
        }
        let t = self.last_canvas_transform;
        let to_sx = |x: f32| t.origin_x + x * t.scale;
        let to_sy = |y: f32| t.baseline_y - y * t.scale;
        let picked = self.chosen_part();
        if let Some(Part::Component(i)) = picked {
            for c in self.component_contours(i) {
                let p = flatten_contour(&c, 12);
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    self.line(scene, root, to_sx(a.x), to_sy(a.y), to_sx(b.x), to_sy(b.y), th.accent, 3.2);
                }
            }
        }
        if let Some(Part::Anchor(name)) = &picked {
            let found = self.attached(name);
            let (from, count, strength) = match self.parts.marks {
                _ if found.is_empty() => (0, 0, 0.0),
                Marks::One => (self.parts.preview % found.len(), 1, 0.4),
                Marks::All => (0, CLOUD, 0.28),
                Marks::None => (0, 0, 0.0),
            };
            for (glyph, at) in found.iter().skip(from).take(count) {
                let one = GlyphLayer::new(self.active_master.clone(), 0.0, vec![Element::component(glyph.clone(), glyph.clone(), *at)]);
                self.fill_layer(scene, root, &one, &to_sx, &to_sy, th.sigma.mul_alpha(strength));
            }
        }
        let anchors = self.parts_layer().map(|l| l.anchors.clone()).unwrap_or_default();
        // Grabbed like points are, in every tool that shows them.
        for (i, a) in anchors.iter().enumerate() {
            let on = picked == Some(Part::Anchor(a.name.clone()));
            let (x, y) = (to_sx(a.pt.x), to_sy(a.pt.y));
            let half = if on { 8.0 } else { 6.0 };
            // A diamond, so it is not taken for a point.
            let points = vec![(half, 0.0), (2.0 * half, half), (half, 2.0 * half), (0.0, half)];
            let id = scene.insert(
                Some(root),
                Rect::new(x - half, y - half, 2.0 * half, 2.0 * half),
                Primitive::Shape { points, fill: if on { th.accent } else { th.sigma }, fill_to: None, fill_angle: 0.0, stroke: None },
            );
            if i < ANCHORS {
                scene.set_interactive(id, WidgetTag(TAG_ANCHOR + i as u32), true);
            }
            self.text(scene, root, Rect::new(x + half + 3.0, y - 8.0, 120.0, 16.0), &a.name, 10.0, if on { th.accent } else { th.sigma }, TextAlign::Left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test font of `align` with `glyph` on the canvas.
    fn app(glyph: &str) -> (GlyphForgeApp, Scene) {
        let mut a = GlyphForgeApp::new();
        let mut p = crate::align::tests::font();
        assert!(crate::codemode::execute_script(&mut p, "action(\"new_glyph\", \"x_parts 600\")").ok);
        a.show_project(p, None);
        a.show_glyph(glyph.to_string());
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        (a, scene)
    }

    fn drag(a: &mut GlyphForgeApp, tag: u32, from: Pt, to: Pt) {
        let t = a.last_canvas_transform;
        a.pointer = t.to_screen(from);
        a.handle_action(InputAction::Press { tag: WidgetTag(tag) });
        let (x, y) = t.to_screen(to);
        a.handle_drag(WidgetTag(tag), x, y);
        a.pointer = (x, y);
        a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
    }

    fn layer<'a>(a: &'a GlyphForgeApp, g: &str) -> &'a GlyphLayer {
        &a.project.glyphs[g].layers[&a.active_master]
    }

    fn type_in(a: &mut GlyphForgeApp, tag: u32, text: &str) {
        a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
        while a.text_field().is_some_and(|f| !f.is_empty()) {
            a.handle_backspace();
        }
        for c in text.chars() {
            a.handle_text(c);
        }
        a.handle_nav_key("enter");
    }

    #[test]
    fn an_anchor_is_dragged_renamed_and_deleted_and_composed_glyphs_follow() {
        let (mut a, _) = app("base");
        a.snapping_enabled = false;
        drag(&mut a, TAG_ANCHOR, Pt::new(200.0, 700.0), Pt::new(260.0, 720.0));
        assert_eq!(layer(&a, "base").anchors[0].pt, Pt::new(260.0, 720.0));
        assert_eq!(layer(&a, "both").elements[1].offset, Pt::new(260.0, 220.0));
        assert_eq!(a.attached("top"), [("acutecomb".to_string(), Pt::new(260.0, 220.0))]);
        a.handle_nav_key("right");
        assert_eq!(layer(&a, "base").anchors[0].pt, Pt::new(261.0, 720.0));
        type_in(&mut a, TAG_RENAME, "ogonek");
        assert!(a.project.glyphs["base"].layers.values().all(|l| l.anchors[0].name == "ogonek"));
        type_in(&mut a, TAG_ADD_ANCHOR, "bottom");
        assert_eq!(a.chosen_part(), Some(Part::Anchor("bottom".into())));
        assert_eq!(layer(&a, "base").anchors[1].pt.x, 200.0);
        a.handle_nav_key("delete");
        assert_eq!(layer(&a, "base").anchors.len(), 1);
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_EDIT_UNDO) });
        assert_eq!(layer(&a, "base").anchors.len(), 2);
    }

    #[test]
    fn a_dragged_anchor_lines_up_and_takes_a_typed_place() {
        let (mut a, _) = app("base");
        a.project.font_guides.clear();
        let master = a.active_master.clone();
        a.project.glyphs.get_mut("base").unwrap().layers.get_mut(&master).unwrap().elements = vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, 310.0, 500.0)])];
        let mid = 180.0;
        a.handle_nav_key("escape");
        type_in(&mut a, TAG_ADD_ANCHOR, "side 11 333");
        drag(&mut a, TAG_ANCHOR + 1, Pt::new(11.0, 333.0), Pt::new(mid + 3.0, 301.0));
        assert_eq!(layer(&a, "base").anchors[1].pt.x, mid.round());
        type_in(&mut a, crate::studio_ui::edit_tools::TAG_COORD, "123");
        type_in(&mut a, crate::studio_ui::edit_tools::TAG_COORD + 1, "-45");
        assert_eq!(layer(&a, "base").anchors[1].pt, Pt::new(123.0, -45.0));
        a.shift_held = true;
        drag(&mut a, TAG_ANCHOR + 1, Pt::new(123.0, -45.0), Pt::new(200.0, -40.0));
        assert_eq!(layer(&a, "base").anchors[1].pt.y, -45.0);
    }

    #[test]
    fn a_click_without_a_drag_changes_nothing() {
        let (mut a, _) = app("base");
        let undo = a.project.undo_stack.len();
        drag(&mut a, TAG_ANCHOR, Pt::new(200.0, 700.0), Pt::new(200.0, 700.0));
        assert_eq!(a.project.undo_stack.len(), undo);
        assert_eq!(a.chosen_part(), Some(Part::Anchor("top".into())));
    }

    #[test]
    fn a_drag_released_off_the_anchor_lets_go_of_it() {
        let (mut a, _) = app("base");
        a.snapping_enabled = false;
        let t = a.last_canvas_transform;
        a.pointer = t.to_screen(Pt::new(200.0, 700.0));
        let tag = WidgetTag(TAG_ANCHOR);
        a.handle_action(InputAction::Press { tag });
        let (x, y) = t.to_screen(Pt::new(260.0, 700.0));
        a.handle_drag(tag, x, y);
        a.handle_action(InputAction::Cancel { tag });
        let (x, y) = t.to_screen(Pt::new(100.0, 100.0));
        a.handle_drag(WidgetTag(TAG_CANVAS_SURFACE), x, y);
        assert_eq!(layer(&a, "base").anchors[0].pt, Pt::new(260.0, 700.0));
    }

    #[test]
    fn keys_leave_the_picked_anchor_alone_when_it_is_not_what_was_picked_last() {
        let (mut a, _) = app("A");
        assert!(crate::codemode::execute_script(&mut a.project, "select(\"A\"); action(\"set_anchor\", \"top 10 10\")").ok);
        let top = |a: &GlyphForgeApp| layer(a, "A").anchors.iter().find(|n| n.name == "top").map(|n| n.pt);
        let had = layer(&a, "A").anchors.len();
        for hide in [ActiveTool::Instructions, ActiveTool::Sketch] {
            a.tool = ActiveTool::Contour;
            a.pick_part(Some(Part::Anchor("top".into())));
            a.tool = hide;
            a.handle_nav_key("delete");
            a.handle_backspace();
            assert_eq!(layer(&a, "A").anchors.len(), had, "{hide:?}");
        }
        a.tool = ActiveTool::Contour;
        a.pick_part(Some(Part::Anchor("top".into())));
        a.handle_nav_key("tab");
        a.handle_nav_key("right");
        assert_eq!(top(&a), Some(Pt::new(10.0, 10.0)), "the point moves, not the anchor");
        a.handle_nav_key("delete");
        assert_eq!(layer(&a, "A").anchors.len(), had);
    }

    #[test]
    fn space_drag_on_an_anchor_moves_the_view() {
        let (mut a, _) = app("base");
        a.pointer = a.last_canvas_transform.to_screen(Pt::new(200.0, 700.0));
        a.space_held = true;
        let (tag, pan) = (WidgetTag(TAG_ANCHOR), a.pan);
        a.handle_action(InputAction::Press { tag });
        a.handle_drag(tag, a.pointer.0 + 40.0, a.pointer.1);
        a.handle_action(InputAction::Cancel { tag });
        assert_eq!((layer(&a, "base").anchors[0].pt, a.pan.0 - pan.0), (Pt::new(200.0, 700.0), 40.0));
    }

    #[test]
    fn a_component_is_picked_moved_added_and_deleted() {
        let (mut a, _) = app("x_parts");
        a.parts_click(TAG_PARTS);
        type_in(&mut a, TAG_ADD_COMPONENT, "x_parts");
        assert!(a.status_hint.contains("contain itself"), "{}", a.status_hint);
        type_in(&mut a, TAG_ADD_COMPONENT, "A");
        assert_eq!(layer(&a, "x_parts").elements.len(), 1);
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let at = crate::ttf_compiler::resolved_layer_contours(&a.project, layer(&a, "x_parts"), &a.active_master, 0)[0].nodes[0].pt;
        a.pick_part(None);
        drag(&mut a, TAG_CANVAS_SURFACE, at, at.add(Pt::new(50.0, 30.0)));
        assert_eq!(a.chosen_part(), Some(Part::Component(0)));
        assert_eq!(layer(&a, "x_parts").elements[0].offset, Pt::new(50.0, 30.0));
        a.handle_nav_key("up");
        assert_eq!(layer(&a, "x_parts").elements[0].offset, Pt::new(50.0, 40.0));
        a.parts_click(TAG_OPEN);
        assert_eq!(a.active_glyph, "A");
        a.show_glyph("x_parts".into());
        a.pick_part(Some(Part::Component(0)));
        a.handle_nav_key("delete");
        assert!(layer(&a, "x_parts").elements.is_empty());
    }

    #[test]
    fn a_mark_dragged_off_its_anchor_stays_and_can_be_put_back() {
        let (mut a, _) = app("both");
        a.pick_part(Some(Part::Component(1)));
        a.nudge_part(30.0, 0.0);
        a.follow_links();
        assert!(layer(&a, "both").elements[1].free);
        assert_eq!(layer(&a, "both").elements[1].offset, Pt::new(230.0, 200.0));
        a.parts_click(TAG_KEEP);
        assert_eq!(layer(&a, "both").elements[1].offset, Pt::new(200.0, 200.0));
        assert!(!layer(&a, "both").elements[1].free);
    }
}
