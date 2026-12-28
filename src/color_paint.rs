//! Paints of colour layers: solid colours and linear, radial and sweep gradients, their text
//! form, how they look at a point, and `COLR` version 1.

use crate::color_fonts::{ColorData, TEXT_COLOR};
use crate::gvar_import::VarStore;
use crate::ttf_compiler::VariationModel;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

/// `x' = m[0] x + m[2] y + m[4]`, `y' = m[1] x + m[3] y + m[5]`.
pub type Affine = [f32; 6];
pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub fn apply(m: &Affine, (x, y): (f32, f32)) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// First `b`, then `a`.
pub fn compose(a: &Affine, b: &Affine) -> Affine {
    let (x, y, o) = (apply(a, (b[0], b[1])), apply(a, (b[2], b[3])), apply(a, (b[4], b[5])));
    [x.0 - a[4], x.1 - a[5], y.0 - a[4], y.1 - a[5], o.0, o.1]
}

pub fn invert(m: &Affine) -> Option<Affine> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-9 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// A palette entry and how much of its opacity is used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub entry: u16,
    pub alpha: f32,
}

impl Ink {
    pub fn new(entry: u16) -> Self {
        Ink { entry, alpha: 1.0 }
    }

    pub fn text(&self) -> String {
        let name = if self.entry == TEXT_COLOR { "text".to_string() } else { self.entry.to_string() };
        if self.alpha == 1.0 { name } else { format!("{}/{}", name, num(self.alpha)) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// From one point to another.
    Linear { from: (f32, f32), to: (f32, f32) },
    /// From the circle around `from` to the circle around `to`.
    Radial { from: (f32, f32), r0: f32, to: (f32, f32), r1: f32 },
    /// Around a point, in degrees counter-clockwise from the right.
    Sweep { center: (f32, f32), start: f32, end: f32 },
}

/// What is painted before the first and after the last stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Extend {
    Pad,
    Repeat,
    Reflect,
}

impl Extend {
    pub fn name(self) -> &'static str {
        ["pad", "repeat", "reflect"][self as usize]
    }

    fn from_index(i: u8) -> Self {
        [Extend::Pad, Extend::Repeat, Extend::Reflect][i.min(2) as usize]
    }

    pub fn next(self) -> Self {
        Self::from_index((self as u8 + 1) % 3)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub shape: Shape,
    pub extend: Extend,
    /// Position (0 to 1) and colour, in order.
    pub stops: Vec<(f32, Ink)>,
    /// Applied to the gradient, not to the glyph: makes circles into ellipses.
    pub warp: Affine,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    Solid(Ink),
    Gradient(Gradient),
}

/// OpenType COLRv1 PaintComposite blend & Porter-Duff composite modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    Clear,
    Src,
    Dest,
    #[default]
    SrcOver,
    DestOver,
    SrcIn,
    DestIn,
    SrcOut,
    DestOut,
    SrcAtop,
    DestAtop,
    Xor,
    Plus,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Multiply,
    HslHue,
    HslSaturation,
    HslColor,
    HslLuminosity,
}

impl BlendMode {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::Clear,
            1 => Self::Src,
            2 => Self::Dest,
            3 => Self::SrcOver,
            4 => Self::DestOver,
            5 => Self::SrcIn,
            6 => Self::DestIn,
            7 => Self::SrcOut,
            8 => Self::DestOut,
            9 => Self::SrcAtop,
            10 => Self::DestAtop,
            11 => Self::Xor,
            12 => Self::Plus,
            13 => Self::Screen,
            14 => Self::Overlay,
            15 => Self::Darken,
            16 => Self::Lighten,
            17 => Self::ColorDodge,
            18 => Self::ColorBurn,
            19 => Self::HardLight,
            20 => Self::SoftLight,
            21 => Self::Difference,
            22 => Self::Exclusion,
            23 => Self::Multiply,
            24 => Self::HslHue,
            25 => Self::HslSaturation,
            26 => Self::HslColor,
            27 => Self::HslLuminosity,
            _ => return None,
        })
    }

    pub fn to_u8(self) -> u8 {
        self as u8
    }

    /// The blend mode of the PDF format, which has no other ways of laying shapes over each other.
    pub(crate) fn pdf_name(self) -> Option<&'static str> {
        const NAMES: [&str; 15] = ["Screen", "Overlay", "Darken", "Lighten", "ColorDodge", "ColorBurn", "HardLight", "SoftLight", "Difference", "Exclusion", "Multiply", "Hue", "Saturation", "Color", "Luminosity"];
        NAMES.get((self as usize).checked_sub(BlendMode::Screen as usize)?).copied()
    }

    /// `src_over` and the like, as fontTools and UFO files write it.
    pub(crate) fn file_name(self) -> &'static str {
        ["clear", "src", "dest", "src_over", "dest_over", "src_in", "dest_in", "src_out", "dest_out", "src_atop", "dest_atop", "xor", "plus", "screen", "overlay", "darken", "lighten", "color_dodge", "color_burn", "hard_light", "soft_light", "difference", "exclusion", "multiply", "hsl_hue", "hsl_saturation", "hsl_color", "hsl_luminosity"][self as usize]
    }

    pub(crate) fn from_file_name(s: &str) -> Option<Self> {
        s.parse().ok().or_else(|| (0..28).find(|i| Self::from_u8(*i).is_some_and(|m| m.file_name() == s))).and_then(Self::from_u8)
    }

    /// Straight colour `s` with opacity `sa` on straight colour `b` with opacity `ba`, 0 to 1
    /// (W3C compositing). The result is straight too.
    pub fn mix(self, s: [f32; 3], sa: f32, b: [f32; 3], ba: f32) -> [f32; 4] {
        use BlendMode::*;
        let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        let sat = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        let set_lum = |c: [f32; 3], l: f32| {
            let c = c.map(|v| v + l - lum(c));
            let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
            let c = if lo < 0.0 { c.map(|v| l + (v - l) * l / (l - lo)) } else { c };
            if hi > 1.0 { c.map(|v| l + (v - l) * (1.0 - l) / (hi - l)) } else { c }
        };
        let set_sat = |c: [f32; 3], s: f32| {
            let lo = c[0].min(c[1]).min(c[2]);
            let range = sat(c);
            c.map(|v| if range > 0.0 { (v - lo) * s / range } else { 0.0 })
        };
        let hard = |s: f32, b: f32| if s <= 0.5 { 2.0 * s * b } else { 1.0 - 2.0 * (1.0 - s) * (1.0 - b) };
        let one = |s: f32, b: f32| match self {
            Multiply => s * b,
            Screen => s + b - s * b,
            Overlay => hard(b, s),
            Darken => s.min(b),
            Lighten => s.max(b),
            ColorDodge => if b == 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) },
            ColorBurn => if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) },
            HardLight => hard(s, b),
            SoftLight if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
            SoftLight => b + (2.0 * s - 1.0) * (if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() } - b),
            Difference => (s - b).abs(),
            Exclusion => s + b - 2.0 * s * b,
            _ => s,
        };
        let mixed = match self {
            HslHue => set_lum(set_sat(s, sat(b)), lum(b)),
            HslSaturation => set_lum(set_sat(b, sat(s)), lum(b)),
            HslColor => set_lum(s, lum(b)),
            HslLuminosity => set_lum(b, lum(s)),
            _ => std::array::from_fn(|i| one(s[i], b[i])),
        };
        // How much of the upper and of the lower one stays.
        let (fa, fb) = match self {
            Clear => (0.0, 0.0),
            Src => (1.0, 0.0),
            Dest => (0.0, 1.0),
            DestOver => (1.0 - ba, 1.0),
            SrcIn => (ba, 0.0),
            DestIn => (0.0, sa),
            SrcOut => (1.0 - ba, 0.0),
            DestOut => (0.0, 1.0 - sa),
            SrcAtop => (ba, 1.0 - sa),
            DestAtop => (1.0 - ba, sa),
            Xor => (1.0 - ba, 1.0 - sa),
            Plus => (1.0, 1.0),
            _ => (1.0, 1.0 - sa),
        };
        let a = (sa * fa + ba * fb).min(1.0);
        if a <= 0.0 {
            return [0.0; 4];
        }
        let c: [f32; 3] = std::array::from_fn(|i| {
            let upper = (1.0 - ba) * s[i] + ba * mixed[i];
            ((sa * fa * upper + ba * fb * b[i]) / a).clamp(0.0, 1.0)
        });
        [c[0], c[1], c[2], a]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Src => "src",
            Self::Dest => "dest",
            Self::SrcOver => "normal",
            Self::DestOver => "dest-over",
            Self::SrcIn => "src-in",
            Self::DestIn => "dest-in",
            Self::SrcOut => "src-out",
            Self::DestOut => "dest-out",
            Self::SrcAtop => "src-atop",
            Self::DestAtop => "dest-atop",
            Self::Xor => "xor",
            Self::Plus => "plus",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::ColorDodge => "color-dodge",
            Self::ColorBurn => "color-burn",
            Self::HardLight => "hard-light",
            Self::SoftLight => "soft-light",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Multiply => "multiply",
            Self::HslHue => "hue",
            Self::HslSaturation => "saturation",
            Self::HslColor => "color",
            Self::HslLuminosity => "luminosity",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "clear" => Ok(Self::Clear),
            "src" => Ok(Self::Src),
            "dest" => Ok(Self::Dest),
            "normal" | "src-over" | "srcover" => Ok(Self::SrcOver),
            "dest-over" | "destover" => Ok(Self::DestOver),
            "src-in" | "srcin" => Ok(Self::SrcIn),
            "dest-in" | "destin" => Ok(Self::DestIn),
            "src-out" | "srcout" => Ok(Self::SrcOut),
            "dest-out" | "destout" => Ok(Self::DestOut),
            "src-atop" | "srcatop" => Ok(Self::SrcAtop),
            "dest-atop" | "destatop" => Ok(Self::DestAtop),
            "xor" => Ok(Self::Xor),
            "plus" | "add" => Ok(Self::Plus),
            "screen" => Ok(Self::Screen),
            "overlay" => Ok(Self::Overlay),
            "darken" => Ok(Self::Darken),
            "lighten" => Ok(Self::Lighten),
            "color-dodge" | "dodge" => Ok(Self::ColorDodge),
            "color-burn" | "burn" => Ok(Self::ColorBurn),
            "hard-light" | "hardlight" => Ok(Self::HardLight),
            "soft-light" | "softlight" => Ok(Self::SoftLight),
            "difference" => Ok(Self::Difference),
            "exclusion" => Ok(Self::Exclusion),
            "multiply" => Ok(Self::Multiply),
            "hue" | "hsl-hue" => Ok(Self::HslHue),
            "saturation" | "hsl-saturation" => Ok(Self::HslSaturation),
            "color" | "hsl-color" => Ok(Self::HslColor),
            "luminosity" | "hsl-luminosity" => Ok(Self::HslLuminosity),
            _ => Err(format!("unknown COLRv1 blend mode `{}` (use e.g. normal, multiply, screen, overlay, darken, lighten, difference, exclusion, hue, saturation, color, luminosity)", s)),
        }
    }
}

