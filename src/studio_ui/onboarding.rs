//! First-run onboarding tour and Quick Start guide for GlyphForge.
//!
//! Opens automatically on first desktop launch (until dismissed with
//! "Don't show on startup") and can be reopened anytime via the `?`
//! button in the titlebar or `F1`.

use std::path::{Path, PathBuf};

use min_engine::scene::{Color, ElementId, Primitive, Rect, Scene, TextAlign, WidgetTag};

use crate::theme::StudioTheme;

use super::GlyphForgeApp;

pub const TAG_ONBOARD_OPEN: u32 = 2960;
pub const TAG_ONBOARD_BACK: u32 = 2961;
pub const TAG_ONBOARD_NEXT: u32 = 2962;
pub const TAG_ONBOARD_CLOSE: u32 = 2963;
pub const TAG_ONBOARD_DONT_SHOW: u32 = 2964;
pub const TAG_ONBOARD_STEP_BASE: u32 = 2965; // 2965..=2968
pub const TAG_ONBOARD_SCRIM: u32 = 2969;

pub struct GuideStep {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub body: &'static str,
    pub shortcut: &'static str,
}

pub const STEPS: [GuideStep; 4] = [
    GuideStep {
        title: "1. Open a Font",
        subtitle: "Start from an existing typeface or a blank canvas",
        body: "Open .ttf, .otf, .glyphs, .ufo, or .designspace files from the toolbar, or browse glyphs in Font Map and the left sidebar.",
        shortcut: "Ctrl+O  Open font   ·   Ctrl+N  New font",
    },
    GuideStep {
        title: "2. Shape & Edit Outlines",
        subtitle: "22 precision tools with live snapping and preview",
        body: "Hover any tool above the canvas to see its shortcut and role. Drag Bézier nodes on the grid, undo freely, and switch on Quick Preview to see the ink while you drag.",
        shortcut: "Ctrl+Z / Ctrl+Y  Undo/Redo   ·   Space + drag  Move the canvas",
    },
    GuideStep {
        title: "3. Proof & Check Multi-Script",
        subtitle: "Catch collisions, joins, and shaping issues early",
        body: "Switch to Notepad for live multi-script text proofing, Kerning for pair adjustments, and Checks to inspect stroke joins and mark overlaps.",
        shortcut: "Ctrl+1..8  Switch workspaces   ·   Hover tabs for tips",
    },
    GuideStep {
        title: "4. Export & Automate",
        subtitle: "Ship production binaries or script batch edits",
        body: "Export TTF, OTF, WOFF2, or Variable Fonts in one click, or open Code Mode and the Command Palette to run repeatable checks and edits.",
        shortcut: "Ctrl+P  Command Palette   ·   F1  Reopen this guide",
    },
];

#[derive(Debug, Clone)]
pub struct OnboardingState {
    pub open: bool,
    pub step: usize,
    pub dont_show_again: bool,
    pub marker_path: Option<PathBuf>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            open: false,
            step: 0,
            dont_show_again: true,
            marker_path: None,
        }
    }
}

impl OnboardingState {
    /// Returns `true` if the user has not yet dismissed the first-run guide
    /// (no marker file at `marker_path`), and opens the guide if so.
    pub fn init_first_run(&mut self, data_dir: &Path) -> bool {
        let marker = data_dir.join("onboarding_seen.v1");
        let first_run = !marker.exists();
        self.marker_path = Some(marker);
        if first_run {
            self.open = true;
            self.step = 0;
        }
        first_run
    }

    pub fn dismiss(&mut self) {
        self.open = false;
        if self.dont_show_again {
            if let Some(p) = &self.marker_path {
                if let Some(parent) = p.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(p, b"seen\n");
            }
        }
    }

    pub fn reopen(&mut self) {
        self.open = true;
        self.step = 0;
    }

    pub fn next(&mut self) {
        if self.step + 1 < STEPS.len() {
            self.step += 1;
        } else {
            self.dismiss();
        }
    }

    pub fn back(&mut self) {
        self.step = self.step.saturating_sub(1);
    }
}

impl GlyphForgeApp {
    /// Enable first-run onboarding if the user has not dismissed it yet.
    pub fn init_onboarding(&mut self, data_dir: &Path) -> bool {
        self.onboarding.init_first_run(data_dir)
    }

