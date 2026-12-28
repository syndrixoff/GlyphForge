//! The shapes card in the right panel (order, names, eye and lock of every shape), and the
//! menu that a right click opens on the canvas.

use super::parts_view::{hits, Part};
use super::*;
use crate::shapes;
use min_engine::scene::ElementId;

/// Opens and closes the card.
pub const TAG_SHAPES: u32 = 600;
const TAG_DO: u32 = 601;
const TAG_NEXT_PAGE: u32 = 611;
const TAG_ROW: u32 = 612;
const TAG_EYE: u32 = 624;
const TAG_LOCK: u32 = 636;
pub const TAG_SHAPES_END: u32 = TAG_LOCK + ROWS as u32;
/// Behind the menu: a click there closes it.
pub const TAG_MENU: u32 = 650;
const TAG_MENU_BOX: u32 = 651;
const TAG_ITEM: u32 = 652;
pub const TAG_MENU_END: u32 = 680;

const ROWS: usize = 12;
const ROW_H: f32 = 25.0;
const BUTTONS: [&str; 9] = ["Up", "Down", "Rename", "Duplicate", "Delete", "Split", "Join below", "From picked", "Show all"];
const MENU_W: f32 = 218.0;
const ITEM_H: f32 = 26.0;
const GAP_H: f32 = 9.0;