/// One colour layer: a glyph and what it is painted with.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub glyph: String,
    pub fill: Fill,
    /// Applied to the glyph and its paint.
    pub place: Affine,
    /// Neighbouring layers of one group (not 0) are made see-through together, by `opacity`.
    pub group: u32,
    pub opacity: f32,
    /// COLRv1 PaintComposite blend mode (`SrcOver` by default).
    pub blend: BlendMode,
    /// Master name -> [`Part::numbers`] where they are not the ones above.
    pub own: BTreeMap<String, Vec<f32>>,
}

/// What numbers of a paint can be set for one master, with their place in [`Part::numbers`].
const SPOTS: [(&str, &str, usize, usize); 12] = [
    ("place", "", 0, 6),
    ("opacity", "", 6, 1),
    ("warp", "", 7, 6),
    ("from", "linear", 13, 2),
    ("to", "linear", 15, 2),
    ("from", "radial", 13, 2),
    ("r0", "radial", 15, 1),
    ("to", "radial", 16, 2),
    ("r1", "radial", 18, 1),
    ("center", "sweep", 13, 2),
    ("start", "sweep", 15, 1),
    ("end", "sweep", 16, 1),
];

impl Part {
    pub fn new(glyph: impl Into<String>, fill: Fill) -> Self {
        Part { glyph: glyph.into(), fill, place: IDENTITY, group: 0, opacity: 1.0, blend: BlendMode::SrcOver, own: BTreeMap::new() }
    }

    fn each_number(&mut self, f: &mut dyn FnMut(&mut f32)) {
        self.place.iter_mut().for_each(&mut *f);
        f(&mut self.opacity);
        match &mut self.fill {
            Fill::Solid(i) => f(&mut i.alpha),
            Fill::Gradient(g) => {
                g.warp.iter_mut().for_each(&mut *f);
                match &mut g.shape {
                    Shape::Linear { from, to } => [&mut from.0, &mut from.1, &mut to.0, &mut to.1].into_iter().for_each(&mut *f),
                    Shape::Radial { from, r0, to, r1 } => [&mut from.0, &mut from.1, r0, &mut to.0, &mut to.1, r1].into_iter().for_each(&mut *f),
                    Shape::Sweep { center, start, end } => [&mut center.0, &mut center.1, start, end].into_iter().for_each(&mut *f),
                }
                g.stops.iter_mut().for_each(|(at, i)| {
                    f(at);
                    f(&mut i.alpha);
                });
            }
        }
    }

    /// Everything about the paint that can differ between masters.
    pub fn numbers(&self) -> Vec<f32> {
        let mut v = Vec::new();
        self.clone_plain().each_number(&mut |x| v.push(*x));
        v
    }

    fn clone_plain(&self) -> Part {
        Part { own: BTreeMap::new(), ..self.clone() }
    }

    /// The same paint with other numbers, and none for single masters.
    pub fn with_numbers(&self, v: &[f32]) -> Part {
        let (mut p, mut it) = (self.clone_plain(), v.iter());
        p.each_number(&mut |x| *x = it.next().copied().unwrap_or(*x));
        p
    }

    /// The paint in a master that says how it is there, or else the common one.
    pub fn in_master(&self, master: &str) -> Part {
        self.own.get(master).map_or_else(|| self.clone_plain(), |v| self.with_numbers(v))
    }

    /// Take the numbers of `p`, the same kind of paint, for one master.
    pub fn set_master(&mut self, master: &str, home: bool, p: &Part) {
        let v = p.numbers();
        if home && !self.own.contains_key(master) {
            *self = Part { own: std::mem::take(&mut self.own), ..self.with_numbers(&v) };
        } else {
            self.own.insert(master.to_string(), v);
        }
    }

    /// Change the paint in every master.
    pub fn everywhere(&mut self, f: impl Fn(&mut Part)) {
        let own: Vec<(String, Part)> = self.own.keys().map(|m| (m.clone(), self.in_master(m))).collect();
        let mut base = self.clone_plain();
        f(&mut base);
        base.own = own
            .into_iter()
            .map(|(m, mut p)| {
                f(&mut p);
                (m, p.numbers())
            })
            .collect();
        *self = base;
    }

    /// Is `p` this paint but for its numbers?
    pub fn same_kind(&self, p: &Part) -> bool {
        self.glyph == p.glyph && self.group == p.group && p.with_numbers(&self.numbers()) == self.clone_plain()
    }

