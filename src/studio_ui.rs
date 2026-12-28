//! **GlyphForge** Studio UI — Built natively in Rust with the **Min SDK**.
//!
//! Tagline: *Craft type. Shape identity.*
//!
//! Professional dual-theme (**Pro Dark Graphite** + **Pro Light Paper Studio**)
//! type-design workspace inspired by FontLab 9 & Apple Pro Apps:
//! - Unified segmented workspace switcher in the title bar (`Glyph Studio`,
//!   `Variations & Sigma`, `Superkerning`, `Notepad Specimen`) + 1-click
//!   **Light / Dark** theme toggle (`Ctrl+T`, with GPU circular ripple in `min-host`).
//! - Grouped bar of 22 tools over the canvas (Select/Sculpt, Draw/Shape, Metrics/Attach, Filters/Trace, Hints/Colour/Sketch)
//!   with crisp 3px cobalt active indicators.
//! - Calm canvas HUDs: top-left segmented glyph switcher (`A | O | $`) + zoom badge,
//!   bottom-left Measurements Widget, bottom-right view toggles (`Quick Preview`,
//!   `Snap`, `Rainbow`, `Elem Color`).
//! - Right inspector dock: clickable Layers & Masters with compatibility dots,
//!   clickable Live Actions (Stem Batch, Smart Corners G2, Ink Traps, Oblique),
//!   and clean non-clipping Font Audit / Contour Doctor.

use min_engine::input::InputAction;
use std::collections::BTreeMap;

use min_engine::scene::{
    Color, ElementId, Primitive, Rect, Scene, TextAlign, Transition, TransitionKind, VerticalAlign,
    WidgetTag,
};

use crate::icons::{draw_icon, draw_icon_rot, Icon};

mod color_tool;
mod glass;
pub mod sketch_tool;
mod hint_tool;
pub mod history_view;
pub mod docs_view;
pub mod onboarding;
pub mod shell;
pub mod compare_view;
mod edit_tools;
pub mod select_ui;
pub mod path_ui;
pub mod parts_view;
pub mod info_form;
pub mod guide_view;
pub mod line_view;
pub mod file_guard;
pub mod curve_aids;
pub mod live_card;
pub mod mesh_view;
pub mod smart_card;
pub mod shapes_view;
pub mod suggest_view;
pub mod grid_view;
mod filter_bar;
pub mod checks_view;
pub mod encoding_view;
pub mod export_ui;
mod kern_groups_view;
mod kern_view;
mod keys_ui;
pub mod instruct_tool;
pub mod tt_hint_tool;
pub mod steps_view;

use crate::codemode::{self, CodeModeReport};
use crate::font_map::{filter_counts, query_font_map, FontMapFilter};
use crate::geometry::{
    apply_ink_traps, apply_oblique, apply_smart_corners, apply_stem_delta, audit_glyph_layer,
    cleaner_erase_rect, compute_thickness_rainbow, detect_stems, expand_power_brush,
    flatten_contour, trowel_simplify, AuditSeverity,
};
use crate::kerning::{
    adjust_kerning_group, suggest_kerning_pair, SpacingAlgorithm, SuperkerningView,
};
use crate::model::{
    GuideOrientation,
    Anchor, Contour, Element, ElementKind, FontProject, GlyphLayer, Node, NodeKind, PasteSpecialMask, Pt,
    RepeatableCommand,
};
use crate::opentype::seed_demo_project;
use crate::theme::{StudioTheme, ThemeMode};
use crate::variations::{
    check_master_compatibility, MasterMatchStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTab {
    GlyphStudio,
    VariationsSigma,
    Superkerning,
    NotepadSpecimen,
    CodeMode,
    FontMap,
    Features,
    Actions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTool {
    Contour,
    PenPreview,
    StemTool,
    Sigma,
    Rapid,
    PowerBrush,
    Trowel,
    Cleaner,
    Metrics,
    Kerning,
    Attach,
    Knife,
    SmartCorner,
    InkTrap,
    QuickMeasure,
    Autotrace,
    Hints,
    Colour,
    Sketch,
    Rectangle,
    Ellipse,
    Instructions,
}

impl ActiveTool {
    pub const ALL: [ActiveTool; 22] = [
        ActiveTool::Contour,
        ActiveTool::PenPreview,
        ActiveTool::StemTool,
        ActiveTool::Sigma,
        ActiveTool::Rapid,
        ActiveTool::PowerBrush,
        ActiveTool::Trowel,
        ActiveTool::Cleaner,
        ActiveTool::Metrics,
        ActiveTool::Kerning,
        ActiveTool::Attach,
        ActiveTool::Knife,
        ActiveTool::SmartCorner,
        ActiveTool::InkTrap,
        ActiveTool::QuickMeasure,
        ActiveTool::Autotrace,
        ActiveTool::Hints,
        ActiveTool::Colour,
        ActiveTool::Sketch,
        ActiveTool::Rectangle,
        ActiveTool::Ellipse,
        ActiveTool::Instructions,
    ];

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Contour => "CTR",
            Self::PenPreview => "PEN",
            Self::StemTool => "STM",
            Self::Sigma => "SIG",
            Self::Rapid => "RPD",
            Self::PowerBrush => "BRS",
            Self::Trowel => "TRW",
            Self::Cleaner => "CLN",
            Self::Metrics => "MTR",
            Self::Kerning => "KRN",
            Self::Attach => "ATC",
            Self::Knife => "KNF",
            Self::SmartCorner => "CRN",
            Self::InkTrap => "TRP",
            Self::QuickMeasure => "MSR",
            Self::Autotrace => "TRC",
            Self::Hints => "HNT",
            Self::Colour => "CLR",
            Self::Sketch => "SKT",
            Self::Rectangle => "RCT",
            Self::Ellipse => "ELP",
            Self::Instructions => "TTI",
        }
    }

    pub fn full_name(self) -> &'static str {
        match self {
            Self::Contour => "Contour",
            Self::PenPreview => "Pen (Next-Seg)",
            Self::StemTool => "Stem Tool",
            Self::Sigma => "Sigma Curve",
            Self::Rapid => "Rapid",
            Self::PowerBrush => "Power Brush",
            Self::Trowel => "Trowel",
            Self::Cleaner => "Cleaner",
            Self::Metrics => "Metrics",
            Self::Kerning => "Kerning",
            Self::Attach => "Attach",
            Self::Knife => "Knife",
            Self::SmartCorner => "Smart Corner G2",
            Self::InkTrap => "Ink Trap",
            Self::QuickMeasure => "Quick Measure",
            Self::Autotrace => "Autotrace",
            Self::Hints => "Hints",
            Self::Colour => "Colour layers",
            Self::Sketch => "Sketch",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Instructions => "Instructions",
        }
    }

    /// Concise designer-friendly description shown in hover tooltips.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Contour => "Select, drag, and edit Bézier nodes",
            Self::PenPreview => "Draw curves with live next-segment preview",
            Self::StemTool => "Adjust optical stem thickness directly",
            Self::Sigma => "Sculpt smooth superellipse / sigma curves",
            Self::Rapid => "Place fast curve & corner points in sequence",
            Self::PowerBrush => "Draw calligraphic strokes with live nib angle",
            Self::Trowel => "Push and sculpt contour curves organically",
            Self::Cleaner => "Remove redundant points & fix extrema",
            Self::Metrics => "Edit left/right sidebearings and advance width",
            Self::Kerning => "Adjust spacing between adjacent glyph pairs",
            Self::Attach => "Place and edit OpenType mark-attachment anchors",
            Self::Knife => "Slice contours cleanly along a cut line",
            Self::SmartCorner => "Apply smooth G2-continuous corner rounding",
            Self::InkTrap => "Carve optical ink traps at acute stroke joins",
            Self::QuickMeasure => "Measure stem widths and distances on canvas",
            Self::Autotrace => "Trace bitmap background images into contours",
            Self::Hints => "Add PostScript stem hints for crisp rendering",
            Self::Colour => "Edit multi-layer COLR/CPAL color glyphs",
            Self::Sketch => "Sketch freehand reference strokes behind outlines",
            Self::Rectangle => "Draw geometric rectangles and stems",
            Self::Ellipse => "Draw circles, bowls, and elliptical counters",
            Self::Instructions => "Edit TrueType bytecode hinting instructions",
        }
    }
}

/// Frameless desktop window control actions emitted by the top command bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WindowAction {
    DragWindow,
    Minimize,
    ToggleMaximize,
    Close,
    ThemeRipple { cx: f32, cy: f32 },
}

/// Active UPM-to-screen mapping for the Glyph Studio canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasTransform {
    pub origin_x: f32,
    pub baseline_y: f32,
    pub scale: f32,
}

impl Default for CanvasTransform {
    fn default() -> Self {
        Self {
            origin_x: 400.0,
            baseline_y: 620.0,
            scale: 0.25,
        }
    }
}

impl CanvasTransform {
    pub fn to_screen(self, pt: Pt) -> (f32, f32) {
        (
            self.origin_x + pt.x * self.scale,
            self.baseline_y - pt.y * self.scale,
        )
    }

    pub fn to_font(self, sx: f32, sy: f32) -> Pt {
        let inv = if self.scale.abs() < 1e-5 {
            1.0
        } else {
            1.0 / self.scale
        };
        Pt::new((sx - self.origin_x) * inv, (self.baseline_y - sy) * inv)
    }
}

/// Identifies a specific Bézier node inside the active glyph layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeRef {
    pub elem_idx: usize,
    pub contour_idx: usize,
    pub node_idx: usize,
}

pub const TAG_TITLEBAR_DRAG: u32 = 100;
pub const TAG_WIN_MINIMIZE: u32 = 101;
pub const TAG_WIN_MAXIMIZE: u32 = 102;
pub const TAG_WIN_CLOSE: u32 = 103;
pub const TAG_THEME_TOGGLE: u32 = 104;
pub const TAG_FILE_OPEN: u32 = 105;
pub const TAG_FILE_SAVE: u32 = 106;
pub const TAG_EDIT_UNDO: u32 = 107;
pub const TAG_EDIT_REDO: u32 = 108;
pub const TAG_TAB_BASE: u32 = 1001;
pub const TAG_RUN_CODEMODE: u32 = 109;
pub const TAG_PILL_BASE: u32 = 1101;
pub const TAG_ZOOM_FIT: u32 = 1105;
pub const TAG_MASTER_BASE: u32 = 1200;
/// Draw the glyph in the active master, or take it out of it.
pub const TAG_LAYER_ADD: u32 = 1280;
pub const TAG_LAYER_REMOVE: u32 = 1281;
/// Draw the glyph in the active master again from the others.
pub const TAG_LAYER_REDRAW: u32 = 1184;
pub const TAG_GLYPH_BASE: u32 = 1300;
pub const TAG_ACTION_BASE: u32 = 1400;
pub const TAG_EXPORT_TTF: u32 = 1410;
pub const TAG_EXPORT_OTF: u32 = 1411;
pub const TAG_EXPORT_WOFF2: u32 = 1412;
pub const TAG_EXPORT_VF: u32 = 1413;
pub const TAG_EXPORT_VF_OTF: u32 = 1414;
pub const TAG_SK_BASE: u32 = 1500;
pub const TAG_CANVAS_SURFACE: u32 = 1600;
/// Draws the other masters behind the glyph.
pub const TAG_ALL_MASTERS: u32 = 2050;
pub const TAG_KERN_DEC: u32 = 1601;
pub const TAG_KERN_INC: u32 = 1602;
pub const TAG_KERN_CYCLE_PAIR: u32 = 1603;
pub const TAG_FONTMAP_FILTER_BASE: u32 = 1700;
pub const TAG_FONTMAP_PREV: u32 = 1720;
pub const TAG_FONTMAP_NEXT: u32 = 1721;
pub const TAG_FONTMAP_CLEAR_SEARCH: u32 = 1722;
/// Features page: `1800..1860` feature rows, then the controls below.
pub const TAG_FEATURE_ROW_BASE: u32 = 1800;
pub const TAG_FEATURE_LIST_PREV: u32 = 1860;
pub const TAG_FEATURE_LIST_NEXT: u32 = 1861;
pub const TAG_FEATURE_REMOVE: u32 = 1863;
pub const TAG_FEATURE_RULES_PREV: u32 = 1864;
pub const TAG_FEATURE_RULES_NEXT: u32 = 1865;
pub const TAG_FEATURE_ADD: u32 = 1866;
pub const TAG_FEATURE_OPEN: u32 = 1867;
pub const TAG_FEATURE_SAVE: u32 = 1868;
/// Actions page: `1900..1960` action rows, then the controls; `2400..2420` group chips.
pub const TAG_ACTION_ROW_BASE: u32 = 1900;
pub const TAG_ACTION_PREV: u32 = 1960;
pub const TAG_ACTION_NEXT: u32 = 1961;
pub const TAG_ACTION_RUN: u32 = 1962;
pub const TAG_ACTION_SCOPE: u32 = 1963;
pub const TAG_ACTION_GROUP_BASE: u32 = 2400;
pub const TAG_TOOL_BASE: u32 = 2000;
pub const TAG_FONTMAP_CELL_BASE: u32 = 3000;
pub const TAG_NODE_BASE: u32 = 5000;
/// Room for 4000 nodes per contour and 1000 contours per element.
const NODE_TAG_CONTOUR: u32 = 4000;
const NODE_TAG_ELEM: u32 = 4_000_000;
/// Width of the rulers along the top and left edge of the canvas.
const RULER: f32 = 14.0;
/// Kerning page: list pages, value buttons and `1520..=1599` pair rows.
pub const TAG_KERN_PREV: u32 = 1510;
pub const TAG_KERN_NEXT: u32 = 1511;
pub const TAG_KERN_MINUS: u32 = 1512;
pub const TAG_KERN_PLUS: u32 = 1513;
pub const TAG_KERN_REMOVE: u32 = 1514;
pub const TAG_KERN_SUGGEST: u32 = 1515;
pub const TAG_KERN_SET: u32 = 1516;
pub const TAG_KERN_ROW_BASE: u32 = 1520;
/// Notepad: the text and the feature field.
pub const TAG_NOTEPAD_TEXT: u32 = 1730;
pub const TAG_NOTEPAD_FEATURES: u32 = 1731;
/// Variations page: axis sliders `1980..=1985`, then buttons, then location rows.
pub const TAG_VAR_AXIS_BASE: u32 = 1980;
pub const TAG_VAR_ADD_MASTER: u32 = 1990;
pub const TAG_VAR_ADD_INSTANCE: u32 = 1991;
pub const TAG_VAR_EXPORT: u32 = 1992;
pub const TAG_VAR_ROW_BASE: u32 = 2100;

/// The canvas itself, or a point, ball or handle on it.
fn on_canvas(tag: u32) -> bool {
    tag == TAG_CANVAS_SURFACE || mesh_view::is_mesh(tag) || tag >= shell::TAG_BALL || parts_view::is_anchor(tag) || (select_ui::TAG_BOX..=select_ui::TAG_BOX + 8).contains(&tag)
}

pub fn encode_node_tag(n: NodeRef) -> WidgetTag {
    WidgetTag(
        TAG_NODE_BASE
            + (n.elem_idx as u32) * NODE_TAG_ELEM
            + (n.contour_idx as u32) * NODE_TAG_CONTOUR
            + (n.node_idx as u32),
    )
}

pub fn decode_node_tag(tag: WidgetTag) -> Option<NodeRef> {
    if tag.0 < TAG_NODE_BASE {
        return None;
    }
    let rel = tag.0 - TAG_NODE_BASE;
    let elem_idx = (rel / NODE_TAG_ELEM) as usize;
    let rem = rel % NODE_TAG_ELEM;
    let contour_idx = (rem / NODE_TAG_CONTOUR) as usize;
    let node_idx = (rem % NODE_TAG_CONTOUR) as usize;
    Some(NodeRef {
        elem_idx,
        contour_idx,
        node_idx,
    })
}

/// How the centre page animates in after a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMotion {
    SlideLeft,
    SlideRight,
    Zoom,
}

fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Action groups in list order.
fn action_groups() -> Vec<&'static str> {
    let mut out: Vec<&str> = crate::actions::ACTIONS.iter().map(|a| a.group).collect();
    out.dedup();
    out
}

fn tab_order(t: WorkspaceTab) -> u8 {
    match t {
        WorkspaceTab::FontMap => 0,
        WorkspaceTab::GlyphStudio => 1,
        WorkspaceTab::VariationsSigma => 2,
        WorkspaceTab::Superkerning => 3,
        WorkspaceTab::Features => 4,
        WorkspaceTab::Actions => 5,
        WorkspaceTab::NotepadSpecimen => 6,
        WorkspaceTab::CodeMode => 7,
    }
}

/// Folder that exports and first saves go to: `GLYPHFORGE_EXPORT_DIR`, else `~/GlyphForge Exports`.
pub fn default_export_dir() -> String {
    if let Ok(d) = std::env::var("GLYPHFORGE_EXPORT_DIR") {
        if !d.trim().is_empty() {
            return d;
        }
    }
    match std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        Ok(home) if !home.is_empty() => format!("{}/GlyphForge Exports", home.trim_end_matches('/')),
        _ => std::env::temp_dir().join("glyphforge-exports").to_string_lossy().to_string(),
    }
}

struct Proof {
    /// Text, features, theme and width the images were made for.
    key: String,
    shaper: crate::proof::Shaper,
    images: Vec<(f32, u32, u32, std::sync::Arc<[u8]>)>,
    note: String,
}

pub struct GlyphForgeApp {
    pub project: FontProject,
    pub theme_mode: ThemeMode,
    pub tab: WorkspaceTab,
    pub tool: ActiveTool,
    pub active_glyph: String,
    /// Glyphs opened last, shown as tabs over the canvas.
    recent: Vec<String>,
    pub active_master: String,
    /// Location shown on the Variations page.
    pub var_loc: crate::instances::Location,
    /// Slider tracks on screen, one per axis.
    var_tracks: Vec<Rect>,
    /// Notepad: compiled font for shaping, the images drawn from it and what they show.
    proof: Option<Proof>,
    pub notepad_features: String,
    notepad_on_features: bool,
    /// Characters after the caret in the active text field.
    caret_back: usize,
    caret_tab: WorkspaceTab,
    pub zoom: f32,
    pub quick_preview_on_drag: bool,
    pub snapping_enabled: bool,
    pub color_code_elements: bool,
    pub show_background: bool,
    background_cache: Option<(String, std::sync::Arc<[u8]>)>,
    pub thickness_rainbow: bool,
    pub edit_across_glyphs: bool,
    pub superkerning_view: SuperkerningView,
    pub spacing_algo: SpacingAlgorithm,
    pub last_render_us: u64,
    pub last_canvas_transform: CanvasTransform,
    pub last_theme_btn_center: (f32, f32),
    pub selected_node: Option<NodeRef>,
    pub dragging_node: Option<NodeRef>,
    pub status_hint: String,
    pub codemode_script: String,
    pub last_codemode_report: Option<CodeModeReport>,
    pub font_map_filter: FontMapFilter,
    pub font_map_query: String,
    pub font_map_page: usize,
    /// Features page: selected feature, list page, rule page, the rule being typed.
    pub feat_sel: usize,
    pub feat_page: usize,
    pub feat_rule_page: usize,
    pub feat_input: String,
    feat_rows: usize,
    feat_rule_rows: usize,
    feat_cache: (String, Vec<String>),
    /// Actions page: group chip, selected action, list page, typed values, whole-font scope.
    pub act_group: usize,
    pub act_sel: usize,
    act_page: usize,
    act_rows: usize,
    pub act_input: String,
    pub act_all: bool,
    pub font_map_visible_glyphs: Vec<String>,
    pub pen_active_contour: Option<(usize, usize)>,
    /// How far the canvas was moved, in pixels.
    pub pan: (f32, f32),
    /// Space is down: a drag moves the canvas.
    pub space_held: bool,
    /// Shift is down: a dragged point stays on one axis.
    pub shift_held: bool,
    /// Alt is down: a dragged handle leaves its partner where it is.
    pub alt_held: bool,
    /// Ctrl is down: a click on a segment adds a point.
    pub ctrl_held: bool,
    /// Pointer at the last step of a canvas move.
    pan_drag: Option<(f32, f32)>,
    /// Where the dragged point was when it was pressed.
    drag_from: Option<Pt>,
    /// Top left corner of the canvas on screen.
    canvas_origin: (f32, f32),
    pub guides: guide_view::GuideUi,
    /// Position the last dragged node snapped to, per direction.
    snap_mark: (Option<f32>, Option<f32>),
    /// Kerning page: selected pair, page, rows that fit and the typed text.
    kern_sel: Option<(String, String)>,
    kern_page: usize,
    kern_rows: usize,
    groups: kern_groups_view::GroupsView,
    pub kern_input: String,
    /// Pen: the point being placed while the mouse is down.
    pen_press: Option<Pt>,
    /// Pen: outgoing handle of the last node, and incoming handle for the first one.
    pen_out: Option<Pt>,
    pen_first_in: Option<Pt>,
    pub knife_line: Option<(Pt, Pt)>,
    pub brush_points: Vec<Pt>,
    pub kern_pair_right: String,
    pub kern_drag_start: Option<(f32, i32)>,
    pub export_dir: String,
    pub last_export_status: String,
    pub current_project_path: Option<String>,
    /// Control under the pointer (`None` once the pointer leaves it or the window).
    pub hovered: Option<u32>,
    /// Per-control hover amount 0..1; fades out by itself when the pointer moves on.
    pub hover_anim: BTreeMap<u32, f32>,
    pub pointer: (f32, f32),
    pub animated: bool,
    pub reduced_motion: bool,
    pub page_anim: f32,
    pub page_kind: PageMotion,
    pub intro_anim: f32,
    /// How far what opened over the window has arrived, and what it is.
    overlay_anim: f32,
    overlay_was: u8,
    pub theme_knob: f32,
    pub wave_t: f32,
    pub wave_origin: (f32, f32),
    pub tool_bar_y: f32,
    pub tool_bar_target: f32,
    pub tab_pill: (f32, f32),
    pub tab_pill_target: (f32, f32),
    pub pending_window_action: Option<WindowAction>,
    pub tooltips: Vec<(u32, Rect, String, bool)>,
    pub onboarding: onboarding::OnboardingState,
    pub docs: docs_view::DocsUi,
    pub selected_nodes: Vec<NodeRef>,
    pub marquee: Option<(Pt, Pt)>,
    /// Corners of the rectangle or ellipse being dragged.
    shape_drag: Option<(Pt, Pt)>,
    pub clipboard: Vec<Contour>,
    pub notepad_text: String,
    pub measure_line: Option<(Pt, Pt)>,
    pub cleaner_rect: Option<(Pt, Pt)>,
    pub metrics_drag: Option<(f32, f32)>,
    pub stem_drag: Option<(f32, f32)>,
    /// State of the Hints and Colour tools.
    pub hint: hint_tool::HintUi,
    pub colors: color_tool::ColorUi,
    pub sketch: sketch_tool::SketchUi,
    pub shell: shell::ShellUi,
    pub path: path_ui::PathUi,
    /// The selection box being dragged.
    turn: Option<select_ui::Turn>,
    /// The metrics formulas and recipes as they stood after the last edit.
    links: crate::links::Watch,
    pub compare: compare_view::CompareUi,
    pub steps: steps_view::StepsUi,
    pub instruct: instruct_tool::InstructUi,
    pub command: tt_hint_tool::CommandUi,
    pub guard: file_guard::Guard,
    pub keys: keys_ui::KeysUi,
    pub exports: export_ui::ExportsUi,
    pub checks: checks_view::ChecksUi,
    pub encoding: encoding_view::EncodingUi,
    pub history: history_view::HistoryUi,
    pub aids: curve_aids::AidsUi,
    pub smart: smart_card::SmartUi,
    pub live: live_card::LiveUi,
    pub parts: parts_view::PartsUi,
    pub shapes: shapes_view::ShapesUi,
    pub line_ui: line_view::LineUi,
    pub near: suggest_view::SuggestUi,
    pub info: info_form::InfoForm,
    /// The design grid behind the glyph.
    pub show_grid: bool,
}

impl Default for GlyphForgeApp {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphForgeApp {
    pub fn new() -> Self {
        let mut app = Self {
            project: seed_demo_project(),
            theme_mode: ThemeMode::Dark,
            tab: WorkspaceTab::GlyphStudio,
            tool: ActiveTool::StemTool,
            active_glyph: "A".into(),
            recent: Vec::new(),
            active_master: "Regular".into(),
            var_loc: Default::default(),
            var_tracks: Vec::new(),
            proof: None,
            notepad_features: String::new(),
            notepad_on_features: false,
            caret_back: 0,
            caret_tab: WorkspaceTab::GlyphStudio,
            zoom: 1.0,
            quick_preview_on_drag: true,
            snapping_enabled: true,
            color_code_elements: true,
            show_background: true,
            background_cache: None,
            thickness_rainbow: true,
            edit_across_glyphs: true,
            superkerning_view: SuperkerningView::DetailedPreview,
            spacing_algo: SpacingAlgorithm::NeuralHeuristic,
            last_render_us: 0,
            last_canvas_transform: CanvasTransform::default(),
            last_theme_btn_center: (1280.0, 26.0),
            selected_node: None,
            dragging_node: None,
            status_hint: "Ready · Ctrl+P finds every action · Ctrl+Z undoes".into(),
            codemode_script: codemode::default_demo_script().to_string(),
            last_codemode_report: None,
            font_map_filter: FontMapFilter::All,
            font_map_query: String::new(),
            font_map_page: 0,
            feat_sel: 0,
            feat_page: 0,
            feat_rule_page: 0,
            feat_input: String::new(),
            feat_rows: 12,
            feat_rule_rows: 20,
            feat_cache: (String::new(), Vec::new()),
            act_group: 0,
            act_sel: 0,
            act_page: 0,
            act_rows: 12,
            act_input: crate::actions::ACTIONS[0].default.to_string(),
            act_all: false,
            font_map_visible_glyphs: Vec::new(),
            pen_active_contour: None,
            pen_press: None,
            pan: (0.0, 0.0),
            space_held: false,
            shift_held: false,
            alt_held: false,
            ctrl_held: false,
            pan_drag: None,
            drag_from: None,
            canvas_origin: (0.0, 0.0),
            guides: Default::default(),
            snap_mark: (None, None),
            kern_sel: None,
            kern_page: 0,
            kern_rows: 1,
            groups: Default::default(),
            kern_input: String::new(),
            pen_out: None,
            pen_first_in: None,
            knife_line: None,
            brush_points: Vec::new(),
            kern_pair_right: "V".into(),
            kern_drag_start: None,
            export_dir: default_export_dir(),
            last_export_status: "Ready · TTF, OTF, WOFF2, or VF".into(),
            current_project_path: None,
            hovered: None,
            hover_anim: BTreeMap::new(),
            pointer: (0.0, 0.0),
            animated: false,
            reduced_motion: false,
            page_anim: 1.0,
            page_kind: PageMotion::Zoom,
            intro_anim: 1.0,
            overlay_anim: 1.0,
            overlay_was: 0,
            theme_knob: 0.0,
            wave_t: 1.0,
            wave_origin: (0.0, 0.0),
            tool_bar_y: -1.0,
            tool_bar_target: -1.0,
            tab_pill: (-1.0, 0.0),
            tab_pill_target: (-1.0, 0.0),
            pending_window_action: None,
            tooltips: Vec::new(),
            onboarding: onboarding::OnboardingState::default(),
            docs: docs_view::DocsUi::default(),
            selected_nodes: Vec::new(),
            marquee: None,
            shape_drag: None,
            clipboard: Vec::new(),
            notepad_text: "Hamburgefonstiv AVATAR To 0123".to_string(),
            measure_line: None,
            cleaner_rect: None,
            metrics_drag: None,
            stem_drag: None,
            hint: Default::default(),
            colors: Default::default(),
            sketch: Default::default(),
            shell: Default::default(),
            path: Default::default(),
            turn: None,
            links: Default::default(),
            compare: Default::default(),
            steps: Default::default(),
            instruct: Default::default(),
            command: Default::default(),
            aids: Default::default(),
            smart: Default::default(),
            live: Default::default(),
            parts: Default::default(),
            shapes: Default::default(),
            line_ui: Default::default(),
            near: Default::default(),
            info: Default::default(),
            show_grid: false,
            guard: Default::default(),
            keys: Default::default(),
            exports: Default::default(),
            checks: Default::default(),
            encoding: Default::default(),
            history: Default::default(),
        };
        app.mark_saved();
        app
    }

    /// Start the window-open animation (called once by the desktop host).
    pub fn play_intro(&mut self) {
        self.animated = true;
        self.intro_anim = 0.0;
        self.page_anim = 1.0;
    }

    fn hover_amt(&self, tag: u32) -> f32 {
        if self.animated {
            ease_out(self.hover_anim.get(&tag).copied().unwrap_or(0.0))
        } else if self.hovered == Some(tag) {
            1.0
        } else {
            0.0
        }
    }

    fn start_motion_after(&mut self, tab0: WorkspaceTab, glyph0: &str, theme0: ThemeMode) {
        if self.tab != tab0 {
            self.page_kind = if tab_order(self.tab) >= tab_order(tab0) {
                PageMotion::SlideLeft
            } else {
                PageMotion::SlideRight
            };
            self.page_anim = 0.0;
        } else if self.active_glyph != glyph0 {
            self.page_kind = PageMotion::Zoom;
            self.page_anim = 0.0;
        }
        if self.theme_mode != theme0 {
            self.wave_t = 0.0;
            self.wave_origin = self.last_theme_btn_center;
        }
    }

    /// Advance every running animation by `dt` seconds. Returns `true` while anything still moves,
    /// which keeps the host redrawing at display rate; it goes idle again afterwards.
    pub fn step_animation(&mut self, dt: f32, reduced_motion: bool) -> bool {
        self.animated = true;
        self.reduced_motion = reduced_motion;
        let dt = dt.clamp(0.0, 0.05);
        let mut moving = false;

        if let Some(h) = self.hovered {
            self.hover_anim.entry(h).or_insert(0.0);
        }
        let hovered = self.hovered;
        self.hover_anim.retain(|k, v| {
            let target = if Some(*k) == hovered { 1.0 } else { 0.0 };
            if reduced_motion {
                *v = target;
            } else {
                let rate = if target > *v { 11.0 } else { 6.0 };
                let step = (dt * rate).min((target - *v).abs());
                *v += step * (target - *v).signum();
            }
            if (*v - target).abs() > 0.001 {
                moving = true;
            }
            *v > 0.0 || target > 0.0
        });

        let over = self.overlay_now();
        if over != self.overlay_was {
            (self.overlay_was, self.overlay_anim) = (over, if over == 0 { 1.0 } else { 0.0 });
        }
        for (v, dur) in [
            (&mut self.page_anim, 0.30f32),
            (&mut self.overlay_anim, glass::ARRIVE),
            (&mut self.intro_anim, 0.45),
            (&mut self.wave_t, 0.95),
        ] {
            if *v < 1.0 {
                *v = if reduced_motion { 1.0 } else { (*v + dt / dur).min(1.0) };
                moving = true;
            }
        }

        let k = if reduced_motion { 1.0 } else { 1.0 - (-dt * 16.0).exp() };
        let knob_target = if self.theme_mode == ThemeMode::Light { 1.0 } else { 0.0 };
        let mut approach = |v: &mut f32, target: f32, eps: f32| {
            if *v < 0.0 || (target - *v).abs() < eps {
                *v = target;
            } else {
                *v += (target - *v) * k;
                moving = true;
            }
        };
        approach(&mut self.theme_knob, knob_target, 0.004);
        if self.tool_bar_target >= 0.0 {
            approach(&mut self.tool_bar_y, self.tool_bar_target, 0.3);
        }
        if self.tab_pill_target.0 >= 0.0 {
            approach(&mut self.tab_pill.0, self.tab_pill_target.0, 0.3);
            let mut w = if self.tab_pill.1 <= 0.0 { -1.0 } else { self.tab_pill.1 };
            approach(&mut w, self.tab_pill_target.1, 0.3);
            self.tab_pill.1 = w;
        }
        moving
    }

    fn active_layer_mut(&mut self) -> Option<&mut GlyphLayer> {
        self.project
            .glyphs
            .get_mut(&self.active_glyph)
            .and_then(|g| g.layers.get_mut(&self.active_master))
    }

    /// Move to the previous (`-1`) or next (`+1`) glyph in the font.
    pub fn step_glyph(&mut self, delta: i32) {
        let names: Vec<&String> = self.project.glyphs.keys().collect();
        if names.is_empty() {
            return;
        }
        let cur = names.iter().position(|n| **n == self.active_glyph).unwrap_or(0) as i32;
        let next = (cur + delta).rem_euclid(names.len() as i32) as usize;
        self.active_glyph = names[next].clone();
        self.selected_node = None;
        self.selected_nodes.clear();
        self.pen_active_contour = None;
        self.status_hint = format!("Active Glyph: {}", self.active_glyph);
    }

