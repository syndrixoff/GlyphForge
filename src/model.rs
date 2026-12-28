//! Core FontLab 9-compatible typeface data model for **GlyphForge**.
//!
//! Covers masters, variable design axes, **Sigma** non-linear interpolation
//! trajectories, **Bracket Layers** (conditional glyph construction switches),
//! element-type color coding, **Skin** elements, **Genius** G2 curvature nodes,
//! **Paste Special** masks, guides, anchors, hints, color layers, and
//! Undo/Redo + **Repeat Last Command** (`Cmd/Ctrl+R`).

use std::collections::BTreeMap;
use std::sync::Arc;

/// 2D point in font design units (UPM coordinates, Y-up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }

    pub fn dist(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }

    pub fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }

    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s)
    }

    pub fn len(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn norm(self) -> Self {
        let l = self.len();
        if l > 1e-6 {
            Self::new(self.x / l, self.y / l)
        } else {
            Self::new(0.0, 0.0)
        }
    }
}

/// Node geometry type, including FontLab 9's G2 curvature-smooth **Genius** nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Corner,
    Smooth,
    /// FontLab 9 Genius node: maintains G2 curvature-smooth transitions at tangent joins.
    Genius,
    OffCurveCubic,
    OffCurveQuad,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub pt: Pt,
    pub kind: NodeKind,
    pub selected: bool,
    pub name: Option<String>,
}

impl Node {
    pub fn on(x: f32, y: f32, kind: NodeKind) -> Self {
        Self {
            pt: Pt::new(x, y),
            kind,
            selected: false,
            name: None,
        }
    }

    pub fn off_cubic(x: f32, y: f32) -> Self {
        Self::on(x, y, NodeKind::OffCurveCubic)
    }

    pub fn off_quad(x: f32, y: f32) -> Self {
        Self::on(x, y, NodeKind::OffCurveQuad)
    }

    pub fn is_on_curve(&self) -> bool {
        matches!(self.kind, NodeKind::Corner | NodeKind::Smooth | NodeKind::Genius)
    }
}

/// Closed or open vector contour.
#[derive(Debug, Clone, PartialEq)]
pub struct Contour {
    pub nodes: Vec<Node>,
    pub closed: bool,
}

impl Contour {
    pub fn new(nodes: Vec<Node>, closed: bool) -> Self {
        Self { nodes, closed }
    }

    pub fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self::new(
            vec![
                Node::on(x0, y0, NodeKind::Corner),
                Node::on(x0, y1, NodeKind::Corner),
                Node::on(x1, y1, NodeKind::Corner),
                Node::on(x1, y0, NodeKind::Corner),
            ],
            true,
        )
    }

    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut x0 = f32::INFINITY;
        let mut y0 = f32::INFINITY;
        let mut x1 = f32::NEG_INFINITY;
        let mut y1 = f32::NEG_INFINITY;
        for n in &self.nodes {
            x0 = x0.min(n.pt.x);
            y0 = y0.min(n.pt.y);
            x1 = x1.max(n.pt.x);
            y1 = y1.max(n.pt.y);
        }
        Some((x0, y0, x1, y1))
    }
}

/// FontLab 9 Element-Type Color Coding categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementKind {
    Outline,
    Component,
    Reference,
    PowerBrushStroke,
    LiveFilter,
    SkinElement,
}

/// Non-destructive live filters attached to an element (Smart Corners, Ink Traps, Power Brush, Skin).
#[derive(Debug, Clone, PartialEq)]
pub enum LiveFilter {
    SmartCorner {
        radius: f32,
        /// G2 curvature continuity (squircle smoothness 0.0..=1.0).
        g2_continuity: f32,
    },
    InkTrap {
        depth: f32,
        width: f32,
        max_angle_deg: f32,
        smoothing: f32,
    },
    PowerBrush {
        thickness: f32,
        angle_deg: f32,
        contrast: f32,
    },
    Skin {
        source_glyph: String,
        target_node_index: usize,
        adapt_orientation: bool,
    },
    /// Delta, weight, warp, shadow and the other effects of `effects.rs`.
    Effect(crate::effects::Effect),
}

/// One modular drawing element inside a glyph layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub name: String,
    pub kind: ElementKind,
    pub contours: Vec<Contour>,
    pub component_ref: Option<String>,
    pub offset: Pt,
    pub scale: Pt,
    /// Axis values a component takes instead of those of the glyph that holds it.
    pub location: BTreeMap<String, f32>,
    /// Balls the outline is drawn from.
    pub balls: Vec<crate::metaball::Ball>,
    pub filters: Vec<LiveFilter>,
    pub visible: bool,
    pub locked: bool,
    /// A component that stays where it is put instead of following anchors.
    pub free: bool,
}

impl Element {
    /// Shown and not locked: its points can be picked and changed.
    pub fn editable(&self) -> bool {
        self.visible && !self.locked
    }

