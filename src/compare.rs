//! A second and third font to hold the open one against: which glyph and master answer to
//! which, its outlines in the units of the open font, and the differences.

use crate::model::{Contour, Element, FontProject, GlyphLayer};
use std::collections::HashMap;

/// Another font, opened only to look at.
pub struct Reference {
    pub name: String,
    pub project: FontProject,
    codes: HashMap<u32, String>,
}

impl Reference {
    pub fn open(path: &str) -> Result<Self, String> {
        let p = std::path::Path::new(path);
        let project = crate::formats_io::open_any(p)?;
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or(path).to_string();
        Ok(Self::new(name, project))
    }

    pub fn new(name: String, project: FontProject) -> Self {
        let codes = project.glyphs.iter().flat_map(|(n, g)| g.all_unicodes().into_iter().map(|u| (u, n.clone()))).collect();
        Self { name, project, codes }
    }

    /// The glyph that answers to `glyph` of `mine`: the same code point, else the same name.
    pub fn glyph_for(&self, mine: &FontProject, glyph: &str) -> Option<&str> {
        let by_code = mine.glyphs.get(glyph).and_then(|g| g.all_unicodes().iter().find_map(|u| self.codes.get(u)));
        by_code.map(String::as_str).or_else(|| self.project.glyphs.get_key_value(glyph).map(|g| g.0.as_str()))
    }

    /// The master that answers to `master`: the same name, else the same place, else the default.
    pub fn master_for(&self, mine: &FontProject, master: &str) -> String {
        let masters = &self.project.masters;
        let place = mine.masters.iter().find(|m| m.name == master).map(|m| &m.location);
        masters
            .iter()
            .find(|m| m.name == master)
            .or_else(|| masters.iter().find(|m| Some(&m.location) == place && !m.partial))
            .map_or_else(|| self.project.default_master_name(), |m| m.name.clone())
    }

    /// The glyph for `glyph` as plain outlines, scaled to the units per em of `mine`.
    pub fn layer(&self, mine: &FontProject, glyph: &str, master: &str) -> Option<GlyphLayer> {
        let name = self.glyph_for(mine, glyph)?;
        let own = self.master_for(mine, master);
        let upm = |p: &FontProject, m: &str| p.masters.iter().find(|x| x.name == m).map_or(1000.0, |x| x.metrics.upm.max(16.0));
        let scale = upm(mine, master) / upm(&self.project, &own);
        let layer = crate::instances::layer_at(&self.project, name, &own)?;
        let mut contours = outlines(&self.project, &layer);
        for n in contours.iter_mut().flat_map(|c| &mut c.nodes) {
            (n.pt.x, n.pt.y) = (n.pt.x * scale, n.pt.y * scale);
        }
        Some(GlyphLayer::new(own, layer.advance_width * scale, vec![Element::outline("Reference", contours)]))
    }
}

/// The closed outlines of a layer, components filled in.
fn outlines(project: &FontProject, layer: &GlyphLayer) -> Vec<Contour> {
    crate::ttf_compiler::resolved_layer_contours(project, layer, &layer.master_name, 0).into_iter().filter(|c| c.closed).collect()
}

/// The same points to the nearest unit, whatever the order of the contours and where they start.
fn points(contours: &[Contour]) -> Vec<(i32, i32)> {
    let mut all: Vec<(i32, i32)> = contours.iter().flat_map(|c| &c.nodes).map(|n| (n.pt.x.round() as i32, n.pt.y.round() as i32)).collect();
    all.sort_unstable();
    all
}

/// What differs between one glyph and its partner: width, bearings and outline.
pub fn difference(mine: &FontProject, glyph: &str, master: &str, other: &Reference) -> Option<String> {
    let layer = crate::instances::layer_at(mine, glyph, master)?;
    let Some(theirs) = other.layer(mine, glyph, master) else { return Some("not in the other font".to_string()) };
    let shapes = outlines(mine, &layer);
    let here = GlyphLayer::new(master.to_string(), layer.advance_width, vec![Element::outline("Own", shapes.clone())]);
    let mut parts = Vec::new();
    for (what, a, b) in [("width", here.advance_width, theirs.advance_width), ("LSB", here.lsb(), theirs.lsb()), ("RSB", here.rsb(), theirs.rsb())] {
        if (a - b).abs() >= 0.5 {
            parts.push(format!("{} {:.0} / {:.0}", what, a, b));
        }
    }
    let (a, b) = (points(&shapes), points(&theirs.elements[0].contours));
    if a != b {
        parts.push(format!("outline differs ({} / {} points)", a.len(), b.len()));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opentype::seed_demo_project;

    #[test]
    fn partners_are_found_and_differences_named() {
        let mine = seed_demo_project();
        let mut other = mine.clone();
        other.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().advance_width += 40.0;
        let other = Reference::new("other".into(), other);
        assert!(difference(&mine, "O", "Regular", &other).is_none());
        let said = difference(&mine, "A", "Regular", &other).unwrap();
        assert!(said.contains("width") && !said.contains("outline"), "{said}");
    }
}