/// What a line of the menu does.
#[derive(Debug, Clone, PartialEq)]
enum Do {
    /// A shape action and its values.
    Shape(&'static str, String),
    Step(&'static str),
    Smooth,
    DeletePoints,
    DeletePart,
    Group,
    Open(String),
    Card,
    /// A line between groups.
    Gap,
}

#[derive(Debug, Clone, Default)]
pub struct ShapesUi {
    pub open: bool,
    /// The picked shape and the glyph it belongs to.
    pick: Option<(String, usize)>,
    /// The new name being typed.
    pub(super) field: Option<String>,
    page: usize,
    /// How many rows the card shows, and where the first one is.
    shown: (usize, f32),
    /// The row being dragged, and the one it is over.
    drag: Option<(usize, usize)>,
    pub(super) menu: Option<Menu>,
}

#[derive(Debug, Clone)]
pub(super) struct Menu {
    at: (f32, f32),
    items: Vec<(String, Do)>,
    sel: Option<usize>,
}

impl GlyphForgeApp {
    fn shapes_layer(&self) -> Option<&GlyphLayer> {
        self.project.glyphs.get(&self.active_glyph)?.layers.get(&self.active_master)
    }

    fn shape_count(&self) -> usize {
        self.shapes_layer().map_or(0, |l| l.elements.len())
    }

    /// The shape of the picked points or component, or the one picked in the list.
    pub(super) fn chosen_shape(&self) -> Option<usize> {
        let part = if let Some(Part::Component(i)) = self.chosen_part() { Some(i) } else { None };
        let listed = self.shapes.pick.as_ref().filter(|p| p.0 == self.active_glyph).map(|p| p.1);
        self.selected_node.map(|r| r.elem_idx).or(part).or(listed).filter(|i| *i < self.shape_count())
    }

    /// Pick a shape: its points or the component, when it can be edited.
    pub(super) fn pick_shape(&mut self, i: usize) {
        self.pick_part(None);
        self.forget_selection();
        self.shapes.field = None;
        let Some(e) = self.shapes_layer().and_then(|l| l.elements.get(i)) else { return };
        let points: Vec<NodeRef> = if e.editable() { e.contours.iter().enumerate().flat_map(|(contour_idx, c)| (0..c.nodes.len()).map(move |node_idx| NodeRef { elem_idx: i, contour_idx, node_idx })).collect() } else { Vec::new() };
        let part = e.component_ref.is_some() && e.editable();
        let said = format!("{}{}{}", shapes::label(self.shapes_layer().unwrap(), i), if e.visible { "" } else { ", hidden" }, if e.locked { ", locked" } else { "" });
        if part {
            let cards = (self.parts.open, self.live.open);
            self.pick_part(Some(Part::Component(i)));
            (self.parts.open, self.live.open) = cards;
        } else {
            (self.selected_node, self.selected_nodes) = (points.first().copied(), points);
        }
        self.shapes.pick = Some((self.active_glyph.clone(), i));
        self.status_hint = said;
    }

    /// Run a shape action on the open drawing; its numbers are those of this master.
    fn shape_run(&mut self, id: &str, words: &str) -> bool {
        let input = format!("{} in={}", words, self.active_master);
        let before = self.shape_count();
        let was = self.chosen_shape();
        let done = self.part_edit(|p, g| crate::actions::run(p, id, &input, &[g.to_string()]));
        if done {
            // Numbers of points and shapes are others now.
            let said = std::mem::take(&mut self.status_hint);
            self.pick_part(None);
            self.forget_selection();
            let first = words.split_whitespace().next().and_then(|w| w.parse::<usize>().ok());
            let now = match id {
                "move_shape" => words.split_whitespace().nth(1).and_then(|w| match w {
                    "up" => first.map(|i| i + 1),
                    "down" => first.map(|i| i.saturating_sub(1)),
                    "top" => Some(before - 1),
                    "bottom" => Some(0),
                    w => w.parse().ok(),
                }),
                "duplicate_shape" => first.map(|i| i + 1),
                "remove_shape" => None,
                "make_shape" => self.shapes_layer().and_then(|l| l.elements.iter().rposition(|e| e.name == "Shape")),
                "join_shapes" => words.split_whitespace().filter_map(|w| w.parse().ok()).min(),
                "show_shape" | "lock_shape" => was,
                _ => first.or(was),
            };
            self.shapes.pick = None;
            if let Some(i) = now.filter(|i| *i < self.shape_count()) {
                self.pick_shape(i);
            }
            self.status_hint = said;
        }
        done
    }

    /// A shape of the contours that have picked points.
    fn group_picked(&mut self) {
        let mut contours: Vec<String> = self.picks().into_iter().map(|p| p.0.to_string()).collect();
        contours.dedup();
        if contours.is_empty() {
            self.status_hint = "Pick points of the contours for the new shape first".into();
            return;
        }
        self.shape_run("make_shape", &contours.join(" "));
    }

    fn page_start(&self) -> usize {
        let rows = self.shapes.shown.0.max(1);
        self.shapes.page % self.shape_count().div_ceil(rows).max(1) * rows
    }

    /// The shape in a row of the card; the top one comes first.
    fn row_shape(&self, row: usize) -> Option<usize> {
        self.shape_count().checked_sub(1 + self.page_start() + row).filter(|_| row < self.shapes.shown.0)
    }

    pub(super) fn is_shape_row(tag: u32) -> bool {
        (TAG_ROW..TAG_ROW + ROWS as u32).contains(&tag)
    }

    /// A row is dragged over the others.
    pub(super) fn drag_shape(&mut self, tag: u32, y: f32) -> bool {
        let Some(from) = self.row_shape((tag - TAG_ROW) as usize) else { return false };
        let over = ((y - self.shapes.shown.1) / ROW_H).floor().max(0.0) as usize;
        let last = (self.shape_count() - self.page_start()).min(self.shapes.shown.0).saturating_sub(1);
        let Some(to) = self.row_shape(over.min(last)) else { return false };
        // A click that shakes is no drag.
        if self.shapes.drag.is_some() || to != from {
            self.shapes.drag = Some((from, to));
        }
        true
    }

    /// The row was let go. `true` when it had been dragged.
    pub(super) fn drop_shape(&mut self) -> bool {
        let Some((from, to)) = self.shapes.drag.take() else { return false };
        if from != to {
            self.shape_run("move_shape", &format!("{} {}", from, to));
        }
        true
    }

    pub(super) fn shapes_click(&mut self, tag: u32) {
        let picked = self.chosen_shape();
        if self.drop_shape() {
            return;
        }
        match tag {
            TAG_SHAPES => {
                self.shapes.open = !self.shapes.open;
                (self.parts.open, self.live.open, self.shapes.field) = (false, false, None);
                if self.shapes.open {
                    (self.tab, self.guides.pick) = (WorkspaceTab::GlyphStudio, None);
                    if matches!(self.tool, ActiveTool::Hints | ActiveTool::Colour | ActiveTool::Sketch | ActiveTool::Instructions) {
                        self.tool = ActiveTool::Contour;
                    }
                }
            }
            TAG_NEXT_PAGE => self.shapes.page = self.shapes.page.wrapping_add(1),
            t if (TAG_DO..TAG_DO + BUTTONS.len() as u32).contains(&t) => {
                let what = BUTTONS[(t - TAG_DO) as usize];
                match what {
                    "From picked" => return self.group_picked(),
                    "Show all" => {
                        self.shape_run("show_shape", "all on");
                        return;
                    }
                    _ => {}
                }
                let Some(i) = picked else {
                    self.status_hint = "Pick a shape in the list first".into();
                    return;
                };
                match what {
                    "Up" => self.shape_run("move_shape", &format!("{i} up")),
                    "Down" => self.shape_run("move_shape", &format!("{i} down")),
                    "Rename" => {
                        let name = self.shapes_layer().map_or(String::new(), |l| l.elements[i].name.clone());
                        // Picking something else while typing does not change what is renamed.
                        self.shapes.pick = Some((self.active_glyph.clone(), i));
                        (self.shapes.field, self.caret_back) = (Some(name), 0);
                        true
                    }
                    "Duplicate" => self.shape_run("duplicate_shape", &format!("{i} 40 -40")),
                    "Delete" => self.shape_run("remove_shape", &i.to_string()),
                    "Split" => self.shape_run("split_shape", &i.to_string()),
                    _ if i == 0 => {
                        self.status_hint = "This is the lowest shape already".into();
                        false
                    }
                    _ => self.shape_run("join_shapes", &format!("{} {}", i - 1, i)),
                };
            }
            t if (TAG_EYE..TAG_SHAPES_END).contains(&t) => {
                let lock = t >= TAG_LOCK;
                let Some(i) = self.row_shape((t - if lock { TAG_LOCK } else { TAG_EYE }) as usize) else { return };
                let Some(e) = self.shapes_layer().map(|l| &l.elements[i]) else { return };
                let on = if lock { !e.locked } else { !e.visible };
                self.shape_run(if lock { "lock_shape" } else { "show_shape" }, &format!("{} {}", i, if on { "on" } else { "off" }));
            }
            t if Self::is_shape_row(t) => {
                if let Some(i) = self.row_shape((t - TAG_ROW) as usize) {
                    self.pick_shape(i);
                }
            }
            _ => {}
        }
    }

    /// Enter and Escape while a shape is renamed.
    pub(super) fn shapes_key(&mut self, key: &str) -> Option<bool> {
        self.shapes.field.as_ref()?;
        match key {
            "enter" => {
                let name = self.shapes.field.take().unwrap_or_default();
                if let (Some((_, i)), false) = (self.shapes.pick.clone().filter(|p| p.0 == self.active_glyph), name.trim().is_empty()) {
                    self.shape_run("rename_shape", &format!("{} {}", i, name.trim()));
                }
            }
            "escape" => self.shapes.field = None,
            _ => return None,
        }
        Some(true)
    }

    pub(super) fn build_shapes_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        self.card(scene, root, r, "SHAPES", th);
        self.button(scene, root, Rect::new(r.x + r.w - 76.0, r.y + 6.0, 64.0, 20.0), TAG_SHAPES, "Close", th.accent, th);
        let (x, w, top) = (r.x + 12.0, r.w - 24.0, r.y + 34.0);
        let count = self.shape_count();
        let foot = 3.0 * 28.0 + 16.0;
        let fits = |h: f32| ((h / ROW_H) as usize).clamp(3, ROWS);
        let room = r.y + r.h - foot - top;
        let rows = if count <= fits(room) { fits(room) } else { fits(room - 24.0) };
        self.shapes.shown = (rows, top);
        let mut y = top;
        if count == 0 {
            self.text(scene, root, Rect::new(x, y, w, 18.0), "Nothing is drawn yet.", 10.5, th.text_muted, TextAlign::Left);
        }
        let (picked, first) = (self.chosen_shape(), self.page_start());
        for row in 0..rows {
            let Some(i) = self.row_shape(row) else { break };
            let Some(l) = self.shapes_layer() else { break };
            let e = &l.elements[i];
            let (name, visible, locked) = (shapes::label(l, i), e.visible, e.locked);
            let what = match &e.component_ref {
                Some(_) => "component".to_string(),
                None if !e.balls.is_empty() => "balls".to_string(),
                None => format!("{} path{}", e.contours.len(), if e.contours.len() == 1 { "" } else { "s" }),
            };
            let at = Rect::new(x, y, w, ROW_H - 3.0);
            let on = picked == Some(i);
            let target = self.shapes.drag.is_some_and(|d| d.0 != d.1 && d.1 == i);
            let border = if target { Some(th.accent) } else { on.then_some(th.accent_border) };
            let id = scene.insert(Some(root), at, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 8.0, border_color: border, border_width: if target { 1.8 } else { 1.0 } });
            scene.set_interactive(id, WidgetTag(TAG_ROW + row as u32), true);
            let typing = self.shapes.field.clone().filter(|_| self.shapes.pick.as_ref().is_some_and(|p| p.1 == i));
            let shown = match &typing {
                Some(t) => self.field_view(t, ((w - 66.0) / 6.6) as usize),
                None => name.chars().take(((w - 128.0) / 6.0) as usize).collect(),
            };
            let ink = if visible { th.text_primary } else { th.text_muted };
            self.text(scene, root, Rect::new(at.x + 8.0, at.y, w - 60.0, at.h), &shown, 10.5, ink, TextAlign::Left);
            if typing.is_none() {
                self.text(scene, root, Rect::new(at.x + w - 124.0, at.y, 70.0, at.h), &what, 9.5, th.text_muted, TextAlign::Right);
            }
            let spot = |k: f32| Rect::new(at.x + w - 48.0 + k * 23.0, at.y, 22.0, at.h);
            let (eye, eye_tip) = if visible { (Icon::Eye, "Hide") } else { (Icon::EyeOff, "Show") };
            self.icon_button(scene, root, spot(0.0), TAG_EYE + row as u32, eye, eye_tip, th, if visible { th.text_secondary } else { th.warn }, false);
            let (lock, lock_tip) = if locked { (Icon::Lock, "Unlock") } else { (Icon::LockOpen, "Lock") };
            self.icon_button(scene, root, spot(1.0), TAG_LOCK + row as u32, lock, lock_tip, th, if locked { th.warn } else { th.text_muted }, false);
            y += ROW_H;
        }
        if count > rows {
            let label = format!("{} to {} of {}: next", first + 1, (first + rows).min(count), count);
            self.button(scene, root, Rect::new(x, y, w, 20.0), TAG_NEXT_PAGE, &label, th.accent, th);
            y += 24.0;
        }
        y += 6.0;
        let bw = (w - 12.0) / 3.0;
        for (i, label) in BUTTONS.into_iter().enumerate() {
            let at = Rect::new(x + (i % 3) as f32 * (bw + 6.0), y + (i / 3) as f32 * 28.0, bw, 24.0);
            self.button(scene, root, at, TAG_DO + i as u32, label, if picked.is_some() || i > 6 { th.text_primary } else { th.text_muted }, th);
        }
    }