    /// Handle clicks on the Quick Start button or inside the onboarding modal.
    pub(super) fn click_onboarding(&mut self, tag: u32) -> bool {
        match tag {
            TAG_ONBOARD_OPEN => {
                (self.docs.open, self.docs.typing) = (false, false);
                if self.onboarding.open {
                    self.onboarding.dismiss();
                } else {
                    self.onboarding.reopen();
                    self.status_hint = "Quick Start Guide · Press Esc to close".into();
                }
                true
            }
            TAG_ONBOARD_BACK => {
                self.onboarding.back();
                true
            }
            TAG_ONBOARD_NEXT => {
                let finishing = self.onboarding.step + 1 >= STEPS.len();
                self.onboarding.next();
                if finishing {
                    self.status_hint = "Ready · Hover any tool or press F1 for the Quick Start Guide".into();
                }
                true
            }
            TAG_ONBOARD_CLOSE | TAG_ONBOARD_SCRIM => {
                self.onboarding.dismiss();
                self.status_hint = "Ready · Press F1 anytime to reopen the Quick Start Guide".into();
                true
            }
            TAG_ONBOARD_DONT_SHOW => {
                self.onboarding.dont_show_again = !self.onboarding.dont_show_again;
                true
            }
            t if (TAG_ONBOARD_STEP_BASE..TAG_ONBOARD_STEP_BASE + STEPS.len() as u32).contains(&t) => {
                self.onboarding.step = (t - TAG_ONBOARD_STEP_BASE) as usize;
                true
            }
            _ => false,
        }
    }

