//! Colour fonts: `CPAL` palettes and `COLR` layers (version 0, and version 1 with gradients) are
//! read into an editable, glyph-name based model and compiled back. `SVG `, `sbix`,
//! `CBDT`/`CBLC` and the rare `COLR` version 1 tables that layers cannot express are kept byte
//! for byte and written back while the glyph order they were made for is unchanged (they
//! address glyphs by number).

use crate::gsub::{spend, start_table};
use crate::color_paint::{Fill, Layer, Part, IDENTITY};
use crate::model::{Element, FontProject, Glyph, GlyphLayer};
use crate::ttf_compiler::VariationModel;
use std::collections::BTreeMap;

/// Tables carried through as they are.
pub const RAW_TAGS: [&str; 7] = ["COLR", "SVG ", "sbix", "CBDT", "CBLC", "MATH", "BASE"];

/// Editable picture of a glyph for one size: a PNG, JPEG or TIFF file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitmapGlyph {
    pub ppem: u16,
    pub x: i16,
    pub y: i16,
    /// Image tag such as `"png "`, `"jpg "`, or `"rgba"`.
    pub format: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ColorData {
    /// `CPAL` palettes, each a list of RGBA colours.
    pub palettes: Vec<Vec<[u8; 4]>>,
    /// Base glyph -> layers bottom to top; palette entry `0xFFFF` is the text colour.
    pub layers: BTreeMap<String, Vec<Part>>,
    /// Editable bitmap strikes per glyph (`sbix`/`CBDT`-style payloads).
    pub bitmaps: BTreeMap<String, Vec<BitmapGlyph>>,
    /// Tables kept verbatim, by tag.
    pub raw: BTreeMap<String, Vec<u8>>,
    /// Glyph order the verbatim tables refer to.
    pub raw_order: Vec<String>,
}

impl ColorData {
    pub fn is_empty(&self) -> bool {
        self.palettes.is_empty() && self.layers.is_empty() && self.bitmaps.is_empty() && self.raw.is_empty()
    }

    /// Short description for status lines, such as `COLR v1, 2 palettes`.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.raw.contains_key("COLR") {
            parts.push("COLR v1".to_string());
        } else if !self.layers.is_empty() {
            let v = if self.layers.values().flatten().all(|p| p.plain().is_some()) { 0 } else { 1 };
            parts.push(format!("COLR v{} ({} colour glyphs)", v, self.layers.len()));
        }
        if !self.palettes.is_empty() {
            parts.push(format!("{} palette{}", self.palettes.len(), if self.palettes.len() == 1 { "" } else { "s" }));
        }
        for (tag, name) in [("SVG ", "SVG"), ("sbix", "sbix bitmaps"), ("CBDT", "CBDT bitmaps"), ("MATH", "MATH table"), ("BASE", "BASE table")] {
            if self.raw.contains_key(tag) {
                parts.push(name.to_string());
            }
        }
        if !self.bitmaps.is_empty() {
            parts.push(format!("pictures of {} glyph(s)", self.bitmaps.len()));
        }
        parts.join(", ")
    }
}

/// Palette entry that stands for the text colour.
pub const TEXT_COLOR: u16 = 0xFFFF;
/// Colours of the first palette made here.
const STARTER: [[u8; 4]; 6] = [[62, 99, 221, 255], [229, 72, 77, 255], [245, 165, 36, 255], [48, 164, 108, 255], [142, 78, 198, 255], [18, 165, 188, 255]];

impl ColorData {
    /// Can the colour layers be edited? Some rare paints are only kept, not edited.
    pub fn check_editable(&self) -> Result<(), String> {
        if self.raw.contains_key("COLR") {
            return Err("the colour layers of this font use blending or other rare paints, which are kept but cannot be edited; the action `color_clear_all` removes them".into());
        }
        Ok(())
    }

    /// The colour of an entry; `None` for the text colour.
    pub fn rgba(&self, palette: usize, entry: u16) -> Option<[u8; 4]> {
        if entry == TEXT_COLOR {
            return None;
        }
        self.palettes.get(palette).or_else(|| self.palettes.first())?.get(entry as usize).copied()
    }

    /// Number of colours in each palette.
    pub fn entries(&self) -> usize {
        self.palettes.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// Add a colour to every palette and return its entry.
    pub fn add_entry(&mut self, rgba: [u8; 4]) -> Result<u16, String> {
        let n = self.entries();
        if n >= 4096 {
            return Err("a palette has at most 4096 colours".into());
        }
        if self.palettes.is_empty() {
            self.palettes.push(Vec::new());
        }
        for p in &mut self.palettes {
            p.resize(n, [0, 0, 0, 255]);
            p.push(rgba);
        }
        Ok(n as u16)
    }

    pub fn set_entry(&mut self, palette: usize, entry: usize, rgba: [u8; 4]) -> Result<(), String> {
        let count = self.palettes.len();
        let slot = self.palettes.get_mut(palette).ok_or_else(|| format!("no palette {}: the font has {}, counted from 0", palette, count))?;
        *slot.get_mut(entry).ok_or_else(|| format!("no colour {} in palette {}", entry, palette))? = rgba;
        Ok(())
    }

    /// Remove an entry that no layer uses.
    pub fn remove_entry(&mut self, entry: usize) -> Result<(), String> {
        if entry >= self.entries() {
            return Err(format!("no colour {}", entry));
        }
        if !self.raw.is_empty() {
            return Err("the imported colour tables may use this colour".into());
        }
        if let Some((g, _)) = self.layers.iter().find(|(_, l)| l.iter().flat_map(|x| x.fill.inks()).any(|i| i.entry as usize == entry)) {
            return Err(format!("`{}` uses colour {}", g, entry));
        }
        self.palettes.iter_mut().filter(|p| entry < p.len()).for_each(|p| {
            p.remove(entry);
        });
        self.layers.values_mut().flatten().flat_map(|l| l.fill.inks_mut()).filter(|i| i.entry != TEXT_COLOR && i.entry as usize > entry).for_each(|i| i.entry -= 1);
        self.palettes.retain(|p| !p.is_empty());
        Ok(())
    }

    /// Rename (`Some`) or forget (`None`) a glyph.
    pub fn rename_glyph(&mut self, old: &str, new: Option<&str>) {
        if let (Some(l), Some(n)) = (self.layers.remove(old), new) {
            self.layers.insert(n.to_string(), l);
        }
        match new {
            Some(n) => self.layers.values_mut().flatten().filter(|l| l.glyph == old).for_each(|l| l.glyph = n.to_string()),
            None => self.layers.values_mut().for_each(|v| v.retain(|l| l.glyph != old)),
        }
        self.layers.retain(|_, l| !l.is_empty());
        if let (Some(b), Some(n)) = (self.bitmaps.remove(old), new) {
            self.bitmaps.insert(n.to_string(), b);
        }
        // The tables of the opened font go by number, which stays.
        if let (Some(at), Some(n)) = (self.raw_order.iter().position(|x| x == old), new) {
            self.raw_order[at] = n.to_string();
        }
    }
}

/// The `sbix` tag of a picture format by its name.
fn bitmap_tag(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "png" => Some("png "),
        "jpg" | "jpeg" => Some("jpg "),
        "tif" | "tiff" => Some("tiff"),
        _ => None,
    }
}

/// The same from the first bytes of a picture.
fn bitmap_format(d: &[u8]) -> Option<&'static str> {
    match d {
        [0x89, b'P', b'N', b'G', ..] => Some("png "),
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg "),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some("tiff"),
        _ => None,
    }
}

/// An `sbix` table with the pictures of the glyphs in `order`, one strike for each size.
fn encode_sbix(bitmaps: &BTreeMap<String, Vec<BitmapGlyph>>, order: &[String]) -> Option<Vec<u8>> {
    let sizes: std::collections::BTreeSet<u16> = order.iter().filter_map(|n| bitmaps.get(n)).flatten().map(|b| b.ppem).collect();
    if sizes.is_empty() {
        return None;
    }
    let mut out = [vec![0, 1, 0, 1], (sizes.len() as u32).to_be_bytes().to_vec()].concat();
    out.resize(8 + 4 * sizes.len(), 0);
    for (i, ppem) in sizes.into_iter().enumerate() {
        let start = out.len();
        out[8 + 4 * i..12 + 4 * i].copy_from_slice(&(start as u32).to_be_bytes());
        out.extend(ppem.to_be_bytes());
        out.extend(72u16.to_be_bytes());
        let list = out.len();
        out.resize(list + 4 * (order.len() + 1), 0);
        for g in 0..=order.len() {
            let at = (out.len() - start) as u32;
            out[list + 4 * g..list + 4 * g + 4].copy_from_slice(&at.to_be_bytes());
            let picture = order.get(g).and_then(|n| bitmaps.get(n)?.iter().find(|b| b.ppem == ppem));
            if let Some((b, tag)) = picture.and_then(|b| Some((b, bitmap_tag(b.format.trim())?))) {
                out.extend(b.x.to_be_bytes());
                out.extend(b.y.to_be_bytes());
                out.extend(tag.as_bytes());
                out.extend(&b.data);
            }
        }
    }
    Some(out)
}

