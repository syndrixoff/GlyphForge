//! A line of text laid out as the compiled font shapes it, and kept up to date as widths and
//! kerning change: the line in the glyph editor and `line_info`.

use crate::model::{pair_through_classes, FontProject};
use crate::proof::{ShapeOptions, Shaper};
use std::collections::BTreeMap;

pub type Pair = (String, String);

/// The most characters of a line.
pub const LONGEST: usize = 80;

#[derive(Debug, Clone)]
pub struct Item {
    pub name: String,
    cluster: usize,
    /// A glyph the shaper gives no width: it goes with its base.
    mark: bool,
    /// Offset from the pen.
    dx: f32,
    dy: f32,
    /// Width as shaped, kerning and all, and the width the glyph had then.
    shaped: f32,
    advance: f32,
}

/// Where a glyph of the line is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    /// Where it is drawn.
    pub x: f32,
    pub y: f32,
    /// Its left edge and width in the line.
    pub pen: f32,
    pub width: f32,
    pub mark: bool,
    /// The pair and value between this glyph and the one before it that is not a mark.
    pub kern: Option<(Pair, i32)>,
}

#[derive(Debug, Clone, Default)]
pub struct Line {
    pub items: Vec<Item>,
}

/// Kerning of two glyphs in a master, through their classes.
pub fn kern(p: &FontProject, master: &str, pair: &Pair) -> i32 {
    kern_in(p, &p.classes_of(), master, pair)
}

fn kern_in(p: &FontProject, classes: &BTreeMap<String, Vec<String>>, master: &str, pair: &Pair) -> i32 {
    let own = p.master_kerning.get(master);
    pair_through_classes(pair, classes, |q| {
        let known = p.kerning_pairs.contains_key(q) || own.is_some_and(|o| o.contains_key(q));
        known.then(|| p.kern_value(master, q))
    })
}

fn width(p: &FontProject, master: &str, name: &str) -> f32 {
    crate::instances::layer_at(p, name, master).map_or(0.0, |l| l.advance_width)
}

/// The pair of two neighbours, the first of the text first.
fn pair(left: &Item, right: &Item) -> Pair {
    let (a, b) = if left.cluster > right.cluster { (right, left) } else { (left, right) };
    (a.name.clone(), b.name.clone())
}

impl Line {
    /// Shape `text`; `/name` picks a glyph. Glyphs come in the order they stand, left to right.
    pub fn shape(p: &FontProject, master: &str, text: &str) -> Self {
        let text: String = text.chars().take(LONGEST).collect();
        let shaper = Shaper::new(p, master);
        let opt = ShapeOptions::default();
        let item = |name: String, cluster: usize, dx: f32, dy: f32, shaped: Option<f32>| {
            let advance = width(p, master, &name);
            Item { mark: shaped == Some(0.0), shaped: shaped.unwrap_or(advance), name, cluster, dx, dy, advance }
        };
        let items = if crate::shape_steps::typed(p, &text).is_err() {
            // A glyph without a code point cannot be shaped: side by side.
            let placed = shaper.line(p, master, &text, &opt).0;
            let mut items: Vec<Item> = placed.into_iter().enumerate().map(|(i, g)| item(g.0, i, 0.0, 0.0, None)).collect();
            // Kerning beside such a glyph is added by hand, as a feature that leads to it would.
            let uncoded = |name: &str| p.glyphs.get(name).is_some_and(|g| g.unicode.is_none());
            for i in 1..items.len() {
                if uncoded(&items[i - 1].name) || uncoded(&items[i].name) {
                    let pr = (items[i - 1].name.clone(), items[i].name.clone());
                    items[i - 1].shaped += kern(p, master, &pr) as f32;
                }
            }
            items
        } else {
            shaper.spots(p, master, &text, &opt).into_iter().map(|s| item(s.name, s.cluster, s.x - s.pen, s.y, Some(s.width))).collect()
        };
        Self { items }
    }

