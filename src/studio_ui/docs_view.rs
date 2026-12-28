//! The manual inside the window (`F2`, or the **Docs** button): ten short chapters with a search.

use min_engine::scene::{Color, ElementId, Primitive, Rect, Scene, TextAlign, WidgetTag};

use crate::theme::StudioTheme;

use super::GlyphForgeApp;

pub const TAG_DOCS_OPEN: u32 = 2970;
pub const TAG_DOCS_CLOSE: u32 = 2971;
pub const TAG_DOCS_SCRIM: u32 = 2972;
pub const TAG_DOCS_SEARCH: u32 = 2973;
pub const TAG_DOCS_PREV: u32 = 2974;
pub const TAG_DOCS_NEXT: u32 = 2975;
/// The card of the manual or of the guide: a click there does nothing.
pub const TAG_OVERLAY_CARD: u32 = 2976;
pub const TAG_DOCS_END: u32 = 2990;
pub const TAG_DOCS_CHAPTER_BASE: u32 = 2980; // 2980..=2989

pub struct DocSection {
    pub heading: &'static str,
    pub body: &'static str,
    pub command: &'static str,
}

pub struct DocChapter {
    pub slug: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub specimen: &'static str,
    pub sections: &'static [DocSection],
}

pub const CHAPTERS: [DocChapter; 10] = [
    DocChapter {
        slug: "orientation",
        title: "1. Orientation",
        summary: "Set up GlyphForge, understand font structures, manage project files, and navigate the studio.",
        specimen: "Aa Bb Gg · தமிழ் · 1000 units per em",
        sections: &[
            DocSection {
                heading: "Workspaces & Navigation",
                body: "Switch between Font Map, Glyph Studio, Variations, Kerning, Features, Actions, Notepad, and Code Mode from the centered top bar. Hover any tab or tool for its role and shortcut.",
                command: "Ctrl+1..8  Switch workspaces  ·  Ctrl+P  Command Palette  ·  F1  Quick Start  ·  F2  Docs",
            },
            DocSection {
                heading: "Opening & Saving Fonts",
                body: "Open and save .gforge, .ufo, .designspace, .glyphs, .glyphspackage, .fontra and .vfj. Open and export .ttf, .otf, .woff, .woff2 and Type 1; also open one font of a .ttc. Unsaved work is copied now and then, and offered again after a crash.",
                command: "Ctrl+O  Open font  ·  Ctrl+S  Save  ·  Ctrl+N  New font",
            },
        ],
    },
    DocChapter {
        slug: "glyph-set",
        title: "2. Glyph Set",
        summary: "Inspect, filter, tag, encode, and organize glyphs across Latin, Indic, Arabic, and global scripts.",
        specimen: "script:tamil · script:arabic · width:>600 · issue:any",
        sections: &[
            DocSection {
                heading: "Font Map & Saved Filters",
                body: "Filter glyphs live with boolean queries: name:*.sc, script:tamil, tag:\"needs review\", colour:red, width:400..600, issue:overlap, combined with `not` and `or`.",
                command: "Action: save_filter / tag_add / production_name",
            },
            DocSection {
                heading: "Encodings & Multi-Unicode Mapping",
                body: "Assign primary and extra Unicode code points per glyph, switch custom encodings, and inspect glyph production names before export.",
                command: "Font Map -> Search bar · Esc clears filter",
            },
        ],
    },
    DocChapter {
        slug: "drawing-spacing",
        title: "3. Drawing & Spacing",
        summary: "Create and refine cubic/quadratic outlines, tune stems and curves, and space glyphs cleanly.",
        specimen: "HAMBURGEVONS · nn oo av aw · 0123456789",
        sections: &[
            DocSection {
                heading: "22 Precision Drawing Tools",
                body: "Contour, Pen (Next-Seg), Stem, Sigma Curve, Rapid, Power Brush, Trowel, Cleaner, Metrics, Kerning, Attach, Knife, Smart Corner G2, Ink Trap, Quick Measure, Autotrace, Hints, Colour, Sketch, Rectangle, Ellipse, and Instructions.",
                command: "Quick Preview below the canvas shows the ink while you drag · Space and drag moves the canvas",
            },
            DocSection {
                heading: "Spacing, Linked Metrics & Audit",
                body: "Edit sidebearings visually or link metrics with formulas across derived glyphs. Run Outline Audit to catch kinks, missing extremes, wrong winding, and overlaps.",
                command: "Action: extremes / harmonize / balance / direction_tt / check()",
            },
        ],
    },
    DocChapter {
        slug: "composition",
        title: "4. Composition & Snapshots",
        summary: "Build glyphs from components, anchors, recipes, and in-font version snapshot layers.",
        specimen: "á é í ó ú ñ · க்ஷ = க + ் + ஷ · base + mark",
        sections: &[
            DocSection {
                heading: "Components, Anchors & Recipes",
                body: "Drag components and mark anchors directly on the canvas with live mark-on-anchor preview. Rebuild accented and composite glyphs automatically via recipes.",
                command: "Action: compose / set_anchor / recipe / link",
            },
            DocSection {
                heading: "In-Font Glyph Snapshot Layers",
                body: "Keep drawings of a glyph under a name inside the font and bring them back, in every master or in one (in=Bold). .gforge and all source files keep them; a compiled font holds them only when Font info, Snapshots in fonts, says so.",
                command: "Action: snapshot_save v1 · snapshot_restore v1 · snapshot_list · snapshot_delete v1",
            },
        ],
    },
    DocChapter {
        slug: "advanced",
        title: "5. Advanced, Filters & COLRv1",
        summary: "Non-destructive live filters (including Optical Blur), metaballs, vector import, and COLRv1 color editing.",
        specimen: "live_blur 20 0.5 · color_blend 0 multiply · color_bitmap add 128 star.png",
        sections: &[
            DocSection {
                heading: "Live Filters & Optical Blur",
                body: "Stack non-destructive filters on elements or layers: weight, slant, roughen, envelope, wave, perspective, extrude, shadow, cornerpart, pattern, glue, mesh, and Optical Blur (the shape is blurred and traced again).",
                command: "Action: live_blur 20 0.5 · live_glue · live_weight · live_mesh",
            },
            DocSection {
                heading: "COLRv1 Blend Modes & Bitmap Strikes",
                body: "Edit CPAL palettes, linear/radial/sweep gradients, all 28 OpenType COLRv1 PaintComposite blend modes (multiply, screen, overlay, difference, etc.), and PNG, JPEG or TIFF pictures per size (exported as sbix). Pictures are shown in the app and in proofs, also those already inside a font you open.",
                command: "Action: color_blend 0 multiply · color_bitmap add 128 picture.png",
            },
        ],
    },
    DocChapter {
        slug: "variation",
        title: "6. Variation & Designspace",
        summary: "Build variable families from masters and axes, match outlines, and export static + variable fonts.",
        specimen: "Thin 100 -> Regular 400 -> Bold 700 -> Black 900",
        sections: &[
            DocSection {
                heading: "Masters, Axes & Bracket Layers",
                body: "Define wght/wdth/opsz/custom axes, match incompatible contours automatically across masters, and configure bracket/swap layers or VARC variable components.",
                command: "Action: match_masters · Workspace: Variations (Ctrl+2)",
            },
            DocSection {
                heading: "Variable TTF & CFF2 OTF Export",
                body: "Export both variable TrueType (gvar/fvar/STAT/HVAR) and variable OpenType (CFF2) plus named static instances in one click.",
                command: "Workspace: Variations -> Export · Code Mode: export()",
            },
        ],
    },
    DocChapter {
        slug: "opentype",
        title: "7. OpenType Layout",
        summary: "Control substitutions, kerning classes, mark attachment, and complex-script shaping.",
        specimen: "fi fl · தமிழ் க்ஷ ஸ்ரீ · नमस्ते क्ष · السلام عليكم · ሰላም",
        sections: &[
            DocSection {
                heading: "GSUB, GPOS & Feature Code (.fea)",
                body: "Write and compile full OpenType feature code supporting all GSUB and GPOS lookup types, per-master kerning groups, and automatic Arabic/Indic joining lookups.",
                command: "Workspace: Features & Kerning (Ctrl+3)",
            },
            DocSection {
                heading: "Step-by-Step Shaping & Collisions",
                body: "Step through every HarfBuzz-compatible shaping lookup applied to a string and run automated collision & join audits across Latin, Tamil, Indic, Arabic, and Ethiopic.",
                command: "Code Mode: shape_steps(\"தமிழ் க்ஷ ஸ்ரீ\") · collisions(\"AVATAR WAVE\")",
            },
        ],
    },
    DocChapter {
        slug: "hinting",
        title: "8. Hinting & TT Debugger",
        summary: "Prepare PostScript stems/zones and TrueType bytecode, and step through instructions live.",
        specimen: "12px · 14px · 16px · Smooth & Full TrueType raster preview",
        sections: &[
            DocSection {
                heading: "Auto-Hinting & Visual TT Commands",
                body: "Configure PostScript blue zones and stems, run the built-in TrueType auto-hinter, or place align/link/double/between/delta hint commands directly on canvas points.",
                command: "Tool: Hints / Instructions · Action: tt_auto / zones / stems",
            },
            DocSection {
                heading: "TrueType Step-by-Step Debugger",
                body: "Switch to the Instructions tool to step through glyph bytecode line by line with Prev, Step, and Reset while inspecting live Stack, RP0/RP1/RP2, Freedom Vector, Storage slots, IP, and pixel grid.",
                command: "Instructions Panel -> <- Prev · Step -> · Reset · Smooth/Full toggle",
            },
        ],
    },
    DocChapter {
        slug: "production",
        title: "9. Production & Checks",
        summary: "Coordinate multi-script families, lock cross-script vertical metrics, proof, and ship binaries.",
        specimen: "sTypo = hhea · line gap 0 · USE_TYPO_METRICS",
        sections: &[
            DocSection {
                heading: "Unified Mixed-Script Vertical Metrics",
                body: "Set USE_TYPO_METRICS (OS/2 v4+ bit 7) with shared sTypoAscender/Descender and hhea ascent/descent across all scripts while keeping usWinAscent/Descent above each script's tallest/deepest marks.",
                command: "sTypo and hhea the same in every font, line gap 0, usWin not below the tallest mark",
            },
            DocSection {
                heading: "Proofing & Release Checks",
                body: "Run release check() (0 fails / 0 warns), inspect multi-script paragraphs in Notepad, export PDF specimen proofs, and ship TTF, OTF, WOFF2, and export profiles.",
                command: "Code Mode: check() · proof(\"text\", \"out.png\") · Workspace: Notepad (Ctrl+4)",
            },
        ],
    },
    DocChapter {
        slug: "workflow",
        title: "10. Workflow, Round-Trip & MCP",
        summary: "Preserve source metadata non-destructively, script atomic edits in Code Mode, and connect AI agents.",
        specimen: "glyphforge-codemode -e 'open(\"Font.ttf\"); check()'",
        sections: &[
            DocSection {
                heading: "Non-Destructive .glyphs & Fontra Merging",
                body: "Saving back to existing .glyphs (glyphs_keep) or .fontra folders merges GlyphForge edits in place and keeps what other programs wrote there: their customData, other keys, and layers that belong to no master.",
                command: "File -> Save / Export over existing .glyphs or .fontra folder",
            },
            DocSection {
                heading: "Atomic Code Mode & --mcp Server",
                body: "Run repeatable multi-step scripts where any error rolls back atomically, browse per-glyph git history, or connect external AI tools over stdio with `glyphforge-codemode --mcp`.",
                command: "glyphforge-codemode --actions · glyphforge-codemode --mcp",
            },
        ],
    },
];

