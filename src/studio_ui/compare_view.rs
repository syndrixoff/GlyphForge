//! Compare mode: a list of other fonts to lay over the open one (font 1). One shows at a time:
//! keys 2 to 9 choose it and 1 shows the open font alone. Each font in the list also has a switch
//! that adds it to what already shows, in its own colour.

use super::*;
use crate::compare::{difference, Reference};

pub const TAG_COMPARE_TOGGLE: u32 = 2460;
pub const TAG_COMPARE_ALONE: u32 = 2461;
pub const TAG_COMPARE_ADD: u32 = 2462;
pub const TAG_COMPARE_ALIGN: u32 = 2463;
pub const TAG_COMPARE_FILL: u32 = 2464;
pub const TAG_COMPARE_MORE: u32 = 2465;
/// Rows of the list: show only this font, add or remove it, take it off the list.
pub const TAG_COMPARE_ROW: u32 = 2470;
pub const TAG_COMPARE_ALSO: u32 = 2480;
pub const TAG_COMPARE_DROP: u32 = 2488;
/// Rows that fit the card; a longer list has pages.
const ROWS: usize = 8;

struct Other {
    font: Reference,
    shown: bool,
    colour: Color,
}

#[derive(Default)]
pub struct CompareUi {
    pub on: bool,
    others: Vec<Other>,
    page: usize,
    added: usize,
    /// Put the outlines on the same centre instead of the same origin.
    pub centred: bool,
    pub outline_only: bool,
}

const COLOURS: [(u8, u8, u8); 6] = [(245, 140, 40), (220, 70, 190), (40, 180, 110), (150, 110, 240), (230, 70, 70), (20, 170, 200)];

impl GlyphForgeApp {
    /// Add a font file to the list and show it alone.
    pub fn add_reference(&mut self, path: &str) -> Result<(), String> {
        let font = Reference::open(path)?;
        self.status_hint = format!("Font {}: {} ({} glyphs)", self.compare.others.len() + 2, font.name, font.project.glyphs.len());
        self.push_reference(font);
        Ok(())
    }

    fn push_reference(&mut self, font: Reference) {
        let (r, g, b) = COLOURS[self.compare.added % COLOURS.len()];
        self.compare.added += 1;
        self.compare.others.push(Other { font, shown: false, colour: Color::rgb(r, g, b) });
        self.show_only(self.compare.others.len() + 1);
        self.tab = WorkspaceTab::GlyphStudio;
    }

    fn pick_reference(&mut self) {
        let named = std::env::var("GLYPHFORGE_COMPARE_PATH").ok().filter(|p| !p.is_empty());
        let filter = "Fonts and sources | *.gforge *.vfj *.ttf *.otf *.woff *.woff2 *.glyphs *.glyphspackage *.ufo *.designspace *.pfb *.pfa";
        match named.or_else(|| pick_native_open_path("Font to compare with", filter)) {
            Some(p) => {
                if let Err(e) = self.add_reference(&p) {
                    self.status_hint = format!("Could not open it: {}", e);
                }
            }
            None => self.status_hint = "No file chosen".into(),
        }
    }

    /// Show the open font alone (1) or with font `number`; asks for a file when there is none yet.
    pub fn compare_with(&mut self, number: usize) {
        (self.compare.on, self.tab) = (true, WorkspaceTab::GlyphStudio);
        if number < 2 {
            self.show_only(1);
            self.status_hint = "Font 1 alone".into();
        } else if let Some(o) = self.compare.others.get(number - 2) {
            self.status_hint = format!("Font 1 with font {}: {}", number, o.font.name);
            self.show_only(number);
        } else {
            self.pick_reference();
        }
    }

    fn show_only(&mut self, number: usize) {
        self.compare.on = true;
        for (i, o) in self.compare.others.iter_mut().enumerate() {
            o.shown = i + 2 == number;
        }
        if number >= 2 {
            self.compare.page = (number - 2) / ROWS;
        }
    }

    pub(super) fn compare_click(&mut self, tag: u32) {
        let row = |first: u32| (tag >= first && tag < first + ROWS as u32).then(|| self.compare.page * ROWS + (tag - first) as usize);
        let (only, also, drop) = (row(TAG_COMPARE_ROW), row(TAG_COMPARE_ALSO), row(TAG_COMPARE_DROP));
        if let Some(i) = only {
            self.compare_with(i + 2);
        } else if let Some(o) = also.and_then(|i| self.compare.others.get_mut(i)) {
            o.shown = !o.shown;
        } else if let Some(i) = drop.filter(|i| *i < self.compare.others.len()) {
            self.status_hint = format!("Took {} off the list", self.compare.others.remove(i).font.name);
            self.compare.page = self.compare.page.min(self.compare.others.len().saturating_sub(1) / ROWS);
        }
        match tag {
            TAG_COMPARE_TOGGLE if self.compare.on => self.compare.on = false,
            TAG_COMPARE_TOGGLE => {
                self.compare.on = true;
                if self.compare.others.is_empty() {
                    self.pick_reference();
                }
            }
            TAG_COMPARE_ALONE => self.compare_with(1),
            TAG_COMPARE_ADD => self.pick_reference(),
            TAG_COMPARE_ALIGN => self.compare.centred = !self.compare.centred,
            TAG_COMPARE_FILL => self.compare.outline_only = !self.compare.outline_only,
            TAG_COMPARE_MORE => self.compare.page = (self.compare.page + 1) % self.compare.others.len().div_ceil(ROWS).max(1),
            _ => {}
        }
    }