/// `#rrggbb` or `#rrggbbaa`.
pub fn parse_hex(word: &str) -> Result<[u8; 4], String> {
    let h = word.trim_start_matches('#');
    if !matches!(h.len(), 6 | 8) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("`{}` is not a colour; write #rrggbb or #rrggbbaa", word));
    }
    let v = unhex(h);
    Ok([v[0], v[1], v[2], v.get(3).copied().unwrap_or(255)])
}

pub fn hex_text(c: [u8; 4]) -> String {
    format!("#{}", hex(if c[3] == 255 { &c[..3] } else { &c }))
}

/// A layer colour as typed: `text`, the number of an entry, or `#rrggbb`, which is looked up in
/// the first palette and added to all palettes when it is new.
fn layer_color(c: &mut ColorData, word: &str) -> Result<u16, String> {
    if word == "text" {
        return Ok(TEXT_COLOR);
    }
    if word.starts_with('#') {
        let rgba = parse_hex(word)?;
        return match c.palettes.first().and_then(|p| p.iter().position(|x| *x == rgba)) {
            Some(i) => Ok(i as u16),
            None => c.add_entry(rgba),
        };
    }
    let n = word.parse::<usize>().map_err(|_| format!("`{}` is not a colour: use #rrggbb, the number of a palette colour, or text", word))?;
    if n < c.entries() { Ok(n as u16) } else { Err(format!("no colour {}: the palette has {}, counted from 0", n, c.entries())) }
}

/// A free name for a layer glyph of `base`.
fn layer_name(p: &FontProject, base: &str) -> String {
    (1..).map(|i| format!("{}.color{}", base, i)).find(|n| !p.glyphs.contains_key(n)).unwrap_or_default()
}

/// A glyph that serves as a colour layer of `base`, made from its layers by `part`.
fn add_layer_glyph(p: &mut FontProject, base: &Glyph, part: impl Fn(&GlyphLayer) -> Vec<Element>) -> String {
    let name = layer_name(p, &base.name);
    let mut g = Glyph::new(name.clone(), None);
    for (m, l) in &base.layers {
        g.layers.insert(m.clone(), GlyphLayer::new(m.clone(), l.advance_width, part(l)));
    }
    crate::actions::add_glyph(p, g);
    name
}

/// Copy the glyph's own shape into a new layer glyph on top of its colour layers.
pub fn add_own_layer(p: &mut FontProject, name: &str, entry: u16) -> Result<String, String> {
    p.color.check_editable()?;
    let g = p.glyphs.get(name).cloned().ok_or_else(|| format!("no glyph named `{}`", name))?;
    let new = add_layer_glyph(p, &g, |l| l.elements.clone());
    for (m, l) in &mut p.glyphs.get_mut(&new).expect("just added").layers {
        l.filters = g.layers[m].filters.clone();
    }
    p.color.layers.entry(name.to_string()).or_default().push(Part::solid(new.clone(), entry));
    Ok(new)
}

/// The shapes of a layer: its elements, or the contours of the only one, holes with their
/// outer contour.
fn shapes(l: &GlyphLayer) -> Vec<(usize, Option<Vec<usize>>)> {
    let filled: Vec<usize> = (0..l.elements.len()).filter(|&i| l.elements[i].visible && (l.elements[i].component_ref.is_some() || !l.elements[i].contours.is_empty())).collect();
    let [only] = filled[..] else { return filled.into_iter().map(|i| (i, None)).collect() };
    let cs = &l.elements[only].contours;
    let area: Vec<f32> = cs.iter().map(crate::geometry::signed_area).collect();
    let inside = |a: usize, b: usize| match (cs[a].bounds(), cs[b].bounds()) {
        (Some(a), Some(b)) => a.0 >= b.0 && a.1 >= b.1 && a.2 <= b.2 && a.3 <= b.3,
        _ => false,
    };
    let owner = |i: usize| (0..cs.len()).filter(|&j| j != i && area[j] * area[i] < 0.0 && area[j].abs() > area[i].abs() && inside(i, j)).min_by(|&a, &b| area[a].abs().total_cmp(&area[b].abs()));
    let roots: Vec<usize> = (0..cs.len()).filter(|&i| owner(i).is_none()).collect();
    roots.iter().map(|&r| (only, Some((0..cs.len()).filter(|&i| i == r || owner(i) == Some(r)).collect()))).collect()
}

/// Turn every shape of a glyph into a colour layer of its own.
pub fn split(p: &mut FontProject, name: &str) -> Result<usize, String> {
    p.color.check_editable()?;
    if !p.color.raw.is_empty() {
        return Err("this font has imported colour pictures that only fit its present list of glyphs".into());
    }
    if p.color.layers.contains_key(name) {
        return Err(format!("`{}` already has colour layers", name));
    }
    let g = p.glyphs.get(name).cloned().ok_or_else(|| format!("no glyph named `{}`", name))?;
    // Filters of the whole glyph act on all its shapes together.
    if g.layers.values().any(|l| !l.filters.is_empty()) {
        return Err("needs the live filters of the glyph expanded first (live_expand)".into());
    }
    let home = p.default_master_name();
    let parts = g.layers.get(&home).or_else(|| g.layers.values().next()).map(shapes).unwrap_or_default();
    if parts.len() < 2 {
        return Err("needs at least two shapes in the glyph".into());
    }
    let size = |l: &GlyphLayer| l.elements.iter().map(|e| e.contours.len()).collect::<Vec<_>>();
    if g.layers.values().any(|l| Some(size(l)) != g.layers.values().next().map(size)) {
        return Err("the masters of the glyph have different shapes".into());
    }
    if p.color.palettes.is_empty() {
        p.color.palettes.push(STARTER.to_vec());
    }
    let n = p.color.entries().max(1);
    let mut layers = Vec::new();
    for (i, (element, contours)) in parts.iter().enumerate() {
        let new = add_layer_glyph(p, &g, |l| {
            let mut e = l.elements[*element].clone();
            if let Some(list) = contours {
                e.contours = list.iter().map(|&c| l.elements[*element].contours[c].clone()).collect();
            }
            vec![e]
        });
        layers.push(Part::solid(new, (i % n) as u16));
    }
    p.color.layers.insert(name.to_string(), layers);
    Ok(parts.len())
}

/// Bounds of a layer glyph in the default master.
fn bounds(p: &FontProject, glyph: &str) -> Option<(f32, f32, f32, f32)> {
    let home = p.default_master_name();
    let l = crate::instances::layer_at(p, glyph, &home)?;
    crate::ttf_compiler::flatten_layer_components(p, &l, &home).bounds()
}