    // ---- The menu ------------------------------------------------------------------

    /// The top shape under a place on screen. A hidden one is not there.
    fn shape_at(&self, x: f32, y: f32) -> Option<usize> {
        let l = self.shapes_layer()?;
        let (pt, near) = (self.last_canvas_transform.to_font(x, y), 6.0 / self.last_canvas_transform.scale.max(1e-3));
        (0..l.elements.len()).rev().filter(|&i| l.elements[i].visible).find(|&i| {
            let one = GlyphLayer::new(l.master_name.clone(), 0.0, vec![l.elements[i].clone()]);
            hits(&crate::ttf_compiler::resolved_layer_contours(&self.project, &one, &l.master_name, 0), pt, near)
        })
    }

    /// A right click, or the menu key.
    pub(super) fn open_menu(&mut self, tag: Option<WidgetTag>, x: f32, y: f32) {
        // A right click beside an open menu closes it.
        let had = self.shapes.menu.take().is_some();
        let Some(tag) = tag.filter(|t| !had && self.tab == WorkspaceTab::GlyphStudio && self.dragging_node.is_none() && on_canvas(t.0)) else { return };
        let shape = match decode_node_tag(tag) {
            Some(r) => {
                if !self.selected_nodes.contains(&r) {
                    self.pick_part(None);
                    (self.selected_node, self.selected_nodes) = (Some(r), vec![r]);
                }
                Some(r.elem_idx)
            }
            None => self.shape_at(x, y),
        };
        if let Some(i) = shape.filter(|&i| !self.selected_nodes.iter().any(|r| r.elem_idx == i)) {
            self.pick_shape(i);
        }
        let mut items: Vec<(String, Do)> = Vec::new();
        let one = self.selected_nodes.len() == 1;
        let on_curve = self.selected_node.filter(|_| one).and_then(|r| self.shapes_layer()?.elements.get(r.elem_idx)?.contours.get(r.contour_idx)?.nodes.get(r.node_idx)).map(|n| (n.is_on_curve(), n.kind));
        if let Some((true, kind)) = on_curve {
            items.push((if kind == NodeKind::Corner { "Make it smooth" } else { "Make it a corner" }.into(), Do::Smooth));
            items.push(("Start the contour here".into(), Do::Step("set_start_point")));
            items.push(("Break the path here".into(), Do::Step("break_path")));
        }
        if !self.selected_nodes.is_empty() && (shape.is_some() || decode_node_tag(tag).is_some()) {
            items.push((if one { "Delete the point" } else { "Delete the points" }.into(), Do::DeletePoints));
            items.push((String::new(), Do::Gap));
            for (label, id) in [("Copy", "copy_contours"), ("Cut", "cut_contours"), ("Duplicate", "duplicate_contours"), ("Reverse direction", "reverse_contours")] {
                items.push((label.into(), Do::Step(id)));
            }
            items.push(("Make a shape of it".into(), Do::Group));
        }
        if let (Some(i), Some(l)) = (shape, self.shapes_layer()) {
            let (e, name): (_, String) = (&l.elements[i], shapes::label(l, i).chars().take(16).collect());
            items.push((String::new(), Do::Gap));
            items.push((format!("Hide {name}"), Do::Shape("show_shape", format!("{i} off"))));
            items.push((format!("{} {name}", if e.locked { "Unlock" } else { "Lock" }), Do::Shape("lock_shape", format!("{i} {}", if e.locked { "off" } else { "on" }))));
            if i + 1 < l.elements.len() {
                items.push(("Bring to the top".into(), Do::Shape("move_shape", format!("{i} top"))));
            }
            if i > 0 {
                items.push(("Send to the bottom".into(), Do::Shape("move_shape", format!("{i} bottom"))));
            }
            if e.component_ref.is_none() && !e.locked && e.contours.len() > 1 {
                items.push(("Split into shapes".into(), Do::Shape("split_shape", i.to_string())));
            }
            if let Some(base) = e.component_ref.clone().filter(|b| self.project.glyphs.contains_key(b)) {
                items.push((format!("Open glyph {base}"), Do::Open(base)));
                if !e.locked {
                    items.push(("Delete the component".into(), Do::DeletePart));
                }
            }
        }
        items.push((String::new(), Do::Gap));
        if !self.clipboard.is_empty() {
            items.push(("Paste".into(), Do::Step("paste_contours")));
        }
        if shape.is_none() {
            items.push(("Select all".into(), Do::Step("select_all")));
        }
        let any = |f: fn(&crate::model::Element) -> bool| self.shapes_layer().is_some_and(|l| l.elements.iter().any(f));
        if any(|e| !e.visible) {
            items.push(("Show all shapes".into(), Do::Shape("show_shape", "all on".into())));
        }
        if any(|e| e.locked) {
            items.push(("Unlock all shapes".into(), Do::Shape("lock_shape", "all off".into())));
        }
        if !self.shapes.open {
            items.push(("List of shapes".into(), Do::Card));
        }
        // No line at an end, nor two in a row.
        items.dedup_by(|a, b| a.1 == Do::Gap && b.1 == Do::Gap);
        if items.first().is_some_and(|i| i.1 == Do::Gap) {
            items.remove(0);
        }
        if items.last().is_some_and(|i| i.1 == Do::Gap) {
            items.pop();
        }
        self.shapes.menu = Some(Menu { at: (x, y), items, sel: None });
    }

