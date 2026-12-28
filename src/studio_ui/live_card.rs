//! The card of the live filters in the right panel: add one, change its numbers, reorder,
//! remove or expand. The canvas shows the result behind the drawn points.

use super::*;
use crate::effects::{describe, has_filters, slots};
use min_engine::scene::ElementId;

/// Opens and closes the card.
pub const TAG_LIVE: u32 = 200;
const TAG_ADD: u32 = 201;
const TAG_ROW: u32 = 215;
const TAG_PAGE: u32 = 219;
/// Smaller and larger, for each of two values.
const TAG_STEP: u32 = 220;
const TAG_REMOVE: u32 = 225;
const TAG_UP: u32 = 226;
const TAG_EXPAND: u32 = 227;
pub const TAG_LIVE_END: u32 = 228;

const ROWS: usize = 4;
/// Chip, action and the values it starts with.
const CHIPS: [(&str, &str, &str); 14] = [
    ("Weight", "live_weight", "10 10"),
    ("Slant", "live_slant", "10"),
    ("Move pts", "live_delta", "0 20"),
    ("Rough", "live_roughen", "60 8"),
    ("Arc", "live_envelope", "100 100"),
    ("Wave", "live_wave", "30 1"),
    ("Persp.", "live_perspective", "0 0 0 0 -80 0 80 0"),
    ("Extrude", "live_extrude", "60 -60"),
    ("Shadow", "live_shadow", "40 -40"),
    ("Round", "live_corners", "20 0.6"),
    ("Traps", "live_ink_traps", "24 14"),
    // The pattern glyph is asked for.
    ("Skin", "live_skin", ""),
    ("Glue", "live_glue", "30 20"),
    ("Mesh", "live_mesh", "2 2"),
];

#[derive(Debug, Clone, Default)]
pub struct LiveUi {
    pub open: bool,
    pub(super) pick: usize,
    /// The point of the mesh being dragged.
    pub(super) mesh: Option<super::mesh_view::Held>,
}

/// Names and steps of the first two numbers of a filter line.
fn knobs(kind: &str) -> &'static [(&'static str, f32)] {
    match kind {
        "weight" => &[("across", 5.0), ("up", 5.0)],
        "slant" => &[("degrees", 2.0)],
        "roughen" => &[("size", 10.0), ("amount", 2.0)],
        "envelope" => &[("top", 20.0), ("bottom", 20.0)],
        "wave" => &[("height", 10.0), ("waves", 0.5)],
        "extrude" | "shadow" => &[("right", 10.0), ("up", 10.0)],
        "corners" => &[("radius", 5.0), ("smooth", 0.1)],
        "inktrap" => &[("depth", 4.0), ("width", 4.0)],
        "delta" => &[("right", 5.0), ("up", 5.0)],
        "pattern" => &[("across", 1.0), ("up", 1.0)],
        "glue" => &[("radius", 5.0), ("gap", 4.0)],
        "perspective" => &[("corner x", 10.0), ("corner y", 10.0)],
        _ => &[],
    }
}

impl GlyphForgeApp {
    pub(super) fn live_layer(&self) -> Option<&GlyphLayer> {
        self.project.glyphs.get(&self.active_glyph)?.layers.get(&self.active_master)
    }

    /// The picked points as `contour.node`, counted over the whole glyph.
    fn picked_points(&self) -> Vec<String> {
        let Some(layer) = self.live_layer() else { return Vec::new() };
        let mut refs: Vec<NodeRef> = self.selected_nodes.clone();
        refs.extend(self.selected_node.filter(|n| !refs.contains(n)));
        let mut before = Vec::new();
        let mut count = 0;
        for e in &layer.elements {
            before.push(count);
            if e.visible {
                let alone = GlyphLayer::new(layer.master_name.clone(), 0.0, vec![e.clone()]);
                count += crate::ttf_compiler::resolved_layer_contours(&self.project, &crate::effects::drawn(&alone), &layer.master_name, 0).len();
            }
        }
        refs.iter().filter_map(|n| Some(format!("{}.{}", before.get(n.elem_idx)? + n.contour_idx, n.node_idx))).collect()
    }

    fn live_run(&mut self, id: &str, input: &str) {
        let redo = self.project.redo_stack.clone();
        self.project.push_undo();
        let done = crate::actions::run(&mut self.project, id, input, std::slice::from_ref(&self.active_glyph));
        self.status_hint = done.unwrap_or_else(|e| {
            self.project.undo_stack.pop();
            self.project.redo_stack = redo;
            e
        });
    }