/// Run one of the "Colour" actions of [`crate::actions`]. Layers count from the bottom, and
/// layers, palettes and colours count from 0 as in the font file.
pub fn run_action(p: &mut FontProject, id: &str, words: &[&str], glyphs: &[String]) -> Result<String, String> {
    let word = |i: usize| words.get(i).copied().ok_or("a value is missing".to_string());
    let index = |i: usize| word(i).and_then(|w| w.parse::<usize>().map_err(|_| format!("`{}` is not a whole number", w)));
    match id {
        "palette_color" => {
            let (pal, entry, rgba) = (index(0)?, index(1)?, parse_hex(word(2)?)?);
            if entry == p.color.entries() && pal <= p.color.palettes.len().saturating_sub(1) {
                p.color.add_entry(rgba)?;
            } else {
                p.color.set_entry(pal, entry, rgba)?;
            }
            return Ok(format!("Colour {} of palette {} is {}", entry, pal, hex_text(rgba)));
        }
        "palette_add" => {
            let copy = p.color.palettes.first().cloned().unwrap_or_else(|| STARTER.to_vec());
            p.color.palettes.push(copy);
            return Ok(format!("Added palette {}", p.color.palettes.len() - 1));
        }
        "palette_remove" => {
            let i = index(0)?;
            if i >= p.color.palettes.len() {
                return Err(format!("no palette {}", i));
            }
            if p.color.palettes.len() == 1 && !(p.color.layers.is_empty() && p.color.raw.is_empty()) {
                return Err("the colour layers need at least one palette".into());
            }
            p.color.palettes.remove(i);
            return Ok(format!("Removed palette {}", i));
        }
        "palette_remove_color" => return p.color.remove_entry(index(0)?).map(|_| "Removed the colour from every palette".into()),
        "color_blend" => {
            let layer_i = index(0)?;
            let mode = crate::color_paint::BlendMode::parse(word(1)?)?;
            let mut count = 0usize;
            for name in glyphs {
                if let Some(layers) = p.color.layers.get_mut(name) {
                    if let Some(group) = layers.get(layer_i).map(|part| part.group) {
                        // A group blends as one.
                        layers.iter_mut().enumerate().filter(|(i, part)| *i == layer_i || group != 0 && part.group == group).for_each(|(_, part)| part.blend = mode);
                        count += 1;
                    }
                }
            }
            if count == 0 {
                return Err(format!("no colour layer {} on selected glyph(s)", layer_i));
            }
            return Ok(format!("Set COLRv1 blend mode of layer {} to {} on {} glyph(s)", layer_i, mode.name(), count));
        }
        "color_bitmap" => {
            let ppem: u16 = word(1)?.parse().ok().filter(|p| *p > 0).ok_or("the size must be a whole number of pixels")?;
            return match word(0)? {
                "add" | "set" => {
                    if ["sbix", "CBDT"].iter().any(|t| p.color.raw.contains_key(*t)) {
                        return Err("the pictures of the opened font are kept as they are; `Remove all colour data` takes them out".into());
                    }
                    let place = |i: usize| words.get(i).map(|w| w.parse::<i16>().map_err(|_| format!("`{w}` is not a place in pixels")));
                    // The place may be left out.
                    let from = if place(2).is_some_and(|v| v.is_ok()) { 4 } else { 2 };
                    let (x, y) = if from == 4 { (place(2).unwrap_or(Ok(0))?, place(3).unwrap_or(Ok(0))?) } else { (0, 0) };
                    let named = words.get(from).is_some_and(|w| bitmap_tag(w).is_some());
                    let what = words.get(from + named as usize..).unwrap_or_default().join(" ");
                    if what.is_empty() {
                        return Err("needs a picture: a PNG, JPEG or TIFF file, or its bytes as hex".into());
                    }
                    let bytes = what.len() % 2 == 0 && what.bytes().all(|b| b.is_ascii_hexdigit());
                    let data = if bytes { unhex(&what) } else { std::fs::read(&what).map_err(|e| format!("read {what}: {e}"))? };
                    let format = bitmap_format(&data).ok_or("that is no PNG, JPEG or TIFF picture")?;
                    if named && bitmap_tag(words[from]) != Some(format) {
                        return Err(format!("the picture is {}, not {}", format.trim(), words[from]));
                    }
                    for name in glyphs {
                        let list = p.color.bitmaps.entry(name.clone()).or_default();
                        list.retain(|b| b.ppem != ppem);
                        list.push(BitmapGlyph { ppem, x, y, format: format.trim().into(), data: data.clone() });
                        list.sort_by_key(|b| b.ppem);
                    }
                    Ok(format!("Set the {}px {} picture of {} glyph(s)", ppem, format.trim(), glyphs.len()))
                }
                "remove" | "delete" => {
                    let mut count = 0usize;
                    for name in glyphs {
                        let Some(list) = p.color.bitmaps.get_mut(name) else { continue };
                        let before = list.len();
                        list.retain(|b| b.ppem != ppem);
                        count += (list.len() != before) as usize;
                    }
                    p.color.bitmaps.retain(|_, v| !v.is_empty());
                    Ok(format!("Removed the {}px picture of {} glyph(s)", ppem, count))
                }
                _ => Err("write `add 128 picture.png`, `add 128 x y picture.png` or `remove 128`".into()),
            };
        }
        "color_clear_all" => {
            let was = p.color.summary();
            // The other tables kept as they are have nothing to do with colour.
            let mut kept = std::mem::take(&mut p.color);
            kept.raw.retain(|tag, _| tag == "MATH" || tag == "BASE");
            if !kept.raw.is_empty() {
                (p.color.raw, p.color.raw_order) = (kept.raw, kept.raw_order);
            }
            return Ok(if was.is_empty() { "The font has no colours".into() } else { format!("Removed {}", was) });
        }
        _ => {}
    }
    p.color.check_editable()?;
    let mut color = p.color.clone();
    let mut done = 0;
    for name in glyphs {
        if !p.glyphs.contains_key(name) {
            return Err(format!("no glyph named `{}`", name));
        }
        if id == "color_split" {
            match split(p, name) {
                Ok(_) => done += 1,
                Err(_) if glyphs.len() > 1 => {}
                Err(e) => return Err(e),
            }
            continue;
        }
        if id == "color_clear" {
            done += color.layers.remove(name).is_some() as usize;
            continue;
        }
        if id == "color_add" {
            let part = word(0)?;
            if !p.glyphs.contains_key(part) {
                return Err(format!("no glyph named `{}`", part));
            }
            let fill = if words.len() > 1 { &words[1..] } else { &["text"] };
            let fill = Fill::from_words(fill, bounds(p, part), &mut |w| layer_color(&mut color, w))?;
            color.layers.entry(name.clone()).or_default().push(Part::new(part, fill));
            done += 1;
            continue;
        }
        let i = index(0)?;
        let count = color.layers.get(name).map_or(0, Vec::len);
        if i >= count {
            return Err(format!("`{}` has {} colour layers, counted from 0 at the bottom", name, count));
        }
        let part = color.layers[name][i].glyph.clone();
        let fill = match id {
            "color_set" | "color_gradient" => {
                let f = Fill::from_words(&words[1..], bounds(p, &part), &mut |w| layer_color(&mut color, w))?;
                if id == "color_gradient" && matches!(f, Fill::Solid(_)) {
                    return Err("say linear, radial or sweep, then the colours, such as `0 linear #ffd60a #e5484d`".into());
                }
                Some(f)
            }
            _ => None,
        };
        let number = |i: usize| word(i).and_then(|w| w.trim_end_matches('%').parse::<f32>().ok().filter(|v| v.is_finite()).ok_or(format!("`{}` is not a number", w)));
        let to = if matches!(id, "color_move" | "color_group") { index(1)?.min(count - 1) } else { 0 };
        let place = match (id, words.len()) {
            ("color_place", 1) => IDENTITY,
            ("color_vary", _) => IDENTITY,
            ("color_place", 3) => [1.0, 0.0, 0.0, 1.0, number(1)?, number(2)?],
            ("color_place", 7) => [number(1)?, number(2)?, number(3)?, number(4)?, number(5)?, number(6)?],
            ("color_place", _) => return Err("give the layer and x y, or the layer and six numbers xx yx xy yy dx dy".into()),
            _ => IDENTITY,
        };
        let varied = if id == "color_vary" { Some(vary(p, &color.layers[name][i], name, i, &words[1..])?) } else { None };
        let opacity = if id == "color_group" { (number(2)? / 100.0).clamp(0.0, 1.0) } else { 1.0 };
        if let Some(l) = color.layers.get_mut(name) {
            match (id, fill) {
                // A new paint is the same in every master, at the place each one has.
                (_, Some(f)) => {
                    let same = l[i].own.values().all(|v| v[..6] == l[i].place);
                    l[i].fill = f.clone();
                    if same {
                        l[i].own.clear();
                    } else {
                        let base = l[i].numbers();
                        l[i].own.values_mut().for_each(|v| *v = [&v[..7], &base[7..]].concat());
                    }
                }
                ("color_vary", _) => l[i] = varied.unwrap_or_else(|| l[i].clone()),
                ("color_move", _) => {
                    let x = l.remove(i);
                    l.insert(to, x);
                }
                ("color_place", _) => l[i].everywhere(|p| p.place = place),
                ("color_group", _) => {
                    let new = if opacity < 1.0 { l.iter().map(|p| p.group).max().unwrap_or(0) + 1 } else { 0 };
                    l[i.min(to)..=i.max(to)].iter_mut().for_each(|p| p.everywhere(|p| (p.group, p.opacity) = (new, opacity)));
                }
                _ => drop(l.remove(i)),
            }
            close_groups(l);
        }
        color.layers.retain(|_, l| !l.is_empty());
        done += 1;
    }
    if id != "color_split" {
        p.color = color;
    }
    Ok(format!("{}: {} glyph{}", crate::actions::find(id).map_or(id, |a| a.title), done, if done == 1 { "" } else { "s" }))
}