    fn menu_run(&mut self, k: usize) {
        let Some(what) = self.shapes.menu.take().and_then(|m| m.items.into_iter().nth(k)).map(|i| i.1) else { return };
        match what {
            Do::Shape(id, words) => {
                self.shape_run(id, &words);
            }
            Do::Step(id) => {
                self.run_step(id);
            }
            Do::Smooth => {
                self.toggle_node_type();
            }
            Do::DeletePoints => {
                self.delete_nodes();
            }
            Do::DeletePart => {
                self.delete_part();
            }
            Do::Group => self.group_picked(),
            Do::Open(name) => {
                self.pick_part(None);
                self.show_glyph(name);
            }
            Do::Card => self.shapes_click(TAG_SHAPES),
            Do::Gap => {}
        }
    }

    pub(super) fn menu_click(&mut self, tag: u32) {
        match tag {
            t if (TAG_ITEM..TAG_MENU_END).contains(&t) => self.menu_run((t - TAG_ITEM) as usize),
            TAG_MENU_BOX => {}
            _ => self.shapes.menu = None,
        }
    }

    /// Keys while the menu is open: they all are its.
    pub(super) fn menu_key(&mut self, key: &str) -> Option<bool> {
        let m = self.shapes.menu.as_mut()?;
        let real: Vec<usize> = (0..m.items.len()).filter(|&i| m.items[i].1 != Do::Gap).collect();
        let at = m.sel.and_then(|s| real.iter().position(|&i| i == s));
        match key {
            "down" => m.sel = real.get(at.map_or(0, |a| (a + 1) % real.len())).copied(),
            "up" => m.sel = real.get(at.map_or(real.len() - 1, |a| (a + real.len() - 1) % real.len())).copied(),
            "enter" => match m.sel {
                Some(k) => self.menu_run(k),
                None => self.shapes.menu = None,
            },
            _ => self.shapes.menu = None,
        }
        Some(true)
    }