    /// The glyph itself, not shaped, between neighbours of its script: for one that the features
    /// of the font always replace, such as a letter taken apart into its base and dots.
    pub fn by_name(p: &FontProject, master: &str, glyph: &str) -> Self {
        let rtl = crate::kern_groups::Directions::new(p).glyph(glyph) == Some(true);
        let upper = glyph.starts_with(char::is_uppercase);
        let named = |c: &str| p.glyphs.contains_key(c) && !rtl;
        let (a, b) = if upper { ("H", "O") } else { ("n", "o") };
        let [a, b] = [a, b].map(|n| if named(n) { n } else { glyph });
        let names = [a, a, glyph, b, b];
        let mut items: Vec<Item> = names.iter().enumerate().map(|(i, n)| {
            let advance = width(p, master, n);
            Item { name: n.to_string(), cluster: if rtl { names.len() - i } else { i }, mark: false, dx: 0.0, dy: 0.0, shaped: advance, advance }
        })
        .collect();
        for i in 1..items.len() {
            let value = kern(p, master, &pair(&items[i - 1], &items[i])) as f32;
            // Right to left the first of the pair is the right one, and moves.
            if rtl {
                (items[i].dx, items[i].shaped) = (value, items[i].shaped + value);
            } else {
                items[i - 1].shaped += value;
            }
        }
        Self { items }
    }

    /// Positions with the widths the glyphs have now; the kerning named is the font's now, and
    /// its place in the line that of the last shaping.
    pub fn layout(&self, p: &FontProject, master: &str) -> Vec<Place> {
        let mut out: Vec<Place> = Vec::with_capacity(self.items.len());
        let (mut pen, mut before): (f32, Option<usize>) = (0.0, None);
        let classes = p.classes_of();
        for (i, item) in self.items.iter().enumerate() {
            let mut place = Place { name: item.name.clone(), x: pen + item.dx, y: item.dy, pen, width: 0.0, mark: item.mark, kern: None };
            if !item.mark {
                place.kern = before.map(|b| {
                    let pr = pair(&self.items[b], item);
                    let value = kern_in(p, &classes, master, &pr);
                    (pr, value)
                });
                place.width = item.shaped + width(p, master, &item.name) - item.advance;
                pen += place.width;
                before = Some(i);
            }
            out.push(place);
        }
        // A mark stays where it is on its base, which may come after it in right-to-left text.
        let mut origin = 0.0;
        let then: Vec<f32> = self.items.iter().map(|i| { origin += i.shaped; origin - i.shaped }).collect();
        for (i, item) in self.items.iter().enumerate().filter(|i| i.1.mark) {
            let base = (0..out.len()).filter(|&b| !self.items[b].mark && self.items[b].cluster <= item.cluster).max_by_key(|&b| self.items[b].cluster);
            if let Some(b) = base {
                out[i].x = out[b].x + (then[i] + item.dx) - (then[b] + self.items[b].dx);
                (out[i].y, out[i].pen) = (item.dy, out[b].pen);
            }
        }
        out
    }
}

/// The text that shows a glyph among usual neighbours.
pub fn text_around(p: &FontProject, glyph: &str) -> String {
    let code = |n: &str| p.glyphs.get(n).and_then(|g| g.unicode).and_then(char::from_u32);
    // A form without a code point is reached through its letter.
    let c = code(glyph).or_else(|| code(glyph.split('.').next().unwrap_or(glyph)));
    let Some(c) = c else { return format!("/{glyph} /{glyph} /{glyph}") };
    if matches!(c as u32, 0x0590..=0x08FF) {
        // Joined, alone and joined again: all four forms.
        return [c, c, c, ' ', c, ' ', c, c, c].iter().collect();
    }
    let (a, b) = if c.is_uppercase() { ('H', 'O') } else { ('n', 'o') };
    [a, a, c, a, b, c, b, b].iter().collect()
}

/// Usual neighbours around a glyph that is picked by its name.
pub fn text_with(p: &FontProject, glyph: &str) -> String {
    let upper = p.glyphs.get(glyph).is_some_and(|g| g.name.starts_with(char::is_uppercase));
    let (a, b) = if upper { ('H', 'O') } else { ('n', 'o') };
    format!("{a}{a}/{glyph} {b}{b}")
}