/// The paint of a layer after `settings… in=master`.
fn vary(p: &FontProject, part: &Part, glyph: &str, layer: usize, words: &[&str]) -> Result<Part, String> {
    let at = words.iter().position(|w| w.starts_with("in=")).ok_or("say which master, at the end, such as in=Black")?;
    let master = words[at..].join(" ")[3..].to_string();
    if !p.masters.iter().any(|m| m.name == master) {
        return Err(format!("no master named `{}`", master));
    }
    let home = master == p.default_master_name();
    let mut out = part.clone();
    if at == 0 {
        if home {
            return Err("this is the default master: the others follow it. Name the master that should go back".into());
        }
        out.own.remove(&master);
        return Ok(out);
    }
    let mut there = crate::instances::colors_at(p, glyph, &master).and_then(|l| l.get(layer).cloned()).unwrap_or_else(|| part.in_master(&master));
    there.set_words(&words[..at])?;
    out.set_master(&master, home, &there);
    Ok(out)
}

/// A group whose layers no longer lie next to each other becomes several.
fn close_groups(parts: &mut [Part]) {
    let (mut next, mut last) = (0, 0);
    for p in parts {
        let own = p.group;
        if own != 0 {
            next += (own != last) as u32;
            p.group = next;
        }
        last = own;
    }
}

fn u16_at(d: &[u8], off: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*d.get(off)?, *d.get(off + 1)?]) as usize)
}

fn u32_at(d: &[u8], off: usize) -> Option<usize> {
    Some(u32::from_be_bytes([*d.get(off)?, *d.get(off + 1)?, *d.get(off + 2)?, *d.get(off + 3)?]) as usize)
}

fn read_cpal(d: &[u8]) -> Option<Vec<Vec<[u8; 4]>>> {
    let (entries, count, records, first) = (u16_at(d, 2)?, u16_at(d, 4)?, u16_at(d, 6)?, u32_at(d, 8)?);
    let mut out = Vec::with_capacity(count);
    for p in 0..count {
        let start = u16_at(d, 12 + p * 2)?;
        if !spend(entries * 4) {
            return None;
        }
        let mut pal = Vec::with_capacity(entries);
        for e in 0..entries {
            if start + e >= records {
                return None;
            }
            let o = first + (start + e) * 4;
            // Stored blue, green, red, alpha.
            pal.push([*d.get(o + 2)?, *d.get(o + 1)?, *d.get(o)?, *d.get(o + 3)?]);
        }
        out.push(pal);
    }
    Some(out)
}

fn read_colr_v0(d: &[u8], names: &[String]) -> Option<BTreeMap<String, Vec<Part>>> {
    let (n_base, base_off, layer_off, n_layers) = (u16_at(d, 2)?, u32_at(d, 4)?, u32_at(d, 8)?, u16_at(d, 12)?);
    let mut out = BTreeMap::new();
    for i in 0..n_base {
        let o = base_off + i * 6;
        let (gid, first, count) = (u16_at(d, o)?, u16_at(d, o + 2)?, u16_at(d, o + 4)?);
        // Each layer is much larger here than in the file.
        if first + count > n_layers || !spend(count * 64) {
            return None;
        }
        let mut layers = Vec::with_capacity(count);
        for l in first..first + count {
            let lo = layer_off + l * 4;
            layers.push(Part::solid(names.get(u16_at(d, lo)?)?.clone(), u16_at(d, lo + 2)? as u16));
        }
        out.insert(names.get(gid)?.clone(), layers);
    }
    Some(out)
}

/// Read the colour tables of a font. `table` returns a table's bytes by tag; `names` is the
/// font's glyph order.
pub fn import_color<'a>(table: impl Fn(&str) -> Option<&'a [u8]>, names: &[String]) -> ColorData {
    let mut c = ColorData::default();
    start_table(table("COLR").or(table("CPAL")).unwrap_or(&[]));
    if let Some(p) = table("CPAL").and_then(read_cpal) {
        c.palettes = p;
    }
    if let Some(d) = table("COLR") {
        let version = u16_at(d, 0).unwrap_or(0);
        let newer = if version == 0 { Some(BTreeMap::new()) } else { crate::color_paint::read_colr_v1(d, names, &c.palettes, &[]) };
        match (read_colr_v0(d, names), newer) {
            (Some(mut layers), Some(newer)) => {
                layers.extend(newer);
                layers.retain(|_, l| !l.is_empty());
                c.layers = layers;
            }
            // What cannot be read as layers stays as it is.
            _ => {
                c.raw.insert("COLR".to_string(), d.to_vec());
            }
        }
    }
    for tag in ["SVG ", "sbix", "CBDT", "CBLC", "MATH", "BASE"] {
        if let Some(d) = table(tag) {
            c.raw.insert(tag.to_string(), d.to_vec());
        }
    }
    if !c.raw.is_empty() {
        c.raw_order = names.to_vec();
    }
    c
}

fn encode_cpal(palettes: &[Vec<[u8; 4]>]) -> Vec<u8> {
    let entries = palettes.iter().map(|p| p.len()).max().unwrap_or(0);
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(entries as u16).to_be_bytes());
    out.extend_from_slice(&(palettes.len() as u16).to_be_bytes());
    out.extend_from_slice(&((entries * palettes.len()) as u16).to_be_bytes());
    out.extend_from_slice(&((12 + palettes.len() * 2) as u32).to_be_bytes());
    for p in 0..palettes.len() {
        out.extend_from_slice(&((p * entries) as u16).to_be_bytes());
    }
    for pal in palettes {
        for e in 0..entries {
            let [r, g, b, a] = pal.get(e).copied().unwrap_or([0, 0, 0, 255]);
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    out
}

/// The `COLR` table: version 0 when every layer is a plain palette colour. Otherwise the glyphs
/// that need more go into the version 1 lists, and the others stay version 0 records.
fn encode_colr(project: &FontProject, gid: &BTreeMap<&str, u16>, model: Option<&VariationModel>) -> Option<Vec<u8>> {
    let c = &project.color;
    // Base glyph records must be sorted by glyph number; layers naming a missing glyph are dropped.
    let mut all: Vec<(u16, Vec<(u16, &Part)>)> = c
        .layers
        .iter()
        .filter_map(|(base, ls)| Some((*gid.get(base.as_str())?, ls.iter().filter_map(|p| Some((*gid.get(p.glyph.as_str())?, p))).collect::<Vec<_>>())))
        .filter(|(_, ls)| !ls.is_empty())
        .collect();
    if all.is_empty() {
        return None;
    }
    all.sort_by_key(|b| b.0);
    let (plain, rich): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, ls)| ls.iter().all(|(_, p)| p.plain().is_some()));
    let bases: Vec<(u16, Vec<(u16, u16)>)> = plain.into_iter().map(|(g, ls)| (g, ls.iter().filter_map(|(l, p)| Some((*l, p.plain()?))).collect())).collect();
    let head: usize = if rich.is_empty() { 14 } else { 34 };
    let total: usize = bases.iter().map(|b| b.1.len()).sum();
    if total > 0xFFFF {
        return None;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(bases.len() as u16).to_be_bytes());
    out.extend_from_slice(&(if bases.is_empty() { 0 } else { head as u32 }).to_be_bytes());
    out.extend_from_slice(&(if bases.is_empty() { 0 } else { (head + bases.len() * 6) as u32 }).to_be_bytes());
    out.extend_from_slice(&(total as u16).to_be_bytes());
    out.resize(head, 0);
    let mut first = 0u16;
    for (g, ls) in &bases {
        out.extend_from_slice(&g.to_be_bytes());
        out.extend_from_slice(&first.to_be_bytes());
        out.extend_from_slice(&(ls.len() as u16).to_be_bytes());
        first += ls.len() as u16;
    }
    for (_, ls) in &bases {
        for (g, pal) in ls {
            out.extend_from_slice(&g.to_be_bytes());
            out.extend_from_slice(&pal.to_be_bytes());
        }
    }
    if rich.is_empty() {
        return Some(out);
    }
    let opaque = (0..c.entries()).find(|&e| c.palettes.iter().all(|p| p.get(e).is_none_or(|v| v[3] == 255))).map_or(TEXT_COLOR, |e| e as u16);
    let partial = |name: &str| project.masters.iter().any(|m| m.partial && m.name == name);
    let rich: Vec<(u16, Vec<Layer>)> = rich
        .into_iter()
        .map(|(g, ls)| (g, ls.into_iter().map(|(g, p)| model.map_or_else(|| Layer::fixed(g, p), |m| Layer::varying(g, p, m, &partial))).collect()))
        .collect();
    crate::color_paint::append_colr_v1(out, &rich, opaque)
}