    /// Tab: select the next point on the contour (Shift-Tab the one before), skipping handles.
    fn step_node(&mut self, back: bool) -> bool {
        // With no point picked, start at the first one, or the last going back.
        let Some(at) = self.selected_node else {
            let Some(layer) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)) else { return false };
            let own = layer.elements.iter().enumerate().filter(|(_, e)| e.component_ref.is_none() && e.editable());
            let mut points = own.flat_map(|(ei, e)| e.contours.iter().enumerate().flat_map(move |(ci, c)| {
                c.nodes.iter().enumerate().filter(|(_, n)| n.is_on_curve()).map(move |(ni, _)| NodeRef { elem_idx: ei, contour_idx: ci, node_idx: ni })
            }));
            let Some(found) = (if back { points.last() } else { points.next() }) else { return false };
            (self.selected_node, self.selected_nodes) = (Some(found), vec![found]);
            return true;
        };
        let Some(nodes) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)).and_then(|l| l.elements.get(at.elem_idx)).and_then(|e| e.contours.get(at.contour_idx)).map(|c| &c.nodes) else { return false };
        let len = nodes.len();
        let step = if back { len.saturating_sub(1) } else { 1 };
        let Some(next) = (1..=len).map(|k| (at.node_idx + k * step) % len).find(|&i| nodes[i].is_on_curve()) else { return false };
        let next = NodeRef { node_idx: next, ..at };
        self.selected_node = Some(next);
        self.selected_nodes = vec![next];
        true
    }

    /// Delete the selected node (the whole contour once fewer than two nodes remain).
    /// Flip (h, j), rotate 90 (l), grow/shrink 5% (g, b) or slant 10 degrees (i) the selection,
    /// or the whole glyph when nothing is selected, about its bounding-box centre.
    pub fn transform_selection(&mut self, op: &str) -> bool {
        let sel = self.selected_nodes.clone();
        self.project.push_undo();
        let Some(layer) = self.active_layer_mut() else { return false };
        let mut refs: Vec<(usize, usize, usize)> = Vec::new();
        for (ei, el) in layer.elements.iter().enumerate().filter(|(_, e)| e.editable()) {
            for (ci, c) in el.contours.iter().enumerate() {
                for ni in 0..c.nodes.len() {
                    if sel.len() < 2 || sel.contains(&NodeRef { elem_idx: ei, contour_idx: ci, node_idx: ni }) {
                        refs.push((ei, ci, ni));
                    }
                }
            }
        }
        if refs.is_empty() {
            self.project.undo_stack.pop();
            return false;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(ei, ci, ni) in &refs {
            let p = layer.elements[ei].contours[ci].nodes[ni].pt;
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let slant = (10.0f32).to_radians().tan();
        for &(ei, ci, ni) in &refs {
            let p = &mut layer.elements[ei].contours[ci].nodes[ni].pt;
            let (dx, dy) = (p.x - cx, p.y - cy);
            let (nx, ny) = match op {
                "h" => (-dx, dy),
                "j" => (dx, -dy),
                "l" => (dy, -dx),
                "g" => (dx * 1.05, dy * 1.05),
                "b" => (dx / 1.05, dy / 1.05),
                _ => (dx + (p.y - y0) * slant, dy),
            };
            p.x = (cx + nx).round();
            p.y = (cy + ny).round();
        }
        let mut clear_sel = false;
        // A mirror flips winding: restore it so counters stay counters.
        if op == "h" || op == "j" {
            let mut cs: Vec<(usize, usize)> = refs.iter().map(|r| (r.0, r.1)).collect();
            cs.dedup();
            for (ei, ci) in cs {
                let c = &mut layer.elements[ei].contours[ci];
                if sel.len() < 2 || c.nodes.len() == refs.iter().filter(|r| r.0 == ei && r.1 == ci).count() {
                    c.nodes.reverse();
                    clear_sel = true;
                }
            }
        }
        if clear_sel {
            self.selected_nodes.clear();
            self.selected_node = None;
        }
        self.status_hint = match op {
            "h" => "Flipped horizontally",
            "j" => "Flipped vertically",
            "l" => "Rotated 90 degrees",
            "g" => "Scaled up 5%",
            "b" => "Scaled down 5%",
            _ => "Slanted 10 degrees",
        }
        .into();
        true
    }

    fn delete_nodes(&mut self) -> bool {
        if self.selected_nodes.len() > 1 {
            self.project.push_undo();
            let sel = std::mem::take(&mut self.selected_nodes);
            let count = sel.len();
            let mut by_contour: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
            for n in &sel {
                by_contour.entry((n.elem_idx, n.contour_idx)).or_default().push(n.node_idx);
            }
            if let Some(layer) = self.active_layer_mut() {
                for ((el, contour), nodes) in &by_contour {
                    if let Some(c) = layer.elements.get_mut(*el).filter(|e| e.editable()).and_then(|e| e.contours.get_mut(*contour)) {
                        crate::geometry::remove_nodes_with_handles(c, nodes);
                    }
                }
                for el in layer.elements.iter_mut().filter(|e| e.editable()) {
                    el.contours.retain(|c| c.nodes.iter().filter(|n| n.is_on_curve()).count() >= 2);
                }
            }
            self.selected_node = None;
            self.pen_active_contour = None;
            self.status_hint = format!("{} node(s) deleted", count);
            return true;
        }
        let Some(n) = self.selected_node else {
            return false;
        };
        self.project.push_undo();
        let mut done = false;
        if let Some(layer) = self.active_layer_mut() {
            if let Some(el) = layer.elements.get_mut(n.elem_idx).filter(|e| e.editable()) {
                if let Some(c) = el.contours.get_mut(n.contour_idx) {
                    if crate::geometry::remove_node_with_handles(c, n.node_idx) {
                        done = true;
                    }
                    if c.nodes.len() < 2 {
                        el.contours.remove(n.contour_idx);
                    }
                }
            }
        }
        self.selected_node = None;
        self.pen_active_contour = None;
        if done {
            self.status_hint = "Node deleted".into();
        }
        done
    }

    /// Typed character: Font Map search or the Code Mode script.
    /// The text the keyboard goes to on this page.
    pub fn text_field(&mut self) -> Option<&mut String> {
        if self.docs.open && self.docs.typing {
            return Some(&mut self.docs.query);
        }
        let guide = self.guide_picked();
        if self.shell.palette.is_some() {
            return self.shell.palette.as_mut().map(|p| &mut p.query);
        }
        if self.instruct.typing && self.tool == ActiveTool::Instructions && self.tab == WorkspaceTab::GlyphStudio {
            return Some(&mut self.instruct.edit);
        }
        if let Some(l) = self.shell.link.as_mut() {
            return Some(&mut l.1);
        }
        if let Some(f) = self.parts.field.as_mut().filter(|_| self.tab == WorkspaceTab::GlyphStudio) {
            return Some(&mut f.1);
        }
        if let Some(f) = self.shapes.field.as_mut().filter(|_| self.tab == WorkspaceTab::GlyphStudio) {
            return Some(f);
        }
        if let Some(f) = self.guides.field.as_mut().filter(|_| guide) {
            return Some(&mut f.1);
        }
        if let Some(c) = self.shell.coord.as_mut() {
            return Some(&mut c.1);
        }
        if self.shell.proof_typing && self.tab == WorkspaceTab::GlyphStudio {
            return Some(&mut self.shell.proof_text);
        }
        if self.shell.side_typing && self.tab == WorkspaceTab::GlyphStudio && !self.shell.side_hidden {
            return Some(&mut self.shell.side_query);
        }
        Some(match self.tab {
            WorkspaceTab::FontMap => &mut self.font_map_query,
            WorkspaceTab::CodeMode => &mut self.codemode_script,
            WorkspaceTab::NotepadSpecimen if self.notepad_on_features => &mut self.notepad_features,
            WorkspaceTab::NotepadSpecimen => &mut self.notepad_text,
            WorkspaceTab::Features if self.steps.on && self.steps.on_options => &mut self.steps.options,
            WorkspaceTab::Features if self.steps.on => &mut self.steps.text,
            WorkspaceTab::Features => &mut self.feat_input,
            WorkspaceTab::Actions => &mut self.act_input,
            WorkspaceTab::Superkerning => &mut self.kern_input,
            _ => return None,
        })
    }

    /// The field's text split at the caret.
    fn caret_split(&mut self) -> Option<(String, String)> {
        let back = self.caret_back;
        let f = self.text_field()?;
        let n = f.chars().count();
        let at = n - back.min(n);
        Some((f.chars().take(at).collect(), f.chars().skip(at).collect()))
    }

    fn set_field(&mut self, before: String, after: String) {
        self.caret_back = after.chars().count();
        if let Some(f) = self.text_field() {
            *f = before + &after;
        }
        self.font_map_page = 0;
        self.kern_page = 0;
    }

    /// Text shown in a one-line field: the caret is always in view.
    fn field_view(&self, value: &str, room: usize) -> String {
        let n = value.chars().count();
        let at = n - self.caret_back.min(n);
        let from = (at + 2).saturating_sub(room);
        let part = |a: usize, b: usize| value.chars().skip(a).take(b.saturating_sub(a)).collect::<String>();
        format!("{}|{}", part(from, at), part(at, (from + room).min(n)))
    }

    /// Insert typed or pasted text at the caret. Line breaks stay only in Code Mode.
    pub fn insert_text(&mut self, text: &str) -> bool {
        if self.guard.ask.is_some() {
            return false;
        }
        self.guard.touched = true;
        if self.panel_open() || self.overlay_open() && !self.docs.typing {
            return false;
        }
        if self.keys.waiting.is_some() && self.shell.palette.is_some() {
            // A letter alone, pressed as the new key of a command.
            return text.chars().next().is_some_and(|c| self.key_down(crate::keymap::Chord::typed(c)));
        }
        let keep = self.tab == WorkspaceTab::CodeMode;
        let clean: String = text.replace("\r\n", "\n").chars().map(|c| if c == '\n' && !keep { ' ' } else { c }).filter(|c| *c == '\n' || !c.is_control()).collect();
        let Some((mut before, after)) = self.caret_split() else {
            let mut chars = text.chars();
            return matches!((chars.next(), chars.next()), (Some(c), None) if self.shell_key(c));
        };
        if let Some(p) = &mut self.shell.palette {
            p.sel = 0;
        }
        let starts_blank = matches!(self.tab, WorkspaceTab::FontMap | WorkspaceTab::Features) && before.is_empty() && after.is_empty();
        before.push_str(if starts_blank { clean.trim_start() } else { &clean });
        self.set_field(before, after);
        if self.tab == WorkspaceTab::FontMap {
            self.status_hint = format!("Search: {}", self.font_map_query);
        }
        true
    }

    pub fn handle_text(&mut self, ch: char) -> bool {
        self.insert_text(ch.encode_utf8(&mut [0; 4]))
    }

    pub fn handle_backspace(&mut self) -> bool {
        if self.guard.ask.is_some() {
            return false;
        }
        self.guard.touched = true;
        if self.overlay_open() && !self.docs.typing {
            return false;
        }
        if self.tab == WorkspaceTab::GlyphStudio && self.text_field().is_none() {
            let done = self.guide_key("delete").is_some() || self.delete_part() || self.delete_selected_node();
            self.follow_links();
            return done;
        }
        let Some((mut before, after)) = self.caret_split() else { return false };
        before.pop();
        self.set_field(before, after);
        true
    }

    /// Move the caret or delete forwards. An empty field leaves the key to the page.
    fn caret_key(&mut self, key: &str) -> bool {
        let Some((before, after)) = self.caret_split() else { return false };
        let n = before.chars().count() + after.chars().count();
        if n == 0 {
            return false;
        }
        let back = self.caret_back.min(n);
        let code = self.tab == WorkspaceTab::CodeMode;
        let line = before.rsplit('\n').next().unwrap_or("").chars().count();
        let rest = after.split('\n').next().unwrap_or("").chars().count();
        self.caret_back = match key {
            "left" => (back + 1).min(n),
            "right" => back.saturating_sub(1),
            "home" => back + line,
            "end" => back - rest,
            "up" if code => {
                let mut lines = before.rsplit('\n').skip(1);
                let Some(above) = lines.next() else { return true };
                back + line + 1 + above.chars().count().saturating_sub(line)
            }
            "down" if code => {
                let Some(below) = after.split('\n').nth(1) else { return true };
                back - rest - 1 - line.min(below.chars().count())
            }
            "delete" if !after.is_empty() => {
                let after: String = after.chars().skip(1).collect();
                self.set_field(before, after);
                return true;
            }
            _ => return false,
        };
        true
    }

    /// Navigation keys: `enter`, `escape`, `delete`, `left`, `right`, `up`, `down`.
    pub fn handle_nav_key(&mut self, key: &str) -> bool {
        if self.guard.ask.is_some() {
            return self.ask_key(key);
        }
        self.guard.touched = true;
        if let Some(done) = self.menu_key(key) {
            self.follow_links();
            return done;
        }
        if self.panel_open() {
            // Keys do nothing to what is hidden behind a panel.
            if key == "escape" {
                self.close_panels();
            }
            return true;
        }
        let (tab0, glyph0, theme0) = (self.tab, self.active_glyph.clone(), self.theme_mode);
        if let Some(done) = self.overlay_key(key) {
            return done;
        }
        if let Some(done) = self.shell_nav_key(key) {
            self.follow_links();
            self.start_motion_after(tab0, &glyph0, theme0);
            return done;
        }
        if self.tab == WorkspaceTab::Features && self.steps.on {
            if let Some(done) = self.steps_key(key) {
                return done;
            }
        }
        if let Some(done) = self.guide_key(key) {
            return done;
        }
        if let Some(done) = self.info_key(key) {
            return done;
        }
        if self.caret_key(key) {
            return true;
        }
        let handled = match (self.tab, key) {
            (WorkspaceTab::CodeMode, "enter") => self.insert_text("\n"),
            (WorkspaceTab::Features, "enter") => {
                self.add_feature_rule();
                true
            }
            (WorkspaceTab::Features, "escape") => {
                self.feat_input.clear();
                true
            }
            (WorkspaceTab::Features, "up") => {
                self.select_feature(self.feat_sel.saturating_sub(1));
                true
            }
            (WorkspaceTab::Features, "down") => {
                self.select_feature(self.feat_sel + 1);
                true
            }
            (WorkspaceTab::Features, "left") => {
                self.feat_rule_page = self.feat_rule_page.saturating_sub(1);
                true
            }
            (WorkspaceTab::Features, "right") => {
                self.feat_rule_page += 1;
                true
            }
            (WorkspaceTab::Superkerning, "enter") => {
                self.set_kerning_typed();
                true
            }
            (WorkspaceTab::Superkerning, "escape") => {
                self.kern_input.clear();
                true
            }
            (WorkspaceTab::Superkerning, "up" | "down") => {
                self.step_kerning_row(if key == "up" { -1 } else { 1 });
                true
            }
            (WorkspaceTab::Superkerning, "left" | "right") => {
                self.change_kerning(if key == "left" { -5 } else { 5 });
                true
            }
            (WorkspaceTab::Superkerning, "delete") => {
                self.remove_kerning();
                true
            }
            (WorkspaceTab::Actions, "enter") => {
                self.run_selected_action();
                true
            }
            (WorkspaceTab::Actions, "escape") => {
                self.act_input.clear();
                true
            }
            (WorkspaceTab::Actions, "up" | "down") => {
                let list = self.group_actions();
                let at = list.iter().position(|&i| i == self.act_sel).unwrap_or(0);
                let to = if key == "up" { at.saturating_sub(1) } else { (at + 1).min(list.len() - 1) };
                self.select_action(list[to]);
                true
            }
            (WorkspaceTab::FontMap, "escape") => {
                self.font_map_query.clear();
                self.font_map_page = 0;
                true
            }
            (WorkspaceTab::FontMap, "right") => {
                self.font_map_page += 1;
                true
            }
            (WorkspaceTab::FontMap, "left") => {
                self.font_map_page = self.font_map_page.saturating_sub(1);
                true
            }
            (WorkspaceTab::GlyphStudio, "delete") if self.on_commands() => self.delete_command(),
            (WorkspaceTab::GlyphStudio, "escape") if self.on_commands() => self.leave_command(),
            (WorkspaceTab::GlyphStudio, "delete") if self.tool == ActiveTool::Hints => self.delete_hint(),
            (WorkspaceTab::GlyphStudio, "delete") if self.tool == ActiveTool::Colour => self.delete_color_layer(),
            (WorkspaceTab::GlyphStudio, "delete") if self.tool == ActiveTool::Sketch => self.delete_sketch_line(),
            (WorkspaceTab::GlyphStudio, "up" | "down") if self.tool == ActiveTool::Colour => self.move_color_layer(key == "up"),
            (WorkspaceTab::GlyphStudio, "left" | "right" | "up" | "down") if self.tool == ActiveTool::Hints && matches!(self.hint.pick, Some(hint_tool::HintPick::Hint(_))) => {
                let (dx, dy) = match key {
                    "left" => (-1.0, 0.0),
                    "right" => (1.0, 0.0),
                    "up" => (0.0, 1.0),
                    _ => (0.0, -1.0),
                };
                self.nudge_hint(dx, dy)
            }
            (WorkspaceTab::GlyphStudio, "delete") if self.chosen_part().is_some() => self.delete_part(),
            (WorkspaceTab::GlyphStudio, "left" | "right" | "up" | "down") if self.chosen_part().is_some() => {
                let step = if self.snapping_enabled { 10.0 } else { 1.0 };
                let (dx, dy) = match key {
                    "left" => (-step, 0.0),
                    "right" => (step, 0.0),
                    "up" => (0.0, step),
                    _ => (0.0, -step),
                };
                self.nudge_part(dx, dy)
            }
            (WorkspaceTab::GlyphStudio, "tab") => self.step_node(false),
            (WorkspaceTab::GlyphStudio, "backtab") => self.step_node(true),
            (WorkspaceTab::GlyphStudio, "delete") => self.delete_selected_node(),
            (WorkspaceTab::GlyphStudio, "escape") => {
                self.pen_active_contour = None;
                self.knife_line = None;
                self.measure_line = None;
                self.cleaner_rect = None;
                self.brush_points.clear();
                self.selected_node = None;
                self.pick_part(None);
                (self.hint.pick, self.colors.layer, self.sketch.pick) = (None, None, None);
                self.status_hint = "Cancelled".into();
                true
            }
            (WorkspaceTab::GlyphStudio, "enter") => {
                if let Some((ei, ci)) = self.pen_active_contour.take() {
                    if let Some(c) = self
                        .active_layer_mut()
                        .and_then(|l| l.elements.get_mut(ei))
                        .and_then(|e| e.contours.get_mut(ci))
                    {
                        c.closed = c.nodes.len() >= 3;
                    }
                    self.status_hint = "Pen: contour finished".into();
                    true
                } else {
                    self.toggle_node_type()
                }
            }
            (WorkspaceTab::GlyphStudio, "left" | "right" | "up" | "down") => {
                let step = if self.snapping_enabled { 10.0 } else { 1.0 };
                let (dx, dy) = match key {
                    "left" => (-step, 0.0),
                    "right" => (step, 0.0),
                    "up" => (0.0, step),
                    _ => (0.0, -step),
                };
                if self.nudge_picked(dx, dy) {
                    true
                } else if dy == 0.0 {
                    self.step_glyph(if dx < 0.0 { -1 } else { 1 });
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        self.follow_links();
        self.start_motion_after(tab0, &glyph0, theme0);
        handled
    }

    /// Bring linked glyphs up to date after an edit; not while a contour is still being drawn.
    fn follow_links(&mut self) {
        if self.pen_active_contour.is_none() {
            self.settle_links();
        }
    }

    fn settle_links(&mut self) {
        let said = self.links.settle(&mut self.project).text();
        if !said.is_empty() {
            self.status_hint = if self.status_hint.is_empty() { said } else { format!("{}; {}", self.status_hint, said) };
        }
    }

    /// Finish whatever canvas gesture is in flight (pointer released).
    fn finish_canvas_gesture(&mut self) {
        if self.drop_part() || self.drop_segment() || self.drop_tunni() || self.drop_guide() || self.drop_hint() || self.drop_sketch() {
            return;
        }
        if let Some((a, b)) = self.shape_drag.take() {
            self.add_shape(a, b);
            return;
        }
        if let Some((_, b)) = self.knife_line {
            let (sx, sy) = self.last_canvas_transform.to_screen(b);
            self.handle_canvas_release(sx, sy);
        } else if let Some(&last) = self.brush_points.last() {
            let (sx, sy) = self.last_canvas_transform.to_screen(last);
            self.handle_canvas_release(sx, sy);
        } else if self.kern_drag_start.is_some() {
            self.handle_canvas_release(0.0, 0.0);
        } else if let Some((a, b)) = self.marquee.take() {
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            let mut picked = Vec::new();
            if let Some(layer) = self.active_layer_mut() {
                for (ei, el) in layer.elements.iter().enumerate().filter(|(_, e)| e.editable()) {
                    for (ci, c) in el.contours.iter().enumerate() {
                        for (ni, nd) in c.nodes.iter().enumerate() {
                            if nd.pt.x >= x0 && nd.pt.x <= x1 && nd.pt.y >= y0 && nd.pt.y <= y1 {
                                picked.push(NodeRef { elem_idx: ei, contour_idx: ci, node_idx: ni });
                            }
                        }
                    }
                }
            }
            if self.shift_held {
                let new: Vec<NodeRef> = picked.into_iter().filter(|r| !self.selected_nodes.contains(r)).collect();
                picked = self.selected_nodes.iter().copied().chain(new).collect();
            }
            self.status_hint = format!("{} node(s) selected", picked.len());
            self.selected_node = picked.first().copied();
            self.selected_nodes = picked;
        } else if let Some((a, b)) = self.cleaner_rect.take() {
            self.project.push_undo();
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            let n = self
                .active_layer_mut()
                .map(|l| cleaner_erase_rect(l, x0, y0, x1, y1))
                .unwrap_or(0);
            self.selected_node = None;
            self.status_hint = format!("Cleaner: erased {} node(s)", n);
        } else if self.metrics_drag.take().is_some() {
            let adv = self.active_layer_mut().map(|l| l.advance_width).unwrap_or(0.0);
            self.status_hint = format!("Advance width set to {:.0}u", adv);
        } else if let Some((sx, cx)) = self.stem_drag.take() {
            let scale = self.last_canvas_transform.scale.abs().max(1e-5);
            let delta = (((cx - sx) / scale) / 12.0).round() * 2.0;
            if delta.abs() >= 2.0 {
                self.apply_repeatable(RepeatableCommand::StemDelta {
                    delta,
                    edit_across_glyphs: false,
                });
            } else {
                self.status_hint = "Stem Tool: drag left or right to thin or thicken".into();
            }
        }
    }

    pub fn theme(&self) -> StudioTheme {
        StudioTheme::for_mode(self.theme_mode)
    }

    /// Handle discrete pointer/scroll/click actions from `min-input` / `min-host`.
    pub fn handle_action(&mut self, action: InputAction) -> Option<WindowAction> {
        if let InputAction::HoverChanged { tag } = action {
            self.hovered = tag.map(|t| t.0);
            return None;
        }
        if self.guard.ask.is_some() {
            return self.ask_action(action);
        }
        self.guard.touched = true;
        match action {
            // With Space down nothing on the canvas is picked or changed: it moves.
            InputAction::Press { tag } if self.space_held && on_canvas(tag.0) => {
                self.pan_drag = Some(self.pointer);
                return None;
            }
            InputAction::Click { .. } | InputAction::Cancel { .. } if self.pan_drag.take().is_some() => return None,
            _ => {}
        }
        let (tab0, glyph0, theme0) = (self.tab, self.active_glyph.clone(), self.theme_mode);
        match action {
            InputAction::Press { tag } if tag.0 == TAG_CANVAS_SURFACE => {
                let (px, py) = self.pointer;
                self.handle_canvas_press(px, py);
            }
            InputAction::Cancel { tag } if tag.0 == TAG_CANVAS_SURFACE => {
                self.finish_canvas_gesture();
            }
            _ => {}
        }
        if matches!(action, InputAction::Click { .. } | InputAction::Cancel { .. }) {
            self.release_node();
            self.drop_box();
            self.drop_mesh();
            if let InputAction::Click { tag } | InputAction::Cancel { tag } = action {
                if decode_node_tag(tag).is_some() {
                    self.path.used = false;
                }
            }
        }
        // A click anywhere else keeps what was typed in the font info form.
        if matches!(action, InputAction::Click { tag } if tag.0 != TAG_ACTION_RUN) {
            self.info_commit();
        }
        let pressed = matches!(action, InputAction::Press { .. });
        let out = self.handle_action_inner(action);
        // Picked points are numbers into one glyph.
        if self.active_glyph != glyph0 {
            (self.selected_node, self.dragging_node, self.pen_active_contour) = (None, None, None);
            self.selected_nodes.clear();
        }
        // A press only starts a drag; the links follow when it ends.
        if !pressed {
            self.follow_links();
        }
        self.start_motion_after(tab0, &glyph0, theme0);
        out
    }

    fn handle_action_inner(&mut self, action: InputAction) -> Option<WindowAction> {
        match action {
            InputAction::Click { tag } if (checks_view::TAG_CHECK_JOINS..checks_view::TAG_CHECK_ROW + 12).contains(&tag.0) => self.check_click(tag.0),
            InputAction::Click { tag } if (encoding_view::TAG_ENCODING..=encoding_view::TAG_ENCODING_ADD).contains(&tag.0) => self.encoding_click(tag.0),
            InputAction::Click { tag } if (history_view::TAG_HISTORY..history_view::TAG_HISTORY_ROW + 8).contains(&tag.0) => self.history_click(tag.0),
            InputAction::Click { tag } if (tt_hint_tool::TAG_CMD_TAB..tt_hint_tool::TAG_CMD_END).contains(&tag.0) => self.command_click(tag.0),
            InputAction::Click { tag } if (instruct_tool::TAG_TT_WHAT..instruct_tool::TAG_TT_LINE + 20).contains(&tag.0) || (instruct_tool::TAG_TT_POINT..4000).contains(&tag.0) => self.instruct_click(tag.0),
            InputAction::Click { tag } if (shell::TAG_LINK..shell::TAG_LINK + 4).contains(&tag.0) => self.link_click((tag.0 - shell::TAG_LINK) as usize),
            InputAction::Click { tag } if (line_view::TAG_LINE..line_view::TAG_LINE_END).contains(&tag.0) => self.line_click(tag.0),
            InputAction::Click { tag } if (parts_view::TAG_PARTS..parts_view::TAG_PARTS_END).contains(&tag.0) => self.parts_click(tag.0),
            InputAction::Click { tag } if (shapes_view::TAG_SHAPES..shapes_view::TAG_SHAPES_END).contains(&tag.0) => self.shapes_click(tag.0),
            InputAction::Click { tag } if (shapes_view::TAG_MENU..shapes_view::TAG_MENU_END).contains(&tag.0) => self.menu_click(tag.0),
            InputAction::Cancel { tag } if Self::is_shape_row(tag.0) => {
                self.drop_shape();
            }
            InputAction::ContextMenu { tag, x, y } => self.open_menu(tag, x, y),
            InputAction::Click { tag } if (live_card::TAG_LIVE..live_card::TAG_LIVE_END).contains(&tag.0) => self.live_click(tag.0),
            InputAction::Click { tag } if (smart_card::TAG_SMART..TAG_LAYER_REDRAW).contains(&tag.0) => self.smart_click(tag.0),
            InputAction::Click { tag } if (curve_aids::TAG_SVG..2400).contains(&tag.0) => self.aid_click(tag.0),
            InputAction::Click { tag } if (steps_view::TAG_STEPS_TOGGLE..1900).contains(&tag.0) => self.steps_click(tag.0),
            InputAction::Click { tag } if (compare_view::TAG_COMPARE_TOGGLE..shell::TAG_PALETTE_OPEN).contains(&tag.0) => self.compare_click(tag.0),
            // The manual and the guide lie over everything else.
            InputAction::Click { tag } if (onboarding::TAG_ONBOARD_OPEN..docs_view::TAG_DOCS_END).contains(&tag.0) => {
                let _ = self.click_docs(tag.0) || self.click_onboarding(tag.0);
            }
            InputAction::Scroll { .. } if self.overlay_open() => {}
            InputAction::Click { tag } if (shell::TAG_PALETTE_OPEN..3000).contains(&tag.0) => return self.shell_click(tag.0),
            InputAction::Scroll { dy, .. } if self.shell_scroll(dy) => {}
            InputAction::Press { tag } => {
                if tag.0 == TAG_TITLEBAR_DRAG {
                    return Some(WindowAction::DragWindow);
                }
                if (TAG_VAR_AXIS_BASE..TAG_VAR_AXIS_BASE + 6).contains(&tag.0) {
                    self.slide_axis((tag.0 - TAG_VAR_AXIS_BASE) as usize, self.pointer.0);
                }
                if (color_tool::TAG_CHANNEL_BASE..color_tool::TAG_CHANNEL_BASE + 4).contains(&tag.0) {
                    self.project.push_undo();
                    self.slide_channel((tag.0 - color_tool::TAG_CHANNEL_BASE) as usize, self.pointer.0);
                }
                self.press_paint(tag.0);
                if (shell::TAG_BALL..shell::TAG_BALL + 2 * crate::metaball::MOST as u32).contains(&tag.0) {
                    self.project.push_undo();
                }
                self.press_sketch_slider(tag.0);
                self.press_aid(tag.0);
                self.press_smart(tag.0);
                self.press_box(tag.0);
                self.press_mesh(tag.0);
                self.press_anchor(tag.0);
                if let Some(nref) = decode_node_tag(tag) {
                    self.pick_part(None);
                    self.press_node(nref);
                }
            }
            InputAction::DoubleClick { tag } => self.double_click(tag),
            InputAction::Click { tag } => {
                // A click elsewhere ends typing in the sidebar, the proof and the coordinates.
                (self.shell.side_typing, self.shell.proof_typing, self.shell.coord, self.instruct.typing) = (false, false, None, false);
                self.shell.link = None;
                self.drop_part();
                if !(parts_view::TAG_PARTS..parts_view::TAG_PARTS_END).contains(&tag.0) {
                    self.parts.field = None;
                }
                self.shapes.field = None;
                match tag.0 {
                    TAG_WIN_MINIMIZE => return Some(WindowAction::Minimize),
                    TAG_WIN_MAXIMIZE => return Some(WindowAction::ToggleMaximize),
                    TAG_WIN_CLOSE => return self.leave_for(file_guard::Ask::Close),
                    file_guard::TAG_FILE_NEW => return self.leave_for(file_guard::Ask::New),
                    TAG_THEME_TOGGLE => {
                        self.theme_mode = self.theme_mode.toggle();
                        self.status_hint = format!("Theme: {} Studio", self.theme_mode.label());
                        let (cx, cy) = self.last_theme_btn_center;
                        return Some(WindowAction::ThemeRipple { cx, cy });
                    }
                    TAG_FILE_OPEN => {
                        let _ = self.open_project_interactive();
                    }
                    TAG_FILE_SAVE => {
                        let _ = self.save_project_interactive(false);
                    }
                    1001 => {
                        self.tab = WorkspaceTab::GlyphStudio;
                        self.status_hint = "Workspace: Glyph Studio".into();
                    }
                    1002 => {
                        self.tab = WorkspaceTab::VariationsSigma;
                        self.status_hint = "Workspace: Variations & Sigma".into();
                    }
                    1003 => {
                        self.tab = WorkspaceTab::Superkerning;
                        self.status_hint = "Workspace: Superkerning".into();
                    }
                    1004 => {
                        self.tab = WorkspaceTab::NotepadSpecimen;
                        self.status_hint = "Workspace: Notepad Specimen".into();
                    }
                    1005 => {
                        self.tab = WorkspaceTab::CodeMode;
                        self.status_hint = "Workspace: Code Mode (Typed Agent SDK)".into();
                    }
                    1007 => {
                        self.tab = WorkspaceTab::Features;
                        let n = crate::features::feature_list(&self.project.layout).len();
                        self.status_hint = format!("Workspace: Features ({} features)", n);
                    }
                    1008 => {
                        self.tab = WorkspaceTab::Actions;
                        self.select_action(self.act_sel);
                        self.status_hint = format!("Workspace: Actions ({} actions)", crate::actions::ACTIONS.len());
                    }
                    t if (TAG_ACTION_ROW_BASE..TAG_ACTION_PREV).contains(&t) => {
                        let at = self.act_page * self.act_rows.max(1) + (t - TAG_ACTION_ROW_BASE) as usize;
                        if let Some(&i) = self.group_actions().get(at) {
                            self.select_action(i);
                        }
                    }
                    t if (TAG_ACTION_GROUP_BASE..TAG_ACTION_GROUP_BASE + 20).contains(&t) => {
                        self.act_group = ((t - TAG_ACTION_GROUP_BASE) as usize).min(action_groups().len() - 1);
                        self.select_action(self.group_actions()[0]);
                    }
                    t if (400..guide_view::TAG_GUIDE_END).contains(&t) => self.guide_click(t),
                    t if (341..info_form::TAG_INFO_END).contains(&t) => self.info_click(t),
                    TAG_ACTION_PREV => self.act_page = self.act_page.saturating_sub(1),
                    TAG_ACTION_NEXT => self.act_page += 1,
                    TAG_ACTION_RUN => drop(self.run_selected_action()),
                    TAG_ACTION_SCOPE => self.act_all = !self.act_all,
                    t if (TAG_FEATURE_ROW_BASE..TAG_FEATURE_LIST_PREV).contains(&t) => {
                        self.select_feature(self.feat_page * self.feat_rows.max(1) + (t - TAG_FEATURE_ROW_BASE) as usize);
                    }
                    TAG_FEATURE_LIST_PREV => self.feat_page = self.feat_page.saturating_sub(1),
                    TAG_FEATURE_LIST_NEXT => self.feat_page += 1,
                    TAG_FEATURE_RULES_PREV => self.feat_rule_page = self.feat_rule_page.saturating_sub(1),
                    TAG_FEATURE_RULES_NEXT => self.feat_rule_page += 1,
                    TAG_FEATURE_ADD => self.add_feature_rule(),
                    TAG_FEATURE_OPEN => {
                        let _ = self.open_project_interactive();
                    }
                    TAG_FEATURE_SAVE => {
                        let path = format!("{}/{}.fea", self.export_dir.trim_end_matches('/'), self.project.family_name.replace(' ', ""));
                        self.status_hint = match crate::project_io::save_text(&crate::opentype::generate_opentype_fea(&self.project), std::path::Path::new(&path)) {
                            Ok(_) => format!("Feature code saved to {}", path),
                            Err(e) => format!("Could not save feature code: {}", e),
                        };
                    }
                    TAG_FEATURE_REMOVE => {
                        let list = crate::features::feature_list(&self.project.layout);
                        if let Some(f) = list.get(self.feat_sel) {
                            self.project.push_undo();
                            crate::features::remove_feature(&mut self.project.layout, f.pos, f.index);
                            self.status_hint = format!("Removed feature {}", f.tag);
                            self.feat_cache.0.clear();
                            self.feat_rule_page = 0;
                        }
                    }
                    1006 => {
                        self.tab = WorkspaceTab::FontMap;
                        self.status_hint = format!(
                            "Workspace: Font Map ({} glyphs)",
                            self.project.glyphs.len()
                        );
                    }
                    TAG_RUN_CODEMODE => {
                        let rep = codemode::execute_script(&mut self.project, &self.codemode_script);
                        // The script looked after the links; it may also have opened another font.
                        self.links = crate::links::Watch::new(&self.project);
                        self.status_hint = if rep.ok {
                            format!(
                                "Code Mode OK: {} ops in {:.1}us",
                                rep.ops_executed, rep.elapsed_us
                            )
                        } else {
                            format!("Code Mode rolled back: {:?}", rep.error)
                        };
                        self.last_codemode_report = Some(rep);
                        self.read_keys();
                    }
                    TAG_CANVAS_SURFACE => {
                        self.finish_canvas_gesture();
                    }
                    TAG_EDIT_UNDO => {
                        self.status_hint = if self.step_history(false) { "Undo applied".into() } else { "Nothing to undo".into() };
                    }
                    TAG_EDIT_REDO => {
                        self.status_hint = if self.step_history(true) { "Redo applied".into() } else { "Nothing to redo".into() };
                    }
                    TAG_KERN_DEC => {
                        self.nudge_inline_kern(-10);
                    }
                    TAG_KERN_INC => {
                        self.nudge_inline_kern(10);
                    }
                    TAG_KERN_CYCLE_PAIR => {
                        let partners = crate::kern_groups::partners(&self.project, &self.active_glyph);
                        let at = partners.iter().position(|c| *c == self.kern_pair_right);
                        if let Some(next) = partners.get(at.map_or(0, |i| (i + 1) % partners.len())) {
                            self.kern_pair_right = next.clone();
                        }
                        self.status_hint = format!(
                            "Inline Kerning Pair: {} + {}",
                            self.active_glyph, self.kern_pair_right
                        );
                    }
                    t if (TAG_FONTMAP_FILTER_BASE..TAG_FONTMAP_FILTER_BASE + 6).contains(&t) => {
                        let idx = (t - TAG_FONTMAP_FILTER_BASE) as usize;
                        self.font_map_filter = FontMapFilter::ALL[idx];
                        self.font_map_page = 0;
                        self.status_hint =
                            format!("Font Map Filter: {}", self.font_map_filter.label());
                    }
                    export_ui::TAG_PROFILE_NEW..=1764 | export_ui::TAG_PROFILE_MORE => self.profile_click(tag.0),
                    keys_ui::TAG_SET_KEY => self.wait_for_key(),
                    filter_bar::TAG_FILTER_SAVE..=1759 => self.filter_click(tag.0),
                    TAG_FONTMAP_PREV => {
                        if self.font_map_page > 0 {
                            self.font_map_page -= 1;
                        }
                        self.status_hint = format!("Font Map Page {}", self.font_map_page + 1);
                    }
                    TAG_FONTMAP_NEXT => {
                        self.font_map_page += 1;
                        self.status_hint = format!("Font Map Page {}", self.font_map_page + 1);
                    }
                    TAG_FONTMAP_CLEAR_SEARCH => {
                        self.font_map_query.clear();
                        self.font_map_page = 0;
                        self.status_hint = "Font Map search cleared".into();
                    }
                    t if (TAG_FONTMAP_CELL_BASE..TAG_FONTMAP_CELL_BASE + 64).contains(&t) => {
                        let idx = (t - TAG_FONTMAP_CELL_BASE) as usize;
                        if self.add_slot(idx) {
                        } else if let Some(gname) = self.font_map_visible_glyphs.get(idx).cloned() {
                            self.active_glyph = gname.clone();
                            self.selected_node = None;
                            self.pen_active_contour = None;
                            self.tab = WorkspaceTab::GlyphStudio;
                            self.status_hint = format!("Opened glyph `{}` from Font Map", gname);
                        }
                    }
                    TAG_ZOOM_FIT => (self.zoom, self.pan) = (1.0, (0.0, 0.0)),
                    1101 => {
                        self.quick_preview_on_drag = !self.quick_preview_on_drag;
                        self.status_hint = format!(
                            "Quick Preview on Drag: {}",
                            if self.quick_preview_on_drag { "ON" } else { "OFF" }
                        );
                    }
                    1102 => {
                        self.snapping_enabled = !self.snapping_enabled;
                        self.status_hint = format!(
                            "Snapping: {}",
                            if self.snapping_enabled { "ON (10u)" } else { "OFF" }
                        );
                    }
                    1103 => {
                        self.thickness_rainbow = !self.thickness_rainbow;
                        self.status_hint = format!(
                            "Thickness Rainbow: {}",
                            if self.thickness_rainbow { "ON" } else { "OFF" }
                        );
                    }
                    1106 => self.background_button(),
                    1107 => self.shell.comb = !self.shell.comb,
                    grid_view::TAG_GRID => self.toggle_grid(),
                    TAG_ALL_MASTERS => {
                        self.shell.all_masters = !self.shell.all_masters;
                        self.tab = WorkspaceTab::GlyphStudio;
                        self.status_hint = match (self.shell.all_masters, self.project.masters.len()) {
                            (true, 0 | 1) => "All masters: ON (this font has only one)".to_string(),
                            (on, _) => format!("All masters: {}", if on { "ON" } else { "OFF" }),
                        };
                    }
                    1104 => {
                        self.color_code_elements = !self.color_code_elements;
                        self.status_hint = format!(
                            "Element Color Coding: {}",
                            if self.color_code_elements { "ON" } else { "OFF" }
                        );
                    }
                    TAG_LAYER_ADD | TAG_LAYER_REMOVE | TAG_LAYER_REDRAW => {
                        let (glyph, master) = (self.active_glyph.clone(), self.active_master.clone());
                        self.project.push_undo();
                        self.selected_node = None;
                        self.selected_nodes.clear();
                        self.pen_active_contour = None;
                        let done = if tag.0 == TAG_LAYER_ADD {
                            crate::instances::add_layer(&mut self.project, &glyph, &master).map(|_| format!("{} is drawn in {} now", glyph, master))
                        } else if tag.0 == TAG_LAYER_REDRAW {
                            crate::actions::run(&mut self.project, "reinterpolate", &master, &[glyph])
                        } else {
                            crate::instances::remove_layer(&mut self.project, &glyph, &master).map(|_| format!("{} follows the other masters in {}", glyph, master))
                        };
                        self.status_hint = done.unwrap_or_else(|e| {
                            self.project.undo_stack.pop();
                            e
                        });
                    }
                    t if (TAG_MASTER_BASE..TAG_MASTER_BASE + 32).contains(&t) => {
                        let idx = (t - TAG_MASTER_BASE) as usize;
                        if let Some(m) = self.project.masters.get(idx) {
                            self.active_master = m.name.clone();
                            self.selected_node = None;
                            self.status_hint = format!("Active Master: {}", self.active_master);
                        }
                    }
                    t if (TAG_GLYPH_BASE..TAG_GLYPH_BASE + 8).contains(&t) => {
                        match t - TAG_GLYPH_BASE {
                            0 => self.step_glyph(-1),
                            1 => self.step_glyph(1),
                            _ => {
                                self.tab = WorkspaceTab::FontMap;
                                self.status_hint = "Pick a glyph in the Font Map".into();
                            }
                        }
                    }
                    1400 => {
                        self.apply_repeatable(RepeatableCommand::StemDelta {
                            delta: 10.0,
                            edit_across_glyphs: self.edit_across_glyphs,
                        });
                    }
                    1401 => {
                        self.apply_repeatable(RepeatableCommand::ApplySmartCorner {
                            radius: 18.0,
                            g2: 0.75,
                        });
                    }
                    1402 => {
                        self.apply_repeatable(RepeatableCommand::ApplyInkTrap {
                            depth: 26.0,
                            width: 24.0,
                        });
                    }
                    1403 => {
                        self.apply_repeatable(RepeatableCommand::Oblique {
                            angle_deg: 10.0,
                            width_comp: 0.98,
                        });
                    }
                    TAG_EXPORT_TTF => {
                        self.export_font("ttf");
                    }
                    TAG_EXPORT_OTF => {
                        self.export_font("otf");
                    }
                    TAG_EXPORT_WOFF2 => {
                        self.export_font("woff2");
                    }
                    TAG_EXPORT_VF => {
                        self.export_font("vf");
                    }
                    TAG_EXPORT_VF_OTF => {
                        self.export_font("vf-otf");
                    }
                    1404 => {
                        let target = self.active_master.clone();
                        let g = self.active_glyph.clone();
                        if self.project.paste_special(
                            &g,
                            "Regular",
                            &target,
                            PasteSpecialMask::METRICS_AND_ANCHORS,
                        ) {
                            self.status_hint =
                                format!("Paste Special (Metrics+Anchors) -> {}", target);
                        }
                    }
                    1500 => {
                        self.superkerning_view = SuperkerningView::TableView;
                        self.status_hint = "Superkerning View: Table".into();
                    }
                    1501 => {
                        self.superkerning_view = SuperkerningView::SimplePreview;
                        self.status_hint = "Superkerning View: Simple Preview".into();
                    }
                    1502 => {
                        self.superkerning_view = SuperkerningView::DetailedPreview;
                        self.status_hint =
                            "Superkerning View: Detailed Preview (Class Overlay)".into();
                    }
                    1503 => {
                        self.spacing_algo = match self.spacing_algo {
                            SpacingAlgorithm::NeuralHeuristic => SpacingAlgorithm::Optical,
                            SpacingAlgorithm::Optical => SpacingAlgorithm::NeuralHeuristic,
                        };
                        self.status_hint = format!("Auto-Kern Engine: {:?}", self.spacing_algo);
                    }
                    1504 => {
                        let pairs: Vec<(String, String)> = self.kern_list().into_iter().cloned().collect();
                        adjust_kerning_group(&mut self.project, &self.active_master, &pairs, -10);
                        self.status_hint = format!("{} listed pairs changed by -10", pairs.len());
                    }
                    TAG_NOTEPAD_TEXT => (self.notepad_on_features, self.caret_back) = (false, 0),
                    TAG_NOTEPAD_FEATURES => (self.notepad_on_features, self.caret_back) = (true, 0),
                    TAG_VAR_ADD_MASTER | TAG_VAR_ADD_INSTANCE | TAG_VAR_EXPORT => self.var_button(tag.0),
                    t if (TAG_VAR_ROW_BASE..TAG_VAR_ROW_BASE + 100).contains(&t) => {
                        if let Some((name, at, is_master)) = self.var_rows().into_iter().nth((t - TAG_VAR_ROW_BASE) as usize) {
                            self.status_hint = format!("{}: {}", name, crate::instances::location_text(&at));
                            self.var_loc = at;
                            if is_master {
                                self.active_master = name;
                            }
                        }
                    }
                    t @ 450..=499 if self.tab == WorkspaceTab::Superkerning => self.group_click(t),
                    TAG_KERN_PREV => self.kern_page = self.kern_page.saturating_sub(1),
                    TAG_KERN_NEXT => self.kern_page += 1,
                    TAG_KERN_MINUS => self.change_kerning(-5),
                    TAG_KERN_PLUS => self.change_kerning(5),
                    TAG_KERN_REMOVE => self.remove_kerning(),
                    TAG_KERN_SUGGEST => self.suggest_kerning(),
                    TAG_KERN_SET => self.set_kerning_typed(),
                    t if (TAG_KERN_ROW_BASE..TAG_KERN_ROW_BASE + 80).contains(&t) => {
                        let i = self.kern_page * self.kern_rows.max(1) + (t - TAG_KERN_ROW_BASE) as usize;
                        self.kern_sel = self.kern_list().get(i).map(|p| (*p).clone());
                    }
                    t if (hint_tool::TAG_HINT_AUTO..color_tool::TAG_COLOR_SPLIT).contains(&t) => self.hint_button(t),
                    t if (color_tool::TAG_COLOR_SPLIT..color_tool::TAG_CHANNEL_BASE).contains(&t) => self.color_button(t),
                    t if (color_tool::TAG_FILL_BASE..color_tool::TAG_RAMP).contains(&t) => self.fill_button(t),
                    t if (sketch_tool::TAG_SKETCH_DRAW..sketch_tool::TAG_SKETCH_SLIDER).contains(&t) => self.sketch_button(t),
                    t if (shell::TAG_RECENT..shell::TAG_RECENT + shell::RECENT as u32).contains(&t) => {
                        if let Some(name) = self.recent.get((t - shell::TAG_RECENT) as usize).cloned() {
                            self.show_glyph(name);
                        }
                    }
                    t if t == shell::TAG_PROPOSAL || t == shell::TAG_PROPOSAL + 1 => self.proposal_click(t == shell::TAG_PROPOSAL),
                    t if (TAG_TOOL_BASE..TAG_TOOL_BASE + ActiveTool::ALL.len() as u32).contains(&t) => {
                        let idx = (t - TAG_TOOL_BASE) as usize;
                        self.tool = ActiveTool::ALL[idx];
                        self.status_hint = format!("Tool: {}", self.tool.full_name());
                    }
                    _ => {}
                }
            }
            // Released off the widget, as after a drag that snapped away from the pointer.
            InputAction::Cancel { .. } => {
                self.dragging_node = None;
                self.drop_part();
                self.drop_tunni();
            }
            InputAction::Scroll { dy, .. } if self.checks.open => self.turn_check_page(if dy < 0 { 1 } else { -1 }),
            InputAction::Scroll { .. } if self.history.open || self.encoding.choosing => {}
            InputAction::Scroll { dx, dy } => {
                if self.tab == WorkspaceTab::Superkerning {
                    let pages = self.kern_list().len().div_ceil(self.kern_rows.max(1)).max(1);
                    self.kern_page = if dy < 0 { (self.kern_page + 1).min(pages - 1) } else { self.kern_page.saturating_sub(1) };
                } else if self.tab == WorkspaceTab::FontMap {
                    if dy < 0 {
                        self.font_map_page += 1;
                    } else if self.font_map_page > 0 {
                        self.font_map_page -= 1;
                    }
                    self.status_hint = format!("Font Map Page {}", self.font_map_page + 1);
                } else {
                    let factor = if dy > 0 { 1.08 } else { 0.92 };
                    let old = self.zoom;
                    self.zoom = (self.zoom * if dy == 0 { 1.0 } else { factor }).clamp(0.3, 24.0);
                    // The point under the mouse stays where it is; sideways scrolling moves the canvas.
                    let t = self.last_canvas_transform;
                    let k = 1.0 - self.zoom / old;
                    if self.tab == WorkspaceTab::GlyphStudio && self.pointer != (0.0, 0.0) {
                        self.pan.0 += (self.pointer.0 - t.origin_x) * k;
                        self.pan.1 += (self.pointer.1 - t.baseline_y) * k;
                    }
                    self.pan.0 += dx as f32;
                    self.status_hint = format!("Canvas Zoom: {:.0}%", self.zoom * 100.0);
                }
            }
            _ => {}
        }
        None
    }

    fn snap_pt(&self, pt: Pt) -> Pt {
        self.snap_to(pt, &[]).0
    }

    /// Snap to guides, metric lines, the sidebearings and `nodes` within a few pixels, else to
    /// the design grid. Also returns the lines it snapped to. Off: whole units only.
    fn snap_to(&self, pt: Pt, nodes: &[Pt]) -> (Pt, (Option<f32>, Option<f32>)) {
        if !self.snapping_enabled {
            return (Pt::new(pt.x.round(), pt.y.round()), (None, None));
        }
        let mut xs = vec![0.0];
        let mut ys = vec![0.0];
        if let Some(l) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.layers.get(&self.active_master)) {
            xs.push(l.advance_width);
            for g in l.guides.iter().chain(self.project.font_guides.iter().filter(|g| g.shows_in(&self.active_master))) {
                match g.orientation {
                    GuideOrientation::Horizontal => ys.push(g.origin.y),
                    GuideOrientation::Vertical => xs.push(g.origin.x),
                    GuideOrientation::Diagonal => {}
                }
            }
        }
        if let Some(m) = self.project.master(&self.active_master) {
            ys.extend([m.metrics.ascender, m.metrics.cap_height, m.metrics.x_height, m.metrics.descender]);
        }
        xs.extend(nodes.iter().map(|n| n.x));
        ys.extend(nodes.iter().map(|n| n.y));
        let reach = 6.0 / self.last_canvas_transform.scale.abs().max(1e-5);
        let near = |v: f32, list: &[f32]| list.iter().copied().filter(|t| (t - v).abs() <= reach).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
        if let Some(on) = self.slanted_guide(pt, reach).filter(|_| near(pt.x, &xs).is_none() && near(pt.y, &ys).is_none()) {
            return (on, (None, None));
        }
        let own = self.design_grid();
        let grid = |v: f32| own.round(v);
        let (mx, my) = (near(pt.x, &xs), near(pt.y, &ys));
        (Pt::new(mx.unwrap_or_else(|| grid(pt.x)), my.unwrap_or_else(|| grid(pt.y))), (mx, my))
    }

    /// Undo or redo, and forget what pointed into the replaced state.
    fn step_history(&mut self, forward: bool) -> bool {
        let done = if forward { self.project.redo() } else { self.project.undo() };
        if done {
            self.links = crate::links::Watch::new(&self.project);
            self.selected_node = None;
            self.selected_nodes.clear();
            self.pick_part(None);
            self.pen_active_contour = None;
            self.feat_cache.0.clear();
            self.proof = None;
            self.steps.forget();
            if !self.project.glyphs.contains_key(&self.active_glyph) {
                self.active_glyph = self.project.glyphs.keys().next().cloned().unwrap_or_default();
            }
        }
        done
    }

    // ---- Kerning page -----------------------------------------------------------

    /// Pairs whose names contain every typed word.
    fn kern_list(&self) -> Vec<&(String, String)> {
        let words: Vec<String> = self.kern_input.split_whitespace().filter(|w| w.parse::<i32>().is_err()).map(|w| w.to_lowercase()).collect();
        self.project
            .kerning_pairs
            .keys()
            .filter(|(l, r)| match words.as_slice() {
                [] => true,
                [one] => l.to_lowercase().contains(one) || r.to_lowercase().contains(one),
                [a, b, ..] => l.to_lowercase().contains(a) && r.to_lowercase().contains(b),
            })
            .collect()
    }

    /// The selected pair, else the first one listed.
    fn kern_current(&self) -> Option<(String, String)> {
        self.kern_sel.clone().filter(|p| self.project.kerning_pairs.contains_key(p)).or_else(|| self.kern_list().first().map(|p| (*p).clone()))
    }

    /// Enter: `A V -60` sets a pair (glyph or class names); a number alone sets the selected one.
    fn set_kerning_typed(&mut self) {
        if self.groups.on {
            return self.type_group();
        }
        let words: Vec<String> = self.kern_input.split_whitespace().map(|w| w.to_string()).collect();
        let (pair, value) = match words.as_slice() {
            [v] if v.parse::<i32>().is_ok() => (self.kern_current(), v.parse().unwrap_or(0)),
            [l, r, v] if v.parse::<i32>().is_ok() => (Some((l.clone(), r.clone())), v.parse().unwrap_or(0)),
            _ => {
                self.status_hint = "Type a pair and a value, such as: A V -60".into();
                return;
            }
        };
        let Some(pair) = pair else {
            self.status_hint = "Select a pair first, or type one: A V -60".into();
            return;
        };
        if let Some(n) = [&pair.0, &pair.1].into_iter().find(|n| !self.project.glyphs.contains_key(*n) && self.project.kerning_class(n).is_none()) {
            self.status_hint = format!("There is no glyph or kerning class named `{}`", n);
            return;
        }
        self.project.push_undo();
        self.status_hint = format!("Kerning {} {} set to {:+}", pair.0, pair.1, value);
        self.project.set_kern(&self.active_master, pair.clone(), value);
        self.kern_sel = Some(pair);
        self.kern_input.clear();
        self.kern_page = 0;
    }

    fn step_kerning_row(&mut self, delta: isize) {
        if self.groups.on {
            return self.step_group(delta);
        }
        let list = self.kern_list();
        let cur = self.kern_current();
        let at = cur.and_then(|c| list.iter().position(|p| **p == c)).unwrap_or(0);
        let to = (at as isize + delta).clamp(0, list.len().max(1) as isize - 1) as usize;
        let next = list.get(to).map(|p| (*p).clone());
        self.kern_page = to / self.kern_rows.max(1);
        self.kern_sel = next;
    }

    fn change_kerning(&mut self, delta: i32) {
        if self.groups.on {
            return;
        }
        if let Some(p) = self.kern_current() {
            adjust_kerning_group(&mut self.project, &self.active_master, std::slice::from_ref(&p), delta);
            self.status_hint = format!("Kerning {} {} is {:+}", p.0, p.1, self.project.kern_value(&self.active_master, &p));
            self.kern_sel = Some(p);
        }
    }

    fn remove_kerning(&mut self) {
        if self.groups.on {
            return self.delete_chosen_group();
        }
        if let Some(p) = self.kern_current() {
            self.step_kerning_row(1);
            self.project.push_undo();
            self.project.remove_kern(&p);
            self.status_hint = format!("Kerning {} {} removed", p.0, p.1);
        }
    }

    /// Glyphs a side of a pair stands for.
    fn kern_members(&self, side: &str) -> Vec<String> {
        self.project.kerning_class(side).cloned().unwrap_or_else(|| vec![side.to_string()])
    }

    fn suggest_kerning(&mut self) {
        let Some(p) = self.kern_current() else { return };
        let layer = |side: &str| {
            let g = self.kern_members(side).into_iter().find(|n| self.project.glyphs.contains_key(n))?;
            let l = self.project.glyphs[&g].layers.get(&self.active_master)?;
            Some(crate::ttf_compiler::flatten_layer_components(&self.project, l, &self.active_master))
        };
        let (Some(l), Some(r)) = (layer(&p.0), layer(&p.1)) else { return };
        let upm = self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm);
        let dirs = crate::kern_groups::Directions::new(&self.project);
        let (l, r) = if dirs.pair(&self.project, &p.0, &p.1) { (r, l) } else { (l, r) };
        let v = suggest_kerning_pair(&l, &r, 140.0 * upm / 2048.0, self.spacing_algo);
        self.project.push_undo();
        self.project.set_kern(&self.active_master, p.clone(), v);
        self.status_hint = format!("Suggested kerning {} {}: {:+}", p.0, p.1, v);
        self.kern_sel = Some(p);
    }

    /// Open a `.vfj`, `.ttf`, `.ufo`, or `.glyphspackage` project directly by path.
    pub fn open_project_path(&mut self, path: &str) -> Result<String, String> {
        let p = std::path::Path::new(path);
        if path.to_ascii_lowercase().ends_with(".fea") {
            // Feature code goes into the open font.
            self.project.push_undo();
            let line = crate::fea::replace_from_file(&mut self.project, p).inspect_err(|e| {
                self.project.undo_stack.pop();
                self.status_hint = e.clone();
            })?;
            self.feat_cache.0.clear();
            (self.tab, self.feat_page, self.feat_rule_page) = (WorkspaceTab::Features, 0, 0);
            self.select_feature(0);
            self.status_hint = format!("Feature code read: {}", line);
            return Ok(p.file_name().and_then(|s| s.to_str()).unwrap_or(path).to_string());
        }
        if path.to_ascii_lowercase().ends_with(".bdf") {
            // Bitmaps go behind the glyphs of the open font.
            self.project.push_undo();
            let names: Vec<String> = self.project.glyphs.keys().cloned().collect();
            let said = crate::bdf::background(&mut self.project, path, &names).inspect_err(|e| {
                self.project.undo_stack.pop();
                self.status_hint = e.clone();
            })?;
            (self.show_background, self.status_hint, self.tab) = (true, said.clone(), WorkspaceTab::GlyphStudio);
            return Ok(said);
        }
        if crate::vector_import::is_artwork(path) {
            return self.import_svg_path(path);
        }
        let mut proj = crate::formats_io::open_any(p)?;
        let notes = std::mem::take(&mut proj.notes);

        let count = proj.glyphs.len();
        self.show_project(proj, Some(path.to_string()));
        let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or(path).to_string();
        self.last_export_status = format!("Opened {} ({} glyphs)", fname, count);
        self.status_hint = match notes.as_slice() {
            [] => format!("Opened {} ({} glyphs)", fname, count),
            [note] => format!("Opened {}. Warning: {}", fname, note),
            [note, rest @ ..] => format!("Opened {}. Warning: {} (and {} more)", fname, note, rest.len()),
        };
        Ok(fname)
    }

    fn open_after_asking(&mut self, path: &str) -> Result<String, String> {
        // Feature code and artwork go into the open font, so nothing is dropped.
        let into = path.to_ascii_lowercase();
        if into.ends_with(".fea") || into.ends_with(".bdf") || crate::vector_import::is_artwork(&into) || !self.unsaved() {
            return self.open_project_path(path);
        }
        self.leave_for(file_guard::Ask::Open(path.to_string()));
        Err("The open font has unsaved changes".into())
    }

    /// Trigger a native OS Open dialog (`zenity` / `kdialog` / `osascript`),
    /// or honor `GLYPHFORGE_OPEN_PATH` for deterministic CLI/automated workflows.
    pub fn open_project_interactive(&mut self) -> Result<String, String> {
        if let Ok(env_path) = std::env::var("GLYPHFORGE_OPEN_PATH") {
            if !env_path.trim().is_empty() {
                return self.open_after_asking(env_path.trim());
            }
        }
        match pick_native_open_path("Open Font or Project — GlyphForge", "Fonts and sources | *.gforge *.vfj *.ttf *.otf *.ttc *.otc *.woff *.woff2 *.glyphs *.glyphspackage *.ufo *.designspace *.fontra *.pfb *.pfa *.fea *.svg *.pdf *.ai *.eps *.bdf") {
            Some(path) => self.open_after_asking(&path),
            None => {
                self.status_hint = "Open canceled".into();
                Err("Open canceled".into())
            }
        }
    }

    /// Save the active project as a `.ufo` v3 directory or `.glyphspackage` bundle.
    pub fn save_project_path(&mut self, path: &str) -> Result<(String, usize), String> {
        self.info_commit();
        self.settle_links();
        let master = crate::smart::home(&self.project, &self.active_master).to_string();
        let lower = path.to_ascii_lowercase();
        let as_source = crate::formats_io::save_source(&self.project, &master, std::path::Path::new(path))?;
        let (target, count) = if let Some(n) = as_source {
            (std::path::PathBuf::from(path), n)
        } else {
            // Native project: every master, kerning, classes, features and font info.
            let target_str = if lower.ends_with(".gforge") { path.to_string() } else { format!("{}.gforge", path) };
            let p = std::path::PathBuf::from(&target_str);
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            crate::project_io::save_project(&self.project, &p)?;
            (p, self.project.glyphs.len())
        };
        let target_str = target.to_string_lossy().to_string();
        let fname = target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&target_str)
            .to_string();
        self.current_project_path = Some(target_str);
        self.mark_saved();
        self.last_export_status = format!("Saved {} ({} glyphs)", fname, count);
        let lost = crate::formats_io::not_kept(&self.project, &target);
        self.status_hint = if lost.is_empty() { format!("Saved project {} ({} glyphs)", fname, count) } else { format!("Saved {} without {}", fname, lost.join("; ")) };
        if let Some(w) = crate::formats_io::source_warning(&self.project).filter(|_| as_source.is_some()) {
            self.status_hint = format!("Saved {}, but {}", fname, w);
        }
        if let Some(t) = crate::font_info::left_behind(&self.project, &target) {
            self.status_hint = format!("Saved {}; {}", fname, t);
        }
        Ok((fname, count))
    }

    /// Save the active project (`Ctrl+S`). Re-saves directly in place when the current
    /// project is already a `.ufo` or `.glyphspackage`, honors `GLYPHFORGE_SAVE_PATH`,
    /// or opens the native OS Save dialog.
    pub fn save_project_interactive(&mut self, force_dialog: bool) -> Result<(String, usize), String> {
        if let Ok(env_path) = std::env::var("GLYPHFORGE_SAVE_PATH") {
            if !env_path.trim().is_empty() {
                return self.save_project_path(env_path.trim());
            }
        }
        if !force_dialog {
            if let Some(cur) = self.current_project_path.clone() {
                let lower = cur.to_ascii_lowercase();
                if lower.ends_with(".gforge") {
                    return self.save_project_path(&cur);
                }
            }
        }
        let default_name = format!(
            "{}/{}.gforge",
            self.export_dir.trim_end_matches('/'),
            self.project.family_name.replace(' ', "")
        );
        if std::env::var("GLYPHFORGE_NO_DIALOG").ok().as_deref() == Some("1") {
            return self.save_project_path(&default_name);
        }
        match pick_native_save_path(&default_name, "Save GlyphForge Project (.gforge)") {
            Some(path) => self.save_project_path(&path),
            None => {
                self.status_hint = "Save canceled".into();
                Err("Save canceled".into())
            }
        }
    }

    pub fn nudge_inline_kern(&mut self, delta: i32) {
        self.project.push_undo();
        self.kern_canvas_pair(self.canvas_pair().0 + delta);
    }

    /// Mouse press on the Glyph Studio canvas for live Pen, Knife, Power Brush, and Inline Kerning tools.
    fn press_canvas(&mut self, x: f32, y: f32) -> bool {
        if self.press_tunni(x, y) || self.press_guide(x, y) || self.press_neighbour(x, y) {
            return true;
        }
        if self.project.glyphs.contains_key(&self.active_glyph) && self.active_layer_mut().is_none() {
            self.status_hint = format!("{} is not drawn in {} yet: press the button below it first", self.active_glyph, self.active_master);
            return false;
        }
        if self.press_segment(x, y) {
            return true;
        }
        let pt = self.snap_pt(self.last_canvas_transform.to_font(x, y));
        match self.tool {
            ActiveTool::Hints => self.press_hint(x, y),
            ActiveTool::Colour => self.press_color(x, y),
            ActiveTool::Sketch => self.press_sketch(x, y),
            ActiveTool::Instructions => self.press_command(x, y),
            ActiveTool::Rectangle | ActiveTool::Ellipse => {
                self.shape_drag = Some((pt, pt));
                true
            }
            ActiveTool::PenPreview | ActiveTool::Rapid => {
                let kind = if self.tool == ActiveTool::Rapid { NodeKind::Smooth } else { NodeKind::Corner };
                self.project.push_undo();
                if self.pen_active_contour.is_none() {
                    (self.pen_out, self.pen_first_in) = (None, None);
                }
                let pen = kind == NodeKind::Corner;
                self.pen_press = pen.then_some(pt);
                let (out_handle, first_in) = (self.pen_out.take(), self.pen_first_in);
                let Some(layer) = self
                    .project
                    .glyphs
                    .get_mut(&self.active_glyph)
                    .and_then(|g| g.layers.get_mut(&self.active_master))
                else {
                    return false;
                };
                if let Some((ei, ci)) = self.pen_active_contour {
                    if let Some(c) = layer.elements.get_mut(ei).and_then(|e| e.contours.get_mut(ci)) {
                        if let Some(first) = c.nodes.first() {
                            let d = ((first.pt.x - pt.x).powi(2) + (first.pt.y - pt.y).powi(2)).sqrt();
                            if c.nodes.iter().filter(|n| n.is_on_curve()).count() >= 3 && d <= 48.0 {
                                c.closed = true;
                                if pen && (out_handle.is_some() || first_in.is_some()) {
                                    let (a, b) = (c.nodes[c.nodes.len() - 1].pt, c.nodes[0].pt);
                                    let (h, k) = (out_handle.unwrap_or(a), first_in.unwrap_or(b));
                                    c.nodes.extend([Node::off_cubic(h.x, h.y), Node::off_cubic(k.x, k.y)]);
                                }
                                self.pen_active_contour = None;
                                self.pen_press = None;
                                self.status_hint = format!("Pen: closed contour ({} nodes)", c.nodes.len());
                                return true;
                            }
                        }
                        if kind == NodeKind::Smooth && !c.nodes.is_empty() {
                            // Rapid: join with a cubic and keep the previous node smooth.
                            let n = c.nodes.len();
                            let prev = c.nodes[n - 1].pt;
                            let before = if n >= 4 && !c.nodes[n - 2].is_on_curve() { Some(c.nodes[n - 4].pt) } else if n >= 2 { Some(c.nodes[n - 2].pt) } else { None };
                            let mut h1 = prev.lerp(pt, 1.0 / 3.0);
                            if let Some(b) = before {
                                let dir = pt.sub(b).norm();
                                h1 = prev.add(dir.scale(prev.dist(pt) / 3.0));
                                if n >= 4 && !c.nodes[n - 2].is_on_curve() {
                                    c.nodes[n - 2].pt = prev.sub(dir.scale(prev.dist(b) / 3.0));
                                }
                            }
                            let h2 = pt.lerp(prev, 1.0 / 3.0);
                            c.nodes.push(Node::off_cubic(h1.x, h1.y));
                            c.nodes.push(Node::off_cubic(h2.x, h2.y));
                        }
                        if let (true, Some(h)) = (pen, out_handle) {
                            c.nodes.extend([Node::off_cubic(h.x, h.y), Node::off_cubic(pt.x, pt.y)]);
                        }
                        c.nodes.push(Node::on(pt.x, pt.y, kind));
                        self.status_hint = format!("Pen: added node ({:.0}, {:.0})", pt.x, pt.y);
                        return true;
                    }
                }
                let ei = layer.drawing_element();
                let ci = layer.elements[ei].contours.len();
                layer.elements[ei].contours.push(Contour::new(
                    vec![Node::on(pt.x, pt.y, kind)],
                    false,
                ));
                self.pen_active_contour = Some((ei, ci));
                self.status_hint = format!("Pen: started contour at ({:.0}, {:.0})", pt.x, pt.y);
                true
            }
            ActiveTool::Knife => {
                self.knife_line = Some((pt, pt));
                self.status_hint = format!("Knife: drag across contour from ({:.0}, {:.0})", pt.x, pt.y);
                true
            }
            ActiveTool::PowerBrush => {
                self.brush_points.clear();
                self.brush_points.push(pt);
                self.status_hint = "Power Brush: dragging calligraphy stroke...".into();
                true
            }
            ActiveTool::Kerning => {
                let key = (self.active_glyph.clone(), self.kern_pair_right.clone());
                let cur = self.project.kern_value(&self.active_master, &key);
                self.project.push_undo();
                self.kern_drag_start = Some((x, cur));
                self.status_hint = format!(
                    "Kerning {} + {} (start {:+}u) — drag left/right",
                    self.active_glyph, self.kern_pair_right, cur
                );
                true
            }
            ActiveTool::Cleaner => {
                self.cleaner_rect = Some((pt, pt));
                self.status_hint = "Cleaner: drag a box over the nodes to erase".into();
                true
            }
            ActiveTool::QuickMeasure => {
                self.measure_line = Some((pt, pt));
                self.status_hint = "Quick Measure: drag to measure".into();
                true
            }
            ActiveTool::Metrics => {
                let adv = self.active_layer_mut().map(|l| l.advance_width).unwrap_or(0.0);
                self.project.push_undo();
                self.metrics_drag = Some((x, adv));
                self.status_hint = format!("Metrics: advance {:.0}u — drag left/right", adv);
                true
            }
            ActiveTool::StemTool => {
                self.stem_drag = Some((x, x));
                self.status_hint = "Stem Tool: drag left or right to thin or thicken".into();
                true
            }
            ActiveTool::Attach => {
                self.project.push_undo();
                let mut added = None;
                if let Some(layer) = self.active_layer_mut() {
                    let name = ["top", "bottom", "_top", "_bottom"]
                        .iter()
                        .find(|n| !layer.anchors.iter().any(|a| a.name == **n))
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| format!("anchor{}", layer.anchors.len() + 1));
                    layer.anchors.push(Anchor { name: name.clone(), pt });
                    added = Some(name);
                }
                if let Some(name) = added {
                    self.status_hint = format!("Anchor `{}` added at ({:.0}, {:.0})", name, pt.x, pt.y);
                }
                true
            }
            ActiveTool::Trowel => {
                self.project.push_undo();
                let mut counts = (0usize, 0usize);
                if let Some(layer) = self.active_layer_mut() {
                    for el in &mut layer.elements {
                        for c in &mut el.contours {
                            counts.0 += c.nodes.len();
                            *c = trowel_simplify(c, 6.0);
                            counts.1 += c.nodes.len();
                        }
                    }
                }
                self.selected_node = None;
                self.status_hint = format!("Trowel: simplified {} -> {} nodes", counts.0, counts.1);
                true
            }
            ActiveTool::SmartCorner => {
                self.apply_repeatable(RepeatableCommand::ApplySmartCorner { radius: 18.0, g2: 0.75 });
                true
            }
            ActiveTool::InkTrap => {
                self.apply_repeatable(RepeatableCommand::ApplyInkTrap { depth: 26.0, width: 24.0 });
                true
            }
            ActiveTool::Contour => {
                if !self.shift_held && self.press_component(x, y) {
                    return true;
                }
                if !self.shift_held {
                    self.selected_node = None;
                    self.selected_nodes.clear();
                }
                self.marquee = Some((pt, pt));
                true
            }
            ActiveTool::Sigma => {
                self.status_hint = "Sigma: trajectories are shown in the Variations tab".into();
                false
            }
            ActiveTool::Autotrace => {
                let path = std::env::var("GLYPHFORGE_IMAGE_PATH").ok().or_else(|| pick_native_open_path("Trace an Image — GlyphForge", "Images | *.png *.jpg *.jpeg *.tif *.tiff *.pgm *.ppm"));
                let Some(path) = path else {
                    self.status_hint = "Autotrace: no image chosen".into();
                    return false;
                };
                let top = self.project.master(&self.active_master).map_or(700.0, |m| m.metrics.cap_height);
                self.project.push_undo();
                let done = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| crate::actions::trace_into(&mut self.project, &self.active_glyph, &self.active_master, &b, 0.0, top));
                self.selected_node = None;
                self.selected_nodes.clear();
                let ok = done.is_ok();
                self.status_hint = done.unwrap_or_else(|e| {
                    self.project.undo_stack.pop();
                    format!("Autotrace: {}", e)
                });
                ok
            }
        }
    }

    /// Mouse release on the Glyph Studio canvas committing Knife slices, Power Brush strokes, or Kerning drags.
    pub fn handle_canvas_release(&mut self, x: f32, y: f32) -> bool {
        let pt = self.snap_pt(self.last_canvas_transform.to_font(x, y));
        match self.tool {
            ActiveTool::Knife => {
                if let Some((a, _)) = self.knife_line.take() {
                    self.project.push_undo();
                    if let Some(g) = self.project.glyphs.get_mut(&self.active_glyph) {
                        let (parted, left) = crate::geometry::slice_glyph_with_line(g, &self.active_master, a, pt);
                        self.status_hint = if parted == 0 {
                            "Knife: the cut did not cross a closed outline".into()
                        } else if left.is_empty() {
                            "Knife: cut, also in the masters that match".into()
                        } else {
                            format!("Knife: cut here, but not in {}: the pieces would not match", left.join(", "))
                        };
                        return true;
                    }
                }
                false
            }
            ActiveTool::PowerBrush => {
                if self.brush_points.len() >= 2 {
                    let pts = std::mem::take(&mut self.brush_points);
                    let expanded = expand_power_brush(&pts, 130.0, 32.0, 0.55);
                    if !expanded.nodes.is_empty() {
                        self.project.push_undo();
                        if let Some(layer) = self
                            .project
                            .glyphs
                            .get_mut(&self.active_glyph)
                            .and_then(|g| g.layers.get_mut(&self.active_master))
                        {
                            let ei = layer.drawing_element();
                            layer.elements[ei].contours.push(expanded);
                            self.status_hint = format!(
                                "Power Brush: expanded calligraphy stroke ({} spine pts)",
                                pts.len()
                            );
                            return true;
                        }
                    }
                }
                self.brush_points.clear();
                false
            }
            ActiveTool::Kerning => {
                if self.kern_drag_start.take().is_some() {
                    let key = (self.active_glyph.clone(), self.kern_pair_right.clone());
                    let val = self.project.kern_value(&self.active_master, &key);
                    self.status_hint = format!(
                        "Kerning committed: {} + {} = {:+}u",
                        self.active_glyph, self.kern_pair_right, val
                    );
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Pen, mouse held down: pull curve handles out of the node just placed.
    fn drag_pen(&mut self, mouse: Pt) -> bool {
        let (Some(node), Some((ei, ci))) = (self.pen_press, self.pen_active_contour) else { return false };
        if node.dist(mouse) < 6.0 {
            return true; // still a click
        }
        let back = node.scale(2.0).sub(mouse);
        let Some(c) = self.active_layer_mut().and_then(|l| l.elements.get_mut(ei)).and_then(|e| e.contours.get_mut(ci)) else { return false };
        let n = c.nodes.len();
        let first = n == 1;
        if let Some(last) = c.nodes.last_mut() {
            last.kind = NodeKind::Smooth;
        }
        if n >= 2 {
            if c.nodes[n - 2].is_on_curve() {
                // The segment was a line: give it handles.
                let a = c.nodes[n - 2].pt;
                c.nodes.splice(n - 1..n - 1, [Node::off_cubic(a.x, a.y), Node::off_cubic(back.x, back.y)]);
            } else {
                c.nodes[n - 2].pt = back;
            }
        }
        if first {
            self.pen_first_in = Some(back);
        }
        self.pen_out = Some(mouse);
        self.status_hint = format!("Pen: curve handle ({:.0}, {:.0})", mouse.x, mouse.y);
        true
    }

    fn node_at(&self, r: NodeRef) -> Option<Pt> {
        let l = self.project.glyphs.get(&self.active_glyph)?.layers.get(&self.active_master)?;
        Some(l.elements.get(r.elem_idx)?.contours.get(r.contour_idx)?.nodes.get(r.node_idx)?.pt)
    }

    /// Space goes down or up. True when the canvas under the pointer takes the key.
    pub fn hold_space(&mut self, down: bool) -> bool {
        if !down {
            return std::mem::replace(&mut self.space_held, false);
        }
        let takes = self.tab == WorkspaceTab::GlyphStudio && self.guard.ask.is_none() && !self.overlay_open() && self.text_field().is_none() && self.hovered.is_some_and(on_canvas);
        self.space_held |= takes;
        self.space_held
    }

    /// Handle continuous pointer dragging on a captured Bézier node or canvas tool surface.
    pub fn handle_drag(&mut self, tag: WidgetTag, x: f32, y: f32) -> bool {
        self.guard.touched = true;
        if let Some((px, py)) = self.pan_drag {
            self.pan = (self.pan.0 + x - px, self.pan.1 + y - py);
            self.pan_drag = Some((x, y));
            return true;
        }
        if Self::is_shape_row(tag.0) {
            return self.drag_shape(tag.0, y);
        }
        if self.live.mesh.is_some() {
            return self.drag_mesh(x, y);
        }
        if self.drag_tunni(x, y) || self.drag_part(x, y) {
            return true;
        }
        if (select_ui::TAG_BOX..=select_ui::TAG_BOX + 8).contains(&tag.0) {
            return self.drag_box(x, y);
        }
        if tag.0 == TAG_CANVAS_SURFACE {
            if self.holds_guide() {
                return self.drag_guide(x, y);
            }
            if self.path.holds() {
                return self.drag_segment(x, y);
            }
            let pt = self.snap_pt(self.last_canvas_transform.to_font(x, y));
            match self.tool {
                ActiveTool::PenPreview => return self.drag_pen(pt),
                ActiveTool::Hints => return self.drag_hint(x, y),
                ActiveTool::Sketch => return self.drag_sketch(x, y),
                ActiveTool::Rectangle | ActiveTool::Ellipse => {
                    let at = self.last_canvas_transform.to_font(x, y);
                    let from = self.shape_drag.map_or(at, |d| d.0);
                    self.shape_drag = Some((from, at));
                    return true;
                }
                ActiveTool::Knife => {
                    if let Some((a, _)) = self.knife_line {
                        self.knife_line = Some((a, pt));
                        self.status_hint = format!(
                            "Knife: ({:.0},{:.0}) -> ({:.0},{:.0})",
                            a.x, a.y, pt.x, pt.y
                        );
                        return true;
                    }
                    self.knife_line = Some((pt, pt));
                    return true;
                }
                ActiveTool::PowerBrush => {
                    let should_push = self.brush_points.last().map_or(true, |last| {
                        ((last.x - pt.x).powi(2) + (last.y - pt.y).powi(2)).sqrt() >= 18.0
                    });
                    if should_push {
                        self.brush_points.push(pt);
                    }
                    return true;
                }
                // In a line the pair this drags is not on screen.
                ActiveTool::Kerning if self.line_ui.on => {
                    self.status_hint = "Kern the line with the buttons above it".into();
                    return true;
                }
                ActiveTool::Kerning => {
                    self.drag_kerning(x);
                    return true;
                }
                ActiveTool::Contour => {
                    let raw = self.last_canvas_transform.to_font(x, y);
                    let a = self.marquee.map(|r| r.0).unwrap_or(raw);
                    self.marquee = Some((a, raw));
                    return true;
                }
                ActiveTool::Cleaner => {
                    let a = self.cleaner_rect.map(|r| r.0).unwrap_or(pt);
                    self.cleaner_rect = Some((a, pt));
                    return true;
                }
                ActiveTool::QuickMeasure => {
                    let a = self.measure_line.map(|r| r.0).unwrap_or(pt);
                    self.measure_line = Some((a, pt));
                    self.status_hint = format!(
                        "Measure: {:.0}u  (dx {:.0}, dy {:.0})",
                        a.dist(pt),
                        pt.x - a.x,
                        pt.y - a.y
                    );
                    return true;
                }
                ActiveTool::Metrics => {
                    if let Some((sx, adv)) = self.metrics_drag {
                        let scale = self.last_canvas_transform.scale.abs().max(1e-5);
                        let next = (adv + (x - sx) / scale).round().max(0.0);
                        if let Some(l) = self.active_layer_mut() {
                            l.advance_width = next;
                        }
                        self.status_hint = format!("Advance width {:.0}u", next);
                    }
                    return true;
                }
                ActiveTool::StemTool => {
                    if let Some((sx, _)) = self.stem_drag {
                        self.stem_drag = Some((sx, x));
                        let scale = self.last_canvas_transform.scale.abs().max(1e-5);
                        let delta = (((x - sx) / scale) / 12.0).round() * 2.0;
                        self.status_hint = format!("Stem Tool: release to apply {:+.0}u", delta);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        if (TAG_VAR_AXIS_BASE..TAG_VAR_AXIS_BASE + 6).contains(&tag.0) {
            return self.slide_axis((tag.0 - TAG_VAR_AXIS_BASE) as usize, x);
        }
        if (color_tool::TAG_CHANNEL_BASE..color_tool::TAG_CHANNEL_BASE + 4).contains(&tag.0) {
            return self.slide_channel((tag.0 - color_tool::TAG_CHANNEL_BASE) as usize, x);
        }
        if self.drag_ball(tag.0, x, y) || self.drag_paint(tag.0, x, y) || self.drag_sketch_slider(tag.0, x) || self.drag_smart(tag.0, x) {
            return true;
        }
        let Some(nref) = decode_node_tag(tag) else {
            return false;
        };
        // The press did something else than take hold of the point.
        if self.path.holds() {
            return true;
        }
        // Line up with the other nodes of the glyph.
        let others: Vec<Pt> = self
            .project
            .glyphs
            .get(&self.active_glyph)
            .and_then(|g| g.layers.get(&self.active_master))
            .map(|l| {
                let mut out = Vec::new();
                for (ei, e) in l.elements.iter().enumerate() {
                    for (ci, c) in e.contours.iter().enumerate() {
                        for (ni, n) in c.nodes.iter().enumerate() {
                            let r = NodeRef { elem_idx: ei, contour_idx: ci, node_idx: ni };
                            if n.is_on_curve() && r != nref && !self.selected_nodes.contains(&r) {
                                out.push(n.pt);
                            }
                        }
                    }
                }
                out
            })
            .unwrap_or_default();
        let raw = self.last_canvas_transform.to_font(x, y);
        let (pt, mark) = self.snap_to(raw, &others);
        let (mut pt, mut mark) = self.suggest_snap(raw, pt, mark);
        if let Some(from) = self.drag_from.filter(|_| self.shift_held) {
            self.suggest_only((raw.x - from.x).abs() >= (raw.y - from.y).abs());
            if (raw.x - from.x).abs() >= (raw.y - from.y).abs() {
                (pt.y, mark.1) = (from.y, None);
            } else {
                (pt.x, mark.0) = (from.x, None);
            }
        }
        self.snap_mark = mark;
        self.drag_node(nref, pt)
    }

    /// Execute a repeatable FontLab 9 command (also invoked by `Edit > Repeat` / `Ctrl+R`).
    pub fn apply_repeatable(&mut self, cmd: RepeatableCommand) {
        self.project.push_undo();
        match &cmd {
            RepeatableCommand::StemDelta {
                delta,
                edit_across_glyphs,
            } => {
                if *edit_across_glyphs {
                    for g in self.project.glyphs.values_mut() {
                        if let Some(ly) = g.layers.get_mut(&self.active_master) {
                            apply_stem_delta(ly, *delta);
                        }
                    }
                    self.status_hint =
                        format!("Stem Tool {:+.0}u applied across all glyphs", delta);
                } else if let Some(ly) = self
                    .project
                    .glyphs
                    .get_mut(&self.active_glyph)
                    .and_then(|g| g.layers.get_mut(&self.active_master))
                {
                    apply_stem_delta(ly, *delta);
                    self.status_hint =
                        format!("Stem Tool {:+.0}u applied to {}", delta, self.active_glyph);
                }
            }
            RepeatableCommand::ApplySmartCorner { radius, g2 } => {
                if let Some(ly) = self
                    .project
                    .glyphs
                    .get_mut(&self.active_glyph)
                    .and_then(|g| g.layers.get_mut(&self.active_master))
                {
                    for el in ly.elements.iter_mut().filter(|e| e.editable()) {
                        for c in &mut el.contours {
                            *c = apply_smart_corners(c, *radius, *g2);
                        }
                    }
                    self.status_hint =
                        format!("G2 Smart Corners (r={:.0}u, sq={:.2}) applied", radius, g2);
                }
            }
            RepeatableCommand::ApplyInkTrap { depth, width } => {
                if let Some(ly) = self
                    .project
                    .glyphs
                    .get_mut(&self.active_glyph)
                    .and_then(|g| g.layers.get_mut(&self.active_master))
                {
                    for el in ly.elements.iter_mut().filter(|e| e.editable()) {
                        for c in &mut el.contours {
                            *c = apply_ink_traps(c, *depth, *width, 65.0);
                        }
                    }
                    self.status_hint =
                        format!("Live Ink Traps (d={:.0}u, w={:.0}u) applied", depth, width);
                }
            }
            RepeatableCommand::Oblique {
                angle_deg,
                width_comp,
            } => {
                if let Some(ly) = self
                    .project
                    .glyphs
                    .get_mut(&self.active_glyph)
                    .and_then(|g| g.layers.get_mut(&self.active_master))
                {
                    apply_oblique(ly, *angle_deg, *width_comp);
                    self.status_hint = format!(
                        "Make Oblique ({:.0} deg, comp={:.2}) applied",
                        angle_deg, width_comp
                    );
                }
            }
            _ => {}
        }
        self.project.last_command = Some(cmd);
    }

    /// Handle desktop keyboard shortcuts (`Ctrl+Z`, `Ctrl+Y`, `Ctrl+R`, `Ctrl+T`, `Ctrl+1..4`).
    pub fn handle_shortcut(&mut self, ctrl: bool, alt: bool, key: &str) -> bool {
        if self.guard.ask.is_some() {
            return true;
        }
        self.press_chord(&crate::keymap::Chord::new(ctrl, alt, false, key)).unwrap_or(false)
    }

    /// The commands that have no button; see `keymap::commands`.
    fn run_step(&mut self, id: &str) -> bool {
        match id {
            "palette" => {
                self.open_palette();
                return true;
            }
            "sidebar" => {
                self.shell.side_hidden = !self.shell.side_hidden;
                return true;
            }
            "break_path" | "join_ends" | "set_start_point" | "align_left" | "align_center" | "align_right" | "align_top" | "align_middle" | "align_bottom" | "distribute_horizontally" | "distribute_vertically" => return self.path_step(id),
            "select_all" => {
                let mut all = Vec::new();
                if let Some(layer) = self.active_layer_mut() {
                    for (ei, el) in layer.elements.iter().enumerate().filter(|(_, e)| e.editable()) {
                        for (ci, c) in el.contours.iter().enumerate() {
                            for ni in 0..c.nodes.len() {
                                all.push(NodeRef { elem_idx: ei, contour_idx: ci, node_idx: ni });
                            }
                        }
                    }
                }
                self.status_hint = format!("{} node(s) selected", all.len());
                self.selected_node = all.first().copied();
                self.selected_nodes = all;
                return true;
            }
            "copy_contours" | "cut_contours" | "duplicate_contours" => {
                let cut = id == "cut_contours";
                let dup = id == "duplicate_contours";
                let mut touched: Vec<(usize, usize)> = self.selected_nodes.iter().map(|n| (n.elem_idx, n.contour_idx)).collect();
                touched.sort();
                touched.dedup();
                let mut copied = Vec::new();
                if let Some(layer) = self.active_layer_mut() {
                    for (ei, el) in layer.elements.iter().enumerate().filter(|(_, e)| e.visible && !(cut && e.locked)) {
                        for (ci, c) in el.contours.iter().enumerate() {
                            if touched.is_empty() || touched.contains(&(ei, ci)) {
                                copied.push(c.clone());
                            }
                        }
                    }
                }
                let count = copied.len();
                if dup {
                    self.project.push_undo();
                    if let Some(layer) = self.active_layer_mut() {
                        let ei = layer.drawing_element();
                        for mut c in copied {
                            for n in &mut c.nodes {
                                n.pt = n.pt.add(Pt::new(40.0, -40.0));
                            }
                            layer.elements[ei].contours.push(c);
                        }
                    }
                    self.status_hint = format!("Duplicated {} contour(s)", count);
                } else {
                    self.clipboard = copied;
                    if cut {
                        self.project.push_undo();
                        if let Some(layer) = self.active_layer_mut() {
                            for (ei, el) in layer.elements.iter_mut().enumerate().filter(|(_, e)| e.editable()) {
                                let mut ci = 0usize;
                                el.contours.retain(|_| {
                                    let keep = !(touched.is_empty() || touched.contains(&(ei, ci)));
                                    ci += 1;
                                    keep
                                });
                            }
                        }
                        self.selected_nodes.clear();
                        self.selected_node = None;
                    }
                    self.status_hint = format!("{} {} contour(s)", if cut { "Cut" } else { "Copied" }, count);
                }
                return true;
            }
            "paste_contours" => {
                if self.clipboard.is_empty() {
                    self.status_hint = "Clipboard is empty".into();
                    return true;
                }
                self.project.push_undo();
                let clip = self.clipboard.clone();
                let count = clip.len();
                if let Some(layer) = self.active_layer_mut() {
                    let ei = layer.drawing_element();
                    layer.elements[ei].contours.extend(clip);
                }
                self.status_hint = format!("Pasted {} contour(s) into {}", count, self.active_glyph);
                return true;
            }
            "selection_flip_h" => return self.transform_selection("h"),
            "selection_flip_v" => return self.transform_selection("j"),
            "selection_rotate" => return self.transform_selection("l"),
            "selection_grow" => return self.transform_selection("g"),
            "selection_shrink" => return self.transform_selection("b"),
            "selection_slant" => return self.transform_selection("i"),
            "reverse_contours" => {
                self.project.push_undo();
                let sel: Vec<(usize, usize)> = self.selected_nodes.iter().map(|n| (n.elem_idx, n.contour_idx)).collect();
                let mut count = 0;
                if let Some(layer) = self.active_layer_mut() {
                    for (ei, el) in layer.elements.iter_mut().enumerate().filter(|(_, e)| e.editable()) {
                        for (ci, c) in el.contours.iter_mut().enumerate() {
                            if sel.is_empty() || sel.contains(&(ei, ci)) {
                                c.nodes.reverse();
                                count += 1;
                            }
                        }
                    }
                }
                self.selected_nodes.clear();
                self.selected_node = None;
                self.status_hint = format!("Reversed direction of {} contour(s)", count);
                return true;
            }
            "merge_overlaps" => {
                self.project.push_undo();
                let changed = self.active_layer_mut().map(crate::boolean::remove_overlap).unwrap_or(false);
                self.selected_nodes.clear();
                self.selected_node = None;
                self.status_hint = if changed { "Overlaps removed".into() } else { "No overlaps in this glyph".into() };
                return true;
            }
            "previous_master" | "next_master" => {
                self.step_master(if id == "next_master" { 1 } else { -1 });
                return true;
            }
            "line_to_curve" => {
                return self.line_to_curve();
            }
            "repeat_filter" => {
                if let Some(cmd) = self.project.last_command.clone() {
                    self.apply_repeatable(cmd);
                    return true;
                }
            }
            "save_as" => {
                let _ = self.save_project_interactive(true);
                return true;
            }
            _ => {
                self.key_step(id);
                return true;
            }
        }
        false
    }

    /// Build the complete Min SDK retained `Scene` for the current frame.
    pub fn build_scene(&mut self, scene: &mut Scene, width: f32, height: f32) {
        scene.clear();
        self.settle_smart();
        self.poll_exports();
        let th = self.theme();

        let root = scene.insert(
            None,
            Rect::new(0.0, 0.0, width, height),
            Primitive::Rect {
                fill: th.canvas_bg,
                radius: 0.0,
                border_color: None,
                border_width: 0.0,
            },
        );

        self.tooltips.clear();
        let top_h = 52.0;
        let status_h = 28.0;
        let dock_w = shell::DOCK_W;
        let body_y = top_h;
        let body_h = height - top_h - status_h;
        let dock_x = width - dock_w;
        let canvas_x = if self.side_shown() { shell::SIDE_W } else { 0.0 };
        let canvas_w = width - canvas_x - dock_w;

        // Window-open animation: the whole studio zooms and fades in once
        if self.animated && self.intro_anim < 1.0 {
            scene.set_transition(
                root,
                Transition::new(TransitionKind::Zoom, ease_out(self.intro_anim)).intensity(0.35),
            );
        }

        // =====================================================================
        // 0. CENTER WORKSPACE PAGE (drawn first; chrome is painted over its edges)
        // =====================================================================
        let page = scene.insert(Some(root), Rect::new(0.0, 0.0, width, height), Primitive::None);
        if self.animated && self.page_anim < 1.0 && self.intro_anim >= 1.0 {
            let p = ease_out(self.page_anim);
            let t = match self.page_kind {
                PageMotion::SlideLeft => Transition::new(TransitionKind::Slide, p).angle(180.0).intensity(0.35),
                PageMotion::SlideRight => Transition::new(TransitionKind::Slide, p).angle(0.0).intensity(0.35),
                PageMotion::Zoom => Transition::new(TransitionKind::Zoom, p).intensity(0.25),
            };
            scene.set_transition(page, t);
        }
        if self.caret_tab != self.tab {
            (self.caret_tab, self.caret_back) = (self.tab, 0);
        }
        if self.tab != WorkspaceTab::NotepadSpecimen {
            self.proof = None; // the font may change on every other page
        }
        if self.tab != WorkspaceTab::Features {
            self.steps.forget();
        }
        match self.tab {
            WorkspaceTab::GlyphStudio => {
                self.build_glyph_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
            }
            WorkspaceTab::VariationsSigma => {
                self.build_variations_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
            }
            WorkspaceTab::Superkerning => {
                self.build_superkerning_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
            }
            WorkspaceTab::NotepadSpecimen => {
                self.build_notepad_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
            }
            WorkspaceTab::CodeMode => {
                self.build_codemode_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
            }
            WorkspaceTab::FontMap => {
                self.build_font_map_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
            }
            WorkspaceTab::Features => {
                if self.steps.on {
                    self.build_steps_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
                } else {
                    self.build_features_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
                }
            }
            WorkspaceTab::Actions => {
                self.build_actions_canvas(scene, page, canvas_x, body_y, canvas_w, body_h, th);
            }
        }

        // =====================================================================
        // 1. TOP COMMAND BAR (52px) — Calm Precision Chrome
        // =====================================================================
        let titlebar_id = scene.insert(
            Some(root),
            Rect::new(0.0, 0.0, width, top_h),
            Primitive::Rect {
                fill: th.chrome_bg,
                radius: 0.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        scene.set_interactive(titlebar_id, WidgetTag(TAG_TITLEBAR_DRAG), false);

        // Brand Mark + Tagline
        scene.insert(
            Some(root),
            Rect::new(14.0, 10.0, 32.0, 32.0),
            Primitive::Rect {
                fill: th.accent,
                radius: 12.0,
                border_color: None,
                border_width: 0.0,
            },
        );
        self.text(
            scene,
            root,
            Rect::new(14.0, 10.0, 32.0, 32.0),
            "GF",
            13.0,
            Color::rgb(255, 255, 255),
            TextAlign::Center,
        );
        // A narrow window keeps the pages and does without, in this order: the name, the two help
        // buttons, the theme switch, undo and redo. All but the name have keys and palette lines.
        let (named, helped, themed, undoable) = (width >= 946.0, width >= 806.0, width >= 718.0, width >= 650.0);
        let left_w = if named { 194.0 } else { 54.0 };
        let right_w = 460.0 - if helped { 0.0 } else { 88.0 } - if themed { 0.0 } else { 68.0 } - if undoable { 0.0 } else { 68.0 };
        if named {
            self.text(scene, root, Rect::new(54.0, 7.0, 160.0, 20.0), "GlyphForge", 15.5, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(54.0, 27.0, 190.0, 16.0), "Craft type. Shape identity.", 10.5, th.text_muted, TextAlign::Left);
        }

        // Centered Unified Segmented Workspace Control
        let mut tabs = [
            (WorkspaceTab::FontMap, "Font Map", 1006u32, 104.0),
            (WorkspaceTab::GlyphStudio, "Glyph Studio", 1001, 124.0),
            (WorkspaceTab::VariationsSigma, "Variations", 1002, 110.0),
            (WorkspaceTab::Superkerning, "Kerning", 1003, 98.0),
            (WorkspaceTab::Features, "Features", 1007, 98.0),
            (WorkspaceTab::Actions, "Actions", 1008, 94.0),
            (WorkspaceTab::NotepadSpecimen, "Notepad", 1004, 100.0),
            (WorkspaceTab::CodeMode, "Code Mode", 1005, 112.0),
        ];
        // Narrower where the buttons on the right need the room; only icons in a small window.
        let room = width - right_w - left_w - 22.0;
        let share = (room / tabs.iter().map(|t| t.3).sum::<f32>()).min(1.0);
        let icons_only = share < 0.82;
        tabs.iter_mut().for_each(|t| t.3 = if icons_only { (room / 8.0).clamp(20.0, 32.0) } else { t.3 * share });
        let seg_total_w: f32 = tabs.iter().map(|t| t.3).sum::<f32>() + 22.0;
        // Centred, but never under the buttons on the right.
        let seg_x = ((width - seg_total_w) * 0.5).min(width - right_w - seg_total_w).max(left_w);
        scene.insert(
            Some(root),
            Rect::new(seg_x, 9.0, seg_total_w, 34.0),
            Primitive::Rect {
                fill: th.recessed_bg,
                radius: 14.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        // Sliding active pill
        let mut tx = seg_x + 4.0;
        for (tb, _, _, tw) in tabs {
            if self.tab == tb {
                self.tab_pill_target = (tx, tw);
            }
            tx += tw + 2.0;
        }
        if !self.animated || self.tab_pill.0 < 0.0 {
            self.tab_pill = self.tab_pill_target;
        }
        scene.insert(
            Some(root),
            Rect::new(self.tab_pill.0, 12.0, self.tab_pill.1.max(1.0), 28.0),
            Primitive::Rect { fill: th.surface_bg, radius: 11.0, border_color: Some(th.border_strong), border_width: 1.0 },
        );
        let mut tx = seg_x + 4.0;
        for (tb, label, tag_id, tw) in tabs {
            let active = self.tab == tb;
            let hv = self.hover_amt(tag_id);
            let id = scene.insert(
                Some(root),
                Rect::new(tx, 12.0, tw, 28.0),
                Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 11.0, border_color: None, border_width: 0.0 },
            );
            scene.set_interactive(id, WidgetTag(tag_id), true);
            let col = if active { th.accent } else { th.text_secondary.lerp(th.text_primary, hv) };
            let icon = match tb {
                WorkspaceTab::FontMap => Icon::Grid,
                WorkspaceTab::GlyphStudio => Icon::Glyph,
                WorkspaceTab::VariationsSigma => Icon::Layers,
                WorkspaceTab::Superkerning => Icon::Type,
                WorkspaceTab::NotepadSpecimen => Icon::Text,
                WorkspaceTab::Features => Icon::Features,
                WorkspaceTab::Actions => Icon::Play,
                WorkspaceTab::CodeMode => Icon::Code,
            };
            draw_icon(scene, root, icon, Rect::new(tx + if icons_only { tw * 0.5 - 8.0 } else { 8.0 }, 12.0, 16.0, 28.0), 14.0 + hv, col, 1.5);
            self.text(
                scene,
                root,
                Rect::new(tx + 26.0, 12.0, (tw - 28.0).max(1.0), 28.0),
                if icons_only { "" } else { label },
                12.0,
                if active { th.text_primary } else { th.text_secondary.lerp(th.text_primary, hv) },
                TextAlign::Left,
            );
            let tab_tip = match tb {
                WorkspaceTab::FontMap => "Font Map — Browse, search, and filter all glyphs",
                WorkspaceTab::GlyphStudio => "Glyph Studio — Draw and edit outlines, anchors, and hints",
                WorkspaceTab::VariationsSigma => "Variations — Manage masters, axes, and variable instances",
                WorkspaceTab::Superkerning => "Kerning — Edit pair kerning and kerning groups",
                WorkspaceTab::Features => "Features — Inspect and edit OpenType GSUB/GPOS rules",
                WorkspaceTab::Actions => "Actions — Run batch outline, metric, and QA transforms",
                WorkspaceTab::NotepadSpecimen => "Notepad — Proof live multi-script text and line spacing",
                WorkspaceTab::CodeMode => "Code Mode — Script repeatable checks, proofs, and edits",
            };
            self.tooltips.push((tag_id, Rect::new(tx, 12.0, tw, 28.0), tab_tip.to_string(), false));
            tx += tw + 2.0;
        }

        // Far-Right Frameless Window Controls
        let win_btns = [
            (Icon::Minimize, TAG_WIN_MINIMIZE, th.text_secondary, "Minimize"),
            (Icon::Maximize, TAG_WIN_MAXIMIZE, th.text_secondary, "Maximize"),
            (Icon::Close, TAG_WIN_CLOSE, th.err, "Close"),
        ];
        scene.insert(
            Some(root),
            Rect::new(width - 12.0 - 96.0, 10.0, 96.0, 32.0),
            Primitive::Rect { fill: th.recessed_bg, radius: 13.0, border_color: Some(th.border_subtle), border_width: 1.0 },
        );
        let mut wx = width - 12.0;
        for (icon, wtag, wcol, tip) in win_btns.iter().rev() {
            wx -= 30.0;
            self.icon_button(scene, root, Rect::new(wx, 12.0, 28.0, 28.0), *wtag, *icon, tip, th, *wcol, false);
            wx -= 4.0;
        }

        // Animated Light / Dark switch: the knob slides and its icon turns from moon to sun
        let theme_w = 58.0;
        let theme_x = if themed { wx - theme_w - 10.0 } else { wx };
        let knob_e = if self.animated {
            self.theme_knob.clamp(0.0, 1.0)
        } else if self.theme_mode == ThemeMode::Light {
            1.0
        } else {
            0.0
        };
        self.last_theme_btn_center = (theme_x + theme_w * 0.5, 26.0);
        if themed {
            let thv = self.hover_amt(TAG_THEME_TOGGLE);
            let theme_r = Rect::new(theme_x, 12.0, theme_w, 28.0);
            let theme_id = scene.insert(
                Some(root),
                theme_r,
                Primitive::Rect {
                    fill: th.recessed_bg,
                    radius: 14.0,
                    border_color: Some(th.border_strong.lerp(th.accent_border, thv)),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(theme_id, WidgetTag(TAG_THEME_TOGGLE), true);
            draw_icon(scene, root, Icon::Sun, Rect::new(theme_x + 3.0, 12.0, 24.0, 28.0), 13.0, th.text_muted, 1.4);
            draw_icon(scene, root, Icon::Moon, Rect::new(theme_x + theme_w - 27.0, 12.0, 24.0, 28.0), 13.0, th.text_muted, 1.4);
            let knob_cx = (theme_x + theme_w - 15.0) + ((theme_x + 15.0) - (theme_x + theme_w - 15.0)) * knob_e;
            let knob_r = 11.0 + thv * 1.0;
            scene.insert(
                Some(root),
                Rect::new(knob_cx - knob_r - 1.0, 26.0 - knob_r - 1.0, knob_r * 2.0 + 2.0, knob_r * 2.0 + 2.0),
                Primitive::Circle { cx: knob_r + 1.0, cy: knob_r + 1.0, radius: knob_r, fill: th.accent, stroke: None },
            );
            draw_icon_rot(
                scene,
                root,
                if knob_e > 0.5 { Icon::Sun } else { Icon::Moon },
                Rect::new(knob_cx - 12.0, 14.0, 24.0, 24.0),
                13.0,
                Color::rgb(255, 255, 255),
                1.5,
                knob_e * 180.0,
            );
            self.tooltips.push((TAG_THEME_TOGGLE, theme_r, self.tip("Switch theme", "switch_theme_dark_light"), false));
        }

        // File and edit actions
        let file_btns = [
            (Icon::Plus, file_guard::TAG_FILE_NEW, self.tip("New font", "new_font")),
            (Icon::Open, TAG_FILE_OPEN, self.tip("Open", "open_font")),
            (Icon::Save, TAG_FILE_SAVE, self.tip("Save", "save")),
            (Icon::Undo, TAG_EDIT_UNDO, self.tip("Undo", "undo")),
            (Icon::Redo, TAG_EDIT_REDO, self.tip("Redo", "redo")),
        ];
        let file_btns = &file_btns[..if undoable { 5 } else { 3 }];
        let file_w = 34.0 * file_btns.len() as f32 + 2.0;
        if helped {
            // In-App Manual & Tutorials button (F2)
            let docs_r = Rect::new(theme_x - 10.0 - file_w - 36.0 - 52.0, 10.0, 46.0, 32.0);
            let docs_hv = self.hover_amt(docs_view::TAG_DOCS_OPEN);
            let docs_id = scene.insert(
                Some(root),
                docs_r,
                Primitive::Rect {
                    fill: if self.docs.open { th.accent_soft } else { th.recessed_bg },
                    radius: 11.0,
                    border_color: Some(if self.docs.open || docs_hv > 0.2 { th.accent_border } else { th.border_subtle }),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(docs_id, WidgetTag(docs_view::TAG_DOCS_OPEN), true);
            self.text(
                scene,
                root,
                docs_r,
                "Docs",
                11.0,
                if self.docs.open { th.accent } else { th.text_primary },
                TextAlign::Center,
            );
            self.tooltips.push((docs_view::TAG_DOCS_OPEN, docs_r, "User Manual & Tutorials (F2)".to_string(), false));

            // Quick Start '?' button
            let help_r = Rect::new(theme_x - 10.0 - file_w - 36.0, 10.0, 30.0, 32.0);
            let help_hv = self.hover_amt(onboarding::TAG_ONBOARD_OPEN);
            let help_id = scene.insert(
                Some(root),
                help_r,
                Primitive::Rect {
                    fill: if self.onboarding.open { th.accent_soft } else { th.recessed_bg },
                    radius: 11.0,
                    border_color: Some(if self.onboarding.open || help_hv > 0.2 { th.accent_border } else { th.border_subtle }),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(help_id, WidgetTag(onboarding::TAG_ONBOARD_OPEN), true);
            self.text(
                scene,
                root,
                help_r,
                "?",
                13.0,
                if self.onboarding.open { th.accent } else { th.text_primary },
                TextAlign::Center,
            );
            self.tooltips.push((onboarding::TAG_ONBOARD_OPEN, help_r, "Quick Start Guide (F1)".to_string(), false));
        }

        scene.insert(
            Some(root),
            Rect::new(theme_x - 10.0 - file_w, 10.0, file_w, 32.0),
            Primitive::Rect { fill: th.recessed_bg, radius: 13.0, border_color: Some(th.border_subtle), border_width: 1.0 },
        );
        let mut fx = theme_x - 10.0;
        for (icon, ftag, tip) in file_btns.iter().rev() {
            fx -= 30.0;
            self.icon_button(scene, root, Rect::new(fx, 12.0, 30.0, 28.0), *ftag, *icon, tip, th, th.text_primary, false);
            fx -= 4.0;
        }

        // =====================================================================
        // 2. GLYPH SIDEBAR AND TOOL BAR (Glyph Studio)
        // =====================================================================
        if self.side_shown() {
            self.build_sidebar(scene, root, body_y, body_h, th);
        }
        if self.tab == WorkspaceTab::GlyphStudio {
            let free = if self.shell.side_hidden { 44.0 } else { 0.0 };
            self.build_tool_bar(scene, root, canvas_x + free, body_y + 20.0, canvas_w - free, th);
            if self.shell.side_hidden {
                let tip = self.tip("Show glyphs", "sidebar");
                self.icon_button(scene, root, Rect::new(canvas_x + 10.0, body_y + 24.0, 32.0, 32.0), shell::TAG_SIDE_TOGGLE, Icon::ChevronRight, &tip, th, th.text_secondary, true);
            }
        }

        // =====================================================================
        // 3. RIGHT INSPECTOR DOCK (316px)
        // =====================================================================
        scene.insert(
            Some(root),
            Rect::new(dock_x, body_y, dock_w, body_h),
            Primitive::Rect {
                fill: th.chrome_bg,
                radius: 0.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        self.build_dock(scene, root, dock_x, body_y, dock_w, body_h, th);

        // =====================================================================
        // 5. BOTTOM STATUS BAR (28px)
        // =====================================================================
        let sy = height - status_h;
        // The canvas hit surface must not swallow clicks meant for chrome drawn after it.
        scene.insert(
            Some(root),
            Rect::new(0.0, sy, width, status_h),
            Primitive::Rect {
                fill: th.chrome_bg,
                radius: 0.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        let hint = match self.exports.busy() {
            Some(b) if !self.status_hint.starts_with("Exporting") => format!("{}  ·  {}", self.status_hint, b),
            _ => self.status_hint.clone(),
        };
        let redundant = hint == format!("Glyph: {}", self.active_glyph)
            || hint == format!("Active Glyph: {}", self.active_glyph);
        let status = if redundant || hint.is_empty() {
            format!(
                "{}  ·  {}  ·  Glyph {} ({})",
                self.project.family_name,
                self.tool.full_name(),
                self.active_glyph,
                self.active_master,
            )
        } else {
            format!(
                "{}  ·  {}  ·  Glyph {} ({})  ·  {}",
                self.project.family_name,
                self.tool.full_name(),
                self.active_glyph,
                self.active_master,
                hint,
            )
        }
        // Lists of several lines, on the one line there is.
        .replace('\n', "  ·  ");
        self.text(
            scene,
            root,
            Rect::new(14.0, sy + 4.0, width - 28.0, 20.0),
            &status,
            11.0,
            th.text_secondary,
            TextAlign::Left,
        );

        // =====================================================================
        // 6. HOVER GLOW — every control lights up under the pointer and fades when it leaves
        // =====================================================================
        let glows: Vec<(u32, f32)> = if self.animated {
            self.hover_anim.iter().map(|(k, v)| (*k, ease_out(*v))).collect()
        } else {
            self.hovered.map(|h| (h, 1.0)).into_iter().collect()
        };
        for (tag, v) in &glows {
            if *v <= 0.01 || *tag == TAG_TITLEBAR_DRAG || *tag == TAG_CANVAS_SURFACE {
                continue;
            }
            let Some(b) = scene.find_tag(WidgetTag(*tag)).and_then(|id| scene.get(id)).map(|e| e.bounds) else {
                continue;
            };
            let grow = 1.5 * v;
            let radius = if *tag >= TAG_NODE_BASE { b.w * 0.5 + grow } else { (b.w.min(b.h) * 0.40).clamp(8.0, 18.0) };
            let tint = if *tag == TAG_WIN_CLOSE { th.err } else { th.accent };
            scene.insert(
                Some(root),
                Rect::new(b.x - grow, b.y - grow, b.w + grow * 2.0, b.h + grow * 2.0),
                Primitive::Rect {
                    fill: tint.mul_alpha(0.13 * v),
                    radius,
                    border_color: Some(tint.mul_alpha(0.55 * v)),
                    border_width: 1.0,
                },
            );
        }

        // 7. TOOLTIP for the hovered icon button
        if let Some((_, r, tip, right)) = self
            .hovered
            .and_then(|h| self.tooltips.iter().find(|t| t.0 == h).cloned())
        {
            let v = self.hover_amt(self.hovered.unwrap_or(0));
            if v > 0.35 {
                let a = ((v - 0.35) / 0.65).clamp(0.0, 1.0);
                let tw = tip.chars().count() as f32 * 6.4 + 20.0;
                let (mut tx, ty) = if right {
                    (r.x + r.w + 8.0 + (1.0 - a) * -6.0, r.y + (r.h - 24.0) * 0.5)
                } else {
                    (r.x + (r.w - tw) * 0.5, r.y + r.h + 6.0 + (1.0 - a) * -4.0)
                };
                tx = tx.clamp(4.0, (width - tw - 4.0).max(4.0));
                scene.insert(
                    Some(root),
                    Rect::new(tx, ty, tw, 24.0),
                    Primitive::Rect {
                        fill: th.hud_bg.mul_alpha(a),
                        radius: 10.0,
                        border_color: Some(th.border_strong.mul_alpha(a)),
                        border_width: 1.0,
                    },
                );
                self.text(scene, root, Rect::new(tx, ty, tw, 24.0), &tip, 11.0, th.text_primary.mul_alpha(a), TextAlign::Center);
            }
        }

        self.build_menu(scene, root, width, height, th);
        let over = self.build_veil(scene, root, width, height);
        self.build_checks(scene, over, width, height, th);
        self.build_encoding_choice(scene, over, width, height, th);
        self.build_history(scene, over, width, height, th);
        self.build_palette(scene, over, width, height, th);
        self.build_ask(scene, over, width, height, th);
        self.build_onboarding(scene, over, width, height, th);
        self.build_docs(scene, over, width, height, th);

        // 8. THEME WAVES — rings spread out from the theme switch after a toggle
        if self.animated && self.wave_t < 1.0 {
            let (cx, cy) = self.wave_origin;
            let reach = (width.max(cx) + height).max(600.0);
            for i in 0..4 {
                let delay = i as f32 * 0.11;
                let t = ((self.wave_t - delay) / (1.0 - delay)).clamp(0.0, 1.0);
                if t <= 0.0 {
                    continue;
                }
                let r = ease_out(t) * reach;
                let fade = (1.0 - t).powi(2);
                let thick = 2.0 + 5.0 * (1.0 - t);
                scene.insert(
                    Some(root),
                    Rect::new(cx - r - thick, cy - r - thick, (r + thick) * 2.0, (r + thick) * 2.0),
                    Primitive::Circle {
                        cx: r + thick,
                        cy: r + thick,
                        radius: r,
                        fill: Color::rgba(0, 0, 0, 0),
                        stroke: Some((th.accent.mul_alpha(0.5 * fade), thick)),
                    },
                );
            }
        }
    }

    /// Square icon button with hover feedback and a tooltip.
    #[allow(clippy::too_many_arguments)]
    fn icon_button(
        &mut self,
        scene: &mut Scene,
        root: ElementId,
        rect: Rect,
        tag: u32,
        icon: Icon,
        tip: &str,
        th: StudioTheme,
        tint: Color,
        tip_right: bool,
    ) {
        let hv = self.hover_amt(tag);
        let id = scene.insert(
            Some(root),
            rect,
            Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 11.0, border_color: None, border_width: 0.0 },
        );
        scene.set_interactive(id, WidgetTag(tag), true);
        draw_icon(scene, root, icon, rect, 15.0 + hv * 2.0, tint.lerp(if tag == TAG_WIN_CLOSE { th.err } else { th.accent }, hv), 1.6);
        self.tooltips.push((tag, rect, tip.to_string(), tip_right));
    }

    fn draw_guides_and_rulers(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) {
        let t = self.last_canvas_transform;
        self.draw_guides(scene, root, r, th);
        if self.dragging_node.is_some() {
            if let Some(v) = self.snap_mark.0 {
                let sx = t.to_screen(Pt::new(v, 0.0)).0;
                self.line(scene, root, sx, r.y, sx, r.y + r.h, th.accent, 1.0);
            }
            if let Some(v) = self.snap_mark.1 {
                let sy = t.to_screen(Pt::new(0.0, v)).1;
                self.line(scene, root, r.x, sy, r.x + r.w, sy, th.accent, 1.0);
            }
        }
        // Rulers: a press on them starts a guide.
        for bar in [Rect::new(r.x, r.y, r.w, RULER), Rect::new(r.x, r.y, RULER, r.h)] {
            scene.insert(Some(root), bar, Primitive::Rect { fill: th.recessed_bg, radius: 0.0, border_color: None, border_width: 0.0 });
        }
        let step = [1.0f32, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0].into_iter().find(|s| s * t.scale >= 44.0).unwrap_or(5000.0);
        let (a, b) = (t.to_font(r.x + RULER, r.y + r.h), t.to_font(r.x + r.w, r.y + RULER));
        let mut v = (a.x / step).ceil() * step;
        while v < b.x {
            let sx = t.to_screen(Pt::new(v, 0.0)).0;
            self.line(scene, root, sx, r.y, sx, r.y + RULER, th.border_strong, 1.0);
            self.text(scene, root, Rect::new(sx + 3.0, r.y, 40.0, RULER), &format!("{:.0}", v), 8.0, th.text_muted, TextAlign::Left);
            v += step;
        }
        let mut v = (a.y / step).ceil() * step;
        while v < b.y {
            let sy = t.to_screen(Pt::new(0.0, v)).1;
            self.line(scene, root, r.x, sy, r.x + RULER, sy, th.border_strong, 1.0);
            v += step;
        }
    }

    fn build_glyph_canvas(
        &mut self,
        scene: &mut Scene,
        root: ElementId,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        th: StudioTheme,
    ) {
        // Interactive canvas hit surface (behind nodes & HUDs) for Pen, Knife, Power Brush & Inline Kerning
        let surf_id = scene.insert(
            Some(root),
            Rect::new(x, y, w, h),
            Primitive::Rect {
                fill: Color::rgba(0, 0, 0, 0),
                radius: 0.0,
                border_color: None,
                border_width: 0.0,
            },
        );
        scene.set_interactive(surf_id, WidgetTag(TAG_CANVAS_SURFACE), false);

        // Subtle architectural grid; the design grid takes its place when it is shown
        let step = if self.show_grid { f32::MAX } else { 48.0 };
        let mut gx = x + step;
        while gx < x + w {
            self.line(scene, root, gx, y, gx, y + h, th.grid_line, 1.0);
            gx += step;
        }
        let mut gy = y + step;
        while gy < y + h {
            self.line(scene, root, x, gy, x + w, gy, th.grid_line, 1.0);
            gy += step;
        }

        // Font-to-screen mapping: at 100% the glyph fills the free height
        let upm = self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm.max(16.0));
        let view_h = (h - 70.0 - shell::STRIP_H - shell::CARD_H - 20.0).max(100.0);
        // The glyph fills the room between the tool bar and the metrics card.
        let (top, bottom) = self.project.master(&self.active_master).map_or((upm * 0.8, -upm * 0.2), |m| (m.metrics.ascender, m.metrics.descender));
        let fit = view_h * 0.96 / (top - bottom).max(upm * 0.5);
        let scale = fit * self.zoom;
        // Zoom grows from the middle of the glyph; `pan` moves it from there.
        let origin_x = x + w * 0.5 - 0.337 * upm * fit + self.pan.0;
        let baseline_y = y + 70.0 + view_h * 0.98 + bottom * fit + self.pan.1;
        self.canvas_origin = (x, y);
        self.last_canvas_transform = CanvasTransform {
            origin_x,
            baseline_y,
            scale,
        };
        let to_sx = |ux: f32| origin_x + ux * scale;
        let to_sy = |uy: f32| baseline_y - uy * scale;

        self.draw_grid(scene, root, Rect::new(x, y, w, h), th);
        self.draw_background(scene, root, Rect::new(x, y, w, h), th);
        self.draw_sketch(scene, root, th);
        self.draw_all_masters(scene, root, th);
        self.draw_reference(scene, root);
        self.draw_proposal(scene, root, th);

        // Horizontal Metric Guides
        let fm = self
            .project
            .master(&self.active_master)
            .map(|m| m.metrics.clone())
            .unwrap_or_default();
        let metrics = [
            (format!("Asc {:.0}", fm.ascender), fm.ascender, th.metric_line),
            (format!("Cap {:.0}", fm.cap_height), fm.cap_height, th.metric_line),
            (format!("xH {:.0}", fm.x_height), fm.x_height, th.metric_line),
            ("Base 0".to_string(), 0.0, th.baseline_line),
            (format!("Desc {:.0}", fm.descender), fm.descender, th.metric_line),
        ];
        for (lbl, uy, col) in metrics {
            let lbl = lbl.as_str();
            let sy = to_sy(uy);
            self.line(scene, root, x + 16.0, sy, x + w - 16.0, sy, col, 1.0);
            self.text(
                scene,
                root,
                // The Hints tool has its zones along the left edge.
                Rect::new(x + if self.tool == ActiveTool::Hints { 112.0 } else { 20.0 }, sy - 16.0, 96.0, 16.0),
                lbl,
                10.0,
                th.text_muted,
                TextAlign::Left,
            );
        }

        self.draw_guides_and_rulers(scene, root, Rect::new(x, y, w, h), th);

        if self.tool == ActiveTool::Hints {
            self.draw_hints(scene, root, Rect::new(x, y, w, h), th);
        }

        // A glyph this master does not hold: its shape between the others, and a way to draw it.
        if let Some(l) = crate::instances::shape_between(&self.project, &self.active_glyph, &self.active_master) {
            for ux in [0.0, l.advance_width] {
                self.line(scene, root, to_sx(ux), y + 54.0, to_sx(ux), y + h - shell::STRIP_H - shell::CARD_H - 16.0, th.metric_line, 1.1);
            }
            self.fill_layer(scene, root, &l, &to_sx, &to_sy, th.glyph_stroke.mul_alpha(0.22));
            let label = format!("Draw {} in {}", self.active_glyph, self.active_master);
            let bw = (label.chars().count() as f32 * 7.2 + 56.0).min(w - 40.0);
            let r = Rect::new(x + (w - bw) * 0.5, y + h - shell::STRIP_H - shell::CARD_H - 56.0, bw, 38.0);
            let hv = self.hover_amt(TAG_LAYER_ADD);
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: th.accent.mul_alpha(0.86 + 0.14 * hv), radius: 14.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(id, WidgetTag(TAG_LAYER_ADD), true);
            crate::icons::draw_icon(scene, root, Icon::Plus, Rect::new(r.x + 14.0, r.y + 11.0, 16.0, 16.0), 16.0, Color::WHITE, 1.8);
            self.text(scene, root, Rect::new(r.x + 36.0, r.y, bw - 48.0, r.h), &label, 12.5, Color::WHITE, TextAlign::Left);
        }

        // Render Active Glyph Contours, Nodes, Handles & Thickness Rainbow
        if let Some(layer) = self
            .project
            .glyphs
            .get(&self.active_glyph)
            .and_then(|g| g.layers.get(&self.active_master)).cloned()
        {
            let layer = &layer;
            let lx = to_sx(0.0);
            let rx = to_sx(layer.advance_width);
            let (top, foot) = (y + 54.0, y + h - shell::STRIP_H - shell::CARD_H - 16.0);
            // Along the slant of an italic, as the bearings are measured.
            let lean = crate::links::slant(&self.project, &self.active_master).map_or((0.0, 0.0), |(k, mid)| ((to_sy(mid) - top) * k, (to_sy(mid) - foot) * k));
            for at in [lx, rx] {
                self.line(scene, root, at + lean.0, top, at + lean.1, foot, th.metric_line, 1.1);
            }

            self.draw_line(scene, root, Rect::new(x, y, w, h), th);
            self.draw_layer_vector(scene, root, layer, to_sx, to_sy, true, th);
            self.draw_starts(scene, root, th);
            self.draw_box(scene, root, th);
            self.draw_parts(scene, root, th);
            self.draw_mesh(scene, root, th);
            if self.tool == ActiveTool::Colour || self.only_picture(&self.active_glyph, layer) {
                self.draw_color_layers(scene, root, th);
            }

            // Live Inline Kerning Overlay when Kerning tool is active
            if self.tool == ActiveTool::Kerning && !self.line_ui.on {
                let kern_val = self.canvas_pair().0;
                if let Some(partner_layer) = crate::instances::layer_at(&self.project, &self.kern_pair_right, &self.active_master) {
                    let partner_x_offset = self.partner_at(layer.advance_width, partner_layer.advance_width);
                    let to_sx_p = |ux: f32| origin_x + (ux + partner_x_offset) * scale;
                    self.draw_layer_vector(scene, root, &partner_layer, to_sx_p, to_sy, false, th);
                }
                // Inline Kerning HUD pill (top-right of canvas)
                let kx = x + w - 284.0;
                let ky = y + 70.0;
                scene.insert(
                    Some(root),
                    Rect::new(kx, ky, 266.0, 32.0),
                    Primitive::Rect {
                        fill: th.hud_bg,
                        radius: 12.0,
                        border_color: Some(th.accent_border),
                        border_width: 1.0,
                    },
                );
                let pair_lbl = format!("{} + {}  {:+}u", self.active_glyph, self.kern_pair_right, kern_val);
                let cyc_id = scene.insert(
                    Some(root),
                    Rect::new(kx + 6.0, ky + 4.0, 152.0, 24.0),
                    Primitive::Rect {
                        fill: th.accent_soft,
                        radius: 5.0,
                        border_color: None,
                        border_width: 0.0,
                    },
                );
                scene.set_interactive(cyc_id, WidgetTag(TAG_KERN_CYCLE_PAIR), true);
                self.text(scene, root, Rect::new(kx + 6.0, ky + 4.0, 152.0, 24.0), &pair_lbl, 11.5, th.accent, TextAlign::Center);

                let dec_id = scene.insert(
                    Some(root),
                    Rect::new(kx + 164.0, ky + 4.0, 44.0, 24.0),
                    Primitive::Rect {
                        fill: th.surface_elev,
                        radius: 5.0,
                        border_color: Some(th.border_subtle),
                        border_width: 1.0,
                    },
                );
                scene.set_interactive(dec_id, WidgetTag(TAG_KERN_DEC), true);
                self.text(scene, root, Rect::new(kx + 164.0, ky + 4.0, 44.0, 24.0), "-10", 11.0, th.text_primary, TextAlign::Center);

                let inc_id = scene.insert(
                    Some(root),
                    Rect::new(kx + 214.0, ky + 4.0, 44.0, 24.0),
                    Primitive::Rect {
                        fill: th.surface_elev,
                        radius: 5.0,
                        border_color: Some(th.border_subtle),
                        border_width: 1.0,
                    },
                );
                scene.set_interactive(inc_id, WidgetTag(TAG_KERN_INC), true);
                self.text(scene, root, Rect::new(kx + 214.0, ky + 4.0, 44.0, 24.0), "+10", 11.0, th.text_primary, TextAlign::Center);
            }

            // Quick Measure ruler
            if let Some((ma, mb)) = self.measure_line {
                self.line(scene, root, to_sx(ma.x), to_sy(ma.y), to_sx(mb.x), to_sy(mb.y), th.ok, 2.0);
                let lbl = format!("{:.0}u", ma.dist(mb));
                let (lx, ly) = ((to_sx(ma.x) + to_sx(mb.x)) * 0.5, (to_sy(ma.y) + to_sy(mb.y)) * 0.5);
                scene.insert(
                    Some(root),
                    Rect::new(lx - 30.0, ly - 26.0, 60.0, 20.0),
                    Primitive::Rect { fill: th.hud_bg, radius: 10.0, border_color: Some(th.ok), border_width: 1.0 },
                );
                self.text(scene, root, Rect::new(lx - 30.0, ly - 26.0, 60.0, 20.0), &lbl, 11.0, th.text_primary, TextAlign::Center);
            }
            // Selection marquee
            if let Some((ca, cb)) = self.marquee {
                let (x0, x1) = (to_sx(ca.x).min(to_sx(cb.x)), to_sx(ca.x).max(to_sx(cb.x)));
                let (y0, y1) = (to_sy(ca.y).min(to_sy(cb.y)), to_sy(ca.y).max(to_sy(cb.y)));
                scene.insert(
                    Some(root),
                    Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)),
                    Primitive::Rect { fill: th.accent.mul_alpha(0.10), radius: 2.0, border_color: Some(th.accent), border_width: 1.0 },
                );
            }
            if let Some((ca, cb)) = self.shape_drag {
                let (x0, x1) = (to_sx(ca.x).min(to_sx(cb.x)), to_sx(ca.x).max(to_sx(cb.x)));
                let (y0, y1) = (to_sy(ca.y).min(to_sy(cb.y)), to_sy(ca.y).max(to_sy(cb.y)));
                let round = if self.tool == ActiveTool::Ellipse { (x1 - x0).min(y1 - y0) / 2.0 } else { 0.0 };
                scene.insert(
                    Some(root),
                    Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)),
                    Primitive::Rect { fill: th.accent.mul_alpha(0.16), radius: round, border_color: Some(th.accent), border_width: 1.5 },
                );
            }
            // Cleaner erase box
            if let Some((ca, cb)) = self.cleaner_rect {
                let (x0, x1) = (to_sx(ca.x).min(to_sx(cb.x)), to_sx(ca.x).max(to_sx(cb.x)));
                let (y0, y1) = (to_sy(ca.y).min(to_sy(cb.y)), to_sy(ca.y).max(to_sy(cb.y)));
                scene.insert(
                    Some(root),
                    Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)),
                    Primitive::Rect { fill: th.err.mul_alpha(0.12), radius: 2.0, border_color: Some(th.err), border_width: 1.5 },
                );
            }

            // Live Knife cut-line preview
            if let Some((ka, kb)) = self.knife_line {
                self.line(
                    scene,
                    root,
                    to_sx(ka.x),
                    to_sy(ka.y),
                    to_sx(kb.x),
                    to_sy(kb.y),
                    th.err,
                    2.5,
                );
            }

            // Live Power Brush stroke preview
            if self.brush_points.len() >= 2 {
                for seg in self.brush_points.windows(2) {
                    self.line(
                        scene,
                        root,
                        to_sx(seg[0].x),
                        to_sy(seg[0].y),
                        to_sx(seg[1].x),
                        to_sy(seg[1].y),
                        th.accent,
                        4.0,
                    );
                }
            }

            if self.tool == ActiveTool::Colour {
                self.draw_gradient_handles(scene, root, th);
            }
            if self.shell.comb {
                self.draw_comb(scene, root, layer, th);
            }
        }
        if self.tool == ActiveTool::Instructions {
            self.draw_instructions(scene, root, th);
        }

        // Bottom-Right Calm Canvas View Toggles (tucked cleanly out of the title bar!)
        self.build_smart_card(scene, root, x + if self.compare.on { 300.0 } else { 24.0 }, y + 68.0, th);
        self.build_compare_card(scene, root, x + 24.0, y + 68.0, th);
        self.draw_balls(scene, root, th);
        self.draw_tunni(scene, root, th);
        self.draw_suggestions(scene, root, th);
        self.draw_audit(scene, root, th);
        self.build_proposal_card(scene, root, Rect::new(x, y + 74.0, w, 40.0), th);
        let area = Rect::new(x, y, w, h);
        self.build_preview_strip(scene, root, area, th);
        self.build_metrics_card(scene, root, area, th);
        self.build_recent_tabs(scene, root, x + 18.0, y + h - shell::STRIP_H - shell::CARD_H - 48.0, w - 480.0, th);
        let pills = [
            (Icon::Eye, "Quick preview while dragging", self.quick_preview_on_drag, 1101u32),
            (Icon::Magnet, "Snap to guides, nodes, edges, centres, stem widths, tangents and the design grid", self.snapping_enabled, 1102),
            (Icon::Grid, "Design grid", self.show_grid, grid_view::TAG_GRID),
            (Icon::Rainbow, "Thickness rainbow", self.thickness_rainbow, 1103),
            (Icon::Palette, "Colour-code elements", self.color_code_elements, 1104),
            (Icon::Sigma, "Curvature comb", self.shell.comb, 1107),
            (Icon::Stem, "All masters behind the glyph", self.shell.all_masters, TAG_ALL_MASTERS),
            (Icon::Rapid, "Tunni lines on curves", self.aids.tunni, curve_aids::TAG_TUNNI),
            (Icon::Search, "Outline audit marks", self.aids.audit, curve_aids::TAG_AUDIT),
            (Icon::Layers, "Compare with another font (keys 2, 3)", self.compare.on, compare_view::TAG_COMPARE_TOGGLE),
            (Icon::Autotrace, "Background image", self.show_background && self.project.glyphs.get(&self.active_glyph).is_some_and(|g| g.background.is_some()), 1106),
        ];
        let mut px = x + w - 18.0;
        let py = y + h - shell::STRIP_H - shell::CARD_H - 48.0;
        for (icon, tip, on, ptag) in pills.iter().rev() {
            px -= 34.0;
            let r = Rect::new(px, py, 34.0, 28.0);
            let hv = self.hover_amt(*ptag);
            let pid = scene.insert(
                Some(root),
                r,
                Primitive::Rect {
                    fill: if *on { th.accent_soft } else { th.hud_bg },
                    radius: 11.0,
                    border_color: Some(if *on { th.accent_border } else { th.border_subtle }),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(pid, WidgetTag(*ptag), true);
            let col = if *on { th.accent } else { th.text_muted.lerp(th.text_primary, hv) };
            draw_icon(scene, root, *icon, r, 16.0 + hv * 1.5, col, 1.5);
            let state = if *on { "on" } else { "off" };
            self.tooltips.push((*ptag, Rect::new(px, py - 62.0, 34.0, 28.0), format!("{} ({})", tip, state), false));
            px -= 6.0;
        }
    }

    /// The picture behind the glyph, resampled for the present zoom.
    fn draw_background(&mut self, scene: &mut Scene, root: ElementId, area: Rect, th: StudioTheme) {
        let Some(b) = self.project.glyphs.get(&self.active_glyph).and_then(|g| g.background.clone()).filter(|_| self.show_background) else { return };
        let t = self.last_canvas_transform;
        let unit = (b.top - b.bottom) / b.height as f32 * t.scale; // screen pixels per image pixel
        let (left, top) = (t.origin_x + b.left * t.scale, t.baseline_y - b.top * t.scale);
        let (x0, y0) = (left.max(area.x).floor(), top.max(area.y).floor());
        let (x1, y1) = ((left + b.width as f32 * unit).min(area.x + area.w).floor(), (top + b.height as f32 * unit).min(area.y + area.h).floor());
        if x1 <= x0 || y1 <= y0 || unit <= 0.0 {
            return;
        }
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let col = th.accent;
        let key = format!("{:?} {} {} {} {} {} {} {:?}", std::sync::Arc::as_ptr(&b.ink), left, top, unit, w, h, x0, (col.r, col.g, col.b));
        if self.background_cache.as_ref().map(|c| &c.0) != Some(&key) {
            // Each screen pixel averages the image pixels it covers.
            let span = |i: usize, from: f32, start: f32, n: usize| {
                let a = ((from + i as f32 - start) / unit).max(0.0) as usize;
                let e = ((from + i as f32 + 1.0 - start) / unit).ceil().max(0.0) as usize;
                (a.min(n - 1), e.clamp(a.min(n - 1) + 1, n))
            };
            let columns: Vec<(usize, usize)> = (0..w).map(|i| span(i, x0, left, b.width)).collect();
            let mut px = Vec::with_capacity(w * h * 4);
            for j in 0..h {
                let (r0, r1) = span(j, y0, top, b.height);
                for &(c0, c1) in &columns {
                    let sum: usize = (r0..r1).map(|r| b.ink[r * b.width + c0..r * b.width + c1].iter().map(|v| *v as usize).sum::<usize>()).sum();
                    px.extend_from_slice(&[col.r, col.g, col.b, (sum / ((r1 - r0) * (c1 - c0)) * 2 / 5) as u8]);
                }
            }
            self.background_cache = Some((key, px.into()));
        }
        if let Some((_, pixels)) = &self.background_cache {
            scene.insert(Some(root), Rect::new(x0, y0, w as f32, h as f32), Primitive::ImageRgba { width: w as u32, height: h as u32, pixels: pixels.clone(), radius: 0.0 });
        }
    }

    /// The canvas button: choose a picture, or show and hide the one there is.
    fn background_button(&mut self) {
        if self.project.glyphs.get(&self.active_glyph).is_some_and(|g| g.background.is_some()) {
            self.show_background = !self.show_background;
            self.status_hint = format!("Background image {}", if self.show_background { "shown" } else { "hidden" });
            return;
        }
        let Some(path) = std::env::var("GLYPHFORGE_IMAGE_PATH").ok().or_else(|| pick_native_open_path("Background Image — GlyphForge", "Images | *.png *.jpg *.jpeg *.tif *.tiff *.pgm *.ppm")) else {
            self.status_hint = "No image chosen".into();
            return;
        };
        let top = self.project.master(&self.active_master).map_or(700.0, |m| m.metrics.cap_height);
        self.project.push_undo();
        let done = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| crate::actions::set_background(&mut self.project, &self.active_glyph, &b, 0.0, top));
        self.show_background = true;
        self.status_hint = done.unwrap_or_else(|e| {
            self.project.undo_stack.pop();
            format!("Background image: {}", e)
        });
    }

    /// Move an axis to where the pointer is on its slider.
    fn slide_axis(&mut self, i: usize, x: f32) -> bool {
        let (Some(r), Some(a)) = (self.var_tracks.get(i), self.project.axes.get(i)) else { return false };
        let v = a.min + ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) * (a.max - a.min);
        let v = if a.max - a.min > 20.0 { v.round() } else { (v * 100.0).round() / 100.0 };
        self.status_hint = format!("{} {}", a.name, v);
        self.var_loc.insert(a.tag.clone(), v);
        true
    }

    /// Masters, then named instances: name, location, is it a master.
    fn var_rows(&self) -> Vec<(String, crate::instances::Location, bool)> {
        let m = self.project.masters.iter().map(|m| (m.name.clone(), m.location.clone(), true));
        m.chain(self.project.instances.iter().map(|(n, l)| (n.clone(), l.clone(), false))).collect()
    }

    /// The slider location, complete and limited to the axes of this font.
    fn var_location(&self) -> crate::instances::Location {
        self.project.axes.iter().map(|a| (a.tag.clone(), self.var_loc.get(&a.tag).copied().unwrap_or(a.default).clamp(a.min, a.max))).collect()
    }

    fn var_button(&mut self, tag: u32) {
        let at = self.var_location();
        let label: String = at.iter().map(|(t, v)| format!("{}{}", t, v)).collect::<Vec<_>>().join(" ");
        self.project.push_undo();
        let done = match tag {
            TAG_VAR_ADD_MASTER => crate::instances::add_master(&mut self.project, &at, &label, false).map(|_| format!("Master `{}` added: redraw it in the Glyph Studio", label)),
            TAG_VAR_ADD_INSTANCE => {
                self.project.instances.retain(|i| i.0 != label);
                self.project.instances.push((label.clone(), at));
                Ok(format!("Instance `{}` added", label))
            }
            _ => {
                self.project.undo_stack.pop();
                let clean: String = label.chars().filter(|c| c.is_alphanumeric()).collect();
                let path = std::path::Path::new(&self.export_dir).join(format!("{}-{}.ttf", self.project.family_name.replace(' ', ""), clean));
                self.start_export(crate::export::Order::Place { at, name: clean, path });
                return;
            }
        };
        self.status_hint = done.unwrap_or_else(|e| {
            self.project.undo_stack.pop();
            e
        });
    }

    fn build_variations_canvas(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, h: f32, th: StudioTheme) {
        let card = |scene: &mut Scene, r: Rect, fill: Color, radius: f32, border: Color| scene.insert(Some(root), r, Primitive::Rect { fill, radius, border_color: Some(border), border_width: 1.0 });
        self.text(scene, root, Rect::new(x + 24.0, y + 16.0, 200.0, 26.0), "Variations", 15.5, th.text_primary, TextAlign::Left);
        let (masters, sigma, brackets) = self.variation_facts();
        let facts = format!("{} masters · {} instances · {} glyphs with curved paths · {} bracket layers", masters, self.project.instances.len(), sigma, brackets.len());
        self.text(scene, root, Rect::new(x + w - 524.0, y + 16.0, 500.0, 26.0), &facts, 11.0, th.text_muted, TextAlign::Right);

        // ---- Preview ------------------------------------------------------------
        let list_w = 280.0f32.min(w * 0.38);
        let axes: Vec<_> = self.project.axes.iter().take(6).cloned().collect();
        let sliders_h = 24.0 + axes.len().max(1) as f32 * 40.0;
        let (px, py, pw, ph) = (x + 24.0, y + 52.0, w - list_w - 62.0, h - 86.0 - sliders_h);
        card(scene, Rect::new(px, py, pw, ph), th.surface_bg, 18.0, th.border_subtle);
        let at = self.var_location();
        let mixer = crate::instances::Mixer::new(&self.project, &at);
        let shape = mixer.as_ref().ok().and_then(|m| m.glyph(&self.project, self.project.glyphs.get(&self.active_glyph)?));
        let fm = self.project.masters.first().map(|m| m.metrics.clone()).unwrap_or_default();
        if let Some(l) = shape {
            let k = ((ph - 70.0) / (fm.ascender - fm.descender).max(1.0)).min((pw - 60.0) / l.advance_width.max(1.0));
            let (ox, base) = (px + (pw - l.advance_width * k) * 0.5, py + 20.0 + fm.ascender * k);
            self.line(scene, root, px + 16.0, base, px + pw - 16.0, base, th.baseline_line, 1.0);
            self.fill_layer(scene, root, &l, &|u| ox + u * k, &|v| base - v * k, th.glyph_stroke);
        }
        let label = if at.is_empty() { "No axes yet: add one in Actions › Variation".to_string() } else { at.iter().map(|(t, v)| format!("{} {}", t, v)).collect::<Vec<_>>().join("   ") };
        self.text(scene, root, Rect::new(px + 18.0, py + ph - 34.0, pw - 170.0, 24.0), &label, 12.0, th.accent, TextAlign::Left);
        for (k, (tag, icon, tip)) in [
            (TAG_VAR_ADD_MASTER, Icon::Layers, "Add a master here"),
            (TAG_VAR_ADD_INSTANCE, Icon::Plus, "Add a named instance here"),
            (TAG_VAR_EXPORT, Icon::Export, "Export this design as a static TTF"),
        ]
        .into_iter()
        .enumerate()
        {
            self.icon_button(scene, root, Rect::new(px + pw - 126.0 + k as f32 * 38.0, py + ph - 40.0, 32.0, 32.0), tag, icon, tip, th, th.text_secondary, false);
        }

        // ---- Sliders --------------------------------------------------------------
        let sy = py + ph + 14.0;
        card(scene, Rect::new(px, sy, pw, sliders_h), th.surface_bg, 18.0, th.border_subtle);
        self.var_tracks.clear();
        for (i, a) in axes.iter().enumerate() {
            let ry = sy + 12.0 + i as f32 * 40.0;
            let track = Rect::new(px + 130.0, ry, pw - 230.0, 40.0);
            self.var_tracks.push(track);
            let tag = TAG_VAR_AXIS_BASE + i as u32;
            let hv = self.hover_amt(tag);
            let v = at.get(&a.tag).copied().unwrap_or(a.default);
            let part = |v: f32| track.x + track.w * ((v - a.min) / (a.max - a.min).max(1e-6)).clamp(0.0, 1.0);
            self.text(scene, root, Rect::new(px + 18.0, ry, 108.0, 40.0), &a.name, 12.0, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(px + pw - 88.0, ry, 70.0, 40.0), &format!("{}", v), 12.0, th.accent, TextAlign::Right);
            let mid = ry + 20.0;
            card(scene, Rect::new(track.x, mid - 3.0, track.w, 6.0), th.recessed_bg, 3.0, th.border_subtle);
            scene.insert(Some(root), Rect::new(track.x, mid - 3.0, (part(v) - track.x).max(1.0), 6.0), Primitive::Rect { fill: th.accent, radius: 3.0, border_color: None, border_width: 0.0 });
            for m in &self.project.masters {
                let mx = part(m.location.get(&a.tag).copied().unwrap_or(a.default));
                scene.insert(Some(root), Rect::new(mx - 2.5, mid + 9.0, 5.0, 5.0), Primitive::Circle { cx: 2.5, cy: 2.5, radius: 2.5, fill: th.text_muted, stroke: None });
            }
            let rad = 8.0 + hv * 1.5;
            scene.insert(Some(root), Rect::new(part(v) - 12.0, mid - 12.0, 24.0, 24.0), Primitive::Circle { cx: 12.0, cy: 12.0, radius: rad, fill: th.surface_elev, stroke: Some((th.accent, 2.0)) });
            let hit = scene.insert(Some(root), track, Primitive::Rect { fill: Color::rgba(0, 0, 0, 0), radius: 0.0, border_color: None, border_width: 0.0 });
            scene.set_interactive(hit, WidgetTag(tag), true);
        }

        // ---- Masters and instances --------------------------------------------------
        let (lx, ly, lh) = (px + pw + 14.0, y + 52.0, h - 72.0);
        card(scene, Rect::new(lx, ly, list_w, lh), th.surface_bg, 18.0, th.border_subtle);
        let rows = self.var_rows();
        let fits = ((lh - 20.0) / 46.0) as usize;
        let glyph = self.project.glyphs.get(&self.active_glyph);
        let home = self.project.default_master_name();
        let base = glyph.and_then(|g| g.layers.get(&home)).cloned();
        for (i, (name, loc, is_master)) in rows.iter().take(fits.min(100)).enumerate() {
            let tag = TAG_VAR_ROW_BASE + i as u32;
            let hv = self.hover_amt(tag);
            let here = !at.is_empty() && at.iter().all(|(t, v)| loc.get(t).map_or(true, |l| (l - v).abs() < 0.01));
            let r = Rect::new(lx + 8.0, ly + 8.0 + i as f32 * 46.0, list_w - 16.0, 42.0);
            let id = scene.insert(
                Some(root),
                r,
                Primitive::Rect { fill: if here { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) }, radius: 13.0, border_color: if here { Some(th.accent_border) } else { None }, border_width: 1.0 },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            let dot = if !*is_master {
                th.accent
            } else {
                match (&base, glyph.and_then(|g| g.layers.get(name))) {
                    (Some(a), Some(b)) if check_master_compatibility(a, b) != MasterMatchStatus::RedIncompatible => th.ok,
                    _ => th.err,
                }
            };
            scene.insert(Some(root), Rect::new(r.x + 12.0, r.y + 10.0, 8.0, 8.0), Primitive::Circle { cx: 4.0, cy: 4.0, radius: 4.0, fill: dot, stroke: None });
            self.text(scene, root, Rect::new(r.x + 28.0, r.y + 4.0, r.w - 100.0, 20.0), name, 12.0, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(r.x + r.w - 72.0, r.y + 4.0, 60.0, 20.0), if !*is_master { "instance" } else if self.project.masters.get(i).is_some_and(|m| m.partial) { "some glyphs" } else { "master" }, 9.5, th.text_muted, TextAlign::Right);
            self.text(scene, root, Rect::new(r.x + 28.0, r.y + 22.0, r.w - 40.0, 16.0), &crate::instances::location_text(loc), 10.0, th.text_secondary, TextAlign::Left);
        }
        if rows.len() > fits {
            self.text(scene, root, Rect::new(lx, ly + lh - 18.0, list_w, 14.0), &format!("and {} more", rows.len() - fits), 9.5, th.text_muted, TextAlign::Center);
        }
    }

    /// Real counts for the open font: (masters, glyphs with sigma trajectories, bracket layers).
    fn variation_facts(&self) -> (usize, usize, Vec<String>) {
        let mut sigma = 0usize;
        let mut brackets = Vec::new();
        for (name, g) in &self.project.glyphs {
            let mut has_sigma = false;
            for l in g.layers.values() {
                has_sigma |= !l.sigma_trajectories.is_empty();
                for b in &l.bracket_layers {
                    let at: Vec<String> = b.ranges().iter().map(|(t, lo, hi)| format!("{} {:.0}–{:.0}", t, lo, hi)).collect();
                    let line = format!("{} switches shape at {}", name, at.join(" and "));
                    if !brackets.contains(&line) {
                        brackets.push(line);
                    }
                }
            }
            if has_sigma {
                sigma += 1;
            }
        }
        (self.project.masters.len(), sigma, brackets)
    }

    fn build_superkerning_canvas(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, h: f32, th: StudioTheme) {
        let card = |scene: &mut Scene, r: Rect, fill: Color, radius: f32, border: Color| scene.insert(Some(root), r, Primitive::Rect { fill, radius, border_color: Some(border), border_width: 1.0 });
        if self.groups.on {
            return self.build_kern_groups(scene, root, x, y, w, h, th);
        }
        self.text(scene, root, Rect::new(x + 24.0, y + 16.0, 200.0, 26.0), "Kerning", 15.5, th.text_primary, TextAlign::Left);
        let list: Vec<(String, String)> = self.kern_list().into_iter().cloned().collect();
        let info = format!("{} · {} pairs · {} classes", self.active_master, self.project.kerning_pairs.len(), self.project.kerning_classes.len());
        self.text(scene, root, Rect::new(x + w - 264.0, y + 16.0, 240.0, 26.0), &info, 11.0, th.text_muted, TextAlign::Right);

        // ---- Pair list ----------------------------------------------------------
        let (lx, ly, lw, lh) = (x + 24.0, y + 52.0, 300.0f32.min(w * 0.4), h - 72.0);
        card(scene, Rect::new(lx, ly, lw, lh), th.surface_bg, 18.0, th.border_subtle);
        let row = 34.0;
        self.kern_rows = (((lh - 56.0) / row) as usize).clamp(1, 80);
        let pages = list.len().div_ceil(self.kern_rows).max(1);
        self.kern_page = self.kern_page.min(pages - 1);
        let current = self.kern_current();
        for (slot, p) in list.iter().skip(self.kern_page * self.kern_rows).take(self.kern_rows).enumerate() {
            let tag = TAG_KERN_ROW_BASE + slot as u32;
            let hv = self.hover_amt(tag);
            let on = current.as_ref() == Some(p);
            let r = Rect::new(lx + 8.0, ly + 8.0 + slot as f32 * row, lw - 16.0, row - 4.0);
            let id = scene.insert(
                Some(root),
                r,
                Primitive::Rect { fill: if on { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) }, radius: 12.0, border_color: if on { Some(th.accent_border) } else { None }, border_width: 1.0 },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            let short = |n: &str| if n.chars().count() > 15 { format!("{}…", n.chars().take(14).collect::<String>()) } else { n.to_string() };
            self.text(scene, root, Rect::new(r.x + 12.0, r.y, r.w * 0.40, r.h), &short(&p.0), 11.5, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(r.x + r.w * 0.44, r.y, r.w * 0.38, r.h), &short(&p.1), 11.5, th.text_primary, TextAlign::Left);
            self.text(scene, root, Rect::new(r.x + r.w - 62.0, r.y, 50.0, r.h), &format!("{:+}", self.project.kern_value(&self.active_master, p)), 11.5, th.warn, TextAlign::Right);
        }
        let py = ly + lh - 40.0;
        self.icon_button(scene, root, Rect::new(lx + 10.0, py, 30.0, 30.0), TAG_KERN_PREV, Icon::ChevronLeft, "Previous pairs", th, th.text_secondary, true);
        self.icon_button(scene, root, Rect::new(lx + lw - 40.0, py, 30.0, 30.0), TAG_KERN_NEXT, Icon::ChevronRight, "More pairs", th, th.text_secondary, false);
        let foot = if list.is_empty() { "No pairs".to_string() } else { format!("{} listed · page {}/{}", list.len(), self.kern_page + 1, pages) };
        self.text(scene, root, Rect::new(lx + 44.0, py, lw - 88.0, 30.0), &foot, 10.5, th.text_muted, TextAlign::Center);

        // ---- Selected pair ------------------------------------------------------
        let (rx, rw) = (lx + lw + 14.0, w - lw - 62.0);
        card(scene, Rect::new(rx, ly, rw, lh), th.surface_bg, 18.0, th.border_subtle);
        let mut bx = rx + 16.0;
        for (label, on, tag, bw) in [
            ("List", self.superkerning_view == SuperkerningView::TableView, 1500u32, 58.0),
            ("In a word", self.superkerning_view == SuperkerningView::SimplePreview, 1501, 84.0),
            ("All members", self.superkerning_view == SuperkerningView::DetailedPreview, 1502, 100.0),
            (if self.spacing_algo == SpacingAlgorithm::Optical { "Engine: optical" } else { "Engine: shape" }, false, 1503, 122.0),
            ("Listed −10", false, 1504, 92.0),
            ("Groups", false, kern_groups_view::TAG_GROUPS, 70.0),
        ] {
            let hv = self.hover_amt(tag);
            let r = Rect::new(bx, ly + 14.0, bw, 28.0);
            let id = card(scene, r, if on { th.accent } else { th.surface_bg.lerp(th.surface_elev, hv) }, 12.0, if on { th.accent } else { th.border_strong });
            scene.set_interactive(id, WidgetTag(tag), true);
            self.text(scene, root, r, label, 11.0, if on { Color::rgb(255, 255, 255) } else { th.text_primary }, TextAlign::Center);
            bx += bw + 8.0;
        }

        if let Some(pair) = current {
            let value = self.project.kern_value(&self.active_master, &pair);
            self.text(scene, root, Rect::new(rx + 20.0, ly + 54.0, rw - 230.0, 28.0), &format!("{}   {}   {:+}", pair.0, pair.1, value), 15.0, th.text_primary, TextAlign::Left);
            for (k, (tag, icon, tip)) in [
                (TAG_KERN_MINUS, Icon::Minus, "Closer by 5 (Left)"),
                (TAG_KERN_PLUS, Icon::Plus, "Wider by 5 (Right)"),
                (TAG_KERN_SUGGEST, Icon::Magnet, "Suggest a value from the shapes"),
                (TAG_KERN_REMOVE, Icon::Close, "Remove this pair (Delete)"),
            ]
            .into_iter()
            .enumerate()
            {
                self.icon_button(scene, root, Rect::new(rx + rw - 164.0 + k as f32 * 38.0, ly + 52.0, 32.0, 32.0), tag, icon, tip, th, th.text_secondary, false);
            }
            let sides = [self.kern_members(&pair.0), self.kern_members(&pair.1)];
            let area = Rect::new(rx + 16.0, ly + 94.0, rw - 32.0, lh - 164.0);
            if self.superkerning_view == SuperkerningView::TableView {
                for (k, side) in sides.iter().enumerate() {
                    let half = area.w * 0.5;
                    let bx = area.x + k as f32 * half;
                    self.text(scene, root, Rect::new(bx + 4.0, area.y, half, 20.0), &format!("{} side · {} glyphs", if k == 0 { "Left" } else { "Right" }, side.len()), 11.0, th.accent, TextAlign::Left);
                    let cols = ((half / 110.0) as usize).max(1);
                    let rows = ((area.h - 30.0) / 18.0) as usize;
                    for (i, n) in side.iter().take(cols * rows).enumerate() {
                        self.text(scene, root, Rect::new(bx + 4.0 + (i % cols) as f32 * 110.0, area.y + 26.0 + (i / cols) as f32 * 18.0, 106.0, 18.0), n, 10.5, th.text_secondary, TextAlign::Left);
                    }
                }
            } else {
                self.draw_kern_preview(scene, root, area, &sides, value, th);
            }
        }

        // ---- Entry --------------------------------------------------------------
        let iy = ly + lh - 54.0;
        card(scene, Rect::new(rx + 14.0, iy, rw - 70.0, 38.0), th.recessed_bg, 19.0, if self.kern_input.is_empty() { th.border_subtle } else { th.accent_border });
        let (shown, col) = if self.kern_input.is_empty() {
            ("Type a name to filter, or a pair and value:  A V -60".to_string(), th.text_muted)
        } else {
            (self.field_view(&self.kern_input, ((rw - 110.0) / 7.2) as usize), th.text_primary)
        };
        self.text(scene, root, Rect::new(rx + 32.0, iy, rw - 110.0, 38.0), &shown, 12.0, col, TextAlign::Left);
        self.icon_button(scene, root, Rect::new(rx + rw - 50.0, iy + 2.0, 34.0, 34.0), TAG_KERN_SET, Icon::Plus, "Set the pair (Enter)", th, th.accent, false);
    }

    /// The pair between two neighbours; "all members" lays the other glyphs of each class over it.
    fn draw_kern_preview(&self, scene: &mut Scene, root: ElementId, area: Rect, sides: &[Vec<String>; 2], value: i32, th: StudioTheme) {
        let layer = |n: &str| {
            let l = crate::instances::layer_at(&self.project, n, &self.active_master)?;
            Some(crate::ttf_compiler::flatten_layer_components(&self.project, &l, &l.master_name))
        };
        let (Some(l), Some(r)) = (sides[0].iter().find_map(|n| layer(n)), sides[1].iter().find_map(|n| layer(n))) else { return };
        let m = self.project.master(&self.active_master).map(|m| m.metrics.clone()).unwrap_or_default();
        let lower = sides[0].iter().chain(&sides[1]).all(|n| n.starts_with(|c: char| c.is_lowercase()));
        // Right to left the second glyph stands on the left, and Latin neighbours say nothing.
        let dirs = crate::kern_groups::Directions::new(&self.project);
        let rtl = sides[0].first().zip(sides[1].first()).is_some_and(|(a, b)| dirs.pair(&self.project, a, b));
        let around = if rtl { None } else { layer(if lower { "n" } else { "H" }) };
        let (l, r, sides) = if rtl { (r, l, [&sides[1], &sides[0]]) } else { (l, r, [&sides[0], &sides[1]]) };
        let aw = around.as_ref().map_or(0.0, |a| a.advance_width);
        let total = aw * 2.0 + l.advance_width + r.advance_width + value as f32;
        let scale = (area.w / total.max(1.0)).min(area.h / (m.ascender - m.descender).max(1.0));
        let left = area.x + (area.w - total * scale) * 0.5;
        let base = area.y + (area.h + (m.ascender + m.descender) * scale) * 0.5;
        self.line(scene, root, area.x, base, area.x + area.w, base, th.baseline_line, 1.0);
        let outline = |scene: &mut Scene, lay: &GlyphLayer, at: f32, col: Color, width: f32| {
            for c in lay.all_contours() {
                let p = flatten_contour(c, 10);
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    self.line(scene, root, left + (at + a.x) * scale, base - a.y * scale, left + (at + b.x) * scale, base - b.y * scale, col, width);
                }
            }
        };
        let joint = aw + l.advance_width;
        if let Some(a) = &around {
            for at in [0.0, joint + value as f32 + r.advance_width] {
                self.fill_layer(scene, root, a, &|x| left + (at + x) * scale, &|y| base - y * scale, th.text_muted.mul_alpha(0.55));
            }
        }
        for (lay, at) in [(&l, aw), (&r, joint + value as f32)] {
            self.fill_layer(scene, root, lay, &|x| left + (at + x) * scale, &|y| base - y * scale, th.glyph_stroke);
        }
        if self.superkerning_view == SuperkerningView::DetailedPreview {
            for o in sides[0].iter().skip(1).take(12).filter_map(|n| layer(n)) {
                outline(scene, &o, joint - o.advance_width, th.sigma.mul_alpha(0.8), 1.0);
            }
            for o in sides[1].iter().skip(1).take(12).filter_map(|n| layer(n)) {
                outline(scene, &o, joint + value as f32, th.sigma.mul_alpha(0.8), 1.0);
            }
        }
    }

    /// Compile and draw the proof when the text, features, theme or width changed.
    fn refresh_proof(&mut self, width: f32, height: f32, ink: Color) {
        let key = format!("{}\u{0}{}\u{0}{}\u{0}{}\u{0}{:?}\u{0}{}", self.notepad_text, self.notepad_features, self.active_master, width as i32, (ink.r, ink.g, ink.b), height as i32);
        if self.proof.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        let shaper = match self.proof.take() {
            Some(p) => p.shaper,
            None => crate::proof::Shaper::new(&self.project, &self.active_master),
        };
        let (mut opt, mut note) = match crate::proof::ShapeOptions::parse(&self.notepad_features) {
            Ok(o) => (o, String::new()),
            Err(e) => (Default::default(), e),
        };
        opt.ink = [ink.r, ink.g, ink.b];
        // An empty field shows a sample when a language or script is named.
        let mut shown = self.notepad_text.clone();
        if opt.script.is_some() || (shown.trim().is_empty() && opt.language.is_some()) {
            match opt.text_for(&self.project, &shown) {
                Ok((text, said)) => (shown, note) = (text, said),
                Err(e) => note = e,
            }
        }
        let upm = self.project.master(&self.active_master).map_or(1000.0, |m| m.metrics.upm);
        let mut images = Vec::new();
        let mut used = 0.0;
        let sizes = if opt.sizes.is_empty() { vec![96.0f32, 60.0, 36.0, 24.0, 16.0, 12.0] } else { opt.sizes.iter().map(|s| s.clamp(4.0, 1000.0)).collect() };
        for px in sizes {
            let lines = shaper.wrap(&self.project, &self.active_master, &shown, &opt, (width - px * 0.5) * upm / px);
            match crate::proof::render_lines(&self.project, &self.active_master, &shaper, &lines, px, &opt) {
                Ok(img) => {
                    if used + img.height as f32 > height {
                        continue;
                    }
                    used += img.height as f32;
                    let rgba: Vec<u8> = if img.rgba.is_empty() { img.pixels.iter().flat_map(|v| [ink.r, ink.g, ink.b, 255 - v]).collect() } else { img.rgba };
                    images.push((px, img.width as u32, img.height as u32, rgba.into()));
                }
                Err(e) => note = e,
            }
        }
        let missing = crate::proof::missing(&self.project, &shown);
        if note.is_empty() && !missing.is_empty() {
            note = format!("Not in this font: {}", missing.iter().take(12).map(|c| c.to_string()).collect::<Vec<_>>().join(" "));
        }
        self.proof = Some(Proof { key, shaper, images, note });
    }

    fn build_notepad_canvas(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, h: f32, th: StudioTheme) {
        self.text(scene, root, Rect::new(x + 24.0, y + 16.0, 200.0, 26.0), "Notepad", 15.5, th.text_primary, TextAlign::Left);
        // ---- Fields ---------------------------------------------------------------
        let fw = (w - 62.0) * 0.64;
        for (tag, r, value, hint, on) in [
            (TAG_NOTEPAD_TEXT, Rect::new(x + 24.0, y + 50.0, fw, 38.0), &self.notepad_text, "Type any text; /name picks a glyph by name", !self.notepad_on_features),
            (TAG_NOTEPAD_FEATURES, Rect::new(x + 38.0 + fw, y + 50.0, w - 62.0 - fw, 38.0), &self.notepad_features, "Features:  ss01 -liga lang=ta", self.notepad_on_features),
        ] {
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: th.recessed_bg, radius: 19.0, border_color: Some(if on { th.accent_border } else { th.border_subtle }), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            let room = (r.w / 7.6) as usize;
            let shown = if on { self.field_view(value, room) } else if value.is_empty() { hint.to_string() } else { value.chars().take(room).collect() };
            self.text(scene, root, Rect::new(r.x + 18.0, r.y, r.w - 36.0, r.h), &shown, 12.0, if value.is_empty() { th.text_muted } else { th.text_primary }, TextAlign::Left);
        }
        // ---- Proof ------------------------------------------------------------------
        let area = Rect::new(x + 24.0, y + 102.0, w - 48.0, h - 148.0);
        scene.insert(Some(root), area, Primitive::Rect { fill: th.surface_bg, radius: 18.0, border_color: Some(th.border_subtle), border_width: 1.0 });
        self.refresh_proof(area.w - 90.0, area.h - 16.0, th.glyph_stroke);
        let Some(p) = &self.proof else { return };
        let mut ly = area.y + 8.0;
        for (px, iw, ih, pixels) in &p.images {
            self.text(scene, root, Rect::new(area.x + 12.0, ly + *ih as f32 * 0.5 - 8.0, 44.0, 16.0), &format!("{:.0} px", px), 9.5, th.accent, TextAlign::Left);
            scene.insert(Some(root), Rect::new(area.x + 60.0, ly, *iw as f32, *ih as f32), Primitive::ImageRgba { width: *iw, height: *ih, pixels: pixels.clone(), radius: 0.0 });
            ly += *ih as f32;
        }
        let note = if p.note.is_empty() { "Shaped with the font's own features, kerning and marks, as other programs will show it" } else { &p.note };
        self.text(scene, root, Rect::new(x + 24.0, y + h - 36.0, w - 48.0, 18.0), note, 11.0, if p.note.is_empty() { th.text_muted } else { th.warn }, TextAlign::Left);
    }

    /// Indices of the actions in the chosen group.
    fn group_actions(&self) -> Vec<usize> {
        let group = action_groups()[self.act_group.min(action_groups().len() - 1)];
        (0..crate::actions::ACTIONS.len()).filter(|&i| crate::actions::ACTIONS[i].group == group).collect()
    }

    /// Select an action and fill in its present or default values.
    pub fn select_action(&mut self, index: usize) {
        let act = &crate::actions::ACTIONS[index.min(crate::actions::ACTIONS.len() - 1)];
        self.act_sel = index;
        self.act_group = action_groups().iter().position(|g| *g == act.group).unwrap_or(0);
        let at = self.group_actions().iter().position(|&i| i == index).unwrap_or(0);
        self.act_page = at / self.act_rows.max(1);
        let present = if act.group == "Font info" { crate::actions::current_value(&self.project, act.id) } else { None };
        self.act_input = present.filter(|v| v != "automatic").unwrap_or_else(|| act.default.to_string());
        if act.group == "Font info" {
            self.info_load();
        }
        if act.id == "reinterpolate" {
            self.act_input = crate::smart::home(&self.project, &self.active_master).to_string();
        }
    }

    /// Run the selected action with the typed values. One undo step for outlines and kerning.
    /// `false` when it did not run.
    pub fn run_selected_action(&mut self) -> bool {
        let act = &crate::actions::ACTIONS[self.act_sel];
        let one = crate::actions::single_glyph(act) || act.id == "delete_glyph" || !self.act_all;
        let names: Vec<String> = if one { vec![self.active_glyph.clone()] } else { self.project.glyphs.keys().cloned().collect() };
        let input = self.act_input.clone();
        if let Some(order) = self.order_of(act.id, &input) {
            // Nothing changes in the font. A bare file name goes where the exports go.
            self.start_export(order);
            return true;
        }
        if matches!(act.id, "next_proposal" | "previous_proposal") {
            // Only another glyph is shown: no undo step.
            let done = crate::actions::run(&mut self.project, act.id, "", &names);
            if let Some(g) = crate::actions::goes_to(&self.project, act.id, &self.active_glyph) {
                self.show_glyph(g);
            }
            self.status_hint = done.unwrap_or_else(|e| e);
            return true;
        }
        self.project.push_undo();
        match crate::actions::run(&mut self.project, act.id, &input, &names) {
            Ok(msg) => {
                self.status_hint = msg;
                self.selected_node = None;
                self.selected_nodes.clear();
                self.pen_active_contour = None;
                let made = input.split_whitespace().next().unwrap_or("");
                if matches!(act.id, "derive" | "duplicate" | "rename" | "new_glyph") && self.project.glyphs.contains_key(made) {
                    self.active_glyph = made.to_string();
                } else if !self.project.glyphs.contains_key(&self.active_glyph) {
                    self.active_glyph = self.project.glyphs.keys().next().cloned().unwrap_or_default();
                }
            }
            Err(e) => {
                self.project.undo_stack.pop();
                self.status_hint = e;
                return false;
            }
        }
        true
    }

    fn build_actions_canvas(&mut self, scene: &mut Scene, root: ElementId, x: f32, y: f32, w: f32, h: f32, th: StudioTheme) {
        let act = &crate::actions::ACTIONS[self.act_sel];
        self.text(scene, root, Rect::new(x + 24.0, y + 14.0, 120.0, 28.0), "Actions", 15.0, th.text_primary, TextAlign::Left);
        let mut gx = x + 104.0;
        // The chips get narrower where the page has no room for all.
        let groups = action_groups();
        let letters: usize = groups.iter().map(|g| g.len()).sum();
        let pad = ((w - 128.0 - letters as f32 * 6.6) / groups.len() as f32 - 6.0).clamp(8.0, 26.0);
        for (i, g) in action_groups().iter().enumerate() {
            let tag = TAG_ACTION_GROUP_BASE + i as u32;
            let (on, hv) = (i == self.act_group, self.hover_amt(tag));
            let gw = pad + g.len() as f32 * 6.6;
            let id = scene.insert(
                Some(root),
                Rect::new(gx, y + 14.0, gw, 28.0),
                Primitive::Rect {
                    fill: if on { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) },
                    radius: 14.0,
                    border_color: Some(if on { th.accent_border } else { th.border_subtle }),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            self.text(scene, root, Rect::new(gx, y + 14.0, gw, 28.0), g, 11.5, if on { th.accent } else { th.text_secondary }, TextAlign::Center);
            gx += gw + 6.0;
        }

        if self.on_info_form() {
            return self.build_info_form(scene, root, Rect::new(x + 24.0, y + 52.0, w - 48.0, h - 62.0), th);
        }

        // ---- Left: actions of the group ---------------------------------------------
        let (lx, ly, lw, lh) = (x + 24.0, y + 52.0, 262.0, h - 76.0);
        let panel = Primitive::Rect { fill: th.surface_bg, radius: 18.0, border_color: Some(th.border_subtle), border_width: 1.0 };
        scene.insert(Some(root), Rect::new(lx, ly, lw, lh), panel.clone());
        let list = self.group_actions();
        let row_h = 36.0;
        self.act_rows = (((lh - 56.0) / row_h).floor() as usize).clamp(1, 60);
        let pages = list.len().div_ceil(self.act_rows).max(1);
        self.act_page = self.act_page.min(pages - 1);
        for (slot, &i) in list.iter().skip(self.act_page * self.act_rows).take(self.act_rows).enumerate() {
            let tag = TAG_ACTION_ROW_BASE + slot as u32;
            let r = Rect::new(lx + 8.0, ly + 8.0 + slot as f32 * row_h, lw - 16.0, row_h - 4.0);
            let (on, hv) = (i == self.act_sel, self.hover_amt(tag));
            let id = scene.insert(
                Some(root),
                r,
                Primitive::Rect {
                    fill: if on { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) },
                    radius: 13.0,
                    border_color: on.then_some(th.accent_border),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            let item = &crate::actions::ACTIONS[i];
            self.text(scene, root, Rect::new(r.x + 14.0, r.y, r.w - 28.0, r.h), item.title, 12.5, th.text_primary, TextAlign::Left);
            if let (true, Some(v)) = (item.group == "Font info", crate::actions::current_value(&self.project, item.id)) {
                let v: String = v.chars().take(16).collect();
                self.text(scene, root, Rect::new(r.x + 110.0, r.y, r.w - 122.0, r.h), &v, 11.0, th.text_muted, TextAlign::Right);
            }
        }
        if pages > 1 {
            let py = ly + lh - 40.0;
            self.icon_button(scene, root, Rect::new(lx + 10.0, py, 30.0, 30.0), TAG_ACTION_PREV, Icon::ChevronLeft, "Previous actions", th, th.text_secondary, true);
            self.icon_button(scene, root, Rect::new(lx + lw - 40.0, py, 30.0, 30.0), TAG_ACTION_NEXT, Icon::ChevronRight, "More actions", th, th.text_secondary, false);
            self.text(scene, root, Rect::new(lx + 44.0, py, lw - 88.0, 30.0), &format!("page {}/{}", self.act_page + 1, pages), 10.5, th.text_muted, TextAlign::Center);
        }

        // ---- Right: what it does, the glyph, the values --------------------------------
        let (rx, ry, rw, rh) = (lx + lw + 14.0, ly, w - 48.0 - lw - 14.0, lh);
        scene.insert(Some(root), Rect::new(rx, ry, rw, rh), panel);
        self.text(scene, root, Rect::new(rx + 20.0, ry + 12.0, rw - 40.0, 28.0), act.title, 19.0, th.accent, TextAlign::Left);
        // Wrap the explanation at word boundaries.
        let max = ((rw - 40.0) / 6.4).max(20.0) as usize;
        let mut lines = vec![String::new()];
        for word in act.help.split(' ') {
            if lines.last().is_some_and(|l| !l.is_empty() && l.len() + word.len() >= max) {
                lines.push(String::new());
            }
            if let Some(l) = lines.last_mut() {
                if !l.is_empty() {
                    l.push(' ');
                }
                l.push_str(word);
            }
        }
        for (i, l) in lines.iter().take(3).enumerate() {
            self.text(scene, root, Rect::new(rx + 20.0, ry + 42.0 + i as f32 * 18.0, rw - 40.0, 18.0), l, 12.0, th.text_secondary, TextAlign::Left);
        }

        let (px, py, pw, ph) = (rx + 14.0, ry + 104.0, rw - 28.0, rh - 104.0 - 112.0);
        if ph > 60.0 {
            scene.insert(Some(root), Rect::new(px, py, pw, ph), Primitive::Rect { fill: th.recessed_bg, radius: 16.0, border_color: Some(th.border_subtle), border_width: 1.0 });
            let layer = crate::instances::layer_at(&self.project, &self.active_glyph, &self.active_master);
            if let Some(layer) = layer.as_deref() {
                let m = self.project.masters.iter().find(|m| m.name == layer.master_name).or_else(|| self.project.masters.first()).map(|m| m.metrics.clone()).unwrap_or_default();
                let flat = crate::ttf_compiler::flatten_layer_components(&self.project, layer, &layer.master_name);
                let b = flat.bounds().unwrap_or((0.0, 0.0, 0.0, 0.0));
                let (lo, hi) = (m.descender.min(b.1), m.ascender.max(b.3));
                let (x0, x1) = (b.0.min(0.0), b.2.max(layer.advance_width));
                let k = ((ph - 48.0) / (hi - lo).max(1.0)).min((pw - 48.0) / (x1 - x0).max(1.0));
                let ox = px + (pw - (x1 - x0) * k) * 0.5 - x0 * k;
                let base = py + 24.0 + hi * k;
                for (v, name) in [(0.0, "baseline"), (m.x_height, "x-height"), (m.cap_height, "cap height")] {
                    let gy = base - v * k;
                    self.line(scene, root, px + 12.0, gy, px + pw - 12.0, gy, th.border_subtle, 1.0);
                    self.text(scene, root, Rect::new(px + 14.0, gy - 14.0, 90.0, 13.0), name, 9.0, th.text_muted, TextAlign::Left);
                }
                for v in [0.0, layer.advance_width] {
                    self.line(scene, root, ox + v * k, py + 14.0, ox + v * k, py + ph - 14.0, th.border_strong, 1.0);
                }
                self.draw_layer_vector(scene, root, &flat, |u| ox + u * k, |u| base - u * k, false, th);
                let info = format!("{} · width {:.0} · {} contours · {} nodes", self.active_glyph, layer.advance_width, flat.all_contours().len(), flat.all_contours().iter().map(|c| c.nodes.len()).sum::<usize>());
                self.text(scene, root, Rect::new(px + 14.0, py + ph - 24.0, pw - 28.0, 18.0), &info, 10.5, th.text_muted, TextAlign::Right);
            }
        }

        let font_wide = crate::actions::is_font_wide(act);
        let single = crate::actions::single_glyph(act) || act.id == "delete_glyph";
        let sy = ry + rh - 100.0;
        let scope = if font_wide {
            "Works on the whole font".to_string()
        } else if single || !self.act_all {
            format!("This glyph: {}", self.active_glyph)
        } else {
            format!("All {} glyphs", self.project.glyphs.len())
        };
        let chip_w = 44.0 + scope.len() as f32 * 6.4;
        let hv = self.hover_amt(TAG_ACTION_SCOPE);
        let id = scene.insert(
            Some(root),
            Rect::new(rx + 14.0, sy, chip_w, 30.0),
            Primitive::Rect { fill: th.surface_elev.lerp(th.accent_soft, hv), radius: 15.0, border_color: Some(th.border_subtle), border_width: 1.0 },
        );
        if !font_wide && !single {
            scene.set_interactive(id, WidgetTag(TAG_ACTION_SCOPE), true);
        }
        draw_icon(scene, root, if font_wide || (self.act_all && !single) { Icon::Grid } else { Icon::Glyph }, Rect::new(rx + 22.0, sy, 18.0, 30.0), 14.0, th.accent, 1.5);
        self.text(scene, root, Rect::new(rx + 44.0, sy, chip_w - 36.0, 30.0), &scope, 11.5, th.text_primary, TextAlign::Left);
        self.text(scene, root, Rect::new(rx + chip_w + 26.0, sy, rw - chip_w - 46.0, 30.0), "Every master is changed · Ctrl+Z undoes outlines and kerning", 10.5, th.text_muted, TextAlign::Right);

        let iy = ry + rh - 54.0;
        let takes = !act.params.is_empty();
        scene.insert(
            Some(root),
            Rect::new(rx + 14.0, iy, rw - 70.0, 38.0),
            Primitive::Rect { fill: th.recessed_bg, radius: 19.0, border_color: Some(if takes { th.accent_border } else { th.border_subtle }), border_width: 1.0 },
        );
        let label_w = if takes { 18.0 + act.params.len() as f32 * 6.6 } else { 0.0 };
        if takes {
            self.text(scene, root, Rect::new(rx + 32.0, iy, label_w, 38.0), act.params, 11.5, th.text_muted, TextAlign::Left);
        }
        let shown = if takes { self.field_view(&self.act_input, ((rw - 110.0 - label_w) / 7.8) as usize) } else { "No values needed: press Enter or the button to run".to_string() };
        self.text(scene, root, Rect::new(rx + 32.0 + label_w, iy, rw - 110.0 - label_w, 38.0), &shown, 13.0, if takes { th.text_primary } else { th.text_muted }, TextAlign::Left);
        self.icon_button(scene, root, Rect::new(rx + rw - 50.0, iy + 2.0, 34.0, 34.0), TAG_ACTION_RUN, Icon::Play, "Run (Enter)", th, th.accent, false);
    }

    /// Select a feature on the Features page and bring its row into view.
    pub fn select_feature(&mut self, index: usize) {
        let n = crate::features::feature_list(&self.project.layout).len();
        if n == 0 {
            return;
        }
        self.feat_sel = index.min(n - 1);
        self.feat_page = self.feat_sel / self.feat_rows.max(1);
        self.feat_rule_page = 0;
    }

    /// Add the rule typed on the Features page: `tag: rule`, or a bare rule for the selected feature.
    pub fn add_feature_rule(&mut self) {
        let input = self.feat_input.trim().to_string();
        if input.is_empty() {
            self.status_hint = "Type a rule first, such as  liga: f i -> f_i".into();
            return;
        }
        let list = crate::features::feature_list(&self.project.layout);
        let selected = list.get(self.feat_sel);
        let explicit = input.split_once(':').filter(|(t, _)| t.trim().len() == 4 && !t.contains("->"));
        let (tag, rule) = match (explicit, selected) {
            (Some((t, r)), _) => (t.trim().to_string(), r.to_string()),
            (None, _) if input.contains('=') => ("kern".to_string(), input.clone()),
            (None, Some(f)) if !f.pos => (f.tag.clone(), input.clone()),
            _ => {
                self.status_hint = "Start the rule with a feature tag, such as  liga: f i -> f_i".into();
                return;
            }
        };
        self.project.push_undo();
        match crate::features::add_rule(&mut self.project, &tag, &rule) {
            Ok(msg) => {
                self.status_hint = msg;
                self.feat_input.clear();
                self.feat_cache.0.clear();
                let list = crate::features::feature_list(&self.project.layout);
                if let Some(i) = list.iter().position(|f| !f.pos && f.tag == tag) {
                    self.select_feature(i);
                }
            }
            Err(e) => {
                self.project.undo_stack.pop();
                self.status_hint = e;
            }
        }
    }

    fn build_features_canvas(
        &mut self,
        scene: &mut Scene,
        root: ElementId,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        th: StudioTheme,
    ) {
        let list = crate::features::feature_list(&self.project.layout);
        if self.feat_sel >= list.len() {
            self.feat_sel = list.len().saturating_sub(1);
        }
        let layout = &self.project.layout;
        let (n_sub, n_pos) = (layout.features.len(), layout.pos_features.len());
        let lookup_total = layout.lookups.len() + layout.pos_lookups.len();
        let rule_total = layout.rule_count();
        let class_total = layout.glyph_class.len();
        self.text(scene, root, Rect::new(x + 24.0, y + 16.0, 300.0, 24.0), "Features", 15.0, th.text_primary, TextAlign::Left);
        self.text(
            scene,
            root,
            Rect::new(x + 120.0, y + 16.0, w - 144.0, 24.0),
            &format!(
                "{} substitution · {} positioning · {} lookups · {} glyph classes",
                n_sub,
                n_pos,
                lookup_total,
                class_total
            ),
            11.0,
            th.text_muted,
            TextAlign::Right,
        );

        // ---- Left: the feature list -------------------------------------------------
        let (lx, ly, lw, lh) = (x + 24.0, y + 52.0, 262.0, h - 76.0);
        scene.insert(
            Some(root),
            Rect::new(lx, ly, lw, lh),
            Primitive::Rect { fill: th.surface_bg, radius: 18.0, border_color: Some(th.border_subtle), border_width: 1.0 },
        );
        let row_h = 36.0;
        let rows = (((lh - 56.0) / row_h).floor() as usize).clamp(1, 60);
        self.feat_rows = rows;
        let pages = (list.len().max(1) + rows - 1) / rows;
        if self.feat_page >= pages {
            self.feat_page = pages - 1;
        }
        for (i, f) in list.iter().enumerate().skip(self.feat_page * rows).take(rows) {
            let slot = (i - self.feat_page * rows) as u32;
            let tag = TAG_FEATURE_ROW_BASE + slot;
            let r = Rect::new(lx + 8.0, ly + 8.0 + slot as f32 * row_h, lw - 16.0, row_h - 4.0);
            let hv = self.hover_amt(tag);
            let selected = i == self.feat_sel;
            let id = scene.insert(
                Some(root),
                r,
                Primitive::Rect {
                    fill: if selected { th.accent_soft } else { th.surface_bg.lerp(th.surface_elev, hv) },
                    radius: 13.0,
                    border_color: if selected { Some(th.accent_border) } else { None },
                    border_width: 1.0,
                },
            );
            scene.set_interactive(id, WidgetTag(tag), true);
            let badge = if f.pos { th.sigma } else { th.accent };
            scene.insert(
                Some(root),
                Rect::new(r.x + 8.0, r.y + 8.0, 34.0, 16.0),
                Primitive::Rect { fill: th.recessed_bg, radius: 8.0, border_color: Some(badge), border_width: 1.0 },
            );
            self.text(scene, root, Rect::new(r.x + 8.0, r.y + 8.0, 34.0, 16.0), if f.pos { "POS" } else { "SUB" }, 8.5, badge, TextAlign::Center);
            self.text(scene, root, Rect::new(r.x + 50.0, r.y, 60.0, r.h), &f.tag, 13.5, th.text_primary, TextAlign::Left);
            let side = if f.scripts.is_empty() {
                format!("{} lookups · unused", f.lookups.len())
            } else if f.scripts.len() <= 2 {
                format!("{} · {}", f.lookups.len(), f.scripts.join(" "))
            } else {
                format!("{} · {} scripts", f.lookups.len(), f.scripts.len())
            };
            self.text(scene, root, Rect::new(r.x + 100.0, r.y, r.w - 110.0, r.h), &side, 10.0, th.text_muted, TextAlign::Right);
        }
        let pager_y = ly + lh - 40.0;
        self.icon_button(scene, root, Rect::new(lx + 10.0, pager_y, 30.0, 30.0), TAG_FEATURE_LIST_PREV, Icon::ChevronLeft, "Previous features", th, th.text_secondary, true);
        self.icon_button(scene, root, Rect::new(lx + 86.0, ly - 40.0, 30.0, 30.0), TAG_FEATURE_OPEN, Icon::Open, "Open feature code (.fea)", th, th.text_secondary, false);
        self.icon_button(scene, root, Rect::new(lx + 122.0, ly - 40.0, 30.0, 30.0), TAG_FEATURE_SAVE, Icon::Save, "Save feature code (.fea)", th, th.text_secondary, false);
        self.icon_button(scene, root, Rect::new(lx + 158.0, ly - 40.0, 30.0, 30.0), steps_view::TAG_STEPS_TOGGLE, Icon::Play, "Follow a text through the features, step by step", th, th.text_secondary, false);
        self.icon_button(scene, root, Rect::new(lx + lw - 40.0, pager_y, 30.0, 30.0), TAG_FEATURE_LIST_NEXT, Icon::ChevronRight, "More features", th, th.text_secondary, false);
        self.text(
            scene,
            root,
            Rect::new(lx + 44.0, pager_y, lw - 88.0, 30.0),
            &if list.is_empty() { "No features".to_string() } else { format!("{} of {} · page {}/{}", self.feat_sel + 1, list.len(), self.feat_page + 1, pages) },
            10.5,
            th.text_muted,
            TextAlign::Center,
        );

        // ---- Right: the rules of the selected feature -------------------------------
        let (rx, ry, rw, rh) = (lx + lw + 14.0, ly, w - 48.0 - lw - 14.0, lh);
        scene.insert(
            Some(root),
            Rect::new(rx, ry, rw, rh),
            Primitive::Rect { fill: th.surface_bg, radius: 18.0, border_color: Some(th.border_subtle), border_width: 1.0 },
        );
        let line_h = 20.0;
        let rule_rows = (((rh - 132.0) / line_h).floor() as usize).max(1);
        self.feat_rule_rows = rule_rows;
        if let Some(f) = list.get(self.feat_sel) {
            let key = format!(
                "{}|{}|{}|{}|{}|{}|{}",
                self.project.family_name,
                self.project.glyphs.len(),
                f.pos,
                f.index,
                f.tag,
                lookup_total,
                rule_total
            );
            if self.feat_cache.0 != key {
                self.feat_cache = (key, crate::features::feature_lines(&self.project.layout, f, 4000));
            }
            let name = self.project.layout.set_names.get(&f.tag).map_or_else(|| crate::features::feature_name(&f.tag).to_string(), |n| n.clone());
            self.text(scene, root, Rect::new(rx + 20.0, ry + 12.0, 70.0, 28.0), &f.tag, 19.0, th.accent, TextAlign::Left);
            self.text(
                scene,
                root,
                Rect::new(rx + 84.0, ry + 14.0, rw - 150.0, 26.0),
                &format!("{}{}", name, if f.pos { "  ·  positioning" } else { "  ·  substitution" }).trim_start_matches("  ·  ").to_string(),
                13.0,
                th.text_primary,
                TextAlign::Left,
            );
            let scripts = if f.scripts.is_empty() { "not used by any script".to_string() } else { format!("Scripts: {}", f.scripts.join(", ")) };
            let mut scripts_short: String = scripts.chars().take(120).collect();
            if scripts_short.len() < scripts.len() {
                scripts_short.push('…');
            }
            self.text(scene, root, Rect::new(rx + 20.0, ry + 40.0, rw - 40.0, 18.0), &scripts_short, 10.5, th.text_muted, TextAlign::Left);
            self.icon_button(scene, root, Rect::new(rx + rw - 44.0, ry + 10.0, 30.0, 30.0), TAG_FEATURE_REMOVE, Icon::Close, "Remove this feature", th, th.text_secondary, false);

            let total = self.feat_cache.1.len();
            let rule_pages = (total.max(1) + rule_rows - 1) / rule_rows;
            if self.feat_rule_page >= rule_pages {
                self.feat_rule_page = rule_pages - 1;
            }
            let mut yy = ry + 68.0;
            for line in self.feat_cache.1.iter().skip(self.feat_rule_page * rule_rows).take(rule_rows) {
                let heading = line.starts_with("Lookup");
                if heading {
                    scene.insert(
                        Some(root),
                        Rect::new(rx + 14.0, yy + 1.0, rw - 28.0, line_h - 2.0),
                        Primitive::Rect { fill: th.recessed_bg, radius: 9.0, border_color: None, border_width: 0.0 },
                    );
                }
                let shown: String = line.chars().take(((rw - 48.0) / 6.6) as usize).collect();
                self.text(
                    scene,
                    root,
                    Rect::new(rx + 24.0, yy, rw - 48.0, line_h),
                    &shown,
                    if heading { 10.5 } else { 12.0 },
                    if heading { th.text_secondary } else { th.text_primary },
                    TextAlign::Left,
                );
                yy += line_h;
            }
            let py = ry + rh - 96.0;
            self.icon_button(scene, root, Rect::new(rx + rw - 84.0, py, 30.0, 30.0), TAG_FEATURE_RULES_PREV, Icon::ChevronLeft, "Previous rules (Left)", th, th.text_secondary, false);
            self.icon_button(scene, root, Rect::new(rx + rw - 48.0, py, 30.0, 30.0), TAG_FEATURE_RULES_NEXT, Icon::ChevronRight, "More rules (Right)", th, th.text_secondary, false);
            self.text(
                scene,
                root,
                Rect::new(rx + 20.0, py, rw - 110.0, 30.0),
                &format!("{} lines · page {}/{}", total, self.feat_rule_page + 1, rule_pages),
                10.5,
                th.text_muted,
                TextAlign::Right,
            );
        } else {
            self.text(scene, root, Rect::new(rx + 20.0, ry + 30.0, rw - 40.0, 26.0), "This font has no features yet", 15.0, th.text_primary, TextAlign::Center);
            self.text(
                scene,
                root,
                Rect::new(rx + 20.0, ry + 60.0, rw - 40.0, 22.0),
                "Type a rule below and press Enter to make the first one, for example   liga: f i -> f_i",
                11.5,
                th.text_muted,
                TextAlign::Center,
            );
        }

        // ---- Rule entry ------------------------------------------------------------
        let iy = ry + rh - 54.0;
        scene.insert(
            Some(root),
            Rect::new(rx + 14.0, iy, rw - 70.0, 38.0),
            Primitive::Rect { fill: th.recessed_bg, radius: 19.0, border_color: Some(if self.feat_input.is_empty() { th.border_subtle } else { th.accent_border }), border_width: 1.0 },
        );
        let (shown, col) = if self.feat_input.is_empty() {
            ("Type a rule:   f i -> f_i   ·   a -> a.alt | a.ss01   ·   A V = -60   ·   new feature:  ss01: a -> a.alt".to_string(), th.text_muted)
        } else {
            (self.field_view(&self.feat_input, ((rw - 110.0) / 7.2) as usize), th.text_primary)
        };
        self.text(scene, root, Rect::new(rx + 32.0, iy, rw - 110.0, 38.0), &shown, 12.0, col, TextAlign::Left);
        self.icon_button(scene, root, Rect::new(rx + rw - 50.0, iy + 2.0, 34.0, 34.0), TAG_FEATURE_ADD, Icon::Plus, "Add the rule (Enter)", th, th.accent, false);
    }

    fn build_codemode_canvas(
        &self,
        scene: &mut Scene,
        root: ElementId,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        th: StudioTheme,
    ) {
        let pad = 22.0;
        let x0 = x + pad;
        let y0 = y + 18.0;
        let inner_w = w - pad * 2.0;

        self.text(
            scene,
            root,
            Rect::new(x0, y0, inner_w - 160.0, 22.0),
            "Code Mode",
            15.0,
            th.text_primary,
            TextAlign::Left,
        );
        self.text(
            scene,
            root,
            Rect::new(x0, y0 + 24.0, inner_w - 160.0, 16.0),
            "One command per line. A failing line undoes the whole script; Ctrl+Z undoes a finished one.",
            11.0,
            th.text_secondary,
            TextAlign::Left,
        );

        let btn_rect = Rect::new(x0 + inner_w - 144.0, y0 + 2.0, 144.0, 34.0);
        let btn_id = scene.insert(
            Some(root),
            btn_rect,
            Primitive::Rect {
                fill: th.accent,
                radius: 12.0,
                border_color: None,
                border_width: 0.0,
            },
        );
        scene.set_interactive(btn_id, WidgetTag(TAG_RUN_CODEMODE), false);
        self.text(
            scene,
            root,
            btn_rect,
            "Run",
            12.0,
            Color::rgb(255, 255, 255),
            TextAlign::Center,
        );

        let col_gap = 16.0;
        let left_w = ((inner_w - col_gap) * 0.58).max(260.0);
        let col_w = (inner_w - col_gap - left_w).max(200.0);
        let body_y = y0 + 52.0;
        let body_h = (h - 92.0).max(240.0);

        // Left Card: Typed SDK Surface (wrapped to fit column width without clipping)
        scene.insert(
            Some(root),
            Rect::new(x0, body_y, left_w, body_h),
            Primitive::Rect {
                fill: th.surface_bg,
                radius: 16.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        self.text(
            scene,
            root,
            Rect::new(x0 + 14.0, body_y + 12.0, left_w - 28.0, 16.0),
            "COMMANDS",
            10.5,
            th.accent,
            TextAlign::Left,
        );
        let max_chars = (((left_w - 28.0) / 6.3).floor() as usize).max(24);
        let max_rows = ((body_h - 44.0) / 17.5).floor() as usize;
        let mut wrapped: Vec<(String, bool)> = Vec::new();
        for raw in codemode::typescript_sdk_declaration().lines() {
            let is_comment = raw.trim().starts_with("//");
            if raw.chars().count() <= max_chars {
                wrapped.push((raw.to_string(), is_comment));
            } else {
                let mut rest = raw;
                let mut first = true;
                while !rest.is_empty() && wrapped.len() < max_rows {
                    let limit = if first { max_chars } else { max_chars.saturating_sub(4).max(16) };
                    let chars: Vec<(usize, char)> = rest.char_indices().collect();
                    if chars.len() <= limit {
                        wrapped.push((if first { rest.to_string() } else { format!("    {}", rest.trim_start()) }, is_comment));
                        break;
                    }
                    let cut = chars[..limit]
                        .iter()
                        .rposition(|&(_, c)| c == ' ' || c == ',' || c == ';')
                        .map(|idx| chars[idx].0 + 1)
                        .unwrap_or(chars[limit].0);
                    let chunk = rest[..cut].trim_end();
                    wrapped.push((if first { chunk.to_string() } else { format!("    {}", chunk.trim_start()) }, is_comment));
                    rest = rest[cut..].trim_start();
                    first = false;
                }
            }
            if wrapped.len() >= max_rows {
                break;
            }
        }
        for (i, (line, is_comment)) in wrapped.into_iter().take(max_rows).enumerate() {
            self.text(
                scene,
                root,
                Rect::new(x0 + 14.0, body_y + 36.0 + i as f32 * 17.5, left_w - 28.0, 15.0),
                &line,
                10.0,
                if is_comment { th.text_muted } else { th.text_primary },
                TextAlign::Left,
            );
        }

        // Right Top Card: Active Pipeline Script
        let rx = x0 + left_w + col_gap;
        let top_h = body_h * 0.45;
        let bot_y = body_y + top_h + 14.0;
        let bot_h = body_h - top_h - 14.0;

        scene.insert(
            Some(root),
            Rect::new(rx, body_y, col_w, top_h),
            Primitive::Rect {
                fill: th.surface_bg,
                radius: 16.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        self.text(
            scene,
            root,
            Rect::new(rx + 14.0, body_y + 12.0, col_w - 28.0, 16.0),
            "SCRIPT",
            10.5,
            th.accent,
            TextAlign::Left,
        );
        // The lines around the caret.
        let marked = {
            let n = self.codemode_script.chars().count();
            let at = n - self.caret_back.min(n);
            let (a, b): (String, String) = (self.codemode_script.chars().take(at).collect(), self.codemode_script.chars().skip(at).collect());
            format!("{}|{}", a, b)
        };
        let fits = ((top_h - 44.0) / 20.0) as usize;
        let caret_line = marked.split('\n').position(|l| l.contains('|')).unwrap_or(0);
        for (i, line) in marked.split('\n').skip((caret_line + 1).saturating_sub(fits)).take(fits).enumerate() {
            self.text(
                scene,
                root,
                Rect::new(rx + 14.0, body_y + 36.0 + i as f32 * 20.0, col_w - 28.0, 16.0),
                line,
                11.5,
                if line.trim().starts_with("//") { th.text_muted } else { th.text_primary },
                TextAlign::Left,
            );
        }

        // Right Bottom Card: Atomic Transaction Result
        scene.insert(
            Some(root),
            Rect::new(rx, bot_y, col_w, bot_h),
            Primitive::Rect {
                fill: th.surface_bg,
                radius: 16.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        self.text(
            scene,
            root,
            Rect::new(rx + 14.0, bot_y + 12.0, col_w - 28.0, 16.0),
            "RESULT",
            10.5,
            th.ok,
            TextAlign::Left,
        );
        let summary_lines: Vec<String> = if let Some(ref rep) = self.last_codemode_report {
            let mut v = vec![
                match &rep.error {
                    Some(e) => format!("Nothing was changed: {}", e),
                    None => format!("Done in {:.1} ms", rep.elapsed_us / 1000.0),
                },
                format!("{} commands, {} glyphs changed", rep.ops_executed, rep.glyphs_touched),
            ];
            for l in rep.logs.iter().take(6) {
                v.push(format!("  • {}", l));
            }
            v
        } else {
            vec![
                "Press Run to see what the script did.".into(),
            ]
        };
        for (i, line) in summary_lines.iter().take(9).enumerate() {
            self.text(
                scene,
                root,
                Rect::new(rx + 14.0, bot_y + 36.0 + i as f32 * 20.0, col_w - 28.0, 16.0),
                line,
                11.0,
                if i == 0 { if self.last_codemode_report.as_ref().is_some_and(|r| !r.ok) { th.err } else { th.ok } } else { th.text_primary },
                TextAlign::Left,
            );
        }
    }

    fn build_masters_card(&mut self, scene: &mut Scene, root: ElementId, x: f32, cy: f32, w: f32, th: StudioTheme) {
        // Card 1: Layers & Masters
        scene.insert(
            Some(root),
            Rect::new(x + 12.0, cy, w - 24.0, 142.0),
            Primitive::Rect {
                fill: th.surface_bg,
                radius: 16.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        self.text(
            scene,
            root,
            Rect::new(x + 24.0, cy + 10.0, w - 48.0, 16.0),
            "LAYERS & MASTERS",
            10.5,
            th.text_muted,
            TextAlign::Left,
        );

        let reg_layer = self
            .project
            .glyphs
            .get(&self.active_glyph)
            .and_then(|g| g.layers.get(&self.project.default_master_name()));
        let removable = self.active_master != self.project.default_master_name() && self.project.masters.iter().any(|m| m.name == self.active_master) && self.project.glyphs.get(&self.active_glyph).is_some_and(|g| g.layers.contains_key(&self.active_master));
        let drawn_in = |m: &str| self.project.glyphs.get(&self.active_glyph).is_some_and(|g| g.layers.contains_key(m));
        let redraws = drawn_in(&self.active_master) && self.project.masters.iter().filter(|m| m.name != self.active_master && drawn_in(&m.name)).count() > 1;
        let (mut remove_at, mut redraw_at) = (None, None);
        let mut my = cy + 32.0;
        // Three rows fit: keep the active master among them.
        let home = crate::smart::home(&self.project, &self.active_master);
        let count = self.project.masters.len();
        let first = self.project.masters.iter().position(|m| m.name == home).unwrap_or(0).saturating_sub(1).min(count.saturating_sub(3));
        for (midx, m) in self.project.masters.iter().enumerate().skip(first).take(3) {
            let is_active_master = home == m.name;
            let mid = scene.insert(
                Some(root),
                Rect::new(x + 18.0, my - 2.0, w - 36.0, 22.0),
                Primitive::Rect {
                    fill: if is_active_master {
                        th.accent_soft
                    } else {
                        Color::rgba(0, 0, 0, 0)
                    },
                    radius: 10.0,
                    border_color: if is_active_master {
                        Some(th.accent_border)
                    } else {
                        None
                    },
                    border_width: if is_active_master { 1.0 } else { 0.0 },
                },
            );
            scene.set_interactive(mid, WidgetTag(TAG_MASTER_BASE + midx as u32), true);
            let dot_col = match (
                reg_layer,
                self.project
                    .glyphs
                    .get(&self.active_glyph)
                    .and_then(|g| g.layers.get(&m.name)),
            ) {
                (Some(r), Some(cur)) => match check_master_compatibility(r, cur) {
                    MasterMatchStatus::GreenCompatible => th.ok,
                    MasterMatchStatus::YellowMinorMismatch => th.warn,
                    MasterMatchStatus::RedIncompatible => th.err,
                },
                _ => th.text_muted,
            };
            scene.insert(
                Some(root),
                Rect::new(x + 25.0, my + 4.0, 10.0, 10.0),
                Primitive::Circle {
                    cx: 5.0,
                    cy: 5.0,
                    radius: 4.0,
                    fill: dot_col,
                    stroke: None,
                },
            );
            let wght = m.location.get("wght").copied().unwrap_or(400.0);
            let row = format!("{}  (wght {:.0}{})", m.name, wght, if m.partial { ", some glyphs" } else { "" });
            self.text(
                scene,
                root,
                Rect::new(x + 42.0, my, w - 64.0, 18.0),
                &row,
                11.5,
                if is_active_master {
                    th.accent
                } else {
                    th.text_primary
                },
                TextAlign::Left,
            );
            if is_active_master && redraws && home == self.active_master {
                redraw_at = Some(my - 1.0);
            }
            if is_active_master && removable {
                remove_at = Some(my - 1.0);
            }
            my += 24.0;
        }
        if let Some(ry) = redraw_at {
            self.icon_button(scene, root, Rect::new(x + w - 66.0, ry, 20.0, 20.0), TAG_LAYER_REDRAW, Icon::Layers, "Redraw this glyph here from the other masters", th, th.text_muted, false);
        }
        if let Some(ry) = remove_at {
            self.icon_button(scene, root, Rect::new(x + w - 42.0, ry, 20.0, 20.0), TAG_LAYER_REMOVE, Icon::Minus, "Take this glyph out of the master", th, th.text_muted, false);
        }
        self.text(
            scene,
            root,
            Rect::new(x + 24.0, cy + 112.0, w - 48.0, 16.0),
            &{
                if count > 3 {
                    format!("{} masters · all on the Variations page", count)
                } else {
                    let (_, sigma, brackets) = self.variation_facts();
                    format!("Sigma glyphs: {}  ·  Bracket layers: {}", sigma, brackets.len())
                }
            },
            10.5,
            th.sigma,
            TextAlign::Left,
        );
    }

    /// Fill the glyph, holes included: all contours joined into one path by bridges that cancel.
    fn fill_layer(&self, scene: &mut Scene, root: ElementId, layer: &GlyphLayer, to_sx: &dyn Fn(f32) -> f32, to_sy: &dyn Fn(f32) -> f32, col: Color) {
        let mut pts: Vec<(f32, f32)> = Vec::new();
        for c in crate::ttf_compiler::resolved_layer_contours(&self.project, layer, &layer.master_name, 0).iter().filter(|c| c.closed) {
            let p: Vec<(f32, f32)> = flatten_contour(c, 10).into_iter().map(|q| (to_sx(q.x), to_sy(q.y))).collect();
            if p.len() < 3 {
                continue;
            }
            pts.extend(&p);
            pts.push(p[0]);
            if pts.len() > p.len() + 1 {
                pts.push(pts[0]);
            }
        }
        if pts.is_empty() {
            return;
        }
        let (x0, y0, x1, y1) = pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)));
        pts.iter_mut().for_each(|p| *p = (p.0 - x0, p.1 - y0));
        scene.insert(
            Some(root),
            Rect::new(x0, y0, (x1 - x0).max(0.1), (y1 - y0).max(0.1)),
            Primitive::Shape { points: pts, fill: col, fill_to: None, fill_angle: 0.0, stroke: None },
        );
    }

    fn draw_layer_vector<FX, FY>(
        &self,
        scene: &mut Scene,
        root: ElementId,
        layer: &GlyphLayer,
        to_sx: FX,
        to_sy: FY,
        show_nodes_and_rainbow: bool,
        th: StudioTheme,
    ) where
        FX: Fn(f32) -> f32,
        FY: Fn(f32) -> f32,
    {
        // These tools leave the nodes alone.
        let grab = !matches!(self.tool, ActiveTool::Hints | ActiveTool::Colour | ActiveTool::Sketch | ActiveTool::Instructions);
        let quick = self.quick_preview_on_drag && self.dragging_node.is_some();
        let faint = if crate::effects::has_filters(layer) { 0.18 } else { 0.07 };
        let ink = if show_nodes_and_rainbow && !quick { th.glyph_stroke.mul_alpha(faint) } else { th.glyph_stroke };
        self.fill_layer(scene, root, layer, &to_sx, &to_sy, ink);
        if !show_nodes_and_rainbow {
            return;
        }
        self.draw_live_result(scene, root, layer, &to_sx, &to_sy, th);
        for (elem_idx, el) in layer.elements.iter().enumerate() {
            if !el.visible {
                continue;
            }
            let stroke_col = if self.color_code_elements {
                match el.kind {
                    ElementKind::Outline => th.glyph_stroke,
                    ElementKind::Component => th.accent,
                    ElementKind::Reference => th.sigma,
                    ElementKind::PowerBrushStroke => th.warn,
                    ElementKind::LiveFilter => th.ok,
                    ElementKind::SkinElement => th.err,
                }
            } else {
                th.glyph_stroke
            };

            // Components show the outline of the glyph they point to.
            if el.component_ref.is_some() {
                let one = GlyphLayer::new(layer.master_name.clone(), 0.0, vec![el.clone()]);
                for c in crate::ttf_compiler::resolved_layer_contours(&self.project, &one, &layer.master_name, 0) {
                    let pts = flatten_contour(&c, 12);
                    for k in 0..pts.len() {
                        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
                        self.line(scene, root, to_sx(a.x), to_sy(a.y), to_sx(b.x), to_sy(b.y), stroke_col, 1.8);
                    }
                }
            }

            for (contour_idx, c) in el.contours.iter().enumerate() {
                let pts = flatten_contour(c, 12);
                if pts.len() >= 2 {
                    for w in pts.windows(2) {
                        self.line(
                            scene,
                            root,
                            to_sx(w[0].x),
                            to_sy(w[0].y),
                            to_sx(w[1].x),
                            to_sy(w[1].y),
                            stroke_col,
                            2.2,
                        );
                    }
                    if c.closed {
                        let first = pts[0];
                        let last = pts[pts.len() - 1];
                        self.line(
                            scene,
                            root,
                            to_sx(last.x),
                            to_sy(last.y),
                            to_sx(first.x),
                            to_sy(first.y),
                            stroke_col,
                            2.2,
                        );
                    }
                }

                let hide_for_quick_preview =
                    self.quick_preview_on_drag && self.dragging_node.is_some();
                if show_nodes_and_rainbow && !hide_for_quick_preview && !el.locked {
                    for (i, nd) in c.nodes.iter().enumerate() {
                        let sx = to_sx(nd.pt.x);
                        let sy = to_sy(nd.pt.y);
                        let nref = NodeRef {
                            elem_idx,
                            contour_idx,
                            node_idx: i,
                        };
                        let is_selected = self.selected_node == Some(nref) || self.selected_nodes.contains(&nref);
                        let node_tag = encode_node_tag(nref);

                        if !nd.is_on_curve() {
                            let prev = &c.nodes[(i + c.nodes.len() - 1) % c.nodes.len()];
                            let next = &c.nodes[(i + 1) % c.nodes.len()];
                            if prev.is_on_curve() {
                                self.line(
                                    scene,
                                    root,
                                    to_sx(prev.pt.x),
                                    to_sy(prev.pt.y),
                                    sx,
                                    sy,
                                    th.handle_line,
                                    1.1,
                                );
                            } else if next.is_on_curve() {
                                self.line(
                                    scene,
                                    root,
                                    to_sx(next.pt.x),
                                    to_sy(next.pt.y),
                                    sx,
                                    sy,
                                    th.handle_line,
                                    1.1,
                                );
                            }
                            let nid = scene.insert(
                                Some(root),
                                Rect::new(sx - 9.0, sy - 9.0, 18.0, 18.0),
                                Primitive::Circle {
                                    cx: 9.0,
                                    cy: 9.0,
                                    radius: if is_selected { 4.4 } else { 3.2 },
                                    fill: th.handle_dot,
                                    stroke: if is_selected {
                                        Some((th.glyph_stroke, 1.5))
                                    } else {
                                        None
                                    },
                                },
                            );
                            if grab {
                                scene.set_interactive(nid, node_tag, true);
                            }
                        } else {
                            let (fill, rad) = match nd.kind {
                                NodeKind::Genius => (th.node_genius, 4.8),
                                NodeKind::Smooth => (th.node_smooth, 4.4),
                                _ => (th.node_corner, 4.4),
                            };
                            let nid = scene.insert(
                                Some(root),
                                Rect::new(sx - 10.0, sy - 10.0, 20.0, 20.0),
                                Primitive::Circle {
                                    cx: 10.0,
                                    cy: 10.0,
                                    radius: if is_selected { rad + 1.8 } else { rad },
                                    fill,
                                    stroke: Some((
                                        if is_selected {
                                            th.accent
                                        } else {
                                            th.node_ring
                                        },
                                        if is_selected { 2.0 } else { 1.3 },
                                    )),
                                },
                            );
                            if grab {
                                scene.set_interactive(nid, node_tag, true);
                            }
                        }
                    }
                }
            }
        }

        // Thickness Rainbow Calipers (FontLab 9 Quick Measurement)
        if show_nodes_and_rainbow && self.thickness_rainbow && self.tool != ActiveTool::Instructions {
            let samples = compute_thickness_rainbow(layer, 168.0);
            for s in samples {
                let col = match th.mode {
                    ThemeMode::Dark => Color::rgb(s.rgb[0], s.rgb[1], s.rgb[2]),
                    // Slightly deeper ink saturation in Light Mode for WCAG-AA legibility on paper
                    ThemeMode::Light => Color::rgb(
                        (s.rgb[0] as f32 * 0.68) as u8,
                        (s.rgb[1] as f32 * 0.68) as u8,
                        (s.rgb[2] as f32 * 0.78) as u8,
                    ),
                };
                let x0 = to_sx(s.p_a.x);
                let y0 = to_sy(s.p_a.y);
                let x1 = to_sx(s.p_b.x);
                let y1 = to_sy(s.p_b.y);
                self.line(scene, root, x0, y0, x1, y1, col, 2.2);
                let mid = Pt::new((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                self.text(
                    scene,
                    root,
                    Rect::new(mid.x - 24.0, mid.y - 18.0, 48.0, 16.0),
                    &format!("{:.0}", s.thickness),
                    10.5,
                    col,
                    TextAlign::Center,
                );
            }
        }
    }

    /// Build the interactive **Font Map** workspace (976+ glyphs, Smart Filters, Search, Vector Grid).
    fn build_font_map_canvas(
        &mut self,
        scene: &mut Scene,
        root: ElementId,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        th: StudioTheme,
    ) {
        let counts = filter_counts(&self.project, &self.active_master);
        let all_matched = query_font_map(
            &self.project,
            &self.active_master,
            self.font_map_filter,
            &self.font_map_query,
        );
        let found = all_matched.len();
        let all_matched = self.encoding_cells(all_matched);

        let cols = 8usize;
        let rows = 5usize;
        let page_size = cols * rows;
        let total_pages = (all_matched.len().max(1) + page_size - 1) / page_size;
        if self.font_map_page >= total_pages {
            self.font_map_page = total_pages.saturating_sub(1);
        }

        // Top Header & Smart Filter Bar
        let hdr_h = 84.0 + self.filter_bar_h();
        scene.insert(
            Some(root),
            Rect::new(x, y, w, hdr_h),
            Primitive::Rect {
                fill: th.surface_bg,
                radius: 0.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        let title = format!(
            "Font Map — {} ({} / {} glyphs)",
            self.project.family_name,
            found,
            self.project.glyphs.len()
        );
        // The family name gives way to the buttons in a narrow window.
        let title = if title.chars().count() as f32 * 7.6 > w - 216.0 - 252.0 - 28.0 { format!("Font Map ({} / {})", found, self.project.glyphs.len()) } else { title };
        self.text(
            scene,
            root,
            Rect::new(x + 20.0, y + 10.0, 480.0, 22.0),
            &title,
            14.5,
            th.text_primary,
            TextAlign::Left,
        );

        // Pagination controls (top-right)
        let page_lbl = format!("Page {} / {}", self.font_map_page + 1, total_pages);
        let prev_x = x + w - 216.0;
        let prev_id = scene.insert(
            Some(root),
            Rect::new(prev_x, y + 10.0, 56.0, 26.0),
            Primitive::Rect {
                fill: th.surface_elev,
                radius: 10.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        scene.set_interactive(prev_id, WidgetTag(TAG_FONTMAP_PREV), true);
        self.text(scene, root, Rect::new(prev_x, y + 10.0, 56.0, 26.0), "Prev", 11.0, th.text_primary, TextAlign::Center);

        self.text(scene, root, Rect::new(prev_x + 60.0, y + 10.0, 82.0, 26.0), &page_lbl, 11.0, th.text_secondary, TextAlign::Center);

        let next_id = scene.insert(
            Some(root),
            Rect::new(prev_x + 146.0, y + 10.0, 56.0, 26.0),
            Primitive::Rect {
                fill: th.surface_elev,
                radius: 10.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        scene.set_interactive(next_id, WidgetTag(TAG_FONTMAP_NEXT), true);
        self.text(scene, root, Rect::new(prev_x + 146.0, y + 10.0, 56.0, 26.0), "Next", 11.0, th.text_primary, TextAlign::Center);

        self.pill(scene, root, Rect::new(prev_x - 96.0, y + 10.0, 80.0, 26.0), checks_view::TAG_CHECK_SHOW, "Checks", false, th);
        self.tooltips.push((checks_view::TAG_CHECK_SHOW, Rect::new(prev_x - 96.0, y + 10.0, 80.0, 26.0), "Joining strokes, and marks or dots that run into ink".into(), false));

        let (name, missing) = match &self.encoding.shown {
            Some(e) => (e.title.chars().take(18).collect::<String>(), e.filled(&self.project).iter().filter(|g| g.is_none()).count()),
            None => ("Encoding".into(), 0),
        };
        let on = self.encoding.shown.is_some();
        self.pill(scene, root, Rect::new(prev_x - 252.0, y + 10.0, 148.0, 26.0), encoding_view::TAG_ENCODING, &name, on, th);
        // With a search or a filter the row holds the search text, and no empty slot is shown.
        if missing > 0 && self.font_map_filter == FontMapFilter::All && self.font_map_query.trim().is_empty() {
            // Beside the filters, at the right end of their row.
            self.pill(scene, root, Rect::new(prev_x + 72.0, y + 44.0, 130.0, 28.0), encoding_view::TAG_ENCODING_ADD, &format!("Add {missing} missing"), false, th);
        }

        // Smart Filter Pills Row
        let mut fx = x + 20.0;
        let fy = y + 44.0;
        for (idx, (filt, cnt)) in counts.iter().enumerate() {
            let active = self.font_map_filter == *filt;
            let lbl = format!("{} ({})", filt.label(), cnt);
            let fw = (lbl.len() as f32 * 6.8 + 20.0).max(74.0);
            let fid = scene.insert(
                Some(root),
                Rect::new(fx, fy, fw, 28.0),
                Primitive::Rect {
                    fill: if active { th.accent } else { th.recessed_bg },
                    radius: 11.0,
                    border_color: Some(if active { th.accent } else { th.border_subtle }),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(fid, WidgetTag(TAG_FONTMAP_FILTER_BASE + idx as u32), true);
            self.text(
                scene,
                root,
                Rect::new(fx, fy, fw, 28.0),
                &lbl,
                11.0,
                if active { Color::rgb(255, 255, 255) } else { th.text_secondary },
                TextAlign::Center,
            );
            fx += fw + 8.0;
        }

        // Search indicator badge
        if !self.font_map_query.is_empty() {
            let sq = format!("Search: {} x", self.field_view(&self.font_map_query, 24));
            let sw = (sq.len() as f32 * 6.8 + 18.0).min(200.0);
            let sid = scene.insert(
                Some(root),
                Rect::new(fx + 6.0, fy, sw, 28.0),
                Primitive::Rect {
                    fill: th.accent_soft,
                    radius: 11.0,
                    border_color: Some(th.accent_border),
                    border_width: 1.0,
                },
            );
            scene.set_interactive(sid, WidgetTag(TAG_FONTMAP_CLEAR_SEARCH), true);
            self.text(scene, root, Rect::new(fx + 6.0, fy, sw, 28.0), &sq, 10.5, th.accent, TextAlign::Center);
        }

        self.build_filter_bar(scene, root, x, y + 80.0, w, th);

        // Vector Glyph Cell Grid (8 cols x 5 rows = 40 tiles per page)
        let pad = 12.0;
        let gx0 = x + pad;
        let gy0 = y + hdr_h + pad;
        let grid_w = w - pad * 2.0;
        let grid_h = h - hdr_h - pad * 2.0;
        let gap = 8.0;
        let cell_w = (grid_w - gap * (cols as f32 - 1.0)) / cols as f32;
        let cell_h = (grid_h - gap * (rows as f32 - 1.0)) / rows as f32;

        let start = self.font_map_page * page_size;
        let end = (start + page_size).min(all_matched.len());
        self.font_map_visible_glyphs = all_matched[start..end].iter().map(|c| c.0.clone()).collect();
        self.encoding.cells = all_matched[start..end].iter().map(|c| c.1).collect();

        for (i, gname) in self.font_map_visible_glyphs.clone().iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let cx = gx0 + c as f32 * (cell_w + gap);
            let cy = gy0 + r as f32 * (cell_h + gap);
            let is_active = self.active_glyph == *gname;

            let cid = scene.insert(
                Some(root),
                Rect::new(cx, cy, cell_w, cell_h),
                Primitive::Rect {
                    fill: if is_active { th.accent_soft } else { th.surface_bg },
                    radius: 14.0,
                    border_color: Some(if is_active { th.accent } else { th.border_subtle }),
                    border_width: if is_active { 1.6 } else { 1.0 },
                },
            );
            scene.set_interactive(cid, WidgetTag(TAG_FONTMAP_CELL_BASE + i as u32), true);
            if let Some(slot) = self.encoding.cells[i].filter(|_| gname.is_empty()) {
                self.build_empty_slot(scene, root, Rect::new(cx, cy, cell_w, cell_h), slot, th);
                continue;
            }

            let Some(glyph) = self.project.glyphs.get(gname) else { continue };
            let short_name = if gname.len() > 11 {
                format!("{}..", &gname[..9])
            } else {
                gname.clone()
            };
            self.text(
                scene,
                root,
                Rect::new(cx + 6.0, cy + 4.0, cell_w - 44.0, 15.0),
                &short_name,
                9.5,
                th.text_primary,
                TextAlign::Left,
            );
            let slot = self.encoding.cells[i].and_then(|s| self.encoding.shown.as_ref()?.slots.get(s)).map(|s| format!("{:02X}", s.code));
            if let Some(code) = slot.or_else(|| glyph.unicode.map(|cp| format!("{:04X}", cp))) {
                self.text(
                    scene,
                    root,
                    Rect::new(cx + cell_w - 42.0, cy + 4.0, 36.0, 15.0),
                    &code,
                    8.5,
                    th.text_muted,
                    TextAlign::Right,
                );
            }

            if let Some([r, g, b, _]) = glyph.mark_color {
                scene.insert(
                    Some(root),
                    Rect::new(cx + 10.0, cy + cell_h - 6.0, cell_w - 20.0, 3.0),
                    Primitive::Rect { fill: Color::rgb(r, g, b), radius: 1.5, border_color: None, border_width: 0.0 },
                );
            }

            // The glyph, centred in its cell and at the same scale as its neighbours.
            let upm = self.project.masters.first().map_or(1000.0, |m| m.metrics.upm).max(1.0);
            if let Some(layer) = crate::instances::layer_at(&self.project, &glyph.name, &self.active_master) {
                let flat = crate::ttf_compiler::flatten_layer_components(&self.project, &layer, &layer.master_name);
                let picture = crate::color_fonts::picture_bounds(&self.project, gname, upm).map(|[a, b, c, d]| (a, b, c, d));
                if let Some((bx0, by0, bx1, by1)) = picture.or_else(|| flat.bounds()) {
                    let gw = (bx1 - bx0).max(120.0);
                    let gh = (by1 - by0).max(120.0);
                    // With a font to compare: it stands on the left, this one on the right.
                    let beside = self.shown().next().and_then(|(_, font, col)| Some((font.layer(&self.project, gname, &self.active_master)?, col)));
                    let columns = if beside.is_some() { 2.0 } else { 1.0 };
                    let avail_w = cell_w / columns - 16.0;
                    let avail_h = cell_h - 42.0;
                    let sc = (avail_w / gw).min(avail_h / gh).min(85.0 / upm);
                    let mid_x = (bx0 + bx1) * 0.5;
                    let mid_y = (by0 + by1) * 0.5;
                    let center_x = cx + cell_w * (if beside.is_some() { 0.73 } else { 0.5 });
                    let center_y = cy + 21.0 + avail_h * 0.5;
                    if let Some((other, col)) = &beside {
                        if let Some((ox0, _, ox1, _)) = other.bounds() {
                            let at = cx + cell_w * 0.27 - (ox0 + ox1) * 0.5 * sc;
                            self.fill_layer(scene, root, other, &|x| at + x * sc, &|y| center_y - (y - mid_y) * sc, *col);
                        }
                    }

                    let ink = if is_active { th.accent } else { th.text_primary };
                    let (to_x, to_y) = (|x: f32| center_x + (x - mid_x) * sc, |y: f32| center_y - (y - mid_y) * sc);
                    if !self.fill_colored(scene, root, gname, &to_x, &to_y, ink) {
                        self.fill_layer(scene, root, &flat, &to_x, &to_y, ink);
                    }
                }
                if !glyph.tags.is_empty() {
                    let words = filter_bar::tag_line(&glyph.tags, ((cell_w - 52.0) / 4.8) as usize);
                    self.text(scene, root, Rect::new(cx + 8.0, cy + cell_h - 19.0, cell_w - 48.0, 14.0), &words, 8.5, th.accent, TextAlign::Left);
                }
                let adv_lbl = format!("{:.0}u", layer.advance_width);
                self.text(
                    scene,
                    root,
                    Rect::new(cx + 6.0, cy + cell_h - 17.0, cell_w - 12.0, 14.0),
                    &adv_lbl,
                    8.5,
                    th.text_muted,
                    TextAlign::Right,
                );
            }
        }
    }

    fn line(
        &self,
        scene: &mut Scene,
        root: ElementId,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: Color,
        thickness: f32,
    ) {
        let bx = x0.min(x1) - thickness;
        let by = y0.min(y1) - thickness;
        let bw = (x1 - x0).abs() + thickness * 2.0 + 1.0;
        let bh = (y1 - y0).abs() + thickness * 2.0 + 1.0;
        scene.insert(
            Some(root),
            Rect::new(bx, by, bw, bh),
            Primitive::Line {
                x0: x0 - bx,
                y0: y0 - by,
                x1: x1 - bx,
                y1: y1 - by,
                color,
                thickness,
            },
        );
    }

    fn text(
        &self,
        scene: &mut Scene,
        root: ElementId,
        rect: Rect,
        txt: &str,
        size_px: f32,
        color: Color,
        align_h: TextAlign,
    ) {
        scene.insert(
            Some(root),
            rect,
            Primitive::Text {
                text: txt.to_string(),
                font_id: 0,
                size_px,
                color,
                align_h,
                align_v: VerticalAlign::Center,
            },
        );
    }
}

fn pick_native_open_path(title: &str, filter: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                &format!("--title={}", title),
                &format!("--file-filter={}", filter),
                "--file-filter=All Files | *",
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
            return None;
        }
        if let Ok(out) = std::process::Command::new("kdialog")
            .args(["--getopenfilename", ".", &filter.split_once(" | ").map_or(filter.to_string(), |(n, p)| format!("{}|{}", p, n))])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("osascript")
            .args(["-e", &format!("POSIX path of (choose file with prompt \"{}\")", title)])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    None
}

fn pick_native_save_path(default_path: &str, title: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--save",
                "--confirm-overwrite",
                &format!("--title={}", title),
                &format!("--filename={}", default_path),
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
            return None;
        }
        if let Ok(out) = std::process::Command::new("kdialog")
            .args(["--title", title, "--getsavefilename", default_path])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("osascript")
            .args([
                "-e",
                &format!(
                    "POSIX path of (choose file name with prompt \"{}\" default name \"{}\")",
                    title,
                    default_path.rsplit('/').next().unwrap_or("Project.gforge")
                ),
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    Some(default_path.to_string())
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use min_engine::scene::Scene;

    #[test]
    fn tab_walks_points_and_opened_glyphs_get_tabs() {
        let (mut app, mut scene) = app();
        app.selected_node = Some(NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 });
        assert!(app.handle_nav_key("tab"));
        assert_ne!(app.selected_node.unwrap().node_idx, 0);
        assert!(app.handle_nav_key("backtab"));
        assert_eq!(app.selected_node.unwrap().node_idx, 0);

        let first = app.active_glyph.clone();
        let other = app.project.glyphs.keys().find(|n| **n != first).unwrap().clone();
        app.show_glyph(other.clone());
        app.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(app.recent, [first.clone(), other]);
        app.handle_action(InputAction::Click { tag: WidgetTag(shell::TAG_RECENT) });
        assert_eq!(app.active_glyph, first);
    }

    #[test]
    fn the_button_beside_a_master_redraws_the_glyph_there() {
        let (mut app, mut scene) = app();
        let g = app.project.glyphs.get_mut("A").unwrap();
        for (m, w) in [("Thin", 500.0), ("Regular", 1.0), ("Black", 900.0)] {
            let l = GlyphLayer::new(m, w, vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, w - 50.0, 700.0)])]);
            g.layers.insert(m.into(), l);
        }
        app.active_glyph = "A".into();
        app.active_master = "Regular".into();
        app.build_scene(&mut scene, 1440.0, 900.0);
        app.handle_action(InputAction::Click { tag: WidgetTag(TAG_LAYER_REDRAW) });
        assert_eq!(app.project.glyphs["A"].layers["Regular"].advance_width, 650.0, "{}", app.status_hint);
        app.project.undo();
        assert_eq!(app.project.glyphs["A"].layers["Regular"].advance_width, 1.0);
    }

    fn app() -> (GlyphForgeApp, Scene) {
        let mut a = GlyphForgeApp::new();
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        (a, scene)
    }

    fn click_canvas(a: &mut GlyphForgeApp, font_pt: Pt) {
        a.pointer = a.last_canvas_transform.to_screen(font_pt);
        let cv = WidgetTag(TAG_CANVAS_SURFACE);
        a.handle_action(InputAction::Press { tag: cv });
        a.handle_action(InputAction::Click { tag: cv });
    }

    #[test]
    fn actions_page_runs_typed_values_and_undoes() {
        let (mut a, mut scene) = app();
        a.handle_action(InputAction::Click { tag: WidgetTag(1008) });
        assert_eq!((a.tab, a.act_input.as_str()), (WorkspaceTab::Actions, "10 0"));
        let left = |a: &GlyphForgeApp| a.project.glyphs[&a.active_glyph].layers[&a.active_master].bounds().unwrap().0;
        let before = left(&a);
        a.handle_nav_key("escape");
        for ch in "25 0".chars() {
            a.handle_text(ch);
        }
        a.handle_nav_key("enter");
        assert_eq!(left(&a), before + 25.0, "{}", a.status_hint);
        assert!(a.project.undo());
        assert_eq!(left(&a), before);
        for (i, g) in action_groups().iter().enumerate() {
            a.handle_action(InputAction::Click { tag: WidgetTag(TAG_ACTION_GROUP_BASE + i as u32) });
            scene.clear();
            a.build_scene(&mut scene, 1440.0, 900.0);
            assert_eq!(crate::actions::ACTIONS[a.act_sel].group, *g);
        }
        // The last group chip ends before the right panel.
        let last = WidgetTag(TAG_ACTION_GROUP_BASE + action_groups().len() as u32 - 1);
        let chip = scene.get(scene.find_tag(last).unwrap()).unwrap().bounds;
        assert!(chip.x + chip.w <= 1440.0 - shell::DOCK_W, "{:?}", chip);
        // A proof goes to the export folder and leaves no undo step.
        let dir = std::env::temp_dir().join(format!("gf-app-proof-{}", std::process::id()));
        a.export_dir = dir.to_string_lossy().to_string();
        a.select_action(crate::actions::ACTIONS.iter().position(|a| a.id == "proof_pdf").unwrap());
        let steps = a.project.undo_stack.len();
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_ACTION_RUN) });
        a.finish_exports();
        assert!(dir.join("proof.pdf").exists() && a.project.undo_stack.len() == steps, "{}", a.status_hint);
        std::fs::remove_dir_all(&dir).unwrap();
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_ACTION_GROUP_BASE + action_groups().len() as u32 - 1) });
        // The last group is Font info: its field starts with the present value.
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_ACTION_ROW_BASE) });
        assert_eq!(a.act_input, a.project.family_name);
        a.act_input = "New Name".into();
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_ACTION_RUN) });
        assert_eq!(a.project.family_name, "New Name");
    }

    #[test]
    fn features_page_adds_selects_and_removes_rules() {
        let (mut a, mut scene) = app();
        a.project.layout = Default::default();
        for n in ["f", "i", "f_i"] {
            a.project.glyphs.entry(n.to_string()).or_insert_with(|| crate::model::Glyph::new(n, None));
        }
        a.handle_action(InputAction::Click { tag: WidgetTag(1007) });
        assert_eq!(a.tab, WorkspaceTab::Features);
        for ch in "liga: f i -> f_i".chars() {
            a.handle_text(ch);
        }
        a.handle_nav_key("enter");
        assert!(a.feat_input.is_empty(), "{}", a.status_hint);
        for ch in "ss01: f -> i".chars() {
            a.handle_text(ch);
        }
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_FEATURE_ADD) });
        let tags = |a: &GlyphForgeApp| crate::features::feature_list(&a.project.layout).iter().map(|f| f.tag.clone()).collect::<Vec<_>>();
        assert_eq!(tags(&a), ["liga", "ss01"]);
        // A bare rule goes to the selected feature; a wrong glyph name is reported, not added.
        scene.clear();
        a.build_scene(&mut scene, 1440.0, 900.0);
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_FEATURE_ROW_BASE) });
        assert_eq!(a.feat_sel, 0);
        for ch in "f q -> f_i".chars() {
            a.handle_text(ch);
        }
        a.handle_nav_key("enter");
        assert!(a.status_hint.contains("no glyph named `q`"));
        a.handle_nav_key("escape");
        a.handle_nav_key("down");
        assert_eq!(a.feat_sel, 1);
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_FEATURE_REMOVE) });
        assert_eq!(tags(&a), ["liga"]);
        scene.clear();
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.feat_sel, 0);
    }

    #[test]
    fn hover_moves_and_old_hover_fades_out() {
        let (mut a, _) = app();
        a.handle_action(InputAction::HoverChanged { tag: Some(WidgetTag(TAG_FILE_OPEN)) });
        for _ in 0..30 {
            a.step_animation(1.0 / 60.0, false);
        }
        assert!(a.hover_anim[&TAG_FILE_OPEN] > 0.99);
        a.handle_action(InputAction::HoverChanged { tag: Some(WidgetTag(TAG_FILE_SAVE)) });
        for _ in 0..60 {
            a.step_animation(1.0 / 60.0, false);
        }
        assert!(!a.hover_anim.contains_key(&TAG_FILE_OPEN), "old hover must dismiss by itself");
        a.handle_action(InputAction::HoverChanged { tag: None });
        let mut frames = 0;
        while a.step_animation(1.0 / 60.0, false) {
            frames += 1;
            assert!(frames < 240, "animation must come to rest");
        }
        assert!(a.hover_anim.is_empty());
    }

    #[test]
    fn space_moves_the_canvas_and_nothing_else() {
        let (mut a, _) = app();
        let node = encode_node_tag(NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 });
        let before = a.project.glyphs[&a.active_glyph].clone();
        a.hovered = Some(1002);
        assert!(!a.hold_space(true), "a focused button keeps Space");
        for tag in [WidgetTag(TAG_CANVAS_SURFACE), node] {
            (a.hovered, a.pan, a.pointer) = (Some(tag.0), (0.0, 0.0), (500.0, 400.0));
            assert!(a.hold_space(true));
            a.handle_action(InputAction::Press { tag });
            a.handle_drag(tag, 530.0, 390.0);
            // Space may come up before the mouse button.
            assert!(a.hold_space(false));
            a.handle_drag(tag, 540.0, 380.0);
            a.handle_action(InputAction::Click { tag });
            assert_eq!(a.pan, (40.0, -20.0));
            assert_eq!(a.project.glyphs[&a.active_glyph], before);
        }
        assert!(a.pan_drag.is_none());
        a.open_palette();
        assert!(!a.hold_space(true), "typing keeps Space");
    }

    #[test]
    fn shift_keeps_a_dragged_point_on_one_axis() {
        let (mut a, _) = app();
        a.snapping_enabled = false;
        let r = NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 };
        let tag = encode_node_tag(r);
        let from = a.node_at(r).unwrap();
        a.handle_action(InputAction::Press { tag });
        a.shift_held = true;
        for (d, want) in [((60.0, 25.0), (60.0, 0.0)), ((20.0, -70.0), (0.0, -70.0))] {
            let s = a.last_canvas_transform.to_screen(Pt::new(from.x + d.0, from.y + d.1));
            a.handle_drag(tag, s.0, s.1);
            let got = a.node_at(r).unwrap();
            assert!((got.x - from.x - want.0).abs() < 0.1 && (got.y - from.y - want.1).abs() < 0.1, "{got:?}");
        }
    }

    #[test]
    fn all_masters_come_from_the_palette_and_are_drawn() {
        let (mut a, _) = app();
        assert!(a.project.masters.len() > 1);
        let count = |a: &mut GlyphForgeApp| -> usize {
            let mut s = Scene::new();
            a.build_scene(&mut s, 1440.0, 900.0);
            s.elements_mut().count()
        };
        let plain = count(&mut a);
        a.open_palette();
        a.insert_text("all masters");
        assert_eq!(a.palette_entries()[0], shell::Entry::Command("Show all masters", TAG_ALL_MASTERS));
        a.palette_enter();
        assert!(count(&mut a) > plain);
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_ALL_MASTERS) });
        assert!(!a.shell.all_masters);
    }

    #[test]
    fn guides_come_from_the_rulers_and_nodes_snap_to_them() {
        let (mut a, _) = app();
        a.project.font_guides.clear();
        let cv = WidgetTag(TAG_CANVAS_SURFACE);
        let (ox, oy) = a.canvas_origin;
        let place = |a: &mut GlyphForgeApp, from: (f32, f32), to: (f32, f32)| {
            a.pointer = from;
            a.handle_action(InputAction::Press { tag: cv });
            a.pointer = to;
            a.handle_drag(cv, to.0, to.1);
            a.handle_action(InputAction::Cancel { tag: cv });
        };
        let to = a.last_canvas_transform.to_screen(Pt::new(0.0, 333.0));
        place(&mut a, (ox + 300.0, oy + 5.0), (ox + 300.0, to.1));
        assert_eq!(a.project.font_guides.len(), 1);
        assert_eq!(a.project.font_guides[0].origin.y, 333.0);
        assert_eq!(a.snap_pt(Pt::new(507.0, 335.0)), Pt::new(510.0, 333.0));
        // Picked up with the Contour tool and dropped on the ruler, it goes away.
        a.tool = ActiveTool::Contour;
        place(&mut a, (ox + 300.0, to.1 + 1.0), (ox + 300.0, oy + 3.0));
        assert!(a.project.font_guides.is_empty());
        assert!(a.handle_shortcut(true, false, "z"));
        assert_eq!(a.project.font_guides.len(), 1);
    }

    #[test]
    fn variation_sliders_masters_and_tracing_work_from_the_app() {
        let (mut a, mut scene) = app();
        a.handle_action(InputAction::Click { tag: WidgetTag(1002) });
        a.build_scene(&mut scene, 1440.0, 900.0);
        let t = a.var_tracks[0];
        assert!(a.handle_drag(WidgetTag(TAG_VAR_AXIS_BASE), t.x + t.w * 0.5, t.y));
        assert_eq!(a.var_location()["wght"], 500.0);
        let before = a.project.masters.len();
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_VAR_ADD_MASTER) });
        assert_eq!(a.project.masters.len(), before + 1, "{}", a.status_hint);
        assert!(a.handle_shortcut(true, false, "z"));
        assert_eq!(a.project.masters.len(), before);
        a.handle_action(InputAction::Click { tag: WidgetTag(1004) });
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(!a.proof.as_ref().unwrap().images.is_empty());
        a.handle_action(InputAction::Click { tag: WidgetTag(TAG_NOTEPAD_FEATURES) });
        "bad".chars().for_each(|c| assert!(a.handle_text(c)));
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(a.proof.as_ref().unwrap().note.contains("bad"));
    }

    #[test]
    fn the_caret_moves_and_paste_goes_where_it_is() {
        let (mut a, _) = app();
        a.tab = WorkspaceTab::CodeMode;
        a.codemode_script = "ab\ncdef".into();
        for (key, back) in [("left", 1), ("up", 5), ("home", 7), ("down", 4), ("end", 0)] {
            assert!(a.handle_nav_key(key));
            assert_eq!(a.caret_back, back, "{}", key);
        }
        a.handle_nav_key("home");
        assert!(a.insert_text("x\r\ny"));
        assert_eq!(a.codemode_script, "ab\nx\nycdef");
        assert!(a.handle_nav_key("delete") && a.handle_backspace());
        assert_eq!(a.codemode_script, "ab\nx\ndef");
        a.tab = WorkspaceTab::Superkerning;
        a.caret_back = 0;
        assert!(a.insert_text("A V\n-60"));
        assert_eq!(a.kern_input, "A V -60");
    }

    #[test]
    fn kerning_is_typed_filtered_changed_and_undone() {
        let (mut a, mut scene) = app();
        a.handle_action(InputAction::Click { tag: WidgetTag(1003) });
        "A O -35".chars().for_each(|c| assert!(a.handle_text(c)));
        a.handle_nav_key("enter");
        let key = ("A".to_string(), "O".to_string());
        assert_eq!(a.project.kerning_pairs[&key], -35);
        a.handle_nav_key("right");
        assert_eq!(a.project.kerning_pairs[&key], -30);
        "A O".chars().for_each(|c| assert!(a.handle_text(c)));
        assert!(a.kern_list().iter().all(|p| p.0.contains('A') || p.0.contains('a')));
        a.build_scene(&mut scene, 1440.0, 900.0);
        a.handle_nav_key("delete");
        assert!(!a.project.kerning_pairs.contains_key(&key));
        assert!(a.handle_shortcut(true, false, "z"));
        assert_eq!(a.project.kerning_pairs[&key], -30);
        a.kern_input = "A nothing 5".into();
        a.handle_nav_key("enter");
        assert!(a.status_hint.contains("nothing"));
    }

    #[test]
    fn what_is_drawn_into_a_composed_glyph_is_kept_in_source_files() {
        let (mut a, _) = app();
        let part = Element::component("A", "A", Pt::new(0.0, 0.0));
        let mut g = crate::model::Glyph::new("Aacute", Some(0xC1));
        g.layers.insert("Regular".into(), crate::model::GlyphLayer::new("Regular", 600.0, vec![part]));
        a.project.glyphs.insert("Aacute".into(), g);
        a.active_glyph = "Aacute".into();
        a.clipboard = vec![Contour::rect(10.0, 10.0, 90.0, 90.0)];
        assert!(a.run_command(crate::keymap::Run::Step("paste_contours")));
        a.tool = ActiveTool::PenPreview;
        for p in [Pt::new(100.0, 100.0), Pt::new(400.0, 100.0), Pt::new(400.0, 400.0), Pt::new(100.0, 100.0)] {
            click_canvas(&mut a, p);
        }
        let dir = std::env::temp_dir().join(format!("gf-composed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let own = |p: &crate::model::FontProject| {
            let l = &p.glyphs["Aacute"].layers["Regular"];
            l.elements.iter().filter(|e| e.component_ref.is_none()).map(|e| e.contours.len()).sum::<usize>()
        };
        a.tool = ActiveTool::PowerBrush;
        a.brush_points = vec![Pt::new(100.0, 500.0), Pt::new(500.0, 500.0)];
        a.handle_canvas_release(0.0, 0.0);
        assert_eq!(own(&a.project), 3);
        // A contour an older version put into the component element itself.
        a.project.glyphs.get_mut("Aacute").unwrap().layers.get_mut("Regular").unwrap().elements[0].contours.push(Contour::rect(500.0, 10.0, 590.0, 90.0));
        let own_after = 4;
        crate::formats_io::export_ufo_v3(&a.project, "Regular", &dir.join("a.ufo")).unwrap();
        assert_eq!(own(&crate::formats_io::import_ufo_v3(&dir.join("a.ufo")).unwrap()), own_after);
        assert_eq!(own(&crate::glyphs_io::import_glyphs_text(&crate::glyphs_io::export_glyphs_text(&a.project)).unwrap()), own_after);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pen_and_rapid_draw_through_real_press_events() {
        let (mut a, _) = app();
        // An empty glyph: a pen click on an outline adds a point to it instead.
        a.project.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().elements[0].contours.clear();
        let before = 0;
        a.tool = ActiveTool::PenPreview;
        for p in [Pt::new(100.0, 100.0), Pt::new(400.0, 100.0), Pt::new(400.0, 400.0), Pt::new(100.0, 100.0)] {
            click_canvas(&mut a, p);
        }
        let el = &a.project.glyphs["A"].layers["Regular"].elements[0];
        assert_eq!(el.contours.len(), before + 1);
        assert!(el.contours.last().unwrap().closed);

        // Dragging while placing a node pulls out handles; closing uses the last ones.
        let screen = |a: &GlyphForgeApp, p: Pt| (a.last_canvas_transform.origin_x + p.x * a.last_canvas_transform.scale, a.last_canvas_transform.baseline_y - p.y * a.last_canvas_transform.scale);
        for (p, h) in [(Pt::new(300.0, 0.0), Pt::new(400.0, 0.0)), (Pt::new(600.0, 300.0), Pt::new(600.0, 400.0)), (Pt::new(300.0, 600.0), Pt::new(200.0, 600.0))] {
            click_canvas(&mut a, p);
            let (x, y) = screen(&a, h);
            assert!(a.handle_drag(WidgetTag(TAG_CANVAS_SURFACE), x, y));
        }
        click_canvas(&mut a, Pt::new(300.0, 0.0));
        let c = a.project.glyphs["A"].layers["Regular"].elements[0].contours.last().unwrap();
        assert!(c.closed);
        let off: Vec<bool> = c.nodes.iter().map(|n| n.is_on_curve()).collect();
        assert_eq!(off, [true, false, false, true, false, false, true, false, false]);
        assert!(c.nodes[1].pt.dist(Pt::new(400.0, 0.0)) < 12.0 && c.nodes[2].pt.dist(Pt::new(600.0, 200.0)) < 12.0);

        a.tool = ActiveTool::Rapid;
        for p in [Pt::new(600.0, 100.0), Pt::new(800.0, 300.0), Pt::new(1000.0, 100.0)] {
            click_canvas(&mut a, p);
        }
        let c = a.project.glyphs["A"].layers["Regular"].elements[0].contours.last().unwrap();
        assert_eq!(c.nodes.iter().filter(|n| n.is_on_curve()).count(), 3);
        assert_eq!(c.nodes.iter().filter(|n| n.kind == NodeKind::OffCurveCubic).count(), 4);
        assert!(a.handle_shortcut(true, false, "z"));
    }

    #[test]
    fn select_all_copy_paste_into_another_glyph_and_delete() {
        let (mut a, _) = app();
        let src = a.project.glyphs["A"].layers["Regular"].elements[0].contours.len();
        assert!(a.handle_shortcut(true, false, "a"));
        assert!(a.selected_nodes.len() > 3);
        assert!(a.handle_shortcut(true, false, "c"));
        assert_eq!(a.clipboard.len(), src);
        a.step_glyph(1);
        let dst_name = a.active_glyph.clone();
        let dst = a.project.glyphs[&dst_name].layers["Regular"].elements[0].contours.len();
        assert!(a.handle_shortcut(true, false, "v"));
        assert_eq!(a.project.glyphs[&dst_name].layers["Regular"].elements[0].contours.len(), dst + src);
        assert!(a.handle_shortcut(true, false, "a"));
        assert!(a.handle_nav_key("delete"));
        assert!(a.project.glyphs[&dst_name].layers["Regular"].elements.iter().all(|e| e.contours.is_empty()));
        assert!(a.handle_shortcut(true, false, "z"));
    }

    #[test]
    fn transforms_node_types_and_line_to_curve() {
        let (mut a, _) = app();
        let area = |a: &GlyphForgeApp| -> f32 {
            a.project.glyphs["A"].layers["Regular"].elements[0].contours.iter().map(crate::geometry::signed_area).sum()
        };
        let before = area(&a);
        assert!(a.handle_shortcut(true, false, "h"));
        assert!((area(&a) - before).abs() < before.abs() * 0.01 + 1.0, "flip keeps area and winding");
        assert!(a.handle_shortcut(true, false, "g"));
        assert!(area(&a).abs() > before.abs() * 1.05);
        assert!(a.handle_shortcut(true, false, "z"));
        assert!(a.handle_shortcut(true, false, "z"));
        assert!((area(&a) - before).abs() < 1.0);

        let n = NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 };
        a.selected_node = Some(n);
        let count = a.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes.len();
        assert!(a.line_to_curve());
        assert_eq!(a.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes.len(), count + 2);
        a.selected_node = Some(n);
        assert!(a.handle_nav_key("enter"));
        assert_eq!(a.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].kind, NodeKind::Smooth);
    }

    #[test]
    fn native_save_and_reopen_keeps_masters_and_kerning() {
        let (mut a, _) = app();
        a.project.kerning_pairs.insert(("A".into(), "O".into()), -77);
        let before = (a.project.masters.len(), a.project.kerning_pairs.len(), a.project.glyphs["A"].layers.len());
        let path = std::env::temp_dir().join(format!("glyphforge-ui-test-{}.gforge", std::process::id()));
        let path_s = path.to_string_lossy().to_string();
        a.save_project_path(&path_s).expect("save");
        a.project.kerning_pairs.clear();
        a.open_project_path(&path_s).expect("open");
        let after = (a.project.masters.len(), a.project.kerning_pairs.len(), a.project.glyphs["A"].layers.len());
        let _ = std::fs::remove_file(&path);
        assert_eq!(before, after);
        assert_eq!(a.project.kerning_pairs[&("A".to_string(), "O".to_string())], -77);
    }

    #[test]
    fn typing_filters_the_font_map_and_theme_toggle_starts_waves() {
        let (mut a, mut scene) = app();
        a.tab = WorkspaceTab::FontMap;
        for ch in "dol".chars() {
            assert!(a.handle_text(ch));
        }
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert_eq!(a.font_map_visible_glyphs, vec!["dollar".to_string()]);
        assert!(a.handle_shortcut(true, false, "t"));
        assert!(matches!(a.pending_window_action, Some(WindowAction::ThemeRipple { .. })));
        assert!(a.wave_t < 1.0);
    }
}