#[derive(Debug, Clone, Default)]
pub struct DocsUi {
    pub open: bool,
    pub chapter: usize,
    pub query: String,
    pub typing: bool,
}

impl DocsUi {
    pub fn filtered_indices(&self) -> Vec<usize> {
        let q = self.query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return (0..CHAPTERS.len()).collect();
        }
        CHAPTERS
            .iter()
            .enumerate()
            .filter(|(_, ch)| {
                ch.title.to_ascii_lowercase().contains(&q)
                    || ch.summary.to_ascii_lowercase().contains(&q)
                    || ch.specimen.to_ascii_lowercase().contains(&q)
                    || ch.sections.iter().any(|s| {
                        s.heading.to_ascii_lowercase().contains(&q)
                            || s.body.to_ascii_lowercase().contains(&q)
                            || s.command.to_ascii_lowercase().contains(&q)
                    })
            })
            .map(|(i, _)| i)
            .collect()
    }
}

fn wrap_lines(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + word.len() > max_chars {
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
    lines
}

impl GlyphForgeApp {
    /// The manual or the guide covers the page.
    pub(super) fn overlay_open(&self) -> bool {
        self.docs.open || self.onboarding.open
    }

    /// `F1`, `F2` and the keys of the manual and the guide. While one of them is open no key
    /// reaches the page behind it.
    pub(super) fn overlay_key(&mut self, key: &str) -> Option<bool> {
        match key.to_ascii_lowercase().as_str() {
            "f2" => drop(self.click_docs(TAG_DOCS_OPEN)),
            "f1" => {
                (self.docs.open, self.docs.typing) = (false, false);
                self.click_onboarding(super::onboarding::TAG_ONBOARD_OPEN);
            }
            // In the search field the caret keys, Delete and the like work as in any field.
            k if self.docs.typing => match k {
                "escape" | "enter" => self.docs.typing = false,
                "left" | "right" | "home" | "end" | "delete" => return Some(self.caret_key(k)),
                _ => {}
            },
            k if self.docs.open => match k {
                "escape" => self.docs.open = false,
                "right" | "down" => self.docs.chapter = (self.docs.chapter + 1).min(CHAPTERS.len() - 1),
                "left" | "up" => self.docs.chapter = self.docs.chapter.saturating_sub(1),
                _ => {}
            },
            k if self.onboarding.open => match k {
                "escape" => self.onboarding.dismiss(),
                "right" | "enter" => self.onboarding.next(),
                "left" => self.onboarding.back(),
                _ => {}
            },
            _ => return None,
        }
        Some(true)
    }

    pub(super) fn click_docs(&mut self, tag: u32) -> bool {
        match tag {
            TAG_DOCS_OPEN => {
                self.onboarding.open = false;
                self.docs.open = !self.docs.open;
                self.docs.typing = false;
                self.status_hint = if self.docs.open {
                    "GlyphForge Manual & Tutorials · Esc to close · F2 to toggle".into()
                } else {
                    "Ready".into()
                };
                true
            }
            TAG_DOCS_CLOSE | TAG_DOCS_SCRIM => {
                self.docs.open = false;
                self.docs.typing = false;
                true
            }
            TAG_DOCS_SEARCH => {
                (self.docs.typing, self.caret_back) = (true, 0);
                true
            }
            TAG_DOCS_PREV => {
                self.docs.chapter = self.docs.chapter.saturating_sub(1);
                self.docs.typing = false;
                true
            }
            TAG_DOCS_NEXT => {
                self.docs.chapter = (self.docs.chapter + 1).min(CHAPTERS.len() - 1);
                self.docs.typing = false;
                true
            }
            t if (TAG_DOCS_CHAPTER_BASE..TAG_DOCS_CHAPTER_BASE + CHAPTERS.len() as u32).contains(&t) => {
                self.docs.chapter = (t - TAG_DOCS_CHAPTER_BASE) as usize;
                self.docs.typing = false;
                true
            }
            _ => false,
        }
    }

    pub(super) fn build_docs(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        if !self.docs.open {
            return;
        }
        self.build_scrim(scene, root, Rect::new(0.0, 52.0, width, height - 52.0), TAG_DOCS_SCRIM);

        let mw = (width - 80.0).clamp(640.0, 1080.0);
        let mh = (height - 80.0).clamp(480.0, 700.0);
        let mx = ((width - mw) * 0.5).max(16.0);
        let my = ((height - mh) * 0.5).max(24.0);

        let card = self.raised(scene, root, Rect::new(mx, my, mw, mh), 18.0, th);
        scene.set_interactive(card, WidgetTag(TAG_OVERLAY_CARD), false);

        // Header bar
        self.text(
            scene,
            root,
            Rect::new(mx + 22.0, my + 14.0, mw - 100.0, 22.0),
            "GLYPHFORGE USER MANUAL",
            11.0,
            th.accent,
            TextAlign::Left,
        );
        let close_r = Rect::new(mx + mw - 40.0, my + 12.0, 26.0, 26.0);
        let cid = scene.insert(
            Some(root),
            close_r,
            Primitive::Rect { fill: th.surface_elev, radius: 8.0, border_color: Some(th.border_subtle), border_width: 1.0 },
        );
        scene.set_interactive(cid, WidgetTag(TAG_DOCS_CLOSE), true);
        self.text(scene, root, close_r, "×", 14.0, th.text_secondary, TextAlign::Center);
        self.line(scene, root, mx, my + 46.0, mx + mw, my + 46.0, th.border_subtle, 1.0);

        // Left TOC sidebar (chapters and search)
        let side_w = 236.0f32;
        let body_y = my + 46.0;
        let body_h = mh - 46.0;
        scene.insert(
            Some(root),
            Rect::new(mx, body_y, side_w, body_h),
            Primitive::Rect { fill: th.chrome_bg, radius: 0.0, border_color: Some(th.border_subtle), border_width: 1.0 },
        );
        let sr = Rect::new(mx + 12.0, body_y + 12.0, side_w - 24.0, 28.0);
        let sid = scene.insert(
            Some(root),
            sr,
            Primitive::Rect {
                fill: th.recessed_bg,
                radius: 10.0,
                border_color: Some(if self.docs.typing { th.accent_border } else { th.border_subtle }),
                border_width: 1.0,
            },
        );
        scene.set_interactive(sid, WidgetTag(TAG_DOCS_SEARCH), true);
        let s_label = if self.docs.query.is_empty() && !self.docs.typing {
            "Search manual...".to_string()
        } else if self.docs.typing {
            self.field_view(&self.docs.query, 24)
        } else {
            self.docs.query.clone()
        };
        self.text(
            scene,
            root,
            Rect::new(sr.x + 10.0, sr.y, sr.w - 16.0, sr.h),
            &s_label,
            11.0,
            if self.docs.query.is_empty() { th.text_muted } else { th.text_primary },
            TextAlign::Left,
        );

        let visible = self.docs.filtered_indices();
        if !visible.is_empty() && !visible.contains(&self.docs.chapter) {
            self.docs.chapter = visible[0];
        }
        for (row, &idx) in visible.iter().enumerate() {
            let ch = &CHAPTERS[idx];
            let ry = body_y + 50.0 + row as f32 * 34.0;
            if ry + 30.0 > my + mh - 12.0 {
                break;
            }
            let rr = Rect::new(mx + 10.0, ry, side_w - 20.0, 30.0);
            let active = idx == self.docs.chapter;
            let bid = scene.insert(
                Some(root),
                rr,
                Primitive::Rect {
                    fill: if active { th.accent_soft } else { Color::rgba(0, 0, 0, 0) },
                    radius: 9.0,
                    border_color: if active { Some(th.accent_border) } else { None },
                    border_width: 1.0,
                },
            );
            scene.set_interactive(bid, WidgetTag(TAG_DOCS_CHAPTER_BASE + idx as u32), true);
            self.text(
                scene,
                root,
                Rect::new(rr.x + 10.0, rr.y, rr.w - 16.0, rr.h),
                ch.title,
                11.5,
                if active { th.accent } else { th.text_primary },
                TextAlign::Left,
            );
        }

        // Right article pane
        let px = mx + side_w + 24.0;
        let pw = mw - side_w - 48.0;
        let ch = &CHAPTERS[self.docs.chapter.min(CHAPTERS.len() - 1)];
        let chars_per_line = ((pw - 24.0) / 6.8).max(48.0) as usize;

        self.text(scene, root, Rect::new(px, body_y + 18.0, pw, 28.0), ch.title, 20.0, th.text_primary, TextAlign::Left);
        self.text(scene, root, Rect::new(px, body_y + 48.0, pw, 20.0), ch.summary, 12.0, th.text_secondary, TextAlign::Left);

        // Specimen strip
        let sp_r = Rect::new(px, body_y + 78.0, pw, 36.0);
        scene.insert(
            Some(root),
            sp_r,
            Primitive::Rect { fill: th.recessed_bg, radius: 10.0, border_color: Some(th.accent_border), border_width: 1.0 },
        );
        self.text(scene, root, Rect::new(sp_r.x + 12.0, sp_r.y, sp_r.w - 24.0, sp_r.h), ch.specimen, 12.5, th.accent, TextAlign::Left);

        // Structured tutorial cards
        let mut cy = body_y + 128.0;
        for sec in ch.sections {
            let lines = wrap_lines(sec.body, chars_per_line);
            let card_h = 74.0 + lines.len() as f32 * 18.0;
            let cr = Rect::new(px, cy, pw, card_h);
            scene.insert(
                Some(root),
                cr,
                Primitive::Rect { fill: th.surface_bg, radius: 12.0, border_color: Some(th.border_subtle), border_width: 1.0 },
            );
            self.text(scene, root, Rect::new(px + 14.0, cy + 10.0, pw - 28.0, 20.0), sec.heading, 13.0, th.text_primary, TextAlign::Left);
            for (li, line) in lines.iter().enumerate() {
                self.text(
                    scene,
                    root,
                    Rect::new(px + 14.0, cy + 34.0 + li as f32 * 18.0, pw - 28.0, 18.0),
                    line,
                    11.5,
                    th.text_secondary,
                    TextAlign::Left,
                );
            }
            let cmd_y = cy + card_h - 32.0;
            let cmd_r = Rect::new(px + 14.0, cmd_y, pw - 28.0, 24.0);
            scene.insert(
                Some(root),
                cmd_r,
                Primitive::Rect { fill: th.recessed_bg, radius: 7.0, border_color: None, border_width: 0.0 },
            );
            self.text(scene, root, Rect::new(cmd_r.x + 10.0, cmd_r.y, cmd_r.w - 20.0, cmd_r.h), sec.command, 10.5, th.accent, TextAlign::Left);
            cy += card_h + 14.0;
        }

        // Footer Prev / Next Chapter navigation
        let fy = my + mh - 46.0;
        if self.docs.chapter > 0 {
            self.button(scene, root, Rect::new(px, fy, 128.0, 30.0), TAG_DOCS_PREV, "← Prev Chapter", th.text_primary, th);
        }
        if self.docs.chapter + 1 < CHAPTERS.len() {
            self.button(scene, root, Rect::new(px + pw - 128.0, fy, 128.0, 30.0), TAG_DOCS_NEXT, "Next Chapter →", th.accent, th);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manual_has_ten_chapters_and_a_search() {
        assert_eq!(CHAPTERS.len(), 10);
        let mut ui = DocsUi::default();
        assert_eq!(ui.filtered_indices().len(), 10);

        ui.query = "blur".into();
        assert_eq!(ui.filtered_indices(), vec![4]);

        ui.query = "debugger".into();
        assert_eq!(ui.filtered_indices(), vec![7]);

        ui.query = "snapshot".into();
        assert_eq!(ui.filtered_indices(), vec![3]);

        ui.query = "release checks".into();
        assert_eq!(ui.filtered_indices(), vec![8]);
    }

    #[test]
    fn docs_viewer_clicks_and_scene_build_work() {
        let mut app = GlyphForgeApp::new();
        assert!(!app.docs.open);
        assert!(app.click_docs(TAG_DOCS_OPEN));
        assert!(app.docs.open);
        assert!(app.click_docs(TAG_DOCS_NEXT));
        assert_eq!(app.docs.chapter, 1);
        assert!(app.click_docs(TAG_DOCS_CHAPTER_BASE + 8));
        assert_eq!(app.docs.chapter, 8);
        let mut scene = Scene::new();
        let root = scene.insert(None, Rect::new(0.0, 0.0, 1440.0, 900.0), Primitive::Rect {
            fill: Color::rgb(12, 14, 18),
            radius: 0.0,
            border_color: None,
            border_width: 0.0,
        });
        app.build_docs(&mut scene, root, 1440.0, 900.0, StudioTheme::dark());
        assert!(app.click_docs(TAG_DOCS_CLOSE));
        assert!(!app.docs.open);
    }

    #[test]
    fn real_clicks_and_keys_stay_in_the_manual() {
        use min_engine::input::InputAction;
        let mut app = GlyphForgeApp::new();
        let click = |app: &mut GlyphForgeApp, t: u32| {
            let _ = app.handle_action(InputAction::Click { tag: WidgetTag(t) });
        };
        app.tab = crate::studio_ui::WorkspaceTab::GlyphStudio;
        app.shell.palette = None;
        click(&mut app, TAG_DOCS_OPEN);
        click(&mut app, TAG_DOCS_NEXT);
        click(&mut app, TAG_OVERLAY_CARD);
        assert!(app.docs.open && app.docs.chapter == 1);
        let before = (app.project.clone(), app.tool, app.tab);
        for k in ["delete", "tab", "enter", "up", "down"] {
            app.handle_nav_key(k);
        }
        app.handle_backspace();
        app.insert_text("p");
        assert!(app.key_down(crate::keymap::Chord::new(true, false, false, "1")));
        assert!(app.docs.open && (app.project.clone(), app.tool, app.tab) == before);
        click(&mut app, TAG_DOCS_SEARCH);
        app.insert_text("blur");
        assert_eq!(app.docs.filtered_indices(), vec![4]);
        app.handle_nav_key("escape");
        app.handle_nav_key("escape");
        assert!(!app.docs.open);
        app.handle_nav_key("f1");
        click(&mut app, super::super::onboarding::TAG_ONBOARD_NEXT);
        click(&mut app, TAG_OVERLAY_CARD);
        assert!(app.onboarding.open && app.onboarding.step == 1);
        click(&mut app, super::super::onboarding::TAG_ONBOARD_SCRIM);
        assert!(!app.overlay_open());
    }
}