    /// The fonts that show over the open one, with their numbers.
    pub(super) fn shown(&self) -> impl Iterator<Item = (usize, &Reference, Color)> {
        let on = self.compare.on;
        self.compare.others.iter().enumerate().filter(move |(_, o)| on && o.shown).map(|(i, o)| (i + 2, &o.font, o.colour))
    }

    /// A font's glyph, in the units of the open one, moved to where it is compared.
    fn reference_layer(&self, font: &Reference, glyph: &str) -> Option<GlyphLayer> {
        let mut layer = font.layer(&self.project, glyph, &self.active_master)?;
        if self.compare.centred {
            let mine = crate::instances::layer_at(&self.project, glyph, &self.active_master)?;
            let by = (mine.advance_width - layer.advance_width) / 2.0;
            layer.elements.iter_mut().flat_map(|e| &mut e.contours).flat_map(|c| &mut c.nodes).for_each(|n| n.pt.x += by);
        }
        Some(layer)
    }

    /// Lay the other fonts' glyphs on the canvas.
    pub(super) fn draw_reference(&self, scene: &mut Scene, root: ElementId) {
        let t = self.last_canvas_transform;
        let (sx, sy) = (|v: f32| t.origin_x + v * t.scale, |v: f32| t.baseline_y - v * t.scale);
        for (_, font, col) in self.shown() {
            let Some(layer) = self.reference_layer(font, &self.active_glyph) else { continue };
            if !self.compare.outline_only {
                self.fill_layer(scene, root, &layer, &sx, &sy, col.mul_alpha(0.22));
            }
            for c in layer.elements.iter().flat_map(|e| &e.contours) {
                let p = flatten_contour(c, 12);
                for i in 0..p.len() {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    self.line(scene, root, sx(a.x), sy(a.y), sx(b.x), sy(b.y), col, 1.6);
                }
            }
            // Where its advance ends.
            if !self.compare.centred {
                let x = sx(layer.advance_width);
                self.line(scene, root, x, sy(0.0) - 24.0, x, sy(0.0) + 24.0, col, 2.0);
            }
        }
    }

    /// The preview strip's words in the other fonts, each with its own spacing.
    pub(super) fn draw_reference_line(&self, scene: &mut Scene, root: ElementId, line: &[String], start: f32, base: f32, scale: f32) {
        for (_, font, col) in self.shown() {
            let mut x = start;
            for name in line {
                let Some(layer) = font.layer(&self.project, name, &self.active_master) else { continue };
                self.fill_layer(scene, root, &layer, &|v| x + v * scale, &|v| base - v * scale, col.mul_alpha(0.55));
                x += layer.advance_width * scale;
            }
        }
    }

    fn chip(&self, scene: &mut Scene, root: ElementId, r: Rect, tag: u32, label: &str, on: bool, th: StudioTheme) {
        let id = scene.insert(Some(root), r, Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_elev }, radius: 10.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
        scene.set_interactive(id, WidgetTag(tag), true);
        self.text(scene, root, r, label, 11.0, th.text_primary, TextAlign::Center);
    }