/// Colour tables for an export whose glyph order is `order`. Verbatim tables are only
/// written when that order is the one they were made for.
pub(crate) fn export_color(project: &FontProject, order: &[String], model: Option<&VariationModel>) -> Vec<(&'static str, Vec<u8>)> {
    let c = &project.color;
    let mut out: Vec<(&'static str, Vec<u8>)> = Vec::new();
    if c.is_empty() {
        return out;
    }
    let raw_ok = !c.raw.is_empty() && c.raw_order.as_slice() == order;
    if raw_ok {
        for tag in RAW_TAGS {
            if let Some(d) = c.raw.get(tag) {
                let mut d = d.clone();
                // Its differences are for the axes the font had; without them it stays the same everywhere.
                if tag == "COLR" && model.is_some_and(|m| crate::color_paint::colr_peaks(&d).first().is_some_and(|p| p.len() != m.axes.len())) {
                    d[26..34].fill(0);
                }
                out.push((tag, d));
            }
        }
    }
    let has_colr = out.iter().any(|(t, _)| *t == "COLR");
    if !has_colr {
        let gid: BTreeMap<&str, u16> = order.iter().enumerate().map(|(i, n)| (n.as_str(), i as u16)).collect();
        if let Some(colr) = encode_colr(project, &gid, model) {
            out.push(("COLR", colr));
        }
    }
    if !out.iter().any(|(t, _)| matches!(*t, "sbix" | "CBDT")) {
        out.extend(encode_sbix(&c.bitmaps, order).map(|d| ("sbix", d)));
    }
    if !c.palettes.is_empty() && out.iter().any(|(t, _)| *t == "COLR" || *t == "SVG ") {
        out.push(("CPAL", encode_cpal(&c.palettes)));
    }
    out
}

pub(crate) fn hex(d: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(d.len() * 2);
    for b in d {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}

pub(crate) fn unhex(s: &str) -> Vec<u8> {
    let v = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    s.as_bytes().chunks_exact(2).map(|p| (v(p[0]) << 4) | v(p[1])).collect()
}

/// A picture of a glyph, ready to be drawn.
pub(crate) struct Picture {
    pub size: (usize, usize),
    pub rgba: std::rc::Rc<Vec<u8>>,
    /// Font units to a pixel, and where its lower left corner is.
    pub unit: f32,
    pub corner: (f32, f32),
}

impl Picture {
    /// Left, bottom, right, top in font units.
    pub fn bounds(&self) -> [f32; 4] {
        let (x, y) = self.corner;
        [x, y, x + self.size.0 as f32 * self.unit, y + self.size.1 as f32 * self.unit]
    }
}

/// A picture as it is stored: pixels to the em, its lower left corner in pixels, and the file.
pub(crate) type Strike<'a> = (u16, i32, i32, &'a [u8]);

/// Every picture a glyph is shown with: those added to it, or those of the opened font.
/// None when it has colour layers, which go before pictures as in browsers.
pub(crate) fn strikes<'a>(c: &'a ColorData, glyph: &str) -> Vec<Strike<'a>> {
    if c.layers.get(glyph).is_some_and(|l| !l.is_empty()) {
        return Vec::new();
    }
    if let Some(own) = c.bitmaps.get(glyph) {
        return own.iter().map(|b| (b.ppem, b.x as i32, b.y as i32, &b.data[..])).collect();
    }
    if !["sbix", "CBDT"].iter().any(|t| c.raw.contains_key(*t)) {
        return Vec::new();
    }
    let Some(gid) = c.raw_order.iter().position(|n| n == glyph) else { return Vec::new() };
    let mut all = Vec::new();
    if let Some(d) = c.raw.get("sbix") {
        let count = long(d, 4).unwrap_or(0).min(d.len() / 4);
        all.extend((0..count).filter_map(|i| sbix_picture(d, long(d, 8 + 4 * i)?, gid, true)));
    } else if let (Some(d), Some(list)) = (c.raw.get("CBDT"), c.raw.get("CBLC")) {
        let count = long(list, 4).unwrap_or(0).min(list.len() / 48);
        all.extend((0..count).filter_map(|i| cbdt_picture(d, list.get(8 + 48 * i..56 + 48 * i)?, list, gid)));
    }
    all.retain(|s| s.0 > 0);
    all
}

fn short(d: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn long(d: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn sbix_picture(d: &[u8], strike: usize, gid: usize, follow: bool) -> Option<Strike<'_>> {
    let part = |g: usize| strike.checked_add(long(d, strike.checked_add(4 + 4 * g)?)?);
    let p = d.get(part(gid)?..part(gid + 1)?).filter(|p| p.len() > 8)?;
    if &p[4..8] == b"dupe" {
        // The picture of another glyph.
        return sbix_picture(d, strike, short(p, 8).filter(|_| follow)?, false);
    }
    let place = |at: usize| short(p, at).map(|v| v as u16 as i16 as i32);
    Some((short(d, strike)? as u16, place(0)?, place(2)?, &p[8..]))
}

/// `size` is the record of one strike in `CBLC`, `list`.
fn cbdt_picture<'a>(d: &'a [u8], size: &[u8], list: &[u8], gid: usize) -> Option<Strike<'a>> {
    let parts = long(size, 0)?;
    for i in 0..long(size, 8)? {
        let at = parts.checked_add(8 * i)?;
        let (first, last) = (short(list, at)?, short(list, at + 2)?);
        if !(first..=last).contains(&gid) {
            continue;
        }
        let (h, n) = (parts.checked_add(long(list, at + 4)?)?, gid - first);
        let (kind, image, data) = (short(list, h)?, short(list, h + 2)?, long(list, h + 4)?);
        // Where it is in `CBDT`, and where metrics that all glyphs here share are.
        let (offset, metrics) = match kind {
            1 => (long(list, h + 8 + 4 * n).filter(|o| long(list, h + 12 + 4 * n).is_some_and(|e| e > *o))?, None),
            3 => (short(list, h + 8 + 2 * n).filter(|o| short(list, h + 10 + 2 * n).is_some_and(|e| e > *o))?, None),
            2 => (long(list, h + 8)?.checked_mul(n)?, Some(h + 12)),
            4 => {
                let k = (0..long(list, h + 8)?).map_while(|k| Some((k, short(list, h + 12 + 4 * k)?))).find(|k| k.1 == gid)?.0;
                (short(list, h + 14 + 4 * k)?, None)
            }
            5 => {
                let k = (0..long(list, h + 20)?).map_while(|k| Some((k, short(list, h + 24 + 2 * k)?))).find(|k| k.1 == gid)?.0;
                (long(list, h + 8)?.checked_mul(k)?, Some(h + 12))
            }
            _ => return None,
        };
        let p = d.get(data.checked_add(offset)?..)?;
        // Height, width, room at the left and height of the top edge come first in all metrics.
        let (m, body) = match image {
            17 => (p, 5),
            18 => (p, 8),
            19 => (list.get(metrics?..)?, 0),
            _ => return None,
        };
        let (x, top) = (*m.get(2)? as i8 as i32, *m.get(3)? as i8 as i32);
        let file = p.get(body + 4..)?.get(..long(p, body)?)?;
        return Some((size[45] as u16, x, top - m[0] as i32, file));
    }
    None
}

/// The picture shown for a glyph at `px` pixels per em: the next larger one, or the largest.
pub(crate) fn picture(project: &FontProject, glyph: &str, upm: f32, px: f32) -> Option<Picture> {
    let mut all = strikes(&project.color, glyph);
    all.sort_by_key(|b| if b.0 as f32 >= px { (0, b.0) } else { (1, u16::MAX - b.0) });
    all.into_iter().find_map(|(ppem, x, y, data)| {
        let (w, h, rgba) = crate::trace::rgba(data, 1 << 22)?;
        let unit = upm / ppem as f32;
        Some(Picture { size: (w, h), rgba: rgba.into(), unit, corner: (x as f32 * unit, y as f32 * unit) })
    })
}