    pub(super) fn live_click(&mut self, tag: u32) {
        let count = self.live_layer().map_or(0, |l| slots(l).len());
        self.live.pick = self.live.pick.min(count.saturating_sub(1));
        match tag {
            TAG_LIVE => (self.live.open, self.parts.open, self.shapes.open) = (!self.live.open, false, false),
            t if (TAG_ADD..TAG_ADD + CHIPS.len() as u32).contains(&t) => {
                let (_, id, values) = CHIPS[(t - TAG_ADD) as usize];
                if values.is_empty() {
                    if let Some(i) = crate::actions::ACTIONS.iter().position(|a| a.id == id) {
                        self.run_command(crate::keymap::Run::Action(i, None));
                    }
                    return;
                }
                let input = if id == "live_delta" { format!("{} {}", values, self.picked_points().join(" ")) } else { values.to_string() };
                self.live_run(id, &input);
                let now = self.live_layer().map_or(0, |l| slots(l).len());
                if now > count {
                    self.live.pick = now - 1;
                }
            }
            t if (TAG_ROW..TAG_PAGE).contains(&t) => self.live.pick = self.live.pick / ROWS * ROWS + (t - TAG_ROW) as usize,
            TAG_PAGE => self.live.pick = (self.live.pick / ROWS + 1) % count.div_ceil(ROWS).max(1) * ROWS,
            t if (TAG_STEP..TAG_STEP + 4).contains(&t) => {
                let k = (t - TAG_STEP) as usize;
                let Some(line) = self.live_layer().and_then(|l| crate::effects::filter_at(l, *slots(l).get(self.live.pick)?)).map(crate::effects::line) else { return };
                let mut words = line.split_whitespace();
                let kind = words.next().unwrap_or("");
                let Some(&(_, step)) = knobs(kind).get(k / 2) else { return };
                let step = if k % 2 == 0 { -step } else { step };
                let values: Vec<f32> = if kind == "delta" {
                    words.next().and_then(|w| w.split_once(':')).map_or(Vec::new(), |(_, v)| v.split(',').filter_map(|v| v.parse().ok()).collect())
                } else {
                    words.map_while(|w| w.parse().ok()).collect()
                };
                // Perspective moves the top corners apart or together.
                let mut new = values.clone();
                if kind == "perspective" && new.len() == 8 {
                    let at = 4 + k / 2;
                    new[at] -= step;
                    new[at + 2] += step;
                } else {
                    let Some(v) = new.get_mut(k / 2) else { return };
                    *v = ((*v + step) * 100.0).round() / 100.0;
                    if kind == "roughen" && k / 2 == 0 {
                        *v = v.max(4.0);
                    }
                    if kind == "pattern" || kind == "glue" {
                        *v = v.max(if kind == "pattern" { 1.0 } else { 0.0 });
                    }
                }
                let takes = match kind {
                    "roughen" => 2,
                    "inktrap" => 4,
                    _ => new.len(),
                };
                let list = new.iter().take(takes).map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
                self.live_run("live_set", &format!("{} {}", self.live.pick, list));
            }
            TAG_REMOVE => self.live_run("live_remove", &self.live.pick.to_string()),
            TAG_UP => {
                let Some(list) = self.live_layer().map(slots) else { return };
                let at = self.live.pick;
                if at > 0 && list[at - 1].0 == list[at].0 {
                    self.live_run("live_move", &format!("{} {}", at, at - 1));
                    self.live.pick = at - 1;
                }
            }
            TAG_EXPAND => {
                self.live_run("live_expand", "");
                (self.selected_node, self.live.pick) = (None, 0);
                self.selected_nodes.clear();
            }
            _ => {}
        }
    }