    pub(super) fn build_menu(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        if self.tab != WorkspaceTab::GlyphStudio {
            self.shapes.menu = None;
        }
        let Some(m) = self.shapes.menu.clone() else { return };
        let scrim = scene.insert(Some(root), Rect::new(0.0, 0.0, width, height), Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 0.0, border_color: None, border_width: 0.0 });
        scene.set_interactive(scrim, WidgetTag(TAG_MENU), false);
        let tall = |d: &Do| if *d == Do::Gap { GAP_H } else { ITEM_H };
        let h = 12.0 + m.items.iter().map(|i| tall(&i.1)).sum::<f32>();
        let at = (m.at.0.min(width - MENU_W - 6.0).max(6.0), m.at.1.min(height - h - 6.0).max(6.0));
        let r = Rect::new(at.0, at.1, MENU_W, h);
        let back = scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius: 14.0, border_color: Some(th.border_strong), border_width: 1.0 });
        scene.set_interactive(back, WidgetTag(TAG_MENU_BOX), false);
        let mut y = r.y + 6.0;
        for (k, (label, what)) in m.items.iter().enumerate() {
            let tag = TAG_ITEM + k as u32;
            if *what == Do::Gap {
                scene.insert(Some(root), Rect::new(r.x + 12.0, y + GAP_H * 0.5, r.w - 24.0, 1.0), Primitive::Rect { fill: th.border_subtle, radius: 0.0, border_color: None, border_width: 0.0 });
            } else {
                let on = m.sel == Some(k) || self.hovered == Some(tag);
                let row = Rect::new(r.x + 6.0, y, r.w - 12.0, ITEM_H);
                let id = scene.insert(Some(root), row, Primitive::Rect { fill: if on { th.accent_soft } else { Color::rgba(0, 0, 0, 0) }, radius: 9.0, border_color: None, border_width: 0.0 });
                scene.set_interactive(id, WidgetTag(tag), true);
                self.text(scene, root, Rect::new(row.x + 10.0, y, row.w - 20.0, ITEM_H), label, 11.5, th.text_primary, TextAlign::Left);
                if let Do::Step(id) = what {
                    let keys = self.keys.map.keys_of(id);
                    self.text(scene, root, Rect::new(row.x + 10.0, y, row.w - 20.0, ITEM_H), keys.split(", ").next().unwrap_or(""), 10.0, th.text_muted, TextAlign::Right);
                }
            }
            y += tall(what);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_ui::path_ui::tests::app;

    /// Two boxes, one of them with a counter, as one shape in every master.
    fn boxes() -> GlyphForgeApp {
        let mut a = app();
        let path = "M 0 0 L 200 0 L 200 200 L 0 200 Z M 400 0 L 700 0 L 700 300 L 400 300 Z M 500 100 L 500 200 L 600 200 L 600 100 Z";
        for l in a.project.glyphs.get_mut("a").unwrap().layers.values_mut() {
            l.elements = vec![crate::model::Element::outline("Main", crate::contour_ops::parse_path(path).unwrap())];
        }
        draw(&mut a);
        a
    }

    fn draw(a: &mut GlyphForgeApp) -> Scene {
        let mut s = Scene::new();
        a.build_scene(&mut s, 1440.0, 900.0);
        s
    }

    fn click(a: &mut GlyphForgeApp, tag: u32) {
        a.handle_action(InputAction::Press { tag: WidgetTag(tag) });
        a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
        draw(a);
    }

    fn right_click(a: &mut GlyphForgeApp, at: Pt) {
        let (x, y) = a.last_canvas_transform.to_screen(at);
        a.handle_action(InputAction::ContextMenu { tag: Some(WidgetTag(TAG_CANVAS_SURFACE)), x, y });
        draw(a);
    }

    fn choose(a: &mut GlyphForgeApp, label: &str) {
        let labels: Vec<String> = a.shapes.menu.as_ref().unwrap().items.iter().map(|i| i.0.clone()).collect();
        let k = labels.iter().position(|l| l == label).unwrap_or_else(|| panic!("{label}: {labels:?}"));
        click(a, TAG_ITEM + k as u32);
    }

    fn list(a: &GlyphForgeApp, m: &str) -> Vec<String> {
        shapes::describe(&a.project.glyphs["a"].layers[m])
    }

    #[test]
    fn the_card_splits_orders_names_locks_and_hides() {
        let mut a = boxes();
        click(&mut a, TAG_SHAPES);
        click(&mut a, TAG_ROW);
        assert_eq!(a.selected_nodes.len(), 12);
        click(&mut a, TAG_DO + 5);
        for m in ["Regular", "Black"] {
            assert_eq!(list(&a, m), ["0: Main 1: 1 path(s)", "1: Main 2: 2 path(s)"], "{m}");
        }
        // The first row is the top shape: drag it below the other.
        a.handle_action(InputAction::Press { tag: WidgetTag(TAG_ROW) });
        let y = a.shapes.shown.1 + ROW_H * 1.5;
        a.handle_drag(WidgetTag(TAG_ROW), 1300.0, y);
        a.handle_action(InputAction::Cancel { tag: WidgetTag(TAG_ROW) });
        draw(&mut a);
        assert_eq!(list(&a, "Black")[0], "0: Main 2: 2 path(s)");
        click(&mut a, TAG_ROW);
        click(&mut a, TAG_DO + 2);
        a.shapes.field = Some("Left box".into());
        assert!(a.handle_nav_key("enter"));
        assert_eq!(list(&a, "Regular")[1], "1: Left box: 1 path(s)");
        click(&mut a, TAG_LOCK);
        click(&mut a, TAG_EYE + 1);
        assert_eq!(list(&a, "Black"), ["0: Main 2: 2 path(s), hidden", "1: Left box: 1 path(s), locked"]);
        // Nothing is left that a selection or a transformation may touch.
        let was = a.project.glyphs["a"].clone();
        a.run_step("select_all");
        assert!(a.selected_nodes.is_empty());
        a.transform_selection("g");
        a.run_step("reverse_contours");
        a.run_step("cut_contours");
        a.set_coordinate(0, 500.0);
        assert_eq!(a.project.glyphs["a"], was);
        while a.project.undo() {}
        assert_eq!(list(&a, "Regular"), ["0: Main: 3 path(s)"]);
    }

    #[test]
    fn a_right_click_offers_what_fits_the_place() {
        let mut a = boxes();
        right_click(&mut a, Pt::new(450.0, 50.0));
        choose(&mut a, "Split into shapes");
        // Inside the counter there is no shape.
        right_click(&mut a, Pt::new(550.0, 150.0));
        assert!(a.shapes.menu.as_ref().unwrap().items.iter().all(|i| !i.0.starts_with("Hide")));
        assert_eq!(a.handle_nav_key("escape"), true);
        assert!(a.shapes.menu.is_none());
        right_click(&mut a, Pt::new(450.0, 50.0));
        choose(&mut a, "Lock Main 2");
        assert!(a.selected_nodes.is_empty());
        let scene = draw(&mut a);
        let tag = encode_node_tag(NodeRef { elem_idx: 1, contour_idx: 0, node_idx: 0 });
        assert!(scene.find_tag(tag).is_none(), "a locked shape has no points to take");
        right_click(&mut a, Pt::new(450.0, 50.0));
        choose(&mut a, "Unlock Main 2");
        right_click(&mut a, Pt::new(100.0, 100.0));
        choose(&mut a, "Hide Main 1");
        assert_eq!(list(&a, "Black")[0], "0: Main 1: 1 path(s), hidden");
        right_click(&mut a, Pt::new(100.0, 100.0));
        choose(&mut a, "Show all shapes");
        // On a point, by the keys.
        a.forget_selection();
        let (x, y) = a.last_canvas_transform.to_screen(Pt::new(0.0, 0.0));
        a.handle_action(InputAction::ContextMenu { tag: Some(encode_node_tag(NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 })), x, y });
        a.handle_nav_key("down");
        a.handle_nav_key("enter");
        assert_eq!(a.project.glyphs["a"].layers["Black"].elements[0].contours[0].nodes[0].kind, NodeKind::Smooth);
        // Other pages have no such menu.
        a.tab = WorkspaceTab::FontMap;
        a.handle_action(InputAction::ContextMenu { tag: Some(WidgetTag(TAG_CANVAS_SURFACE)), x, y });
        assert!(a.shapes.menu.is_none());
    }
}