    /// Change the numbers of one master as typed: `from=0,0 to=0,700`, also `r0= r1= center=
    /// start= end= warp= place= opacity=`, `stops=` with all positions and `alphas=` with the
    /// opacity of every colour, 0 to 1.
    pub fn set_words(&mut self, words: &[&str]) -> Result<(), String> {
        let mut v = self.numbers();
        let kind = self.fill.kind();
        let colors = self.fill.inks().len();
        for w in words {
            let (name, value) = w.split_once('=').ok_or_else(|| format!("`{}` is not a setting such as to=0,700", w))?;
            let new: Vec<f32> = value.split(',').filter_map(|w| w.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
            let spot = SPOTS.iter().find(|s| s.0 == name && (s.1.is_empty() || s.1 == kind));
            let slots: Vec<usize> = match (name, spot) {
                ("warp", _) if kind == "solid" => return Err("a plain colour has no warp".into()),
                (_, Some(s)) => (s.2..s.2 + s.3).collect(),
                ("stops", _) if kind != "solid" => (0..colors).map(|i| v.len() - 2 * (colors - i)).collect(),
                ("alphas", _) if kind == "solid" => vec![7],
                ("alphas", _) => (0..colors).map(|i| v.len() - 2 * (colors - i) + 1).collect(),
                _ => return Err(format!("`{}` is not a setting of a {} paint", name, kind)),
            };
            if new.len() != slots.len() {
                return Err(format!("`{}` should be {} number{}, with commas between", w, slots.len(), if slots.len() == 1 { "" } else { "s" }));
            }
            let part = matches!(name, "opacity" | "stops" | "alphas");
            let round = matches!(name, "r0" | "r1");
            if name == "stops" && new.windows(2).any(|w| w[0] > w[1]) {
                return Err("the positions of the colours must go up".into());
            }
            slots.iter().zip(new).for_each(|(s, n)| v[*s] = if part { n.clamp(0.0, 1.0) } else if round { n.max(0.0) } else if matches!(name, "start" | "end") { n.clamp(0.0, 360.0) } else { n });
        }
        *self = self.with_numbers(&v);
        Ok(())
    }

    pub fn solid(glyph: impl Into<String>, entry: u16) -> Self {
        Self::new(glyph, Fill::Solid(Ink::new(entry)))
    }

    /// The palette entry, when that is all there is to it (`COLR` version 0).
    pub fn plain(&self) -> Option<u16> {
        match self.fill {
            Fill::Solid(Ink { entry, alpha }) if alpha == 1.0 && self.place == IDENTITY && self.group == 0 && self.blend == BlendMode::SrcOver && self.own.is_empty() => Some(entry),
            _ => None,
        }
    }

    pub fn gradient(&self) -> Option<&Gradient> {
        if let Fill::Gradient(g) = &self.fill { Some(g) } else { None }
    }

    /// Everything but the glyph, as typed in the actions.
    pub fn text(&self) -> String {
        let mut s = self.fill.text();
        if self.place != IDENTITY {
            s += &format!(" place={}", nums(&self.place));
        }
        if self.group != 0 {
            s += &format!(" group={}/{}", self.group, num(self.opacity));
        }
        if self.blend != BlendMode::SrcOver {
            s += &format!(" blend={}", self.blend.name());
        }
        for (m, v) in &self.own {
            s += &format!(" in={}:{}", m.replace('%', "%25").replace(' ', "%20"), nums(v));
        }
        s
    }

    pub fn from_words(glyph: &str, words: &[&str]) -> Result<Self, String> {
        let mut part = Part::solid(glyph, TEXT_COLOR);
        let (mut rest, mut own) = (Vec::new(), BTreeMap::new());
        for w in words {
            if let Some((m, v)) = w.strip_prefix("in=").and_then(|v| v.rsplit_once(':')) {
                own.insert(m.replace("%20", " ").replace("%25", "%"), v.split(',').filter_map(|n| n.parse().ok()).collect::<Vec<f32>>());
            } else if let Some(v) = w.strip_prefix("place=") {
                part.place = numbers(v)?;
            } else if let Some((g, o)) = w.strip_prefix("group=").and_then(|v| v.split_once('/')) {
                part.group = g.parse().map_err(|_| format!("`{}` is not a group", w))?;
                part.opacity = numbers::<1>(o)?[0].clamp(0.0, 1.0);
            } else if let Some(b) = w.strip_prefix("blend=") {
                part.blend = BlendMode::parse(b)?;
            } else {
                rest.push(*w);
            }
        }
        part.fill = Fill::from_words(&rest, None, &mut |w| if w == "text" { Ok(TEXT_COLOR) } else { w.parse().map_err(|_| format!("`{}` is not a colour", w)) })?;
        let n = part.numbers().len();
        own.retain(|_, v| v.len() == n && v.iter().all(|x| x.is_finite()));
        part.own = own;
        Ok(part)
    }

    /// Scale the paint and the place along with the font.
    pub fn scale(&mut self, k: f32) {
        self.everywhere(|p| p.scale_one(k));
    }

    fn scale_one(&mut self, k: f32) {
        (self.place[4], self.place[5]) = (self.place[4] * k, self.place[5] * k);
        if let Fill::Gradient(g) = &mut self.fill {
            let s = |p: &mut (f32, f32)| *p = (p.0 * k, p.1 * k);
            (g.warp[4], g.warp[5]) = (g.warp[4] * k, g.warp[5] * k);
            match &mut g.shape {
                Shape::Linear { from, to } => [from, to].into_iter().for_each(s),
                Shape::Radial { from, r0, to, r1 } => {
                    [from, to].into_iter().for_each(s);
                    (*r0, *r1) = (*r0 * k, *r1 * k);
                }
                Shape::Sweep { center, .. } => s(center),
            }
        }
    }
}

fn num(v: f32) -> String {
    let s = format!("{:.6}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn nums(v: &[f32]) -> String {
    v.iter().map(|v| num(*v)).collect::<Vec<_>>().join(",")
}

fn numbers<const N: usize>(text: &str) -> Result<[f32; N], String> {
    let v: Vec<f32> = text.split(',').filter_map(|w| w.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
    <[f32; N]>::try_from(v).map_err(|_| format!("`{}` should be {} number{}, with commas between", text, N, if N == 1 { "" } else { "s" }))
}

impl Fill {
    pub fn kind(&self) -> &'static str {
        match self {
            Fill::Solid(_) => "solid",
            Fill::Gradient(g) => match g.shape {
                Shape::Linear { .. } => "linear",
                Shape::Radial { .. } => "radial",
                Shape::Sweep { .. } => "sweep",
            },
        }
    }

    pub fn inks(&self) -> Vec<Ink> {
        match self {
            Fill::Solid(i) => vec![*i],
            Fill::Gradient(g) => g.stops.iter().map(|s| s.1).collect(),
        }
    }

    pub fn inks_mut(&mut self) -> Vec<&mut Ink> {
        match self {
            Fill::Solid(i) => vec![i],
            Fill::Gradient(g) => g.stops.iter_mut().map(|s| &mut s.1).collect(),
        }
    }

    pub fn text(&self) -> String {
        let g = match self {
            Fill::Solid(i) => return i.text(),
            Fill::Gradient(g) => g,
        };
        let pt = |p: (f32, f32)| nums(&[p.0, p.1]);
        let mut s = match g.shape {
            Shape::Linear { from, to } => format!("linear from={} to={}", pt(from), pt(to)),
            Shape::Radial { from, r0, to, r1 } => format!("radial from={} r0={} to={} r1={}", pt(from), num(r0), pt(to), num(r1)),
            Shape::Sweep { center, start, end } => format!("sweep center={} start={} end={}", pt(center), num(start), num(end)),
        };
        if g.extend != Extend::Pad {
            s += &format!(" extend={}", g.extend.name());
        }
        if g.warp != IDENTITY {
            s += &format!(" warp={}", nums(&g.warp));
        }
        g.stops.iter().for_each(|(at, ink)| s += &format!(" {}@{}", ink.text(), num(*at)));
        s
    }

    /// Read a colour (`3`, `#ff8800`, `text`, with `/0.5` for half see-through) or a gradient:
    /// `linear`, `radial` or `sweep`, its colours with an optional `@position`, and any of
    /// `from= to= r0= r1= center= start= end= extend= warp=`. What is left out follows from
    /// `bounds`. `color` turns a colour word into a palette entry.
    pub fn from_words(words: &[&str], bounds: Option<(f32, f32, f32, f32)>, color: &mut dyn FnMut(&str) -> Result<u16, String>) -> Result<Fill, String> {
        let mut ink = |w: &str| -> Result<Ink, String> {
            let (name, alpha) = w.split_once('/').map_or((w, Ok([1.0])), |(n, a)| (n, numbers::<1>(a)));
            Ok(Ink { entry: color(name)?, alpha: alpha?[0].clamp(0.0, 1.0) })
        };
        let (kind, rest) = words.split_first().ok_or("a colour is missing")?;
        if !matches!(*kind, "linear" | "radial" | "sweep") {
            return if rest.is_empty() { Ok(Fill::Solid(ink(kind)?)) } else { Err(format!("`{}` is not a gradient: use linear, radial or sweep", kind)) };
        }
        let (x0, y0, x1, y1) = bounds.unwrap_or((0.0, 0.0, 1000.0, 1000.0));
        let mid = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (mut from, mut to, mut center) = (None, None, None);
        let (mut r0, mut r1, mut start, mut end) = (0.0, ((x1 - x0).max(y1 - y0) / 2.0).max(1.0), 0.0, 360.0);
        let (mut extend, mut warp) = (Extend::Pad, IDENTITY);
        let mut stops: Vec<(Option<f32>, Ink)> = Vec::new();
        let pt = |v: &str| numbers::<2>(v).map(|v| Some((v[0], v[1])));
        for w in rest {
            match w.split_once('=') {
                Some(("from", v)) => from = pt(v)?,
                Some(("to", v)) => to = pt(v)?,
                Some(("center", v)) => center = pt(v)?,
                Some(("r0", v)) => r0 = numbers::<1>(v)?[0].max(0.0),
                Some(("r1", v)) => r1 = numbers::<1>(v)?[0].max(0.0),
                Some(("start", v)) => start = numbers::<1>(v)?[0],
                Some(("end", v)) => end = numbers::<1>(v)?[0],
                Some(("warp", v)) => warp = numbers(v)?,
                Some(("extend", v)) => extend = [Extend::Pad, Extend::Repeat, Extend::Reflect].into_iter().find(|e| e.name() == v).ok_or("extend is pad, repeat or reflect")?,
                Some((k, _)) => return Err(format!("`{}` is not a setting of a gradient", k)),
                None => {
                    let (c, at) = w.split_once('@').map_or((*w, None), |(c, at)| (c, Some(at)));
                    stops.push((at.map(|a| numbers::<1>(a).map(|v| v[0].clamp(0.0, 1.0))).transpose()?, ink(c)?));
                }
            }
        }
        if stops.is_empty() {
            return Err("a gradient needs colours, such as `linear #ffd60a #e5484d`".into());
        }
        let last = (stops.len() - 1).max(1) as f32;
        let mut stops: Vec<(f32, Ink)> = stops.into_iter().enumerate().map(|(i, (at, c))| (at.unwrap_or(i as f32 / last), c)).collect();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let shape = match *kind {
            "linear" => Shape::Linear { from: from.unwrap_or((mid.0.round(), y0.round())), to: to.unwrap_or((mid.0.round(), y1.round())) },
            "radial" => {
                let to = to.or(center).unwrap_or((mid.0.round(), mid.1.round()));
                Shape::Radial { from: from.unwrap_or(to), r0, to, r1: r1.round().max(1.0) }
            }
            _ => Shape::Sweep { center: center.unwrap_or((mid.0.round(), mid.1.round())), start: start.clamp(0.0, 360.0), end: end.clamp(0.0, 360.0) },
        };
        Ok(Fill::Gradient(Gradient { shape, extend, stops, warp }))
    }
}

impl Gradient {
    /// The gradient moved by `m`. Whole coordinates stay whole: what cannot be written that
    /// way goes into `warp`.
    pub(crate) fn moved(mut self, m: &Affine) -> Self {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4 * (1.0 + a.abs());
        let whole = |p: (f32, f32)| (p.0 - p.0.round()).abs() < 0.01 && (p.1 - p.1.round()).abs() < 0.01;
        if self.warp == IDENTITY && near(m[0], m[3]) && near(m[1], -m[2]) {
            let (k, turn) = (m[0].hypot(m[1]), m[1].atan2(m[0]).to_degrees());
            let shape = match self.shape {
                Shape::Linear { from, to } => Shape::Linear { from: apply(m, from), to: apply(m, to) },
                Shape::Radial { from, r0, to, r1 } => Shape::Radial { from: apply(m, from), r0: r0 * k, to: apply(m, to), r1: r1 * k },
                Shape::Sweep { center, start, end } => Shape::Sweep { center: apply(m, center), start: start + turn, end: end + turn },
            };
            let fits = match shape {
                Shape::Linear { from, to } => whole(from) && whole(to),
                Shape::Radial { from, r0, to, r1 } => whole(from) && whole(to) && whole((r0, r1)),
                Shape::Sweep { center, start, end } => whole(center) && start >= 0.0 && end >= 0.0 && start <= 360.0 && end <= 360.0,
            };
            if fits {
                self.shape = shape;
                return self;
            }
        }
        self.warp = compose(m, &self.warp);
        self
    }
}

/// A paint ready to be asked for its colour at any point.
pub enum Shader {
    /// Straight RGBA, 0 to 1.
    Solid([f32; 4]),
    Gradient { back: Affine, shape: Shape, extend: Extend, stops: Vec<(f32, [f32; 4])> },
    /// Pixels of a picture; `back` takes the points asked for to them, `reach` of them a side.
    Picture { back: Affine, size: (usize, usize), rgba: std::rc::Rc<Vec<u8>>, reach: usize },
}

impl Shader {
    /// `to` takes font units to the units of the points asked for.
    pub fn new(part: &Part, color: &ColorData, palette: usize, text: [u8; 3], to: &Affine) -> Self {
        let rgba = |i: &Ink| {
            let c = color.rgba(palette, i.entry).unwrap_or([text[0], text[1], text[2], 255]).map(|v| v as f32 / 255.0);
            [c[0], c[1], c[2], c[3] * i.alpha]
        };
        match &part.fill {
            Fill::Solid(i) => Shader::Solid(rgba(i)),
            Fill::Gradient(g) => {
                let degenerate = matches!(g.shape, Shape::Linear { from, to } if from == to) || matches!(g.shape, Shape::Radial { from, r0, to, r1 } if from == to && r0 == r1);
                match (&g.stops[..], invert(&compose(&compose(to, &part.place), &g.warp))) {
                    ([only], Some(_)) if !degenerate => Shader::Solid(rgba(&only.1)),
                    ([_, .., _], Some(back)) if !degenerate => {
                        // Colours are mixed with their opacity already in them.
                        let mut stops: Vec<(f32, [f32; 4])> = g.stops.iter().map(|(at, i)| (*at, rgba(i))).map(|(at, c)| (at, [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]])).collect();
                        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                        Shader::Gradient { back, shape: g.shape, extend: g.extend, stops }
                    }
                    _ => Shader::Solid([0.0; 4]),
                }
            }
        }
    }

    /// Straight RGBA at a point.
    pub fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let (back, shape, extend, stops) = match self {
            Shader::Solid(c) => return *c,
            Shader::Gradient { back, shape, extend, stops } => (back, shape, extend, stops),
            Shader::Picture { back, size: (w, h), rgba, reach } => {
                // The mean of the pixels round the point, weighted by their opacity. An enlarged
                // picture goes smoothly from the middle of one pixel to that of the next.
                let soft = back[0].abs() < 1.0;
                let (px, py) = apply(back, (x, y));
                let first = |v: f32| (v - *reach as f32 / 2.0).round().clamp(-1e6, 1e6) as i64;
                let (x0, y0, n) = if soft { ((px - 0.5).floor().clamp(-1e6, 1e6) as i64, (py - 0.5).floor().clamp(-1e6, 1e6) as i64, 2) } else { (first(px), first(py), (*reach).max(1) as i64) };
                let near = |v: f32, i: i64| if soft { (1.0 - (v - 0.5 - i as f32).abs()).max(0.0) } else { 1.0 / n as f32 };
                let mut sum = [0.0f32; 4];
                for j in y0..y0 + n {
                    for i in x0..x0 + n {
                        let at = (j.clamp(0, *h as i64 - 1) as usize * w + i.clamp(0, *w as i64 - 1) as usize) * 4;
                        let a = rgba[at + 3] as f32 * near(px, i) * near(py, j);
                        (0..3).for_each(|k| sum[k] += rgba[at + k] as f32 * a);
                        sum[3] += a;
                    }
                }
                let c = |k: usize| sum[k] / (sum[3] * 255.0);
                return if sum[3] <= 0.0 { [0.0; 4] } else { [c(0), c(1), c(2), sum[3] / 255.0] };
            }
        };
        let p = apply(back, (x, y));
        let t = match *shape {
            Shape::Linear { from, to } => {
                let d = (to.0 - from.0, to.1 - from.1);
                ((p.0 - from.0) * d.0 + (p.1 - from.1) * d.1) / (d.0 * d.0 + d.1 * d.1)
            }
            Shape::Radial { from, r0, to, r1 } => {
                // The largest circle position whose circle, of positive radius, holds the point.
                let (d, dr, q) = ((to.0 - from.0, to.1 - from.1), r1 - r0, (p.0 - from.0, p.1 - from.1));
                let a = d.0 * d.0 + d.1 * d.1 - dr * dr;
                let b = q.0 * d.0 + q.1 * d.1 + r0 * dr;
                let c = q.0 * q.0 + q.1 * q.1 - r0 * r0;
                let both = if a.abs() < 1e-4 {
                    [c / (2.0 * b), f32::NAN]
                } else {
                    let root = (b * b - a * c).sqrt();
                    let (s, t) = ((b + root) / a, (b - root) / a);
                    [s.max(t), s.min(t)]
                };
                match both.into_iter().find(|t| t.is_finite() && r0 + t * dr >= 0.0) {
                    Some(t) => t,
                    None => return [0.0; 4],
                }
            }
            Shape::Sweep { center, start, end } => {
                let at = (p.1 - center.1).atan2(p.0 - center.0).to_degrees().rem_euclid(360.0);
                if start == end { if at < start { 0.0 } else { 1.0 } } else { (at - start) / (end - start) }
            }
        };
        let c = ramp(stops, *extend, t);
        if c[3] <= 0.0 { [0.0; 4] } else { [c[0] / c[3], c[1] / c[3], c[2] / c[3], c[3]] }
    }
}