    /// Draw the first-run onboarding / Quick Start modal overlay when open.
    pub(super) fn build_onboarding(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        if !self.onboarding.open {
            return;
        }
        self.build_scrim(scene, root, Rect::new(0.0, 52.0, width, height - 52.0), TAG_ONBOARD_SCRIM);

        let cw = 520.0f32.min(width - 48.0).max(320.0);
        let ch = 310.0f32;
        let cx = ((width - cw) * 0.5).max(16.0);
        let cy = ((height - ch) * 0.5).max(48.0);
        let card = Rect::new(cx, cy, cw, ch);

        let card = self.raised(scene, root, card, 18.0, th);
        scene.set_interactive(card, WidgetTag(super::docs_view::TAG_OVERLAY_CARD), false);

        // Header + close button
        self.text(
            scene,
            root,
            Rect::new(cx + 24.0, cy + 18.0, cw - 84.0, 20.0),
            "WELCOME TO GLYPHFORGE · QUICK START",
            10.5,
            th.accent,
            TextAlign::Left,
        );
        let docs_r = Rect::new(cx + cw - 148.0, cy + 14.0, 98.0, 26.0);
        self.button(scene, root, docs_r, super::docs_view::TAG_DOCS_OPEN, "Manual (F2)", th.accent, th);
        let close_r = Rect::new(cx + cw - 42.0, cy + 14.0, 26.0, 26.0);
        let close_id = scene.insert(
            Some(root),
            close_r,
            Primitive::Rect {
                fill: th.surface_elev,
                radius: 8.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        scene.set_interactive(close_id, WidgetTag(TAG_ONBOARD_CLOSE), true);
        self.text(scene, root, close_r, "×", 14.0, th.text_secondary, TextAlign::Center);

        // Step indicator pills (1..4)
        let pill_w = (cw - 48.0 - 18.0) / STEPS.len() as f32;
        for i in 0..STEPS.len() {
            let pr = Rect::new(cx + 24.0 + i as f32 * (pill_w + 6.0), cy + 44.0, pill_w, 6.0);
            let active = i == self.onboarding.step;
            let done = i < self.onboarding.step;
            let fill = if active {
                th.accent
            } else if done {
                th.accent.mul_alpha(0.45)
            } else {
                th.border_subtle
            };
            let pid = scene.insert(
                Some(root),
                pr,
                Primitive::Rect { fill, radius: 3.0, border_color: None, border_width: 0.0 },
            );
            scene.set_interactive(pid, WidgetTag(TAG_ONBOARD_STEP_BASE + i as u32), true);
        }

        // Step content
        let step = &STEPS[self.onboarding.step.min(STEPS.len() - 1)];
        self.text(
            scene,
            root,
            Rect::new(cx + 24.0, cy + 66.0, cw - 48.0, 26.0),
            step.title,
            18.0,
            th.text_primary,
            TextAlign::Left,
        );
        self.text(
            scene,
            root,
            Rect::new(cx + 24.0, cy + 94.0, cw - 48.0, 20.0),
            step.subtitle,
            12.0,
            th.text_secondary,
            TextAlign::Left,
        );

        // Wrapped body lines (simple word-wrap at ~68 chars so it stays crisp inside the card)
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in step.body.split_whitespace() {
            if !cur.is_empty() && cur.len() + 1 + word.len() > 64 {
                lines.push(cur);
                cur = String::new();
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        for (idx, line) in lines.iter().take(4).enumerate() {
            self.text(
                scene,
                root,
                Rect::new(cx + 24.0, cy + 124.0 + idx as f32 * 19.0, cw - 48.0, 18.0),
                line,
                12.0,
                th.text_primary,
                TextAlign::Left,
            );
        }

        // Shortcut callout pill
        let sc_r = Rect::new(cx + 24.0, cy + 206.0, cw - 48.0, 32.0);
        scene.insert(
            Some(root),
            sc_r,
            Primitive::Rect {
                fill: th.recessed_bg,
                radius: 10.0,
                border_color: Some(th.border_subtle),
                border_width: 1.0,
            },
        );
        self.text(scene, root, sc_r, step.shortcut, 11.5, th.accent, TextAlign::Center);

        // Footer: "Don't show on startup" toggle + Back / Next buttons
        let chk_r = Rect::new(cx + 24.0, cy + ch - 46.0, 195.0, 28.0);
        let chk_id = scene.insert(
            Some(root),
            chk_r,
            Primitive::Rect {
                fill: Color::rgba(0, 0, 0, 0),
                radius: 8.0,
                border_color: None,
                border_width: 0.0,
            },
        );
        scene.set_interactive(chk_id, WidgetTag(TAG_ONBOARD_DONT_SHOW), true);
        let box_r = Rect::new(chk_r.x, chk_r.y + 6.0, 16.0, 16.0);
        scene.insert(
            Some(root),
            box_r,
            Primitive::Rect {
                fill: if self.onboarding.dont_show_again { th.accent } else { th.recessed_bg },
                radius: 4.0,
                border_color: Some(if self.onboarding.dont_show_again { th.accent_border } else { th.border_strong }),
                border_width: 1.0,
            },
        );
        if self.onboarding.dont_show_again {
            self.text(scene, root, box_r, "✓", 11.0, Color::rgb(255, 255, 255), TextAlign::Center);
        }
        self.text(
            scene,
            root,
            Rect::new(chk_r.x + 24.0, chk_r.y, chk_r.w - 24.0, 28.0),
            "Don't show on startup",
            11.5,
            th.text_secondary,
            TextAlign::Left,
        );

        let next_label = if self.onboarding.step + 1 >= STEPS.len() { "Start Designing" } else { "Next →" };
        let next_w = if self.onboarding.step + 1 >= STEPS.len() { 126.0 } else { 88.0 };
        let next_r = Rect::new(cx + cw - 24.0 - next_w, cy + ch - 48.0, next_w, 32.0);
        let next_id = scene.insert(
            Some(root),
            next_r,
            Primitive::Rect {
                fill: th.accent,
                radius: 10.0,
                border_color: Some(th.accent_border),
                border_width: 1.0,
            },
        );
        scene.set_interactive(next_id, WidgetTag(TAG_ONBOARD_NEXT), true);
        self.text(scene, root, next_r, next_label, 12.0, Color::rgb(255, 255, 255), TextAlign::Center);

        if self.onboarding.step > 0 {
            let back_r = Rect::new(next_r.x - 84.0, cy + ch - 48.0, 74.0, 32.0);
            self.button(scene, root, back_r, TAG_ONBOARD_BACK, "← Back", th.text_primary, th);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onboarding_first_run_opens_and_persists_dismissal() {
        let dir = std::env::temp_dir().join(format!("gf_onboard_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut st = OnboardingState::default();
        assert!(st.init_first_run(&dir));
        assert!(st.open);
        assert_eq!(st.step, 0);

        st.next();
        assert_eq!(st.step, 1);
        st.back();
        assert_eq!(st.step, 0);

        // Advance through all steps -> auto-dismisses and writes marker
        for _ in 0..STEPS.len() {
            st.next();
        }
        assert!(!st.open);
        assert!(dir.join("onboarding_seen.v1").exists());

        // Second launch should not auto-open
        let mut st2 = OnboardingState::default();
        assert!(!st2.init_first_run(&dir));
        assert!(!st2.open);

        // Reopen manually works
        st2.reopen();
        assert!(st2.open);
        assert_eq!(st2.step, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn onboarding_clicks_and_scene_build_work() {
        let mut app = GlyphForgeApp::new();
        assert!(!app.onboarding.open);
        assert!(app.click_onboarding(TAG_ONBOARD_OPEN));
        assert!(app.onboarding.open);
        assert!(app.click_onboarding(TAG_ONBOARD_NEXT));
        assert_eq!(app.onboarding.step, 1);
        assert!(app.click_onboarding(TAG_ONBOARD_STEP_BASE + 3));
        assert_eq!(app.onboarding.step, 3);
        let mut scene = Scene::new();
        let root = scene.insert(None, Rect::new(0.0, 0.0, 1440.0, 900.0), Primitive::Rect {
            fill: Color::rgb(12, 14, 18),
            radius: 0.0,
            border_color: None,
            border_width: 0.0,
        });
        app.build_onboarding(&mut scene, root, 1440.0, 900.0, StudioTheme::dark());
        assert!(app.click_onboarding(TAG_ONBOARD_CLOSE));
        assert!(!app.onboarding.open);
    }
}