    pub(super) fn build_live_card(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        self.card(scene, root, r, "LIVE FILTERS", th);
        self.button(scene, root, Rect::new(r.x + r.w - 76.0, r.y + 6.0, 64.0, 20.0), TAG_LIVE, "Close", th.accent, th);
        let (x, w) = (r.x + 12.0, r.w - 24.0);
        let cw = (w - 18.0) / 4.0;
        for (i, (label, _, _)) in CHIPS.iter().enumerate() {
            let at = Rect::new(x + (i % 4) as f32 * (cw + 6.0), r.y + 32.0 + (i / 4) as f32 * 28.0, cw, 24.0);
            self.button(scene, root, at, TAG_ADD + i as u32, label, th.text_primary, th);
        }
        let mut y = r.y + 32.0 + CHIPS.len().div_ceil(4) as f32 * 28.0 + 6.0;
        let lines = self.live_layer().map(describe).unwrap_or_default();
        if lines.is_empty() {
            self.text(scene, root, Rect::new(x, y, w, 18.0), "None yet. The drawing is never changed.", 10.5, th.text_muted, TextAlign::Left);
            return;
        }
        self.live.pick = self.live.pick.min(lines.len() - 1);
        let first = self.live.pick / ROWS * ROWS;
        for (i, line) in lines.iter().enumerate().skip(first).take(ROWS) {
            let at = Rect::new(x, y, w, 22.0);
            let on = i == self.live.pick;
            let id = scene.insert(Some(root), at, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 8.0, border_color: on.then_some(th.accent_border), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(TAG_ROW + (i - first) as u32), true);
            let room = (w / 6.2) as usize;
            // The piece counts of roughen are bookkeeping.
            let short: String = line.split(" counts=").next().unwrap_or("").chars().take(room).collect();
            self.text(scene, root, Rect::new(at.x + 8.0, at.y, at.w - 16.0, at.h), &short, 10.5, th.text_primary, TextAlign::Left);
            y += 25.0;
        }
        if lines.len() > ROWS {
            let label = format!("{} to {} of {}: next", first + 1, (first + ROWS).min(lines.len()), lines.len());
            self.button(scene, root, Rect::new(x, y, w, 20.0), TAG_PAGE, &label, th.accent, th);
            y += 24.0;
        }
        let picked = self.live_layer().and_then(|l| crate::effects::filter_at(l, *slots(l).get(self.live.pick)?)).map(crate::effects::line).unwrap_or_default();
        for (k, (name, _)) in knobs(picked.split_whitespace().next().unwrap_or("")).iter().enumerate() {
            y += 2.0;
            self.text(scene, root, Rect::new(x + 4.0, y, w - 90.0, 22.0), name, 11.0, th.text_secondary, TextAlign::Left);
            for (s, sign) in ["−", "+"].into_iter().enumerate() {
                self.button(scene, root, Rect::new(x + w - 70.0 + s as f32 * 36.0, y, 34.0, 22.0), TAG_STEP + (k * 2 + s) as u32, sign, th.text_primary, th);
            }
            y += 24.0;
        }
        if picked.starts_with("mesh") {
            self.text(scene, root, Rect::new(x + 4.0, y, w - 8.0, 18.0), "Drag the points of the grid on the canvas.", 10.5, th.text_secondary, TextAlign::Left);
            y += 20.0;
        }
        y += 4.0;
        let bw = (w - 12.0) / 3.0;
        for (i, (label, tag)) in [("Remove", TAG_REMOVE), ("Move up", TAG_UP), ("Expand all", TAG_EXPAND)].into_iter().enumerate() {
            self.button(scene, root, Rect::new(x + i as f32 * (bw + 6.0), y, bw, 24.0), tag, label, th.accent, th);
        }
    }

    /// The outline of the filtered glyph, over the faint fill of the result.
    pub(super) fn draw_live_result(&self, scene: &mut Scene, root: ElementId, layer: &GlyphLayer, to_sx: &dyn Fn(f32) -> f32, to_sy: &dyn Fn(f32) -> f32, th: StudioTheme) {
        if !has_filters(layer) {
            return;
        }
        let shown = crate::ttf_compiler::flatten_layer_components(&self.project, layer, &layer.master_name);
        for c in shown.elements.iter().flat_map(|e| &e.contours) {
            let p = flatten_contour(c, 10);
            let n = if c.closed { p.len() } else { p.len().saturating_sub(1) };
            for i in 0..n {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                self.line(scene, root, to_sx(a.x), to_sy(a.y), to_sx(b.x), to_sy(b.y), th.ok, 1.6);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_adds_changes_and_removes_filters() {
        let mut app = GlyphForgeApp::new();
        let layer = |a: &GlyphForgeApp| a.live_layer().unwrap().clone();
        let drawn = layer(&app).elements;
        let line = |a: &GlyphForgeApp| layer(a).filters.iter().map(crate::effects::line).collect::<Vec<_>>();
        app.live_click(TAG_LIVE);
        app.live_click(TAG_ADD + 1);
        app.live_click(TAG_ADD + 4);
        assert_eq!(line(&app), ["slant 10", "envelope 100 100"]);
        app.live_click(TAG_STEP + 1);
        app.live_click(TAG_UP);
        assert_eq!(line(&app), ["envelope 120 100", "slant 10"]);
        app.live_click(TAG_REMOVE);
        assert_eq!((line(&app), layer(&app).elements), (vec!["slant 10".to_string()], drawn.clone()));
        // Points picked on the canvas are the ones a delta moves.
        app.selected_nodes = vec![NodeRef { elem_idx: 0, contour_idx: 1, node_idx: 2 }];
        app.live_click(TAG_ADD + 2);
        assert_eq!(line(&app)[1], "delta 1.2:0,20");
        app.live_click(TAG_EXPAND);
        assert!(line(&app).is_empty() && app.live_layer().unwrap().elements != drawn);
    }
}