fn ramp(stops: &[(f32, [f32; 4])], extend: Extend, t: f32) -> [f32; 4] {
    let (first, last) = (stops[0].0, stops[stops.len() - 1].0);
    let span = last - first;
    let t = match extend {
        _ if span <= 0.0 => t,
        Extend::Pad => t,
        Extend::Repeat => first + (t - first).rem_euclid(span),
        Extend::Reflect => {
            let u = (t - first).rem_euclid(2.0 * span);
            first + if u > span { 2.0 * span - u } else { u }
        }
    };
    let next = stops.partition_point(|s| s.0 <= t);
    if next == 0 {
        return stops[0].1;
    }
    let (a, Some(b)) = (&stops[next - 1], stops.get(next)) else { return stops[next - 1].1 };
    let k = (t - a.0) / (b.0 - a.0);
    std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * k)
}

/// The colours of a gradient along a bar from 0 to 1, for showing it.
pub fn ramp_colors(g: &Gradient, color: &ColorData, palette: usize, text: [u8; 3], n: usize) -> Vec<[u8; 4]> {
    let bar = Part::new("", Fill::Gradient(Gradient { shape: Shape::Linear { from: (0.0, 0.0), to: (1.0, 0.0) }, extend: Extend::Pad, stops: g.stops.clone(), warp: IDENTITY }));
    let s = Shader::new(&bar, color, palette, text, &IDENTITY);
    (0..n).map(|i| s.at((i as f32 + 0.5) / n as f32, 0.0).map(|v| (v * 255.0).round() as u8)).collect()
}

/// A straight gradient from the three points `COLR` has: the third one turns the lines of equal
/// colour.
pub(crate) fn linear(from: (f32, f32), to: (f32, f32), third: (f32, f32)) -> Shape {
    let (d, q) = ((to.0 - from.0, to.1 - from.1), (third.0 - from.0, third.1 - from.1));
    let n = (-q.1, q.0);
    let len = n.0 * n.0 + n.1 * n.1;
    let k = if len == 0.0 { 0.0 } else { (d.0 * n.0 + d.1 * n.1) / len };
    Shape::Linear { from, to: if d.0 * q.0 + d.1 * q.1 == 0.0 && len > 0.0 { to } else { (from.0 + n.0 * k, from.1 + n.1 * k) } }
}