    pub fn outline(name: impl Into<String>, contours: Vec<Contour>) -> Self {
        Self {
            name: name.into(),
            kind: ElementKind::Outline,
            contours,
            component_ref: None,
            offset: Pt::new(0.0, 0.0),
            scale: Pt::new(1.0, 1.0),
            location: BTreeMap::new(),
            balls: Vec::new(),
            filters: Vec::new(),
            visible: true,
            locked: false,
            free: false,
        }
    }

    pub fn component(name: impl Into<String>, target_glyph: impl Into<String>, offset: Pt) -> Self {
        Self {
            name: name.into(),
            kind: ElementKind::Component,
            contours: Vec::new(),
            component_ref: Some(target_glyph.into()),
            offset,
            scale: Pt::new(1.0, 1.0),
            location: BTreeMap::new(),
            balls: Vec::new(),
            filters: Vec::new(),
            visible: true,
            locked: false,
            free: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub name: String,
    pub pt: Pt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideOrientation {
    Horizontal,
    Vertical,
    Diagonal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Guide {
    pub name: String,
    pub tag: Option<String>,
    pub origin: Pt,
    pub angle_deg: f32,
    pub orientation: GuideOrientation,
    pub is_font_guide: bool,
    pub locked: bool,
    /// The master a font guide belongs to; none for all of them.
    pub master: Option<String>,
    /// The guide as the UFO it came from has it.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    pub is_vertical: bool,
    pub position: f32,
    pub width: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColorLayer {
    pub name: String,
    pub palette_index: usize,
    pub rgba: [u8; 4],
    pub element_indices: Vec<usize>,
}

/// FontLab 9 **Sigma** non-linear interpolation trajectory for a corresponding node.
/// Allows points to move along quadratic or cubic paths between compatible masters
/// without altering source master coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct SigmaTrajectory {
    pub contour_idx: usize,
    pub node_idx: usize,
    /// Relative curve deflection control point 1 in normalized [0..1] axis space (`dx`, `dy` in UPM).
    pub ctrl1_delta: Pt,
    /// Optional second control point for cubic Sigma trajectories.
    pub ctrl2_delta: Option<Pt>,
}

/// FontLab 9 **Bracket Layer**: switches glyph construction at a chosen location in design space.
#[derive(Debug, Clone, PartialEq)]
pub struct BracketLayer {
    pub name: String,
    pub axis_tag: String,
    pub min_value: f32,
    pub max_value: f32,
    /// Ranges on more axes (tag, minimum, maximum) that must hold too.
    pub more: Vec<(String, f32, f32)>,
    pub elements: Vec<Element>,
    pub advance_width: f32,
}

impl BracketLayer {
    /// The range on each axis: axis tag, minimum and maximum.
    pub fn ranges(&self) -> Vec<(String, f32, f32)> {
        std::iter::once((self.axis_tag.clone(), self.min_value, self.max_value)).chain(self.more.iter().cloned()).collect()
    }

    /// Is this place inside every range?
    pub fn covers(&self, at: &BTreeMap<String, f32>) -> bool {
        self.ranges().iter().all(|(tag, lo, hi)| at.get(tag).is_some_and(|v| v >= lo && v <= hi))
    }
}

/// A line of the sketch layer. A line of width 0 only shows a path.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub line: Contour,
    pub width: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GlyphLayer {
    pub master_name: String,
    pub advance_width: f32,
    pub elements: Vec<Element>,
    /// Live filters on the whole glyph, run after those of the elements.
    pub filters: Vec<LiveFilter>,
    pub anchors: Vec<Anchor>,
    pub guides: Vec<Guide>,
    pub hints: Vec<Hint>,
    pub color_layers: Vec<ColorLayer>,
    pub sigma_trajectories: Vec<SigmaTrajectory>,
    pub bracket_layers: Vec<BracketLayer>,
    /// Pencil lines behind the glyph, never exported.
    pub sketch: Vec<Stroke>,
    /// Advance height and top origin in this master, where they differ from the glyph's.
    pub vertical: Option<(f32, f32)>,
}

impl GlyphLayer {
    pub fn new(master_name: impl Into<String>, advance_width: f32, elements: Vec<Element>) -> Self {
        Self {
            master_name: master_name.into(),
            advance_width,
            elements,
            filters: Vec::new(),
            vertical: None,
            anchors: Vec::new(),
            guides: Vec::new(),
            hints: Vec::new(),
            color_layers: Vec::new(),
            sigma_trajectories: Vec::new(),
            bracket_layers: Vec::new(),
            sketch: Vec::new(),
        }
    }

    /// The element that new outlines go into: never a component, whose contours source
    /// files have no place for, nor a ball drawing. One is made when there is none.
    pub fn drawing_element(&mut self) -> usize {
        self.elements.iter().position(|e| e.component_ref.is_none() && e.balls.is_empty() && e.visible && !e.locked).unwrap_or_else(|| {
            self.elements.push(Element::outline("Outline", Vec::new()));
            self.elements.len() - 1
        })
    }

    pub fn all_contours(&self) -> Vec<&Contour> {
        self.elements
            .iter()
            .filter(|e| e.visible)
            .flat_map(|e| e.contours.iter())
            .collect()
    }

    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let mut res: Option<(f32, f32, f32, f32)> = None;
        for c in self.all_contours() {
            if let Some(b) = c.bounds() {
                res = Some(match res {
                    None => b,
                    Some((x0, y0, x1, y1)) => (x0.min(b.0), y0.min(b.1), x1.max(b.2), y1.max(b.3)),
                });
            }
        }
        res
    }

    pub fn lsb(&self) -> f32 {
        self.bounds().map(|b| b.0).unwrap_or(0.0)
    }

    pub fn rsb(&self) -> f32 {
        self.bounds().map(|b| self.advance_width - b.2).unwrap_or(self.advance_width)
    }
}

/// A picture behind a glyph, to draw over. It is never exported.
#[derive(Debug, Clone, PartialEq)]
pub struct Background {
    pub width: usize,
    pub height: usize,
    /// Ink per pixel, 0 (paper) to 255, row by row from the top.
    pub ink: std::sync::Arc<Vec<u8>>,
    pub left: f32,
    pub bottom: f32,
    pub top: f32,
}

/// Named in-font version snapshot of a glyph layer (kept inside the font file).
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotLayer {
    pub name: String,
    pub layer: GlyphLayer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub name: String,
    pub unicode: Option<u32>,
    pub layers: BTreeMap<String, GlyphLayer>,
    pub left_kern_class: Option<String>,
    pub right_kern_class: Option<String>,
    /// Label colour in the Font Map.
    pub mark_color: Option<[u8; 4]>,
    /// Free words about the glyph, to find it by.
    pub tags: Vec<String>,
    pub background: Option<Background>,
    /// Additional code points mapped to this glyph besides `unicode`
    /// (e.g. `space` mapped to U+0020, U+200C and U+200D).
    pub extra_unicodes: Vec<u32>,
    /// TrueType program kept from a font or written by hand; used when the font has
    /// [`FontProject::instructions`].
    pub instructions: Option<Box<crate::tt_code::GlyphCode>>,
    /// TrueType hinting by commands; it takes the place of automatic and written instructions.
    pub tt_commands: crate::tt_commands::Commands,
    /// Advance height and top origin for vertical text, the same in every master. Glyphs
    /// without them take the line height and the ascender.
    pub vertical: Option<(f32, f32)>,
    /// A change offered to the designer, not yet made.
    pub proposal: Option<Box<Proposal>>,
    /// Metrics formulas and the recipe that tie this glyph to others.
    pub links: crate::links::Links,
    /// Axes of this glyph alone, and which of its layers are drawn on them.
    pub smart: crate::smart::Smart,
    /// What the glyph is in source files and at export.
    pub meta: crate::glyph_meta::GlyphMeta,
    /// Named in-font version snapshots of this glyph's layers.
    pub snapshots: Vec<SnapshotLayer>,
}

/// Outlines proposed for a glyph, with those it had when they were proposed.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub note: String,
    pub layers: BTreeMap<String, GlyphLayer>,
    pub from: BTreeMap<String, GlyphLayer>,
}

impl Proposal {
    /// Has the glyph been left as it was since this was proposed?
    pub fn still_fits(&self, now: &BTreeMap<String, GlyphLayer>) -> bool {
        let drawn = |l: &GlyphLayer| {
            let points: Vec<_> = l.elements.iter().flat_map(|e| &e.contours).map(|c| (c.closed, c.nodes.iter().map(|n| (n.pt, n.is_on_curve())).collect::<Vec<_>>())).collect();
            let parts: Vec<_> = l.elements.iter().map(|e| (e.component_ref.clone(), e.offset, e.scale, e.location.clone())).collect();
            (l.advance_width, points, parts)
        };
        now.len() == self.from.len() && now.iter().all(|(m, l)| self.from.get(m).is_some_and(|f| drawn(f) == drawn(l)))
    }
}

impl FontMetrics {
    /// The advance height and top origin of a glyph that has none of its own.
    pub fn usual_vertical(&self) -> (f32, f32) {
        (self.ascender - self.descender, self.ascender)
    }
}

impl FontProject {
    /// Ascender, descender and line gap of vertical text, from what a source gives of them.
    pub fn vhea_from(upm: f32, given: [Option<f32>; 3]) -> Option<(f32, f32, f32)> {
        let half = (upm / 2.0).round();
        let [up, down, gap] = given;
        given.iter().any(|v| v.is_some()).then(|| (up.unwrap_or(half), down.unwrap_or(-half), gap.unwrap_or(0.0)))
    }

    /// Does the font, or any glyph, say how it stands in vertical text?
    pub fn has_vertical(&self) -> bool {
        self.vhea.is_some() || self.glyphs.values().any(|g| g.vertical.is_some() || g.layers.values().any(|l| l.vertical.is_some()))
    }

    /// Advance height and top origin of a glyph in a master.
    pub fn vertical_of(&self, g: &Glyph, master: &str) -> (f32, f32) {
        let own = g.layers.get(master).and_then(|l| l.vertical).or(g.vertical);
        own.unwrap_or_else(|| self.masters.iter().find(|m| m.name == master).or_else(|| self.masters.first()).map_or((1000.0, 800.0), |m| m.metrics.usual_vertical()))
    }
}

impl Glyph {
    /// After an import that gave every layer what its source said: keep the default master's
    /// values on the glyph and only the differences on the layers.
    pub fn settle_vertical(&mut self, masters: &[MasterDef], home: &str) {
        if self.layers.values().all(|l| l.vertical.is_none()) {
            return;
        }
        self.vertical = self.layers.get(home).and_then(|l| l.vertical);
        for m in masters {
            if let Some(l) = self.layers.get_mut(&m.name) {
                let own = l.vertical.unwrap_or_else(|| m.metrics.usual_vertical());
                l.vertical = (own != self.vertical.unwrap_or_else(|| m.metrics.usual_vertical())).then_some(own);
            }
        }
    }

    pub fn new(name: impl Into<String>, unicode: Option<u32>) -> Self {
        Self {
            name: name.into(),
            unicode,
            layers: BTreeMap::new(),
            left_kern_class: None,
            right_kern_class: None,
            mark_color: None,
            tags: Vec::new(),
            background: None,
            extra_unicodes: Vec::new(),
            instructions: None,
            tt_commands: Default::default(),
            vertical: None,
            proposal: None,
            links: Default::default(),
            smart: Default::default(),
            meta: Default::default(),
            snapshots: Vec::new(),
        }
    }

    /// Every code point mapped to this glyph: the primary `unicode` first, then the extras.
    pub fn all_unicodes(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self.unicode.into_iter().collect();
        for &u in &self.extra_unicodes {
            if !out.contains(&u) {
                out.push(u);
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesignAxis {
    pub tag: String,
    pub name: String,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FontMetrics {
    pub upm: f32,
    pub ascender: f32,
    pub descender: f32,
    pub cap_height: f32,
    pub x_height: f32,
    pub italic_angle: f32,
    pub typo_ascender: f32,
    pub typo_descender: f32,
    /// OS/2 `sTypoLineGap`.
    pub typo_line_gap: f32,
    /// `hhea` ascender / descender / lineGap. `None` falls back to the typo values.
    pub hhea_ascender: Option<f32>,
    pub hhea_descender: Option<f32>,
    pub hhea_line_gap: Option<f32>,
    /// OS/2 `usWinAscent` / `usWinDescent` (both positive). `None` falls back to the typo values.
    pub win_ascent: Option<f32>,
    pub win_descent: Option<f32>,
}

impl FontMetrics {
    /// Usual metrics for an em size. Lines are 1.2 em apart, with room for accents on capitals.
    pub fn for_upm(upm: f32) -> Self {
        let at = |v: f32| (v * upm).round();
        Self {
            upm,
            ascender: at(0.8),
            descender: at(-0.2),
            cap_height: at(0.7),
            x_height: at(0.5),
            typo_ascender: at(0.95),
            typo_descender: at(-0.25),
            ..Self::default()
        }
    }

    /// `(ascender, descender, lineGap)` written to the `hhea` table.
    pub fn hhea_values(&self) -> (f32, f32, f32) {
        (
            self.hhea_ascender.unwrap_or(self.typo_ascender),
            self.hhea_descender.unwrap_or(self.typo_descender),
            self.hhea_line_gap.unwrap_or(self.typo_line_gap),
        )
    }

    /// `(usWinAscent, usWinDescent)` written to the `OS/2` table.
    pub fn win_values(&self) -> (f32, f32) {
        (
            self.win_ascent.unwrap_or(self.typo_ascender.max(0.0)),
            self.win_descent.unwrap_or(self.typo_descender.abs()),
        )
    }
}

impl Default for FontMetrics {
    fn default() -> Self {
        // Usual metrics at UPM 2048.
        Self {
            upm: 2048.0,
            ascender: 1526.0,
            descender: -420.0,
            cap_height: 1475.0,
            x_height: 1102.0,
            italic_angle: 0.0,
            typo_ascender: 1980.0,
            typo_descender: -860.0,
            typo_line_gap: 0.0,
            hhea_ascender: None,
            hhea_descender: None,
            hhea_line_gap: None,
            win_ascent: None,
            win_descent: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MasterDef {
    pub name: String,
    pub location: BTreeMap<String, f32>,
    pub metrics: FontMetrics,
    /// Here for a few glyphs only: metrics, kerning and hinting come from the other masters.
    pub partial: bool,
}

/// FontLab 9 **Paste Special** selective copy-paste mask across masters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasteSpecialMask {
    pub contours: bool,
    pub appearance: bool,
    pub metrics: bool,
    pub anchors: bool,
    pub guides: bool,
    pub hints: bool,
}

impl PasteSpecialMask {
    pub const ALL: Self = Self {
        contours: true,
        appearance: true,
        metrics: true,
        anchors: true,
        guides: true,
        hints: true,
    };

    pub const METRICS_AND_ANCHORS: Self = Self {
        contours: false,
        appearance: false,
        metrics: true,
        anchors: true,
        guides: false,
        hints: false,
    };
}

/// Repeatable command record for FontLab 9 `Edit > Repeat` (`Cmd/Ctrl+R`).
#[derive(Debug, Clone, PartialEq)]
pub enum RepeatableCommand {
    StemDelta { delta: f32, edit_across_glyphs: bool },
    ApplySmartCorner { radius: f32, g2: f32 },
    ApplyInkTrap { depth: f32, width: f32 },
    Oblique { angle_deg: f32, width_comp: f32 },
    AutoSpace,
    CenterInMetrics,
}

/// A state in the undo history. Glyphs that did not change are shared between the states.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Everything but the glyphs.
    rest: Arc<FontProject>,
    /// By name, in order.
    glyphs: Vec<Arc<(String, Glyph)>>,
    /// Nodes that this state holds alone.
    copied: usize,
}

impl Snapshot {
    /// Tells this state from the others that are alive.
    pub fn id(&self) -> usize {
        self.glyphs.as_ptr() as usize
    }
}

/// Complete typeface project in **GlyphForge**.
#[derive(Debug, Clone, PartialEq)]
pub struct FontProject {
    pub family_name: String,
    pub designer: String,
    pub version: String,
    /// Copyright, licence, vendor and the like.
    pub info: crate::font_info::FontInfo,
    pub axes: Vec<DesignAxis>,
    pub masters: Vec<MasterDef>,
    pub glyphs: BTreeMap<String, Glyph>,
    pub font_guides: Vec<Guide>,
    pub kerning_pairs: BTreeMap<(String, String), i32>,
    /// Pairs whose value differs in another master: master -> pair -> value.
    pub master_kerning: BTreeMap<String, BTreeMap<(String, String), i32>>,
    pub kerning_classes: BTreeMap<String, Vec<String>>,
    pub opentype_fea: String,
    /// Non-linear axis maps (`avar`): axis tag -> `(from, to)` pairs in normalized coordinates.
    pub axis_maps: BTreeMap<String, Vec<(f32, f32)>>,
    /// Axes that move each other (`avar` version 2) of an imported font.
    pub avar2: Option<crate::gvar_import::Avar2>,
    /// Named instances of a variable font: name and axis values.
    pub instances: Vec<(String, BTreeMap<String, f32>)>,
    /// `STAT` of an imported font. Without it the table is made from the named instances.
    pub stat: Option<crate::stat::Stat>,
    /// Glyph order of the imported font; glyphs not listed follow by name.
    pub glyph_order: Vec<String>,
    /// Underline `(position, thickness)` when the source font gave one.
    pub underline: Option<(f32, f32)>,
    /// Ascender, descender and line gap of vertical text (`vhea`); without them, half the em to
    /// either side of the middle and no gap.
    pub vhea: Option<(f32, f32, f32)>,
    /// Alignment zones and standard stems set by hand: master -> settings.
    pub hinting: BTreeMap<String, crate::hints::HintSettings>,
    /// Font-wide TrueType instructions; without them the font is hinted automatically.
    pub instructions: Option<crate::tt_code::FontCode>,
    /// Colour font data: palettes, layers and tables kept as they are.
    pub color: crate::color_fonts::ColorData,
    /// Named searches of the Font Map.
    pub filters: Vec<crate::filters::SavedFilter>,
    /// Named sets of exports.
    pub profiles: Vec<crate::export::Profile>,
    /// Structured substitutions and glyph classes read from an imported font.
    pub layout: crate::gsub::LayoutModel,
    /// Glyph files that were read from a package; not saved.
    pub read_files: Vec<std::path::PathBuf>,
    /// What could not be read or kept from the opened file, for the message after opening. Not saved.
    pub notes: Vec<String>,
    pub last_command: Option<RepeatableCommand>,
    /// Earlier and undone states; their own stacks are empty.
    pub undo_stack: Vec<Snapshot>,
    pub redo_stack: Vec<Snapshot>,
}

/// A pair as text layout finds it: the pair itself, then through the classes of its two sides.
pub(crate) fn pair_through_classes(pair: &(String, String), classes: &BTreeMap<String, Vec<String>>, get: impl Fn(&(String, String)) -> Option<i32>) -> i32 {
    if let Some(v) = get(pair) {
        return v;
    }
    let (left, right) = (classes.get(&pair.0).map_or(&[][..], |c| c), classes.get(&pair.1).map_or(&[][..], |c| c));
    let glyph_first = right.iter().map(|r| (&pair.0, r));
    let class_first = left.iter().flat_map(|l| std::iter::once(&pair.1).chain(right).map(move |r| (l, r)));
    glyph_first.chain(class_first).find_map(|(l, r)| get(&(l.clone(), r.clone()))).unwrap_or(0)
}

/// An empty font for a design from nothing: one master, `Regular`, 1000 units per em, and an empty
/// glyph for each name (code points come from the names where the glyph database knows them).
pub fn new_blank_font(family: &str, names: &[String]) -> FontProject {
    let mut p = FontProject::new(family);
    p.axes.clear();
    p.axis_maps.clear();
    // Nobody is named and no guide set yet; those of `new` belong to the example font.
    p.designer.clear();
    p.font_guides.clear();
    let metrics = FontMetrics::for_upm(1000.0);
    let mut location = BTreeMap::new();
    location.clear();
    p.masters = vec![MasterDef { name: "Regular".into(), location, metrics, partial: false }];
    for name in names {
        let mut g = Glyph::new(name.clone(), crate::glyph_db::unicode_for_name(name).or_else(|| crate::glyph_db::latin_extra(name)));
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 500.0, Vec::new()));
        p.glyph_order.push(name.clone());
        p.glyphs.insert(name.clone(), g);
    }
    p
}

impl FontProject {
    pub fn new(family_name: impl Into<String>) -> Self {
        let mut loc_thin = BTreeMap::new();
        loc_thin.insert("wght".into(), 100.0);
        let mut loc_reg = BTreeMap::new();
        loc_reg.insert("wght".into(), 400.0);
        let mut loc_blk = BTreeMap::new();
        loc_blk.insert("wght".into(), 900.0);

        Self {
            family_name: family_name.into(),
            designer: String::new(),
            version: "1.000".into(),
            info: Default::default(),
            axes: vec![
                DesignAxis {
                    tag: "wght".into(),
                    name: "Weight".into(),
                    min: 100.0,
                    default: 400.0,
                    max: 900.0,
                },
                DesignAxis {
                    tag: "wdth".into(),
                    name: "Width".into(),
                    min: 75.0,
                    default: 100.0,
                    max: 125.0,
                },
            ],
            masters: vec![
                MasterDef { name: "Thin".into(), location: loc_thin, metrics: FontMetrics::default(), partial: false },
                MasterDef { name: "Regular".into(), location: loc_reg, metrics: FontMetrics::default(), partial: false },
                MasterDef { name: "Black".into(), location: loc_blk, metrics: FontMetrics::default(), partial: false },
            ],
            glyphs: BTreeMap::new(),
            font_guides: vec![
                Guide {
                    name: "Cap Height".into(),
                    tag: Some("metrics".into()),
                    origin: Pt::new(0.0, 1475.0),
                    angle_deg: 0.0,
                    orientation: GuideOrientation::Horizontal,
                    is_font_guide: true,
                    locked: true,
                    master: None,
                    source: String::new(),
                },
                Guide {
                    name: "x-Height".into(),
                    tag: Some("metrics".into()),
                    origin: Pt::new(0.0, 1102.0),
                    angle_deg: 0.0,
                    orientation: GuideOrientation::Horizontal,
                    is_font_guide: true,
                    locked: true,
                    master: None,
                    source: String::new(),
                },
            ],
            kerning_pairs: BTreeMap::new(),
            master_kerning: BTreeMap::new(),
            kerning_classes: BTreeMap::new(),
            opentype_fea: String::new(),
            last_command: None,
            read_files: Vec::new(),
            undo_stack: Vec::new(),
            layout: Default::default(),
            notes: Vec::new(),
            axis_maps: BTreeMap::new(),
            avar2: None,
            instances: Vec::new(),
            stat: None,
            glyph_order: Vec::new(),
            underline: None,
            vhea: None,
            hinting: BTreeMap::new(),
            instructions: None,
            color: Default::default(),
            filters: Vec::new(),
            profiles: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Name of the default master: the one sitting at every axis default, else `Regular`,
    /// else the first master.
    /// Glyphs in export order: the stored glyph order first, the rest by name
    /// (`space` leads when no order is stored).
    pub fn ordered_glyphs(&self) -> Vec<(&String, &Glyph)> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out: Vec<(&String, &Glyph)> = Vec::with_capacity(self.glyphs.len());
        let lead = if self.glyph_order.is_empty() { vec!["space".to_string()] } else { Vec::new() };
        for n in lead.iter().chain(self.glyph_order.iter()) {
            if let Some((k, g)) = self.glyphs.get_key_value(n) {
                if seen.insert(k.as_str()) {
                    out.push((k, g));
                }
            }
        }
        out.extend(self.glyphs.iter().filter(|(k, _)| !seen.contains(k.as_str())));
        out
    }

    /// Kerning of a pair in one master; masters without a value of their own follow the default.
    pub fn kern_value(&self, master: &str, pair: &(String, String)) -> i32 {
        if self.masters.iter().any(|m| m.partial && m.name == master) {
            return crate::instances::kern_between(self, master, pair);
        }
        let own = self.master_kerning.get(master).and_then(|m| m.get(pair));
        own.or_else(|| self.kerning_pairs.get(pair)).copied().unwrap_or(0)
    }

    /// A partial master with kerning of its own becomes a full one.
    pub fn set_kern(&mut self, master: &str, pair: (String, String), value: i32) {
        crate::instances::make_full(self, master);
        let is_default = master == self.default_master_name() || !self.masters.iter().any(|m| m.name == master);
        if is_default {
            // A new exception to a group: masters with their own group value keep it.
            if !self.master_kerning.is_empty() && !self.kerning_pairs.contains_key(&pair) {
                let classes = self.classes_of();
                self.start_pair(&pair, &classes);
            }
            self.kerning_pairs.insert(pair, value);
        } else {
            if !self.kerning_pairs.contains_key(&pair) {
                let classes = self.classes_of();
                self.start_pair(&pair, &classes);
            }
            self.master_kerning.entry(master.to_string()).or_default().insert(pair, value);
        }
    }

    /// The kerning classes of each glyph.
    pub(crate) fn classes_of(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (k, members) in &self.kerning_classes {
            members.iter().for_each(|m| out.entry(m.clone()).or_default().push(format!("@{}", k)));
        }
        out
    }

    /// Add a pair that only some masters set: the others go on with the value of its classes.
    fn start_pair(&mut self, pair: &(String, String), classes: &BTreeMap<String, Vec<String>>) {
        if self.kerning_pairs.contains_key(pair) {
            return;
        }
        let base = pair_through_classes(pair, classes, |p| self.kerning_pairs.get(p).copied());
        for own in self.master_kerning.values_mut() {
            let v = pair_through_classes(pair, classes, |p| own.get(p).or_else(|| self.kerning_pairs.get(p)).copied());
            if v != base {
                own.entry(pair.clone()).or_insert(v);
            }
        }
        self.kerning_pairs.insert(pair.clone(), base);
    }

    /// Keep the kerning of another master: only the pairs that differ from the default.
    pub fn add_master_kerning(&mut self, master: &str, pairs: &BTreeMap<(String, String), i32>) {
        let classes = self.classes_of();
        pairs.keys().for_each(|k| self.start_pair(k, &classes));
        let own: BTreeMap<_, _> = self
            .kerning_pairs
            .iter()
            .map(|(k, base)| (k, *base, pair_through_classes(k, &classes, |p| pairs.get(p).copied())))
            .filter(|(_, base, v)| base != v)
            .map(|(k, _, v)| (k.clone(), v))
            .collect();
        if !own.is_empty() {
            self.master_kerning.insert(master.to_string(), own);
        }
    }

    pub fn remove_kern(&mut self, pair: &(String, String)) {
        self.kerning_pairs.remove(pair);
        self.master_kerning.values_mut().for_each(|m| {
            m.remove(pair);
        });
    }

    pub fn default_master_name(&self) -> String {
        let at_default = |m: &&MasterDef| {
            !self.axes.is_empty()
                && self.axes.iter().all(|a| {
                    (m.location.get(&a.tag).copied().unwrap_or(a.default) - a.default).abs() < 0.01
                })
        };
        self.masters
            .iter()
            .find(at_default)
            .or_else(|| self.masters.iter().find(|m| m.name == "Regular"))
            .or_else(|| self.masters.first())
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "Regular".to_string())
    }

    /// Replace the fabricated default masters/axes with one real master (used by importers).
    pub fn set_single_master(&mut self, name: &str, weight: f32, metrics: FontMetrics) {
        let mut location = BTreeMap::new();
        location.insert("wght".to_string(), weight);
        self.axes.clear();
        self.masters = vec![MasterDef { name: name.to_string(), location, metrics, partial: false }];
    }

    /// Members of a kerning class named as in a pair (`@L_A`); class keys carry no `@`.
    pub fn kerning_class(&self, key: &str) -> Option<&Vec<String>> {
        self.kerning_classes.get(key.strip_prefix('@')?).or_else(|| self.kerning_classes.get(key))
    }

    /// The present state. Glyphs that are the same in `like` are shared with it, not copied.
    fn snapshot(&mut self, like: Option<&Snapshot>) -> Snapshot {
        let glyphs = std::mem::take(&mut self.glyphs);
        let (undo, redo) = (std::mem::take(&mut self.undo_stack), std::mem::take(&mut self.redo_stack));
        let rest = like.filter(|s| *s.rest == *self).map_or_else(|| Arc::new(self.clone()), |s| s.rest.clone());
        (self.undo_stack, self.redo_stack) = (undo, redo);
        let mut copied = 0;
        let mut old = like.map_or(&[][..], |s| &s.glyphs).iter().peekable();
        let shared = glyphs
            .iter()
            .map(|(name, g)| {
                while old.next_if(|o| o.0 < *name).is_some() {}
                if let Some(o) = old.next_if(|o| o.0 == *name && o.1 == *g) {
                    return o.clone();
                }
                copied += 1 + g.layers.values().flat_map(|l| &l.elements).flat_map(|e| &e.contours).map(|c| c.nodes.len()).sum::<usize>();
                Arc::new((name.clone(), g.clone()))
            })
            .collect();
        self.glyphs = glyphs;
        Snapshot { rest, glyphs: shared, copied }
    }

    /// Go to a stored state; the present one is returned for the other stack.
    fn swap_state(&mut self, state: Snapshot) -> Snapshot {
        let now = self.snapshot(Some(&state));
        let mut glyphs = std::mem::take(&mut self.glyphs);
        let kept: std::collections::HashSet<*const (String, Glyph)> = now.glyphs.iter().map(Arc::as_ptr).collect();
        let glyphs = state
            .glyphs
            .iter()
            .map(|g| {
                let same = if kept.contains(&Arc::as_ptr(g)) { glyphs.remove(&g.0) } else { None };
                (g.0.clone(), same.unwrap_or_else(|| g.1.clone()))
            })
            .collect();
        let (undo_stack, redo_stack) = (std::mem::take(&mut self.undo_stack), std::mem::take(&mut self.redo_stack));
        if !Arc::ptr_eq(&state.rest, &now.rest) {
            *self = (*state.rest).clone();
        }
        (self.glyphs, self.undo_stack, self.redo_stack) = (glyphs, undo_stack, redo_stack);
        now
    }

    /// Remember the whole project: outlines, kerning, features and font info.
    /// The glyph with a waiting proposal after or before `from`, in the order of glyph names and
    /// around the end, with its place from 1 and how many wait.
    pub fn step_proposal(&self, from: &str, forward: bool) -> Option<(&str, usize, usize)> {
        let all: Vec<&str> = self.glyphs.iter().filter(|(_, g)| g.proposal.is_some()).map(|(n, _)| n.as_str()).collect();
        let at = if forward { all.iter().position(|n| *n > from).unwrap_or(0) } else { all.iter().rposition(|n| *n < from).unwrap_or(all.len().saturating_sub(1)) };
        all.get(at).map(|n| (*n, at + 1, all.len()))
    }

    pub fn push_undo(&mut self) {
        self.redo_stack.clear();
        let last = self.undo_stack.last().cloned();
        let state = self.snapshot(last.as_ref());
        self.undo_stack.push(state);
        // Edits of the whole font take the most room; the history stays within a few hundred MB.
        let mut room = 6_000_000usize;
        let keep = self.undo_stack.iter().rev().take(500).take_while(|s| {
            let fits = room > 0;
            room = room.saturating_sub(s.copied);
            fits
        });
        let keep = keep.count().max(8);
        self.undo_stack.drain(..self.undo_stack.len().saturating_sub(keep));
    }

    pub fn undo(&mut self) -> bool {
        let Some(state) = self.undo_stack.pop() else { return false };
        let now = self.swap_state(state);
        self.redo_stack.push(now);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(state) = self.redo_stack.pop() else { return false };
        let now = self.swap_state(state);
        self.undo_stack.push(now);
        true
    }

    /// FontLab 9 **Paste Special**: selectively copy properties from `src_master` to `dst_master`.
    pub fn paste_special(
        &mut self,
        glyph_name: &str,
        src_master: &str,
        dst_master: &str,
        mask: PasteSpecialMask,
    ) -> bool {
        let Some(src_layer) = self
            .glyphs
            .get(glyph_name)
            .and_then(|g| g.layers.get(src_master))
            .cloned()
        else {
            return false;
        };
        self.push_undo();
        if let Some(dst_layer) = self
            .glyphs
            .get_mut(glyph_name)
            .and_then(|g| g.layers.get_mut(dst_master))
        {
            if mask.contours {
                dst_layer.elements = src_layer.elements.clone();
            }
            if mask.appearance {
                dst_layer.color_layers = src_layer.color_layers.clone();
            }
            if mask.metrics {
                dst_layer.advance_width = src_layer.advance_width;
            }
            if mask.anchors {
                dst_layer.anchors = src_layer.anchors.clone();
            }
            if mask.guides {
                dst_layer.guides = src_layer.guides.clone();
            }
            if mask.hints {
                dst_layer.hints = src_layer.hints.clone();
            }
            true
        } else {
            false
        }
    }

    /// FontLab 9 **Remove Guides** filtered by orientation and optional tag.
    pub fn remove_guides(
        &mut self,
        orientation: Option<GuideOrientation>,
        tag_filter: Option<&str>,
    ) -> usize {
        let before = self.font_guides.len();
        self.font_guides.retain(|g| {
            if g.locked {
                return true;
            }
            let orient_match = orientation.map(|o| g.orientation == o).unwrap_or(true);
            let tag_match = tag_filter
                .map(|t| g.tag.as_deref() == Some(t))
                .unwrap_or(true);
            !(orient_match && tag_match)
        });
        before - self.font_guides.len()
    }
}
