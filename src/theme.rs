//! Dual-theme professional color system for **GlyphForge** (*Craft type. Shape identity.*).
//!
//! Designed for long-session type design in both **Pro Dark Graphite** and
//! **Pro Light Paper Studio** modes:
//! - Zero pure `#000000` or harsh neon glows.
//! - Single intentional Cobalt primary accent; semantic hues reserved strictly
//!   for master compatibility, node types, and Thickness Rainbow calipers.
//! - High-contrast WCAG-AA ink/surface ratios across both themes.

use min_engine::scene::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

/// Complete semantic palette for a GlyphForge studio frame.
#[derive(Debug, Clone, Copy)]
pub struct StudioTheme {
    pub mode: ThemeMode,
    pub canvas_bg: Color,
    pub chrome_bg: Color,
    pub surface_bg: Color,
    pub surface_elev: Color,
    pub recessed_bg: Color,
    pub border_subtle: Color,
    pub border_strong: Color,
    pub grid_line: Color,
    pub metric_line: Color,
    pub baseline_line: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub accent_border: Color,
    pub glyph_stroke: Color,
    pub handle_line: Color,
    pub handle_dot: Color,
    pub node_corner: Color,
    pub node_smooth: Color,
    pub node_genius: Color,
    pub node_ring: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
    pub sigma: Color,
    pub hud_bg: Color,
}

impl StudioTheme {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    /// **Pro Dark Graphite** — calm deep slate surfaces, crisp alabaster outlines,
    /// precision cobalt accent (inspired by Apple Pro Apps & Linear).
    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            canvas_bg: Color::rgb(17, 19, 24),
            chrome_bg: Color::rgb(23, 25, 32),
            surface_bg: Color::rgb(28, 31, 40),
            surface_elev: Color::rgb(36, 40, 52),
            recessed_bg: Color::rgb(14, 16, 21),
            border_subtle: Color::rgba(255, 255, 255, 22),
            border_strong: Color::rgba(255, 255, 255, 42),
            grid_line: Color::rgba(148, 163, 184, 20),
            metric_line: Color::rgba(96, 165, 250, 74),
            baseline_line: Color::rgba(245, 158, 11, 130),
            accent: Color::rgb(96, 165, 250),
            accent_soft: Color::rgba(59, 130, 246, 38),
            accent_border: Color::rgba(96, 165, 250, 145),
            glyph_stroke: Color::rgb(241, 245, 249),
            handle_line: Color::rgba(167, 139, 250, 155),
            handle_dot: Color::rgb(167, 139, 250),
            node_corner: Color::rgb(245, 158, 11),
            node_smooth: Color::rgb(56, 189, 248),
            node_genius: Color::rgb(52, 211, 153),
            node_ring: Color::rgb(17, 19, 24),
            text_primary: Color::rgb(241, 245, 249),
            text_secondary: Color::rgb(161, 171, 192),
            text_muted: Color::rgb(108, 118, 142),
            ok: Color::rgb(52, 211, 153),
            warn: Color::rgb(245, 158, 11),
            err: Color::rgb(244, 63, 94),
            sigma: Color::rgb(167, 139, 250),
            hud_bg: Color::rgba(24, 27, 35, 238),
        }
    }

    /// **Pro Light Paper Studio** — warm archival paper canvas, carbon-ink glyph outlines,
    /// tactile frosted white cards, and deep cobalt focus accent.
    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            canvas_bg: Color::rgb(248, 249, 251),
            chrome_bg: Color::rgb(239, 241, 246),
            surface_bg: Color::rgb(255, 255, 255),
            surface_elev: Color::rgb(244, 246, 250),
            recessed_bg: Color::rgb(227, 231, 239),
            border_subtle: Color::rgba(15, 23, 42, 26),
            border_strong: Color::rgba(15, 23, 42, 52),
            grid_line: Color::rgba(15, 23, 42, 16),
            metric_line: Color::rgba(37, 99, 235, 68),
            baseline_line: Color::rgba(217, 119, 6, 135),
            accent: Color::rgb(37, 99, 235),
            accent_soft: Color::rgba(37, 99, 235, 24),
            accent_border: Color::rgba(37, 99, 235, 128),
            glyph_stroke: Color::rgb(15, 23, 42),
            handle_line: Color::rgba(124, 58, 237, 155),
            handle_dot: Color::rgb(124, 58, 237),
            node_corner: Color::rgb(217, 119, 6),
            node_smooth: Color::rgb(2, 132, 199),
            node_genius: Color::rgb(5, 150, 105),
            node_ring: Color::rgb(255, 255, 255),
            text_primary: Color::rgb(15, 23, 42),
            text_secondary: Color::rgb(71, 85, 105),
            text_muted: Color::rgb(100, 116, 139),
            ok: Color::rgb(5, 150, 105),
            warn: Color::rgb(217, 119, 6),
            err: Color::rgb(225, 29, 72),
            sigma: Color::rgb(124, 58, 237),
            hud_bg: Color::rgba(255, 255, 255, 242),
        }
    }
}