struct Reader<'a> {
    d: &'a [u8],
    names: &'a [String],
    palette: Option<&'a Vec<[u8; 4]>>,
    layer_list: usize,
    bases: BTreeMap<u16, usize>,
    /// Differences at the place that is read, and where their index map is.
    store: Option<VarStore<'a>>,
    map: usize,
}

impl Reader<'_> {
    fn u8(&self, at: usize) -> Option<u8> {
        self.d.get(at).copied()
    }
    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_be_bytes([self.u8(at)?, self.u8(at + 1)?]))
    }
    fn i16(&self, at: usize) -> Option<f32> {
        self.u16(at).map(|v| v as i16 as f32)
    }
    fn f2dot14(&self, at: usize) -> Option<f32> {
        self.i16(at).map(|v| v / 16384.0)
    }
    fn u32(&self, at: usize) -> Option<usize> {
        Some((self.u16(at)? as usize) << 16 | self.u16(at + 2)? as usize)
    }
    fn fixed(&self, at: usize) -> Option<f32> {
        self.u32(at).map(|v| (v as u32 as i32 as f64 / 65536.0) as f32)
    }
    /// The paint a 24-bit offset at `at` leads to, from `base`.
    fn child(&self, base: usize, at: usize) -> Option<usize> {
        Some(base + ((self.u8(at)? as usize) << 16 | self.u16(at + 1)? as usize))
    }

    /// The difference of number `i` of a paint whose first index is stored at `at`; without
    /// `at` the paint does not vary.
    fn delta(&self, at: Option<usize>, i: usize) -> f32 {
        let (Some(store), Some(base)) = (&self.store, at.and_then(|a| self.u32(a))) else { return 0.0 };
        if base == 0xFFFF_FFFF {
            return 0.0;
        }
        let (outer, inner) = if self.map == 0 { ((base + i) >> 16, (base + i) & 0xFFFF) } else { crate::gvar_import::map_index(self.d, self.map, base + i) };
        store.delta(outer, inner)
    }

    /// A palette entry with its opacity, number `i` of the paint.
    fn ink(&self, at: usize, var: Option<usize>, i: usize) -> Option<Ink> {
        Some(Ink { entry: self.u16(at)?, alpha: (self.f2dot14(at + 2)? + self.delta(var, i) / 16384.0).clamp(0.0, 1.0) })
    }

    /// Matrix of a transform paint, formats 12 to 31. The odd ones vary.
    fn matrix(&self, p: usize, format: u8) -> Option<Affine> {
        let count = match format | 1 {
            21 | 25 => 1,
            15 | 17 | 29 => 2,
            23 | 27 => 3,
            _ => 4,
        };
        let var = (format & 1 == 1).then_some(p + 4 + 2 * count);
        let v = |i: usize| Some(self.f2dot14(p + 4 + 2 * i)? + self.delta(var, i) / 16384.0);
        let at = |i: usize| Some((self.i16(p + 4 + 2 * i)? + self.delta(var, i), self.i16(p + 6 + 2 * i)? + self.delta(var, i + 1)));
        let turn = |deg: f32| {
            let (s, c) = (deg * std::f32::consts::PI).sin_cos();
            [c, s, -s, c, 0.0, 0.0]
        };
        let lean = |x: f32, y: f32| [1.0, (y * std::f32::consts::PI).tan(), -(x * std::f32::consts::PI).tan(), 1.0, 0.0, 0.0];
        let (m, center) = match format & !1 {
            12 => {
                let t = self.child(p, p + 4)?;
                let var = var.map(|_| t + 24);
                let f = |i: usize| Some(self.fixed(t + 4 * i)? + self.delta(var, i) / 65536.0);
                return Some([f(0)?, f(1)?, f(2)?, f(3)?, f(4)?, f(5)?]);
            }
            14 => {
                let (x, y) = at(0)?;
                return Some([1.0, 0.0, 0.0, 1.0, x, y]);
            }
            16 => ([v(0)?, 0.0, 0.0, v(1)?, 0.0, 0.0], None),
            18 => ([v(0)?, 0.0, 0.0, v(1)?, 0.0, 0.0], at(2)),
            20 => ([v(0)?, 0.0, 0.0, v(0)?, 0.0, 0.0], None),
            22 => ([v(0)?, 0.0, 0.0, v(0)?, 0.0, 0.0], at(1)),
            24 => (turn(v(0)?), None),
            26 => (turn(v(0)?), at(1)),
            28 => (lean(v(0)?, v(1)?), None),
            30 => (lean(v(0)?, v(1)?), at(2)),
            _ => return None,
        };
        Some(center.map_or(m, |(x, y)| compose(&[1.0, 0.0, 0.0, 1.0, x, y], &compose(&m, &[1.0, 0.0, 0.0, 1.0, -x, -y]))))
    }

    fn fill(&self, p: usize, depth: usize) -> Option<Fill> {
        let format = self.u8(p).filter(|_| depth < 32)?;
        if format == 2 || format == 3 {
            return Some(Fill::Solid(self.ink(p + 1, (format == 3).then_some(p + 5), 0)?));
        }
        let varies = format & 1 == 1;
        if format >= 12 {
            let m = self.matrix(p, format)?;
            return Some(match self.fill(self.child(p, p + 1)?, depth + 1)? {
                Fill::Gradient(g) => Fill::Gradient(g.moved(&m)),
                solid => solid,
            });
        }
        let line = self.child(p, p + 1)?;
        let stop = |i: usize| {
            let s = line + 3 + if varies { 10 } else { 6 } * i;
            let var = varies.then_some(s + 6);
            let at = self.f2dot14(s)?;
            Some((at, (at + self.delta(var, 0) / 16384.0, self.ink(s + 2, var, 1)?)))
        };
        let count = self.u16(line + 1)? as usize;
        if !crate::gsub::spend(count * 8) {
            return None;
        }
        let mut stops = (0..count).map(stop).collect::<Option<Vec<_>>>()?;
        // In the order of the default master, so that every master has the same one.
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let stops = stops.into_iter().map(|s| s.1).collect();
        let var = varies.then_some(p + if format == 9 { 12 } else { 16 });
        let v = |i: usize| Some(self.i16(p + 4 + 2 * i)? + self.delta(var, i));
        let radius = |i: usize| Some((self.u16(p + 4 + 2 * i)? as f32 + self.delta(var, i)).max(0.0));
        let angle = |i: usize| Some((self.f2dot14(p + 4 + 2 * i)? + self.delta(var, i) / 16384.0 + 1.0) * 180.0);
        let shape = match format & !1 {
            4 => linear((v(0)?, v(1)?), (v(2)?, v(3)?), (v(4)?, v(5)?)),
            6 => Shape::Radial { from: (v(0)?, v(1)?), r0: radius(2)?, to: (v(3)?, v(4)?), r1: radius(5)? },
            8 => Shape::Sweep { center: (v(0)?, v(1)?), start: angle(2)?, end: angle(3)? },
            _ => return None,
        };
        Some(Fill::Gradient(Gradient { shape, extend: Extend::from_index(self.u8(line)?), stops, warp: IDENTITY }))
    }

    /// Add the layers of a paint. `None` for what a list of layers cannot say.
    fn layers(&mut self, p: usize, m: &Affine, group: u32, out: &mut Vec<Part>, depth: usize) -> Option<()> {
        // Damaged paints can hold each other many times over.
        let format = self.u8(p).filter(|_| depth < 32 && crate::gsub::spend(64))?;
        match format {
            1 => {
                let first = self.u32(p + 2)?;
                for i in first..first + self.u8(p + 1)? as usize {
                    let to = self.layer_list + self.u32(self.layer_list + 4 + 4 * i)?;
                    self.layers(to, m, group, out, depth + 1)?;
                }
            }
            10 => {
                let glyph = self.names.get(self.u16(p + 4)? as usize)?.clone();
                out.push(Part { place: *m, group, ..Part::new(glyph, self.fill(self.child(p, p + 1)?, depth + 1)?) });
            }
            11 => {
                let to = *self.bases.get(&self.u16(p + 1)?)?;
                self.layers(to, m, group, out, depth + 1)?;
            }
            12..=31 => {
                let m = compose(m, &self.matrix(p, format)?);
                self.layers(self.child(p, p + 1)?, &m, group, out, depth + 1)?;
            }
            32 => {
                let (source, mode, under) = (self.child(p, p + 1)?, self.u8(p + 4)?, self.child(p, p + 5)?);
                match mode {
                    3 => {
                        self.layers(under, m, group, out, depth + 1)?;
                        self.layers(source, m, group, out, depth + 1)?;
                    }
                    // Kept where a plain colour is: the usual way to make a group see-through.
                    5 if group == 0 && matches!(self.u8(under)?, 2 | 3) => {
                        let ink = self.ink(under + 1, (self.u8(under)? == 3).then_some(under + 5), 0)?;
                        let full = self.palette.and_then(|p| p.get(ink.entry as usize)).map_or(1.0, |c| c[3] as f32 / 255.0);
                        let (id, from) = (out.iter().map(|p| p.group).max().unwrap_or(0) + 1, out.len());
                        self.layers(source, m, id, out, depth + 1)?;
                        out[from..].iter_mut().for_each(|p| p.opacity = ink.alpha * full);
                    }
                    // A layer blends with all that lies below it in the glyph, so what is below
                    // must be the whole of it. Other uses are kept as they are in the file.
                    other if group == 0 && out.is_empty() => {
                        let blend = BlendMode::from_u8(other)?;
                        let nothing = matches!(self.u8(under)?, 2 | 3) && self.ink(under + 1, (self.u8(under)? == 3).then_some(under + 5), 0)?.alpha == 0.0;
                        if !nothing {
                            self.layers(under, m, 0, out, depth + 1)?;
                        }
                        let mut above = Vec::new();
                        self.layers(source, m, 0, &mut above, depth + 1)?;
                        add_blended(out, above, blend)?;
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// Put `above` on the layers of `out` with a blend mode: one layer, or several that become a
/// group. `None` when they hold groups or blending of their own.
pub(crate) fn add_blended(out: &mut Vec<Part>, mut above: Vec<Part>, blend: BlendMode) -> Option<()> {
    let first = above.first()?.group;
    if above.iter().any(|p| p.group != first || p.blend != BlendMode::SrcOver) {
        return None;
    }
    let id = out.iter().map(|p| p.group).max().unwrap_or(0) + 1;
    let grouped = first != 0 || above.len() > 1;
    for p in &mut above {
        p.blend = blend;
        p.group = if grouped { id } else { 0 };
    }
    out.extend(above);
    Some(())
}

/// The variation store of a `COLR` table.
fn colr_store(d: &[u8]) -> Option<&[u8]> {
    if d.len() < 34 || d[1] == 0 {
        return None;
    }
    let at = u32::from_be_bytes([d[30], d[31], d[32], d[33]]) as usize;
    if at == 0 { None } else { d.get(at..) }
}

/// Where in the design space the paints of a `COLR` table have versions of their own.
pub fn colr_peaks(d: &[u8]) -> Vec<Vec<f32>> {
    colr_store(d).map(crate::gvar_import::region_peaks).unwrap_or_default()
}

/// Give the layers the paints they have at the masters. `None` when one is of another kind there.
pub fn read_masters(layers: &mut BTreeMap<String, Vec<Part>>, d: &[u8], names: &[String], palettes: &[Vec<[u8; 4]>], masters: &[(String, Vec<f32>)]) -> Option<()> {
    if colr_store(d).is_none() {
        return Some(());
    }
    for (m, loc) in masters {
        for (glyph, there) in read_colr_v1(d, names, palettes, loc)? {
            let own = layers.get_mut(&glyph).filter(|l| l.len() == there.len())?;
            for (p, t) in own.iter_mut().zip(there) {
                if !p.same_kind(&t) {
                    return None;
                }
                p.own.insert(m.clone(), t.numbers());
            }
        }
    }
    let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1e-4 * (1.0 + a.abs()));
    for p in layers.values_mut().flatten() {
        let base = p.numbers();
        if p.own.values().all(|v| near(v, &base)) {
            p.own.clear();
        }
    }
    Some(())
}

/// The version 1 glyphs of a `COLR` table at a place in the design space (empty for the default
/// one); `None` when they say more than layers can hold.
pub fn read_colr_v1(d: &[u8], names: &[String], palettes: &[Vec<[u8; 4]>], loc: &[f32]) -> Option<BTreeMap<String, Vec<Part>>> {
    crate::gsub::start_table(d);
    let store = if loc.is_empty() { None } else { VarStore::new(colr_store(d)?, loc) };
    let mut r = Reader { d, names, palette: palettes.first(), layer_list: 0, bases: BTreeMap::new(), store, map: 0 };
    r.map = r.u32(26)?;
    let list = r.u32(14)?;
    r.layer_list = r.u32(18)?;
    if list == 0 {
        return Some(BTreeMap::new());
    }
    for i in 0..r.u32(list)? {
        r.bases.insert(r.u16(list + 4 + 6 * i)?, list + r.u32(list + 6 + 6 * i)?);
    }
    let mut out = BTreeMap::new();
    for (gid, paint) in r.bases.clone() {
        let mut parts = Vec::new();
        r.layers(paint, &IDENTITY, 0, &mut parts, 0)?;
        out.insert(names.get(gid as usize)?.clone(), parts);
    }
    Some(out)
}

/// A piece of the table and where in it 24-bit offsets to other pieces go.
type Piece = (Vec<u8>, Vec<(usize, usize)>);

/// Pieces of the table, each written once. What a piece points to is made before it.
#[derive(Default)]
struct Pieces {
    list: Vec<Piece>,
    known: HashMap<Piece, usize>,
    differ: Differ,
}

/// A layer as it is written: its glyph number and its paint in every master of `model`, the
/// default one apart.
pub(crate) struct Layer<'a> {
    pub glyph: u16,
    pub part: Cow<'a, Part>,
    pub(crate) model: Option<Cow<'a, VariationModel>>,
    pub others: Vec<Part>,
}

impl<'a> Layer<'a> {
    pub fn fixed(glyph: u16, part: &'a Part) -> Self {
        Layer { glyph, part: Cow::Borrowed(part), model: None, others: Vec::new() }
    }

    /// A layer of a variable font. Partial masters count where the paint has numbers for them.
    pub(crate) fn varying(glyph: u16, part: &'a Part, model: &'a VariationModel, partial: &dyn Fn(&str) -> bool) -> Self {
        if part.own.is_empty() {
            return Self::fixed(glyph, part);
        }
        let have: Vec<bool> = model.masters.iter().map(|m| part.own.contains_key(&m.name) || !partial(&m.name)).collect();
        let model = model.only(&have);
        let others = model.masters.iter().map(|m| part.in_master(&m.name)).collect();
        Layer { glyph, part: Cow::Owned(part.in_master(&model.default_master)), model: Some(model), others }
    }

    fn versions(&self) -> impl Iterator<Item = &Part> {
        std::iter::once(&*self.part).chain(&self.others)
    }
}

/// The rows of the variation store: region and difference.
#[derive(Default)]
struct Differ {
    regions: Vec<Vec<(f32, f32, f32)>>,
    rows: Vec<Vec<(usize, i32)>>,
    runs: HashMap<Vec<Vec<(usize, i32)>>, u32>,
}

impl Differ {
    /// The first index of a run of rows, one for each of the numbers `of` gives for a version,
    /// in the units they are stored in. `None` when nothing varies.
    fn run(&mut self, layer: &Layer, of: impl Fn(&Part) -> Vec<f64>) -> Option<u32> {
        let model = layer.model.as_ref()?;
        let base = of(&layer.part);
        let others: Vec<Vec<f64>> = layer.others.iter().map(&of).collect();
        let mut run = Vec::new();
        for (i, b) in base.iter().enumerate() {
            let diffs: Vec<f64> = others.iter().map(|o| o[i].round() - b.round()).collect();
            let row: Vec<(usize, i32)> = model
                .long_deltas(&diffs)
                .into_iter()
                .zip(&model.masters)
                .filter(|(d, _)| *d != 0)
                .map(|(d, m)| {
                    let at = self.regions.iter().position(|r| *r == m.support).unwrap_or_else(|| {
                        self.regions.push(m.support.clone());
                        self.regions.len() - 1
                    });
                    (at, d)
                })
                .collect();
            run.push(row);
        }
        if run.iter().all(Vec::is_empty) {
            return None;
        }
        if let Some(i) = self.runs.get(&run) {
            return Some(*i);
        }
        // An index counts through sets of 65536 rows; a run stays within one.
        while self.rows.len() % 0x10000 + run.len() > 0x10000 {
            self.rows.push(Vec::new());
        }
        let first = self.rows.len() as u32;
        self.rows.extend(run.iter().cloned());
        self.runs.insert(run, first);
        Some(first)
    }

    /// The `ItemVariationStore`, with 32-bit differences where one is large.
    fn encode(&self) -> Vec<u8> {
        let axes = self.regions.first().map_or(0, Vec::len);
        let sets: Vec<&[Vec<(usize, i32)>]> = self.rows.chunks(0x10000).collect();
        let list = 8 + 4 * sets.len();
        let mut out = [1u16.to_be_bytes().to_vec(), (list as u32).to_be_bytes().to_vec(), (sets.len() as u16).to_be_bytes().to_vec()].concat();
        out.resize(list, 0);
        out.extend([(axes as u16).to_be_bytes(), (self.regions.len() as u16).to_be_bytes()].concat());
        for &(lo, peak, hi) in self.regions.iter().flatten() {
            let on = if peak == 0.0 { 0.0 } else { 1.0 };
            [lo * on, peak, hi * on].into_iter().for_each(|v| out.extend(f2dot14(v)));
        }
        for (s, rows) in sets.iter().enumerate() {
            let at = out.len() as u32;
            out[8 + 4 * s..12 + 4 * s].copy_from_slice(&at.to_be_bytes());
            let mut used: Vec<usize> = rows.iter().flatten().map(|d| d.0).collect();
            used.sort();
            used.dedup();
            let long = rows.iter().flatten().any(|d| i16::try_from(d.1).is_err());
            let words = used.len() as u16 | if long { 0x8000 } else { 0 };
            [rows.len() as u16, words, used.len() as u16].into_iter().chain(used.iter().map(|u| *u as u16)).for_each(|v| out.extend(v.to_be_bytes()));
            for row in *rows {
                for u in &used {
                    let d = row.iter().find(|d| d.0 == *u).map_or(0, |d| d.1);
                    if long { out.extend(d.to_be_bytes()) } else { out.extend((d as i16).to_be_bytes()) }
                }
            }
        }
        out
    }
}

impl Pieces {
    fn add(&mut self, bytes: Vec<u8>, links: Vec<(usize, usize)>) -> usize {
        let piece = (bytes, links);
        if let Some(i) = self.known.get(&piece) {
            return *i;
        }
        self.list.push(piece.clone());
        self.known.insert(piece, self.list.len() - 1);
        self.list.len() - 1
    }

    /// Wrap the piece `of` in a transform; `get` takes its matrix out of a paint.
    fn transform(&mut self, layer: &Layer, get: fn(&Part) -> Affine, of: usize) -> usize {
        if layer.versions().all(|p| get(p) == IDENTITY) {
            return of;
        }
        let whole = |v: f32| v.fract() == 0.0 && v.abs() < 32768.0;
        let m = get(&layer.part);
        if layer.versions().map(get).all(|m| m[..4] == IDENTITY[..4]) && whole(m[4]) && whole(m[5]) {
            let var = self.differ.run(layer, |p| get(p)[4..].iter().map(|v| *v as f64).collect());
            return self.add([vec![14 + var.is_some() as u8, 0, 0, 0], i16s(&m[4..]), index(var)].concat(), vec![(1, of)]);
        }
        let fixed = |m: Affine| m.map(|v| v as f64 * 65536.0);
        let var = self.differ.run(layer, |p| fixed(get(p)).to_vec());
        let numbers: Vec<u8> = fixed(m).iter().flat_map(|v| (v.round() as i32).to_be_bytes()).collect();
        let matrix = self.add([numbers, index(var)].concat(), Vec::new());
        self.add(vec![12 + var.is_some() as u8, 0, 0, 0, 0, 0, 0], vec![(1, of), (4, matrix)])
    }

    /// A plain colour, with the opacity `alpha` takes out of a paint.
    fn solid(&mut self, layer: &Layer, entry: u16, alpha: fn(&Part) -> f32) -> usize {
        let var = self.differ.run(layer, |p| vec![alpha(p) as f64 * 16384.0]);
        self.add([vec![2 + var.is_some() as u8], entry.to_be_bytes().to_vec(), f2dot14(alpha(&layer.part)).to_vec(), index(var)].concat(), Vec::new())
    }

    fn fill(&mut self, layer: &Layer) -> usize {
        let g = match &layer.part.fill {
            Fill::Solid(i) => return self.solid(layer, i.entry, |p| p.fill.inks()[0].alpha),
            Fill::Gradient(g) => g,
        };
        let of = |p: &Part, i: usize| p.gradient().and_then(|g| g.stops.get(i)).map_or((0.0, 1.0), |s| (s.0, s.1.alpha));
        // The third point of a line: square to it, and far enough away to keep its direction.
        let mut k = 1.0;
        let third = |from: (f32, f32), to: (f32, f32), k: f32| (from.0 - (to.1 - from.1) * k, from.1 + (to.0 - from.0) * k);
        let far = |p: &Part, k: f32| matches!(p.gradient(), Some(Gradient { shape: Shape::Linear { from, to }, .. }) if third(*from, *to, k).0.abs().max(third(*from, *to, k).1.abs()) > 32000.0);
        while k > 0.01 && layer.versions().any(|p| far(p, k)) {
            k /= 2.0;
        }
        let shape = |p: &Part| -> Vec<f64> {
            let v = match p.gradient().map(|g| g.shape) {
                Some(Shape::Linear { from, to }) => vec![from.0, from.1, to.0, to.1, third(from, to, k).0, third(from, to, k).1],
                Some(Shape::Radial { from, r0, to, r1 }) => vec![from.0, from.1, r0, to.0, to.1, r1],
                Some(Shape::Sweep { center, start, end }) => vec![center.0, center.1, (start / 180.0 - 1.0) * 16384.0, (end / 180.0 - 1.0) * 16384.0],
                None => Vec::new(),
            };
            v.into_iter().map(f64::from).collect()
        };
        // One index for the shape and one for each colour; the paint varies as a whole.
        let var = self.differ.run(layer, shape);
        let stops: Vec<Option<u32>> = (0..g.stops.len()).map(|i| self.differ.run(layer, |p| vec![of(p, i).0 as f64 * 16384.0, of(p, i).1 as f64 * 16384.0])).collect();
        let varies = var.is_some() || stops.iter().any(Option::is_some);
        let always = |v: Option<u32>| if varies { v.unwrap_or(u32::MAX).to_be_bytes().to_vec() } else { Vec::new() };
        let mut line = vec![g.extend as u8];
        line.extend((g.stops.len() as u16).to_be_bytes());
        g.stops.iter().zip(&stops).for_each(|((at, i), v)| line.extend([f2dot14(*at).to_vec(), i.entry.to_be_bytes().to_vec(), f2dot14(i.alpha).to_vec(), always(*v)].concat()));
        let line = self.add(line, Vec::new());
        let radial = matches!(g.shape, Shape::Radial { .. });
        let body = shape(&layer.part).into_iter().enumerate().flat_map(|(i, v)| if radial && i % 3 == 2 { (v.round().clamp(0.0, 65535.0) as u16).to_be_bytes() } else { (v.round().clamp(-32768.0, 32767.0) as i16).to_be_bytes() }).collect::<Vec<u8>>();
        let format = match g.shape {
            Shape::Linear { .. } => 4,
            Shape::Radial { .. } => 6,
            Shape::Sweep { .. } => 8,
        };
        let paint = self.add([vec![format + varies as u8, 0, 0, 0], body, always(var)].concat(), vec![(1, line)]);
        self.transform(layer, |p| p.gradient().map_or(IDENTITY, |g| g.warp), paint)
    }
}

/// The index at the end of a paint that varies.
fn index(var: Option<u32>) -> Vec<u8> {
    var.map(|v| v.to_be_bytes().to_vec()).unwrap_or_default()
}

fn i16s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|v| (v.round().clamp(-32768.0, 32767.0) as i16).to_be_bytes()).collect()
}

fn f2dot14(v: f32) -> [u8; 2] {
    ((v * 16384.0).round().clamp(-32768.0, 32767.0) as i16).to_be_bytes()
}

/// Append the version 1 lists to a `COLR` table whose first 14 bytes are its version 0 header,
/// with 20 more bytes left free after them. `opaque` is a palette entry without transparency.
pub(crate) fn append_colr_v1(mut out: Vec<u8>, glyphs: &[(u16, Vec<Layer>)], opaque: u16) -> Option<Vec<u8>> {
    let mut pieces = Pieces::default();
    // Offsets of the layer list, as pieces, and the paint of every glyph.
    let mut layers: Vec<usize> = Vec::new();
    let mut bases: Vec<(u16, usize)> = Vec::new();
    // One paint for any number of layers: at most 255 fit in a list, so longer ones are nested.
    fn stack(pieces: &mut Pieces, layers: &mut Vec<usize>, mut list: Vec<usize>) -> usize {
        while list.len() > 1 {
            list = list
                .chunks(255)
                .map(|c| {
                    let first = layers.len() as u32;
                    layers.extend_from_slice(c);
                    pieces.add([vec![1, c.len() as u8], first.to_be_bytes().to_vec()].concat(), Vec::new())
                })
                .collect();
        }
        list[0]
    }
    for (gid, parts) in glyphs.iter().filter(|g| !g.1.is_empty()) {
        let mut list = Vec::new();
        for same in parts.chunk_by(|a, b| a.part.group == b.part.group) {
            let own: Vec<usize> = same
                .iter()
                .map(|l| {
                    let fill = pieces.fill(l);
                    let shape = pieces.add([vec![10, 0, 0, 0], l.glyph.to_be_bytes().to_vec()].concat(), vec![(1, fill)]);
                    pieces.transform(l, |p| p.place, shape)
                })
                .collect();
            let first = &same[0];
            let faded = first.part.group != 0 && !first.versions().all(|p| p.opacity == 1.0);
            // What is painted at once: a group, or each layer by itself.
            let mut sources = if first.part.group != 0 && (faded || first.part.blend != BlendMode::SrcOver) { vec![stack(&mut pieces, &mut layers, own)] } else { own };
            if faded {
                let under = pieces.solid(first, opaque, |p| p.opacity);
                sources = vec![pieces.add(vec![32, 0, 0, 0, 5, 0, 0, 0], vec![(1, sources[0]), (5, under)])];
            }
            for (i, source) in sources.into_iter().enumerate() {
                let blend = same[i].part.blend;
                if blend == BlendMode::SrcOver {
                    list.push(source);
                    continue;
                }
                let under = if list.is_empty() { pieces.add([vec![2], opaque.to_be_bytes().to_vec(), vec![0, 0]].concat(), Vec::new()) } else { stack(&mut pieces, &mut layers, std::mem::take(&mut list)) };
                list = vec![pieces.add(vec![32, 0, 0, 0, blend.to_u8(), 0, 0, 0], vec![(1, source), (5, under)])];
            }
        }
        bases.push((*gid, stack(&mut pieces, &mut layers, list)));
    }

    // Glyph list, layer list, then the pieces, last made first, so all offsets go forward.
    let base_list = out.len();
    let layer_list = base_list + 4 + 6 * bases.len();
    let mut at = layer_list + 4 + 4 * layers.len();
    let mut place = vec![0usize; pieces.list.len()];
    for (i, p) in pieces.list.iter().enumerate().rev() {
        place[i] = at;
        at += p.0.len();
    }
    out.extend((bases.len() as u32).to_be_bytes());
    for (g, p) in &bases {
        out.extend(g.to_be_bytes());
        out.extend(((place[*p] - base_list) as u32).to_be_bytes());
    }
    out.extend((layers.len() as u32).to_be_bytes());
    layers.iter().for_each(|p| out.extend(((place[*p] - layer_list) as u32).to_be_bytes()));
    for (i, (bytes, links)) in pieces.list.iter().enumerate().rev() {
        let from = out.len();
        out.extend_from_slice(bytes);
        for (slot, to) in links {
            let offset = place[*to].checked_sub(place[i]).filter(|o| *o < 1 << 24)? as u32;
            out[from + slot..from + slot + 3].copy_from_slice(&offset.to_be_bytes()[1..]);
        }
    }
    out[..2].copy_from_slice(&1u16.to_be_bytes());
    out[14..18].copy_from_slice(&(base_list as u32).to_be_bytes());
    out[18..22].copy_from_slice(&(layer_list as u32).to_be_bytes());
    if !pieces.differ.rows.is_empty() {
        let at = out.len() as u32;
        out[30..34].copy_from_slice(&at.to_be_bytes());
        out.extend(pieces.differ.encode());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(text: &str) -> Part {
        Part::from_words("x", &text.split(' ').collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn paints_keep_their_text_form() {
        for t in [
            "3",
            "text/0.5",
            "linear from=0,0 to=0,700 0@0 1/0.25@0.5 text@1",
            "radial from=10,20 r0=5 to=30,40 r1=300 extend=reflect 0@0 1@1 place=1,0,0,1,40,-5",
            "sweep center=5,6 start=90 end=360 extend=repeat warp=1,0,0,0.5,0,0 0@0.1 1@0.9 group=2/0.4",
        ] {
            assert_eq!(part(t).text(), t);
        }
        let mut color = |w: &str| w.parse().map_err(|_| w.to_string());
        let auto = Fill::from_words(&["linear", "0", "1", "2"], Some((100.0, 0.0, 300.0, 700.0)), &mut color).unwrap();
        assert_eq!(auto.text(), "linear from=200,0 to=200,700 0@0 1@0.5 2@1");
        for bad in [&["conic", "1"][..], &["linear"], &["linear", "0", "size=3"], &["radial", "0", "r0=x"], &[]] {
            assert!(Fill::from_words(bad, None, &mut color).is_err(), "{:?}", bad);
        }
    }

    #[test]
    fn gradients_have_the_right_colour_at_every_point() {
        let color = ColorData { palettes: vec![vec![[0, 0, 0, 255], [255, 255, 255, 255]]], ..Default::default() };
        let grey = |t: &str, x: f32, y: f32| {
            let c = Shader::new(&part(t), &color, 0, [0; 3], &IDENTITY).at(x, y);
            if c[3] == 0.0 { -1.0 } else { (c[0] * 100.0).round() / 100.0 }
        };
        let linear = "linear from=0,0 to=100,0 0 1";
        assert_eq!([-50.0, 25.0, 75.0, 150.0].map(|x| grey(linear, x, 9.0)), [0.0, 0.25, 0.75, 1.0]);
        assert_eq!([125.0, 150.0].map(|x| grey(&format!("{} extend=repeat", linear), x, 0.0)), [0.25, 0.5]);
        assert_eq!([125.0, -25.0].map(|x| grey(&format!("{} extend=reflect", linear), x, 0.0)), [0.75, 0.25]);
        assert_eq!(grey(&format!("{} warp=2,0,0,1,0,0", linear), 100.0, 0.0), 0.5);
        assert_eq!(grey(&format!("{} place=1,0,0,1,50,0", linear), 75.0, 0.0), 0.25);
        assert_eq!([0.0, 50.0, 200.0].map(|x| grey("radial from=0,0 r0=0 to=0,0 r1=100 0 1", x, 0.0)), [0.0, 0.5, 1.0]);
        // Two equal circles side by side: nothing above and below them.
        assert_eq!([(50.0, 0.0), (0.0, 20.0)].map(|p| grey("radial from=0,0 r0=10 to=100,0 r1=10 0 1", p.0, p.1)), [0.6, -1.0]);
        assert_eq!([(5.0, 5.0), (-5.0, 0.0), (0.0, -5.0)].map(|p| grey("sweep center=0,0 0 1", p.0, p.1)), [0.13, 0.5, 0.75]);
        assert_eq!(grey("linear from=0,0 to=0,0 0 1", 5.0, 5.0), -1.0);
    }

    #[test]
    fn version_1_tables_read_back_as_they_were_written() {
        let names: Vec<String> = ["x", "y", "z", "u", "v", "w"].map(String::from).into();
        let mut many = vec![part("0"); 300];
        many[7] = part("sweep center=0,0 start=0 end=360 0@0 1@1");
        let glyphs = [
            (0u16, vec![part("linear from=0,0 to=30,40 extend=repeat 0@0 1/0.5@1 place=0.5,0,0,0.5,3,4"), part("radial from=1,2 r0=3 to=4,5 r1=6 warp=2,0,0,1,0,0 0@0 text@1")]),
            (1, vec![part("0"), part("0 group=1/0.5"), part("1 group=1/0.5"), part("1 group=2/0.25")]),
            (2, many),
            (3, vec![part("0 blend=multiply")]),
            (4, vec![part("0"), part("1"), part("1 blend=screen"), part("0")]),
            (5, vec![part("0"), part("0 group=1/0.5 blend=xor"), part("1 group=1/0.5 blend=xor"), part("1 blend=hue")]),
        ];
        let list: Vec<(u16, Vec<Layer>)> = glyphs.iter().map(|(g, l)| (*g, l.iter().map(|p| Layer::fixed(0, p)).collect())).collect();
        let table = append_colr_v1(vec![0; 34], &list, 0).unwrap();
        let back = read_colr_v1(&table, &names, &[vec![[0, 0, 0, 255]; 2]], &[]).unwrap();
        for (g, want) in &glyphs {
            assert_eq!(&back[&names[*g as usize]], want);
        }
        // The same glyphs in a UFO.
        let color = ColorData { layers: back, ..Default::default() };
        let text = crate::source_colors::ufo_lib(&color, &BTreeMap::new());
        let lib = crate::formats_io::xml_plist(&format!("<plist><dict>{text}</dict></plist>"));
        for g in ["u", "v", "w"] {
            assert_eq!(crate::source_colors::read_ufo_lib(&lib).layers[g], color.layers[g], "{g}");
        }
        assert!(read_colr_v1(&table[..table.len() / 2], &names, &[], &[]).is_none());
    }

    #[test]
    fn blend_modes_mix_as_the_specification_says() {
        let grey = |v: f32| [v; 3];
        let mix = |m: BlendMode, s: f32, b: f32| m.mix(grey(s), 1.0, grey(b), 1.0)[0];
        assert!((mix(BlendMode::Multiply, 0.5, 0.5) - 0.25).abs() < 1e-6);
        assert!((mix(BlendMode::Screen, 0.5, 0.5) - 0.75).abs() < 1e-6);
        assert!((mix(BlendMode::Difference, 0.2, 0.9) - 0.7).abs() < 1e-6);
        assert_eq!(BlendMode::Clear.mix(grey(1.0), 1.0, grey(1.0), 1.0)[3], 0.0);
        assert_eq!(BlendMode::Xor.mix(grey(1.0), 1.0, grey(1.0), 1.0)[3], 0.0);
        // Over nothing every blend mode shows its own colour.
        assert_eq!(BlendMode::Multiply.mix(grey(0.4), 1.0, grey(0.0), 0.0), [0.4, 0.4, 0.4, 1.0]);
        for i in 0..28 {
            let m = BlendMode::from_u8(i).unwrap();
            assert_eq!(BlendMode::from_file_name(m.file_name()), Some(m));
        }
        assert_eq!(BlendMode::HslHue.pdf_name(), Some("Hue"));
        assert_eq!((BlendMode::Multiply.pdf_name(), BlendMode::SrcOver.pdf_name(), BlendMode::Screen.pdf_name()), (Some("Multiply"), None, Some("Screen")));
    }
}