    /// The list of fonts, over the left of the canvas.
    pub(super) fn build_compare_card(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, th: StudioTheme) {
        if !self.compare.on {
            return;
        }
        let total = self.compare.others.len();
        let rows: Vec<(String, Color, bool)> = self.compare.others.iter().skip(self.compare.page * ROWS).take(ROWS).map(|o| (o.font.name.clone(), o.colour, o.shown)).collect();
        let said: Vec<(Color, String)> = self
            .shown()
            .take(3)
            .map(|(n, f, col)| (col, format!("{}: {}", n, difference(&self.project, &self.active_glyph, &self.active_master, f).unwrap_or_else(|| "same width and outline".to_string()))))
            .collect();
        let w = 264.0;
        let h = 82.0 + (rows.len() + 1) as f32 * 30.0 + said.len() as f32 * 30.0 + if total > ROWS { 24.0 } else { 0.0 };
        let r = Rect::new(x, y, w, h);
        let id = self.glass(scene, root, r, 16.0, th.border_strong, th);
        scene.set_interactive(id, WidgetTag(TAG_TITLEBAR_DRAG + 9), false);
        self.text(scene, root, Rect::new(x + 14.0, y + 8.0, 120.0, 18.0), "COMPARE", 10.5, th.text_muted, TextAlign::Left);
        self.chip(scene, root, Rect::new(x + w - 132.0, y + 6.0, 60.0, 22.0), TAG_COMPARE_ALIGN, "Centre", self.compare.centred, th);
        self.chip(scene, root, Rect::new(x + w - 68.0, y + 6.0, 60.0, 22.0), TAG_COMPARE_FILL, "Lines", self.compare.outline_only, th);
        let dot = |scene: &mut Scene, at: f32, col: Color| {
            scene.insert(Some(root), Rect::new(x + 16.0, at + 9.0, 8.0, 8.0), Primitive::Circle { cx: 4.0, cy: 4.0, radius: 4.0, fill: col, stroke: None });
        };
        let mut cy = y + 36.0;
        let alone = rows.iter().all(|r| !r.2) && said.is_empty();
        let mine = format!("1  {}", self.project.family_name.chars().take(24).collect::<String>());
        self.chip(scene, root, Rect::new(x + 8.0, cy, w - 16.0, 26.0), TAG_COMPARE_ALONE, "", alone, th);
        dot(scene, cy, th.glyph_stroke);
        self.text(scene, root, Rect::new(x + 32.0, cy, w - 44.0, 26.0), &mine, 11.0, th.text_primary, TextAlign::Left);
        cy += 30.0;
        for (i, (name, col, shown)) in rows.iter().enumerate() {
            let line = Rect::new(x + 8.0, cy, w - 72.0, 26.0);
            self.chip(scene, root, line, TAG_COMPARE_ROW + i as u32, "", *shown, th);
            dot(scene, cy, *col);
            let number = self.compare.page * ROWS + i + 2;
            let short: String = if name.chars().count() > 22 { name.chars().take(21).chain(['…']).collect() } else { name.clone() };
            self.text(scene, root, Rect::new(x + 32.0, cy, w - 100.0, 26.0), &format!("{}  {}", number, short), 11.0, th.text_primary, TextAlign::Left);
            let tip = if *shown { "Hide this font" } else { "Show it as well" };
            self.icon_button(scene, root, Rect::new(x + w - 60.0, cy, 26.0, 26.0), TAG_COMPARE_ALSO + i as u32, Icon::Eye, tip, th, if *shown { *col } else { th.text_muted }, false);
            self.icon_button(scene, root, Rect::new(x + w - 32.0, cy, 26.0, 26.0), TAG_COMPARE_DROP + i as u32, Icon::Close, "Take off the list", th, th.text_muted, false);
            cy += 30.0;
        }
        if total > ROWS {
            let label = format!("More fonts  ({}/{})", self.compare.page + 1, total.div_ceil(ROWS));
            self.chip(scene, root, Rect::new(x + 8.0, cy, w - 16.0, 20.0), TAG_COMPARE_MORE, &label, false, th);
            cy += 24.0;
        }
        self.chip(scene, root, Rect::new(x + 8.0, cy + 4.0, w - 16.0, 26.0), TAG_COMPARE_ADD, "Add font…", false, th);
        cy += 36.0;
        for (col, text) in said {
            // Two lines of room for each.
            let cut = text.char_indices().nth(42).map_or(text.len(), |c| c.0);
            let cut = if cut < text.len() { text[..cut].rfind(' ').unwrap_or(cut) } else { cut };
            self.text(scene, root, Rect::new(x + 14.0, cy, w - 24.0, 14.0), &text[..cut], 10.0, col, TextAlign::Left);
            self.text(scene, root, Rect::new(x + 14.0, cy + 14.0, w - 24.0, 14.0), text[cut..].trim(), 10.0, col, TextAlign::Left);
            cy += 30.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_switches_choose_the_fonts() {
        let mut a = GlyphForgeApp::new();
        let mine = a.project.clone();
        for i in 0..12 {
            let mut other = mine.clone();
            other.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().advance_width += 10.0 * i as f32;
            a.push_reference(Reference::new(format!("font {i}"), other));
        }
        let shown = |a: &GlyphForgeApp| a.shown().map(|s| s.0).collect::<Vec<_>>();
        let mut scene = Scene::new();
        for (key, want) in [('2', vec![2]), ('3', vec![3]), ('1', vec![])] {
            assert!(a.handle_text(key));
            assert_eq!(shown(&a), want);
            a.build_scene(&mut scene, 1440.0, 900.0);
        }
        a.compare_with(3);
        a.compare_click(TAG_COMPARE_ALSO); // adds font 2 to font 3
        assert_eq!(shown(&a), [2, 3]);
        a.compare_click(TAG_COMPARE_MORE); // second page: fonts 10 to 13
        a.compare_click(TAG_COMPARE_ROW + 3);
        assert_eq!(shown(&a), [13]);
        a.compare_click(TAG_COMPARE_DROP);
        assert_eq!(a.compare.others.len(), 11);
        a.compare_click(TAG_COMPARE_TOGGLE);
        assert!(shown(&a).is_empty() && !a.compare.on);
    }
}