/// The space the pictures of a glyph take in font units, without reading their pixels.
pub(crate) fn picture_bounds(project: &FontProject, glyph: &str, upm: f32) -> Option<[f32; 4]> {
    let all = strikes(&project.color, glyph).into_iter().filter_map(|(ppem, x, y, data)| {
        let ((w, h), unit) = (crate::trace::size(data)?, upm / ppem as f32);
        let (x, y) = (x as f32 * unit, y as f32 * unit);
        Some([x, y, x + w as f32 * unit, y + h as f32 * unit])
    });
    all.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// Key under which source formats keep the pictures of a glyph.
pub(crate) const PICTURES: &str = "glyphforge.pictures";

/// The pictures of a glyph, a line for each: size, place, format and bytes.
pub(crate) fn pictures_text(c: &ColorData, glyph: &str) -> String {
    let line = |b: &BitmapGlyph| format!("{} {} {} {} {}\n", b.ppem, b.x, b.y, b.format.replace(' ', "_"), hex(&b.data));
    c.bitmaps.get(glyph).into_iter().flatten().map(line).collect()
}

/// Reads them back.
pub(crate) fn read_pictures(c: &mut ColorData, glyph: &str, text: &str) {
    for line in text.lines() {
        if let [ppem, x, y, format, data] = line.split(' ').collect::<Vec<_>>()[..] {
            if let (Ok(ppem), Ok(x), Ok(y)) = (ppem.parse::<u16>(), x.parse(), y.parse()) {
                if ppem > 0 {
                    c.bitmaps.entry(glyph.to_string()).or_default().push(BitmapGlyph { ppem, x, y, format: format.replace('_', " "), data: unhex(data) });
                }
            }
        }
    }
}

/// Text form for the `.gforge` project file: one record per line.
pub fn to_text(c: &ColorData) -> String {
    let mut s = String::new();
    for p in &c.palettes {
        s.push_str(&format!("palette {}\n", p.iter().map(|rgba| hex(rgba)).collect::<Vec<_>>().join(" ")));
    }
    for (base, layers) in &c.layers {
        if let Some(plain) = layers.iter().map(|p| Some(format!("{}:{}", p.glyph, p.plain()?))).collect::<Option<Vec<_>>>() {
            s.push_str(&format!("layers {} {}\n", base, plain.join(" ")));
        } else {
            layers.iter().for_each(|p| s.push_str(&format!("part {} {} {}\n", base, p.glyph, p.text())));
        }
    }
    for glyph in c.bitmaps.keys() {
        pictures_text(c, glyph).lines().for_each(|l| s.push_str(&format!("bitmap {} {}\n", glyph, l)));
    }
    for (tag, d) in &c.raw {
        s.push_str(&format!("raw {} {}\n", tag.replace(' ', "_"), hex(d)));
    }
    if !c.raw_order.is_empty() {
        s.push_str(&format!("order {}\n", c.raw_order.join(" ")));
    }
    s
}

pub fn from_text(text: &str) -> ColorData {
    let mut c = ColorData::default();
    for line in text.lines() {
        let Some((kind, rest)) = line.split_once(' ') else { continue };
        match kind {
            "palette" => c.palettes.push(
                rest.split(' ')
                    .filter_map(|h| {
                        let b = unhex(h);
                        (b.len() == 4).then(|| [b[0], b[1], b[2], b[3]])
                    })
                    .collect(),
            ),
            "layers" => {
                let mut it = rest.split(' ');
                if let Some(base) = it.next() {
                    let layers = it.filter_map(|l| l.rsplit_once(':')).filter_map(|(g, p)| Some(Part::solid(g, p.parse().ok()?))).collect();
                    c.layers.insert(base.to_string(), layers);
                }
            }
            "part" => {
                let words: Vec<&str> = rest.split(' ').collect();
                if let [base, glyph, paint @ ..] = &words[..] {
                    c.layers.entry(base.to_string()).or_default().extend(Part::from_words(glyph, paint).ok());
                }
            }
            "bitmap" => {
                if let Some((glyph, line)) = rest.split_once(' ') {
                    read_pictures(&mut c, glyph, line);
                }
            }
            "raw" => {
                if let Some((tag, h)) = rest.split_once(' ') {
                    c.raw.insert(tag.replace('_', " "), unhex(h));
                }
            }
            "order" => c.raw_order = rest.split(' ').map(|s| s.to_string()).collect(),
            _ => {}
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<String> {
        [".notdef", "heart", "heart.fill", "heart.shine"].iter().map(|s| s.to_string()).collect()
    }

    fn font(c: &ColorData) -> FontProject {
        FontProject { color: c.clone(), ..FontProject::new("C") }
    }

    fn sample() -> ColorData {
        let mut c = ColorData::default();
        c.palettes = vec![vec![[220, 20, 60, 255], [255, 255, 255, 128]], vec![[30, 30, 200, 255], [255, 255, 0, 255]]];
        c.layers.insert("heart".into(), vec![Part::solid("heart.fill", 0), Part::solid("heart.shine", 1), Part::solid("heart.fill", 0xFFFF)]);
        c
    }

    #[test]
    fn palettes_and_layers_compile_and_read_back() {
        let c = sample();
        let tables = export_color(&font(&c), &names(), None);
        assert_eq!(tables.iter().map(|t| t.0).collect::<Vec<_>>(), ["COLR", "CPAL"]);
        let get = |tag: &str| tables.iter().find(|t| t.0 == tag).map(|t| t.1.as_slice());
        let back = import_color(get, &names());
        assert_eq!(back, c);
        // A different glyph order moves the glyph numbers but keeps the layers.
        let mut order = names();
        order.swap(1, 3);
        let tables = export_color(&font(&c), &order, None);
        let get = |tag: &str| tables.iter().find(|t| t.0 == tag).map(|t| t.1.as_slice());
        assert_eq!(import_color(get, &order).layers, c.layers);
    }

    /// A PNG of 2 by 2 pixels, stored without compression: red, green, blue, clear.
    fn png() -> Vec<u8> {
        let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8], body: &[u8]| {
            d.extend((body.len() as u32).to_be_bytes());
            d.extend(kind.iter().chain(body).chain(&[0; 4]));
        };
        chunk(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0]);
        let raw = [0, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 0, 255, 255, 9, 9, 9, 0];
        let mut z = vec![0x78, 1, 1, raw.len() as u8, 0, !(raw.len() as u8), 255];
        z.extend(raw);
        chunk(b"IDAT", &z);
        chunk(b"IEND", &[]);
        d
    }

    #[test]
    fn pictures_are_drawn_where_the_font_puts_them() {
        let mut p = crate::opentype::seed_demo_project();
        let upm = p.masters[0].metrics.upm;
        let put = |ppem, x, data: Vec<u8>| BitmapGlyph { ppem, x, y: 0, format: "png".into(), data };
        p.color.bitmaps.insert("A".into(), vec![put(2, 1, png()), put(4, 0, vec![1, 2, 3])]);
        // One pixel of the picture is half an em, and it begins one pixel to the right.
        let to = [10.0 / upm, 0.0, 0.0, -10.0 / upm, 0.0, 10.0];
        let px = crate::proof::color_picture(&p, "Regular", "A", 0, [0; 3], &to, (20, 10), |_| false).unwrap();
        let at = |x: usize, y: usize| &px[(y * 20 + x) * 4..][..4];
        assert_eq!((at(2, 2), at(7, 2), at(12, 2)), (&[0, 0, 0, 0][..], &[255, 0, 0, 255][..], &[0, 255, 0, 255][..]));
        assert_eq!((at(7, 7), at(12, 7)[3]), (&[0, 0, 255, 255][..], 0));
        assert_eq!(crate::proof::color_bounds(&p, "Regular", "A"), Some((upm / 2.0, 0.0, upm * 1.5, upm)));
        // Proofs show it, on pages too, and colour layers go before it.
        let img = crate::proof::render_text(&p, "Regular", "A", 40.0, &Default::default()).unwrap();
        assert!(img.rgba.chunks(4).any(|c| c == [255, 0, 0, 255]));
        let pdf = crate::pdf::proof(&p, "Regular", "A", 40.0, &Default::default()).unwrap().0;
        assert!(String::from_utf8_lossy(&pdf).contains("/Subtype /Image /Width 2 /Height 2"));
        p.color.layers.insert("A".into(), vec![Part::solid("H", 0xFFFF)]);
        assert!(picture(&p, "A", upm, 10.0).is_none() && picture_bounds(&p, "A", upm).is_none());
        // A damaged picture leaves the outline.
        p.color.layers.clear();
        p.color.bitmaps.insert("A".into(), vec![put(2, 0, png()[..40].to_vec())]);
        assert!(crate::proof::render_text(&p, "Regular", "A", 40.0, &Default::default()).unwrap().rgba.is_empty());
    }

    /// `CBLC` and `CBDT` with one strike of 2 pixels to the em and the picture for glyph 5.
    fn bitmap_tables(kind: u16, image: u16) -> [(String, Vec<u8>); 2] {
        let (w, l) = (|v: u16| v.to_be_bytes().to_vec(), |v: u32| v.to_be_bytes().to_vec());
        // Height, width, room at the left, height of the top edge.
        let metrics = [2, 2, 1, 1, 3, 0, 0, 0];
        let mut data = vec![0, 3, 0, 0];
        data.extend(&metrics[..match image {
            17 => 5,
            18 => 8,
            _ => 0,
        }]);
        data.extend([l(png().len() as u32), png()].concat());
        let len = data.len() as u32 - 4;
        let mut list = [vec![0, 3, 0, 0], l(1), l(56), l(100), l(1), l(0), vec![0; 24], w(4), w(6), vec![2, 2, 32, 1]].concat();
        // Glyphs 4 to 6 in the second part; the first is for others.
        list.extend([w(1), w(3), l(9999), w(4), w(6), l(16), w(kind), w(image), l(4)].concat());
        list.extend(match kind {
            1 => [l(0), l(0), l(len), l(len)].concat(),
            3 => [w(0), w(0), w(len as u16), w(len as u16)].concat(),
            4 => [l(1), w(5), w(0), w(0), w(len as u16)].concat(),
            2 => [l(0), metrics.to_vec()].concat(),
            _ => [l(len), metrics.to_vec(), l(1), w(5)].concat(),
        });
        list[8 + 8..8 + 12].copy_from_slice(&l(2));
        [("CBLC".into(), list), ("CBDT".into(), data)]
    }

    #[test]
    fn pictures_of_an_opened_font_are_found() {
        let names: Vec<String> = (0..8).map(|i| format!("g{i}")).collect();
        for (kind, image) in [(1, 17), (1, 18), (2, 19), (3, 17), (4, 18), (5, 19)] {
            let c = ColorData { raw: bitmap_tables(kind, image).into(), raw_order: names.clone(), ..Default::default() };
            assert_eq!(strikes(&c, "g5"), [(2, 1, -1, &png()[..])], "{kind} {image}");
            // Where all glyphs share their metrics and size, each has a picture.
            assert!(strikes(&c, "g7").is_empty() && strikes(&c, "other").is_empty() && (kind == 2 || strikes(&c, "g4").is_empty()));
            for (tag, d) in &c.raw {
                crate::damaged_files::spoil(d, 500, |bad| {
                    let mut c = c.clone();
                    c.raw.insert(tag.clone(), bad.to_vec());
                    names.iter().for_each(|n| _ = strikes(&c, n).len());
                });
            }
        }
        // `sbix`: both sizes, and a glyph that shows the picture of another one.
        let put = |ppem, format: &str, data| BitmapGlyph { ppem, x: 1, y: -2, format: format.into(), data };
        let own: BTreeMap<_, _> = [("g1".to_string(), vec![put(2, "png", png()), put(4, "jpg", vec![0xFF, 0xD8])]), ("g3".to_string(), vec![put(2, "tiff", vec![0, 1])])].into();
        let mut d = encode_sbix(&own, &names).unwrap();
        let at = d.windows(4).position(|w| w == b"tiff").unwrap();
        d[at..at + 4].copy_from_slice(b"dupe");
        let mut c = ColorData { raw: [("sbix".to_string(), d)].into(), raw_order: names.clone(), ..Default::default() };
        assert_eq!(strikes(&c, "g1"), [(2, 1, -2, &png()[..]), (4, 1, -2, &[0xFF, 0xD8][..])]);
        assert_eq!(strikes(&c, "g3"), [(2, 1, -2, &png()[..])]);
        // A glyph with a new name keeps its picture.
        c.rename_glyph("g3", Some("star"));
        assert!(strikes(&c, "g3").is_empty() && strikes(&c, "star").len() == 1);
        // It is drawn and measured like an added one.
        let mut p = crate::opentype::seed_demo_project();
        c.raw_order[1] = "A".into();
        p.color = c;
        let upm = p.masters[0].metrics.upm;
        assert_eq!(picture_bounds(&p, "A", upm), Some([upm * 0.5, -upm, upm * 1.5, 0.0]));
        let img = crate::proof::render_text(&p, "Regular", "A", 40.0, &Default::default()).unwrap();
        assert!(img.rgba.chunks(4).any(|c| c == [255, 0, 0, 255]));
    }

    #[test]
    fn kept_tables_survive_in_a_font_without_a_space() {
        let mut p = font(&ColorData::default());
        p.glyphs.remove("space");
        p.glyphs.insert("heart".into(), Glyph::new("heart", None));
        assert!(crate::ttf_compiler::lacks_space(&p));
        let order: Vec<String> = p.glyphs.keys().cloned().collect();
        (p.color.raw, p.color.raw_order) = ([("sbix".to_string(), vec![1, 2, 3])].into(), order);
        assert!(!crate::ttf_compiler::lacks_space(&p));
        p.glyphs.insert("extra".into(), Glyph::new("extra", None));
        assert!(crate::ttf_compiler::lacks_space(&p));
    }

    #[test]
    fn verbatim_tables_need_their_glyph_order() {
        let mut c = sample();
        c.raw.insert("SVG ".into(), vec![0, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 0]);
        c.raw.insert("sbix".into(), vec![1, 2, 3]);
        c.raw_order = names();
        let tags = |order: &[String]| export_color(&font(&c), order, None).iter().map(|t| t.0).collect::<Vec<_>>();
        assert_eq!(tags(&names()), ["SVG ", "sbix", "COLR", "CPAL"]);
        let mut other = names();
        other.push("extra".into());
        assert_eq!(tags(&other), ["COLR", "CPAL"]);
        // And the project text form keeps everything.
        assert_eq!(from_text(&to_text(&c)), c);
        assert_eq!(c.summary(), "COLR v0 (1 colour glyphs), 2 palettes, SVG, sbix bitmaps");
    }

    #[test]
    fn damaged_tables_are_ignored() {
        let short = [0u8, 0, 0, 5];
        let c = import_color(|t| (t == "CPAL").then_some(&short[..]), &names());
        assert!(c.palettes.is_empty());
        let c = import_color(|t| (t == "COLR").then_some(&short[..]), &names());
        assert!(c.layers.is_empty() && c.raw.contains_key("COLR"));
    }

    #[test]
    fn colour_layers_are_made_edited_and_exported() {
        use crate::model::Contour;
        let mut p = FontProject::new("C");
        p.set_single_master("Regular", 400.0, Default::default());
        let mut hole = Contour::rect(150.0, 150.0, 250.0, 250.0);
        hole.nodes.reverse();
        let shapes = vec![Contour::rect(100.0, 100.0, 300.0, 300.0), hole, Contour::rect(400.0, 0.0, 500.0, 700.0)];
        let mut g = Glyph::new("A", Some(0x41));
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 600.0, vec![Element::outline("o", shapes)]));
        p.glyphs.insert("A".into(), g);
        let a = ["A".to_string()];
        let mut run = |id: &str, text: &str| crate::actions::run(&mut p, id, text, &a).map(|_| p.clone());
        let q = run("color_split", "").unwrap();
        assert_eq!(q.color.layers["A"], [Part::solid("A.color1", 0), Part::solid("A.color2", 1)]);
        assert_eq!(q.glyphs["A.color1"].layers["Regular"].elements[0].contours.len(), 2, "a hole stays with its shape");
        assert!(run("color_split", "").is_err());
        run("color_set", "1 #11223380").unwrap();
        run("color_add", "A text").unwrap();
        run("color_move", "2 0").unwrap();
        run("palette_add", "").unwrap();
        run("palette_color", "1 6 #ffffff").unwrap();
        assert!(run("palette_remove_color", "6").is_err(), "in use");
        assert!(run("color_set", "9 text").is_err());
        run("rename", "A.base").unwrap();
        let q = {
            crate::actions::run(&mut p, "rename", "A", &["A.base".to_string()]).unwrap();
            p.clone()
        };
        let want = vec![Part::solid("A", TEXT_COLOR), Part::solid("A.color1", 0), Part::solid("A.color2", 6)];
        assert_eq!(q.color.layers["A"], want);
        for font in [crate::ttf_compiler::compile_static_ttf(&q, "Regular"), crate::otf_cff::compile_static_otf(&q, "Regular")] {
            let back = crate::importers::import_ttf_bytes(&font).unwrap();
            assert_eq!(back.color.layers["A"], want);
            assert_eq!(back.color.rgba(0, 6), Some([0x11, 0x22, 0x33, 0x80]));
            assert_eq!(back.color.rgba(1, 6), Some([255; 4]));
        }
        assert_eq!(crate::project_io::project_from_str(&crate::project_io::project_to_string(&q)).unwrap().color, q.color);
        // Gradients: edited, exported next to plain layers, read back, saved, scaled.
        let mut run = |id: &str, text: &str| crate::actions::run(&mut p, id, text, &a).map(|_| p.clone());
        assert!(run("color_gradient", "1 #ffffff").is_err());
        run("color_gradient", "1 linear 0/0.5 #00ff00").unwrap();
        run("color_gradient", "2 radial #00ff00 text to=450,350 r1=90 extend=reflect").unwrap();
        run("color_place", "2 10 -20").unwrap();
        run("color_group", "0 1 50").unwrap();
        assert!(run("color_place", "2 10").is_err());
        crate::actions::run(&mut p, "color_add", "A.color1 #00ff00", &["A.color2".to_string()]).unwrap();
        let texts = |p: &FontProject| p.color.layers["A"].iter().map(|l| l.text()).collect::<Vec<_>>();
        let want = ["text group=1/0.5", "linear from=200,100 to=200,300 0/0.5@0 7@1 group=1/0.5", "radial from=450,350 r0=0 to=450,350 r1=90 extend=reflect 7@0 text@1 place=1,0,0,1,10,-20"];
        assert_eq!(texts(&p), want);
        for font in [crate::ttf_compiler::compile_static_ttf(&p, "Regular"), crate::otf_cff::compile_static_otf(&p, "Regular")] {
            assert_eq!(crate::importers::import_ttf_bytes(&font).unwrap().color.layers, p.color.layers);
        }
        assert_eq!(crate::project_io::project_from_str(&crate::project_io::project_to_string(&p)).unwrap().color, p.color);
        let mut half = p.clone();
        let upm = half.masters[0].metrics.upm;
        crate::actions::run(&mut half, "upm", &(upm / 2.0).to_string(), &[]).unwrap();
        assert_eq!(texts(&half)[2], "radial from=225,175 r0=0 to=225,175 r1=45 extend=reflect 7@0 text@1 place=1,0,0,1,5,-10");
        crate::actions::run(&mut p, "delete_glyph", "", &["A.color1".to_string()]).unwrap();
        assert_eq!(p.color.layers["A"].len(), 2);
        crate::actions::run(&mut p, "color_clear_all", "", &[]).unwrap();
        assert!(p.color.is_empty());
    }

    #[test]
    fn paints_vary_between_masters() {
        let mut p = crate::opentype::seed_demo_project();
        let a = ["A".to_string()];
        for (id, text) in [
            ("color_add", "O linear #ff0000 #00ff00 #0000ff from=100,0 to=100,700"),
            ("color_vary", "0 from=0,0 to=600,700 stops=0,0.25,1 alphas=1,0.5,1 place=1,0.5,0,3,20,-10 in=Black"),
            ("color_add", "O sweep #ff0000 #00ff00 center=300,350 start=0 end=90"),
            ("color_vary", "1 center=200,300 end=360 warp=0.5,0,0,1,0,0 in=Thin"),
            ("color_add", "dollar radial #ff0000 text to=300,250 r1=250"),
            ("color_vary", "2 r1=400 place=1,0,0,1,50,-20 in=Black"),
            ("color_add", "O #ff0000"),
            ("color_vary", "3 alphas=0.25 in=Black"),
            ("color_group", "2 3 50"),
            ("color_vary", "2 opacity=0.75 in=Black"),
            ("color_vary", "3 opacity=0.75 in=Black"),
        ] {
            crate::actions::run(&mut p, id, text, &a).unwrap_or_else(|e| panic!("{}: {}", text, e));
        }
        for bad in ["0 to=1,2", "0 to=1,2 in=Heavy", "0 r1=5 in=Black", "0 to=5 in=Black", "0 stops=1,0,1 in=Black", "0 in=Regular"] {
            assert!(crate::actions::run(&mut p, "color_vary", bad, &a).is_err(), "{}", bad);
        }
        assert_eq!(crate::project_io::project_from_str(&crate::project_io::project_to_string(&p)).unwrap().color, p.color);
        // The same paints come back from the variable font, at every master.
        let there = |p: &FontProject, m: &str| crate::instances::colors_at(p, "A", m).unwrap().into_owned();
        let near = |a: &[Part], b: &[Part], gap: f32| {
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(b) {
                assert!(x.same_kind(y) && x.numbers().iter().zip(y.numbers()).all(|(v, w)| (v - w).abs() <= gap), "{} / {}", x.text(), y.text());
            }
        };
        for font in [crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap(), crate::ttf_compiler::try_compile_variable_otf(&p).unwrap()] {
            let q = crate::importers::import_ttf_bytes(&font).unwrap();
            for m in &p.masters {
                let other = q.masters.iter().find(|o| (o.location["wght"] - m.location["wght"]).abs() < 0.5).unwrap();
                near(&there(&q, &other.name), &there(&p, &m.name), 0.02);
            }
            // Only what differs is kept.
            assert!(q.color.layers["A"].iter().zip(["Thin", "Black", "Thin", "Thin"]).all(|(l, m)| !l.own.contains_key(m)));
        }
        // Halfway, in an instance, in a static font of a master, and in a new master.
        let half = crate::instances::instantiate(&p, &[("wght".to_string(), 650.0)].into(), "Half").unwrap();
        assert!(half.color.layers["A"][0].text().starts_with("linear from=50,0 to=350,700 0@0 1/0.75@0.375 2@1"), "{}", half.color.layers["A"][0].text());
        let font = crate::importers::import_ttf_bytes(&crate::ttf_compiler::compile_static_ttf(&p, "Black")).unwrap();
        near(&font.color.layers["A"], &there(&p, "Black"), 0.02);
        crate::instances::add_master(&mut p, &[("wght".to_string(), 650.0)].into(), "Half", false).unwrap();
        near(&there(&p, "Half"), &half.color.layers["A"], 0.001);
        crate::instances::make_partial(&mut p, "Half").unwrap();
        p.color.layers.values_mut().flatten().for_each(|l| drop(l.own.remove("Half")));
        near(&there(&p, "Half"), &half.color.layers["A"], 0.001);
        // Back to the common paint, and a new one for all.
        crate::actions::run(&mut p, "color_vary", "0 in=Black", &a).unwrap();
        crate::actions::run(&mut p, "color_set", "2 text", &a).unwrap();
        assert!(p.color.layers["A"][0].own.is_empty() && p.color.layers["A"][2].own["Black"].len() == 8);
    }

    #[test]
    fn colrv1_blend_modes_and_bitmap_strikes_edit_and_round_trip() {
        let mut p = FontProject::new("ColorBlend");
        p.glyphs.insert("star".into(), crate::model::Glyph::new("star", Some(0x2605)));
        p.color = sample();
        p.color.layers.insert("star".into(), vec![Part::solid("star", 0)]);

        let msg = run_action(&mut p, "color_blend", &["0", "multiply"], &["star".into()]).unwrap();
        assert!(msg.contains("multiply"));
        assert_eq!(p.color.layers["star"][0].blend, crate::color_paint::BlendMode::Multiply);

        let msg2 = run_action(&mut p, "color_bitmap", &["add", "128", "4", "-8", "png", "89504e47"], &["star".into()]).unwrap();
        assert!(msg2.contains("128px"));
        for bad in [&["add", "128"][..], &["add", "128", "png"], &["add", "128", "png", "00ff"], &["add", "0", "89504e47"], &["add", "64", "jpg", "89504e47"], &["add", "64", "/no/such.png"]] {
            assert!(run_action(&mut p, "color_bitmap", bad, &["star".into()]).is_err(), "{bad:?}");
        }
        // The font gets the picture: one strike, nothing for the first glyph.
        let sbix = encode_sbix(&p.color.bitmaps, &[".notdef".into(), "star".into()]).unwrap();
        assert_eq!(sbix[..12], [0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 12]);
        assert_eq!(sbix[12..28], [0, 128, 0, 72, 0, 0, 0, 16, 0, 0, 0, 16, 0, 0, 0, 28]);
        assert_eq!(sbix[28..], [&[0, 4, 0xFF, 0xF8], &b"png \x89PNG"[..]].concat());
        let order = [".notdef".to_string(), "star".into()];
        assert!(export_color(&p, &order, None).iter().any(|(t, _)| *t == "sbix"));
        let mut other = p.color.clone();
        other.rename_glyph("star", Some("sun"));
        assert!(other.bitmaps.contains_key("sun"));
        other.rename_glyph("sun", None);
        assert!(other.bitmaps.is_empty());

        assert_eq!(p.color.bitmaps["star"].len(), 1);
        assert_eq!(p.color.bitmaps["star"][0].data, vec![0x89, 0x50, 0x4E, 0x47]);

        // Text round-trip preserves both blend mode and bitmap strike
        let text = to_text(&p.color);
        let back = from_text(&text);
        assert_eq!(back.layers["star"][0].blend, crate::color_paint::BlendMode::Multiply);
        assert_eq!(back.bitmaps["star"], p.color.bitmaps["star"]);
    }
}