/// What `line_info` says: each glyph from the left, its place, width and side bearings, and the
/// kerning before it.
pub fn describe(p: &FontProject, master: &str, text: &str) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("needs a text".into());
    }
    if !p.masters.iter().any(|m| m.name == master) {
        return Err(format!("no master named `{}`", master));
    }
    let places = Line::shape(p, master, text).layout(p, master);
    let lines = places.iter().map(|g| {
        let kern = g.kern.as_ref().map_or(String::new(), |(pr, v)| format!("kern {} {} {}; ", pr.0, pr.1, v));
        if g.mark {
            return format!("{} mark at {:.0},{:.0}", g.name, g.x, g.y);
        }
        let sides = match crate::links::measure(p, &g.name, master) {
            Some([Some(l), Some(r), _]) => format!(", lsb {l:.0} rsb {r:.0}"),
            _ => String::new(),
        };
        format!("{}{} at {:.0}, width {:.0}{}", kern, g.name, g.x, g.width, sides)
    });
    Ok(lines.collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemode::execute_script;

    fn font() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        p.kerning_pairs.clear();
        p.master_kerning.clear();
        p.kerning_classes.clear();
        p
    }

    #[test]
    fn a_line_is_kerned_as_shaped_and_follows_widths() {
        let mut p = font();
        let m = p.default_master_name();
        let av = ("A".to_string(), "O".to_string());
        p.kerning_pairs.insert(av.clone(), -80);
        let line = Line::shape(&p, &m, "AOA");
        let at = line.layout(&p, &m);
        let (a, v) = (width(&p, &m, "A"), width(&p, &m, "O"));
        assert_eq!(at.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["A", "O", "A"]);
        assert_eq!(at[1].pen, a - 80.0);
        assert_eq!(at[1].kern, Some((av.clone(), -80)));
        assert_eq!(at[2].pen, a - 80.0 + v);
        for l in p.glyphs.get_mut("O").unwrap().layers.values_mut() {
            l.advance_width += 10.0;
        }
        let at = line.layout(&p, &m);
        assert_eq!((at[1].pen, at[2].pen), (a - 80.0, a - 80.0 + v + 10.0));
        assert_eq!(at, Line::shape(&p, &m, "AOA").layout(&p, &m));
    }

    #[test]
    fn a_glyph_without_a_code_point_stands_between_letters_with_its_kerning() {
        let mut p = font();
        let m = p.default_master_name();
        let mut g = p.glyphs["O"].clone();
        (g.name, g.unicode) = ("O.alt".into(), None);
        g.extra_unicodes.clear();
        p.glyph_order.push("O.alt".into());
        p.glyphs.insert("O.alt".into(), g);
        p.kerning_pairs.insert(("O.alt".into(), "O".into()), -40);
        let at = Line::shape(&p, &m, "A/O.alt O").layout(&p, &m);
        assert_eq!(at.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["A", "O.alt", "O"]);
        assert_eq!(at[2].pen - at[1].pen, width(&p, &m, "O.alt") - 40.0);
    }

    #[test]
    fn a_glyph_the_features_take_apart_still_stands_in_a_line() {
        let mut p = font();
        let m = p.default_master_name();
        let mut g = p.glyphs["O"].clone();
        (g.name, g.unicode) = ("beh".into(), Some(0x628));
        g.extra_unicodes.clear();
        p.glyph_order.push("beh".into());
        p.glyphs.insert("beh".into(), g);
        p.kerning_pairs.insert(("beh".into(), "beh".into()), -30);
        let at = Line::by_name(&p, &m, "beh").layout(&p, &m);
        assert!(at.len() == 5 && at.iter().all(|g| g.name == "beh"));
        assert_eq!((at[1].x - at[0].x, at[2].x - at[1].x), (width(&p, &m, "beh") - 30.0, width(&p, &m, "beh") - 30.0));
        p.kerning_pairs.insert(("A".into(), "O".into()), -80);
        p.kerning_pairs.insert(("O".into(), "O".into()), -20);
        let at = Line::by_name(&p, &m, "A").layout(&p, &m);
        assert_eq!((at[2].name.as_str(), at[3].pen - at[2].pen, at[4].pen - at[3].pen), ("A", width(&p, &m, "A") - 80.0, width(&p, &m, "O") - 20.0));
    }

    #[test]
    fn class_kerning_is_read_and_line_info_says_it() {
        let mut p = font();
        let m = p.default_master_name();
        p.kerning_classes.insert("L".into(), vec!["A".into()]);
        p.kerning_pairs.insert(("@L".into(), "O".into()), -55);
        assert_eq!(kern(&p, &m, &("A".into(), "O".into())), -55);
        let r = execute_script(&mut p, "action(\"line_info\", \"AO\")");
        assert!(r.ok, "{:?}", r.error);
        let said = r.logs.join("\n");
        assert!(said.contains("kern A O -55; O at "), "{said}");
        assert!(said.contains("A at 0, width ") && said.contains("lsb "), "{said}");
        assert!(!execute_script(&mut p, "action(\"line_info\", \" \")").ok);
    }

    #[test]
    fn the_text_around_a_glyph_contains_it() {
        let p = font();
        assert_eq!(text_around(&p, "A"), "HHAHOAOO");
        assert_eq!(text_around(&p, "A.alt"), "HHAHOAOO", "a form is reached through its letter");
        assert!(text_around(&p, "nothing").starts_with("/nothing"));
    }
}
