//! The design grid of a font: what points snap to, and the lines that can be shown.

use crate::glyphs_io::Plist;

/// Lines every `units`, each step divided into `parts`. Points snap to the parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub units: f32,
    pub parts: u16,
}

/// What a font without a grid of its own snaps to.
pub const USUAL: Grid = Grid { units: 10.0, parts: 1 };

/// Key in the `lib` of a UFO and the custom data of a Fontra font.
pub const KEY: &str = "com.glyphforge.grid";

impl Grid {
    pub fn new(units: f32, parts: f32) -> Option<Grid> {
        let fits = (0.01..=16384.0).contains(&units) && (1.0..=1000.0).contains(&parts) && parts.fract() == 0.0;
        (fits && units / parts >= 0.01).then_some(Grid { units, parts: parts as u16 })
    }

    pub fn step(&self) -> f32 {
        self.units / self.parts as f32
    }

    pub fn round(&self, v: f32) -> f32 {
        let s = self.step();
        // Divided last, so that thirds of 10 meet 10 again.
        let v = (v / s).round() * self.units / self.parts as f32;
        (v * 1000.0).round() / 1000.0
    }

    pub fn text(&self) -> String {
        if self.parts == 1 { self.units.to_string() } else { format!("{} {}", self.units, self.parts) }
    }
}

/// `100 10`: lines every 100 units in 10 parts. `None` for anything else.
pub fn parse(text: &str) -> Option<Grid> {
    let v: Vec<f32> = text.split_whitespace().map(|w| w.parse().ok()).collect::<Option<_>>()?;
    match v[..] {
        [units] => Grid::new(units, 1.0),
        [units, parts] => Grid::new(units, parts),
        _ => None,
    }
}

/// `gridLength` and `gridSubDivision`, in the settings of format 3 or at the top of format 2.
pub fn from_glyphs(root: &Plist) -> Option<Grid> {
    let at = root.get("settings").filter(|s| s.get("gridLength").is_some()).unwrap_or(root);
    Grid::new(at.num("gridLength")? as f32, at.num("gridSubDivision").unwrap_or(1.0) as f32)
}

pub fn glyphs_text(grid: Option<Grid>) -> String {
    let Some(g) = grid else { return String::new() };
    let sub = if g.parts > 1 { format!("gridSubDivision = {};\n", g.parts) } else { String::new() };
    format!("settings = {{\ngridLength = {};\n{}}};\n", g.units, sub)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FontProject;

    #[test]
    fn a_grid_is_typed_rounds_and_scales_with_the_font() {
        assert_eq!(parse("100 10").unwrap().round(446.0), 450.0);
        assert_eq!(parse("10 3").unwrap().round(9.0), 10.0);
        assert_eq!(parse("0.5").unwrap().round(3.3), 3.5);
        assert!(["", "0", "-5", "10 0", "10 2.5", "a", "1 2 3", "nan", "0.01 10"].iter().all(|t| parse(t).is_none()));
        let mut p = FontProject::new("Grid");
        let twice = (p.masters[0].metrics.upm * 2.0).to_string();
        let mut run = |id: &str, text: &str| crate::actions::run(&mut p, id, text, &[]).map(|_| p.info.grid);
        assert_eq!(run("grid", "100 10").unwrap(), parse("100 10"));
        assert_eq!(run("upm", &twice).unwrap(), parse("200 10"));
        assert!(run("grid", "0").unwrap_err().contains("units"));
        assert_eq!(run("grid", "auto").unwrap(), None);
    }

    #[test]
    fn source_formats_keep_the_grid() {
        let dir = std::env::temp_dir().join(format!("glyphforge-grid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = FontProject::new("Grid");
        for grid in [parse("30 6"), parse("12.5"), None] {
            p.info.grid = grid;
            for ext in ["gforge", "glyphs", "glyphspackage", "ufo", "designspace", "fontra"] {
                let path = dir.join(format!("g.{ext}"));
                let done = if ext == "gforge" { crate::project_io::save_project(&p, &path).map(Some) } else { crate::formats_io::save_source(&p, "Regular", &path) };
                assert!(done.unwrap().is_some(), "{}", ext);
                let back = crate::formats_io::open_any(&path).unwrap();
                assert_eq!(back.info.grid, grid, "{}", ext);
                assert!(back.info.ufo.values().all(|u| u.lib.iter().all(|(k, _)| k != KEY)), "{}", ext);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let old = crate::glyphs_io::parse_plist("{ gridLength = 20; gridSubDivision = 5; }").unwrap();
        assert_eq!(from_glyphs(&old), parse("20 5"));
    }
}
