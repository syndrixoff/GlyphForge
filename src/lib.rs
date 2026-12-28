//! **GlyphForge** — *Craft type. Shape identity.*
//!
//! Pure-Rust type-design studio built on the **Min SDK**, implementing FontLab 9's
//! flagship feature set: Stem Tool, Sigma non-linear interpolation trajectories,
//! Bracket Layers, Superkerning (Table/Simple/Detailed + Optical/Neural Auto-Space
//! & Auto-Kern), Smooth Smart Corners (G2), Live Ink Traps, Power Brush, Trowel,
//! Cleaner, Quick Measurement & Thickness Rainbow, Paste Special, Glyphtracy-style
//! Autotrace, Font Audit / Contour Doctor, OpenType `.fea`, and FontLab `.vfj` JSON.

#[cfg(feature = "desktop")]
pub mod desktop;
pub mod boolean;
pub mod brotli;
pub mod actions;
pub mod bdf;
pub mod outputs;
mod outline_export;
pub mod audit;
pub mod codemode;
pub mod compare;
pub mod color_fonts;
pub mod color_paint;
pub mod sketch;
pub mod source_colors;
pub mod contour_ops;
pub mod font_map;
pub mod font_info;
mod font_snapshots;
pub mod formats_io;
pub mod glyph_db;
pub mod glyph_meta;
pub mod glyphs_io;
pub mod glyphs_keep;
pub mod gpos;
pub mod line;
pub mod designspace_io;
pub mod encodings;
pub mod effects;
pub mod export;
pub mod fea;
pub mod filters;
pub mod features;
pub mod gsub;
pub mod gvar_import;
pub mod history;
pub mod hints;
pub mod icons;
pub mod geometry;
pub mod importers;
pub mod instances;
pub mod joining;
pub mod autofit;
pub mod connected;
pub mod kern_groups;
pub mod kerning;
pub mod keymap;
pub mod links;
pub mod master_match;
pub mod masters;
pub mod more_glyphs;
pub mod model;
pub mod opentype;
pub mod ot_layout;
pub mod otf_cff;
pub mod postscript;
pub mod project_io;
pub mod path_commands;
pub mod path_edit;
pub mod path_ops;
pub mod pdf;
pub mod proof;
pub mod samples;
pub mod collisions;
pub mod joins;
pub mod shape_steps;
pub mod shapes;
pub mod trace;
mod jpeg;
mod tiff;
pub mod vector_import;
pub mod tt_code;
pub mod tt_commands;
pub mod tt_hinter;
pub mod tt_interp;
pub mod study;
pub mod svg_import;
pub mod carets;
pub mod checks;
mod varc;
#[cfg(test)]
mod damaged_files;
pub mod metaball;
pub mod fontra_io;
pub mod smart;
pub mod align;
pub mod parts;
pub mod lig_anchors;
pub mod reinterpolate;
pub mod suggest;
pub mod grid;
pub mod guides;
pub mod studio_ui;
pub mod stat;
pub mod theme;
pub mod ttf_compiler;
pub mod variations;
pub mod woff;

use std::time::Instant;

use min_engine::font::FontRegistry;
use min_engine::font_anbu::register_anbu_weights;
use min_engine::render_soft::SoftRenderer;
use min_engine::scene::Scene;

use crate::studio_ui::GlyphForgeApp;

/// Self-contained **GlyphForge** runtime powered by the **Min SDK** (`SoftRenderer` and its fonts).
pub struct GlyphForgeRuntime {
    pub app: GlyphForgeApp,
    pub scene: Scene,
    pub registry: FontRegistry,
    pub renderer: SoftRenderer,
    pub scale_factor: f32,
}

impl Default for GlyphForgeRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphForgeRuntime {
    pub fn new() -> Self {
        let mut registry = FontRegistry::new();
        let _ = register_anbu_weights(&mut registry);
        Self {
            app: GlyphForgeApp::new(),
            scene: Scene::new(),
            registry,
            renderer: SoftRenderer::new(),
            scale_factor: 1.0,
        }
    }

    pub fn set_scale_factor(&mut self, sf: f32) {
        self.scale_factor = sf.clamp(1.0, 4.0);
        self.renderer.scale_factor = self.scale_factor;
    }

    /// Render the current GlyphForge studio workspace into an ARGB/XRGB pixel buffer.
    pub fn render_into(&mut self, pixels: &mut [u32], width: usize, height: usize) {
        let t0 = Instant::now();
        let lw = width as f32 / self.scale_factor;
        let lh = height as f32 / self.scale_factor;
        self.app.build_scene(&mut self.scene, lw, lh);
        // The renderer scales the scene itself, as in the desktop window.
        let (items, _hits) = self.scene.compile();
        self.renderer
            .render(&items, &self.registry, pixels, width, height);
        self.app.last_render_us = t0.elapsed().as_micros() as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{
        apply_ink_traps, apply_oblique, apply_smart_corners, apply_stem_delta, audit_glyph_layer,
        cleaner_erase_rect, compute_thickness_rainbow, detect_stems,
        expand_power_brush, trowel_simplify, AuditSeverity,
    };
    use crate::kerning::{
        adjust_kerning_group, auto_space_layer, suggest_kerning_pair, SpacingAlgorithm,
    };
    use crate::model::{Contour, PasteSpecialMask, Pt};
    use crate::opentype::{export_vfj_json, generate_opentype_fea, seed_demo_project};
    use crate::variations::{
        check_master_compatibility, interpolate_glyph_at_weight, MasterMatchStatus,
    };

    #[test]
    fn a_scaled_window_shows_the_same_picture() {
        let shot = |k: usize| {
            let mut rt = GlyphForgeRuntime::new();
            rt.set_scale_factor(k as f32);
            let mut px = vec![0u32; 1440 * k * 900 * k];
            rt.render_into(&mut px, 1440 * k, 900 * k);
            px
        };
        let (one, two) = (shot(1), shot(2));
        // Mean brightness of 60 by 60 tiles: a layout drawn too large would differ everywhere.
        let tile = |px: &[u32], k: usize, tx: usize, ty: usize| {
            let n = 60 * k;
            let sum: u64 = (0..n * n).map(|i| (px[(ty * n + i / n) * 1440 * k + tx * n + i % n] >> 8 & 255) as u64).sum();
            sum as f32 / (n * n) as f32
        };
        let off = (0..24 * 15).filter(|i| (tile(&one, 1, i % 24, i / 24) - tile(&two, 2, i % 24, i / 24)).abs() > 12.0).count();
        assert!(off <= 6, "{off} of 360 tiles differ");
    }

    #[test]
    fn test_master_compatibility_sigma_and_bracket_layers() {
        let proj = seed_demo_project();
        let g_a = proj.glyphs.get("A").unwrap();
        let thin = g_a.layers.get("Thin").unwrap();
        let reg = g_a.layers.get("Regular").unwrap();
        let blk = g_a.layers.get("Black").unwrap();

        assert_eq!(
            check_master_compatibility(thin, reg),
            MasterMatchStatus::GreenCompatible
        );
        assert_eq!(
            check_master_compatibility(reg, blk),
            MasterMatchStatus::GreenCompatible
        );

        // Verify Sigma non-linear lift on intermediate weight (wght=650)
        let mid = interpolate_glyph_at_weight(g_a, 650.0).unwrap();
        assert_eq!(mid.all_contours().len(), 2);

        // Verify Bracket Layer switch on dollar glyph at wght >= 650 (2 contours -> 3 contours)
        let dollar = proj.glyphs.get("dollar").unwrap();
        let light_dollar = interpolate_glyph_at_weight(dollar, 400.0).unwrap();
        let heavy_dollar = interpolate_glyph_at_weight(dollar, 750.0).unwrap();
        assert_eq!(light_dollar.all_contours().len(), 2);
        assert_eq!(heavy_dollar.all_contours().len(), 3);
    }

    #[test]
    fn test_stem_tool_smart_corners_ink_traps_power_brush_trowel_cleaner() {
        let mut proj = seed_demo_project();
        let layer = proj
            .glyphs
            .get_mut("A")
            .unwrap()
            .layers
            .get_mut("Regular")
            .unwrap();

        let stems = detect_stems(layer);
        assert!(!stems.is_empty(), "Stem Tool should detect stems on A");
        let rainbow = compute_thickness_rainbow(layer, 168.0);
        assert_eq!(rainbow.len(), stems.len());

        let before_bounds = layer.bounds().unwrap();
        apply_stem_delta(layer, 20.0);
        let after_bounds = layer.bounds().unwrap();
        assert!(after_bounds.2 - after_bounds.0 > before_bounds.2 - before_bounds.0);

        let rect = Contour::rect(0.0, 0.0, 400.0, 400.0);
        let squircle = apply_smart_corners(&rect, 40.0, 0.8);
        assert!(squircle.nodes.len() > rect.nodes.len());

        let trapped = apply_ink_traps(&rect, 30.0, 20.0, 95.0);
        assert!(trapped.nodes.len() > rect.nodes.len());

        let brush = expand_power_brush(
            &[Pt::new(0.0, 0.0), Pt::new(200.0, 400.0), Pt::new(400.0, 0.0)],
            140.0,
            30.0,
            0.5,
        );
        assert_eq!(brush.nodes.len(), 6);

        let simplified = trowel_simplify(&squircle, 5.0);
        assert!(simplified.nodes.len() <= squircle.nodes.len());

        apply_oblique(layer, 10.0, 0.98);
        let erased = cleaner_erase_rect(layer, -500.0, -500.0, 2000.0, 2000.0);
        assert!(erased > 0);
    }

    #[test]
    fn test_superkerning_autospace_paste_special_audit_and_exports() {
        let mut proj = seed_demo_project();
        let a_reg = proj
            .glyphs
            .get("A")
            .unwrap()
            .layers
            .get("Regular")
            .unwrap()
            .clone();
        let o_reg = proj
            .glyphs
            .get("O")
            .unwrap()
            .layers
            .get("Regular")
            .unwrap()
            .clone();

        let kern_opt = suggest_kerning_pair(&a_reg, &o_reg, 140.0, SpacingAlgorithm::Optical);
        let kern_neu =
            suggest_kerning_pair(&a_reg, &o_reg, 140.0, SpacingAlgorithm::NeuralHeuristic);
        assert!(kern_opt <= 120 && kern_neu <= 120);

        let mut spaced = a_reg.clone();
        let (lsb, rsb) = auto_space_layer(&mut spaced, 120.0, SpacingAlgorithm::NeuralHeuristic);
        assert!(lsb > 0.0 && rsb > 0.0);

        adjust_kerning_group(
            &mut proj,
            "Regular",
            &[("T".into(), "o".into()), ("V".into(), "A".into())],
            -10,
        );
        assert_eq!(
            *proj.kerning_pairs.get(&("T".into(), "o".into())).unwrap(),
            -65
        );
        assert!(proj.undo());

        assert!(proj.paste_special(
            "A",
            "Regular",
            "Black",
            PasteSpecialMask::METRICS_AND_ANCHORS
        ));
        let audit = audit_glyph_layer(&a_reg);
        assert_eq!(audit[0].severity, AuditSeverity::Pass);


        let fea = generate_opentype_fea(&proj);
        assert!(fea.contains("feature kern") && fea.contains("feature liga"));
        let vfj = export_vfj_json(&proj);
        assert!((vfj.contains("\"version\": 8") || vfj.contains("\"version\": 9")) && vfj.contains("GlyphForge Demo"));
    }

    #[test]
    fn test_min_sdk_studio_renders_nonzero_pixels() {
        let mut rt = GlyphForgeRuntime::new();
        let (w, h) = (640, 400);
        let mut buf = vec![0u32; w * h];
        rt.render_into(&mut buf, w, h);
        let non_bg = buf
            .iter()
            .filter(|&&px| (px & 0x00FF_FFFF) != 0x000B_0D13)
            .count();
        assert!(
            non_bg > 5000,
            "Min SDK studio UI should render rich non-background pixels"
        );
    }

    #[test]
    fn test_interactive_desktop_tabs_tools_and_bezier_node_dragging() {
        use min_engine::input::{InputEvent, InteractionEngine};
        use crate::studio_ui::{encode_node_tag, ActiveTool, NodeRef, WorkspaceTab};

        let mut rt = GlyphForgeRuntime::new();
        let mut input = InteractionEngine::default();

        // Build initial scene and feed hit targets into Min's InteractionEngine
        rt.app.build_scene(&mut rt.scene, 1440.0, 900.0);
        let (_items, hits) = rt.scene.compile_scaled(1.0);
        input.update_targets(hits.clone());

        // 1. Interactive Tab Switching via hit-target click (Variations & Sigma = tag 1002)
        let var_tab = hits.iter().find(|h| h.tag.0 == 1002).expect("Variations tab hit target");
        let cx = var_tab.bounds.x + var_tab.bounds.w * 0.5;
        let cy = var_tab.bounds.y + var_tab.bounds.h * 0.5;
        if let Some(a) = input.dispatch(InputEvent::PointerDown { x: cx, y: cy }) {
            rt.app.handle_action(a);
        }
        if let Some(a) = input.dispatch(InputEvent::PointerUp { x: cx, y: cy }) {
            rt.app.handle_action(a);
        }
        assert_eq!(rt.app.tab, WorkspaceTab::VariationsSigma);

        // Switch back to Glyph Studio via Ctrl+1 shortcut
        assert!(rt.app.handle_shortcut(true, false, "1"));
        assert_eq!(rt.app.tab, WorkspaceTab::GlyphStudio);

        // 2. Interactive Tool Selection via hit-target click (PenPreview = tag 2001)
        let pen_tool = hits.iter().find(|h| h.tag.0 == 2001).expect("Pen tool hit target");
        let tx = pen_tool.bounds.x + pen_tool.bounds.w * 0.5;
        let ty = pen_tool.bounds.y + pen_tool.bounds.h * 0.5;
        if let Some(a) = input.dispatch(InputEvent::PointerDown { x: tx, y: ty }) {
            rt.app.handle_action(a);
        }
        if let Some(a) = input.dispatch(InputEvent::PointerUp { x: tx, y: ty }) {
            rt.app.handle_action(a);
        }
        assert_eq!(rt.app.tool, ActiveTool::PenPreview);

        // 3. Interactive Master Switching (Black = tag 1202 -> back to Regular = tag 1201)
        let black_row = hits.iter().find(|h| h.tag.0 == 1202).expect("Black master row");
        let bx = black_row.bounds.x + 20.0;
        let by = black_row.bounds.y + 10.0;
        if let Some(a) = input.dispatch(InputEvent::PointerDown { x: bx, y: by }) {
            rt.app.handle_action(a);
        }
        if let Some(a) = input.dispatch(InputEvent::PointerUp { x: bx, y: by }) {
            rt.app.handle_action(a);
        }
        assert_eq!(rt.app.active_master, "Black");
        let reg_row = hits.iter().find(|h| h.tag.0 == 1201).expect("Regular master row");
        let rx = reg_row.bounds.x + 20.0;
        let ry = reg_row.bounds.y + 10.0;
        if let Some(a) = input.dispatch(InputEvent::PointerDown { x: rx, y: ry }) {
            rt.app.handle_action(a);
        }
        if let Some(a) = input.dispatch(InputEvent::PointerUp { x: rx, y: ry }) {
            rt.app.handle_action(a);
        }
        assert_eq!(rt.app.active_master, "Regular");

        // 4. Interactive Bézier Node Dragging + 10u Snap + Ctrl+Z Undo
        rt.app.build_scene(&mut rt.scene, 1440.0, 900.0);
        let (_items, hits2) = rt.scene.compile_scaled(1.0);
        input.update_targets(hits2.clone());

        let target_node = NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 };
        let node_tag = encode_node_tag(target_node);
        let orig_pt = rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].pt;

        let nhit = hits2.iter().find(|h| h.tag == node_tag).expect("Bezier node hit target");
        let nx = nhit.bounds.x + nhit.bounds.w * 0.5;
        let ny = nhit.bounds.y + nhit.bounds.h * 0.5;

        if let Some(a) = input.dispatch(InputEvent::PointerDown { x: nx, y: ny }) {
            rt.app.handle_action(a);
        }
        assert_eq!(input.captured, Some(node_tag));
        assert!(rt.app.handle_drag(node_tag, nx + 60.0, ny - 40.0));

        let moved_pt = rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].pt;
        assert!(moved_pt.x > orig_pt.x + 50.0, "Dragged node X should increase in UPM space");
        assert!(moved_pt.y > orig_pt.y + 30.0, "Dragged node Y should increase in UPM space");

        // Release and verify Ctrl+Z Undo restores exact original node coordinates
        if let Some(a) = input.dispatch(InputEvent::PointerUp { x: nx + 60.0, y: ny - 40.0 }) {
            rt.app.handle_action(a);
        }
        assert!(rt.app.handle_shortcut(true, false, "z"));
        let undone_pt = rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].pt;
        assert!((undone_pt.x - orig_pt.x).abs() < 0.01 && (undone_pt.y - orig_pt.y).abs() < 0.01);
    }

    #[test]
    fn test_binary_static_and_variable_ttf_compiler() {
        use crate::ttf_compiler::{compile_static_ttf, compile_variable_ttf};

        let proj = seed_demo_project();
        let static_ttf = compile_static_ttf(&proj, "Regular");
        let var_ttf = compile_variable_ttf(&proj);

        // 1. Verify TrueType SFNT magic header (0x00010000)
        assert_eq!(&static_ttf[0..4], &[0x00, 0x01, 0x00, 0x00]);
        assert_eq!(&var_ttf[0..4], &[0x00, 0x01, 0x00, 0x00]);
        assert!(var_ttf.len() > static_ttf.len(), "Variable font should include fvar/STAT/gvar");

        // 2. Verify full SFNT checksum == 0xB1B0AFBA
        let sfnt_sum = |data: &[u8]| -> u32 {
            let mut sum = 0u32;
            let mut i = 0;
            while i < data.len() {
                let w = u32::from_be_bytes([
                    data[i],
                    *data.get(i + 1).unwrap_or(&0),
                    *data.get(i + 2).unwrap_or(&0),
                    *data.get(i + 3).unwrap_or(&0),
                ]);
                sum = sum.wrapping_add(w);
                i += 4;
            }
            sum
        };
        assert_eq!(sfnt_sum(&static_ttf), 0xB1B0_AFBA, "Static TTF SFNT checksum must match OpenType spec");
        assert_eq!(sfnt_sum(&var_ttf), 0xB1B0_AFBA, "Variable TTF SFNT checksum must match OpenType spec");

        // 3. Verify Variable Font contains fvar, STAT, and gvar table tags in directory
        let num_tables = u16::from_be_bytes([var_ttf[4], var_ttf[5]]) as usize;
        let mut tags = Vec::new();
        for i in 0..num_tables {
            let off = 12 + i * 16;
            tags.push(std::str::from_utf8(&var_ttf[off..off + 4]).unwrap().to_string());
        }
        assert!(tags.contains(&"fvar".to_string()));
        assert!(tags.contains(&"gvar".to_string()));
        assert!(tags.contains(&"STAT".to_string()));
        assert!(tags.contains(&"glyf".to_string()));
        assert!(tags.contains(&"cmap".to_string()));

        // 4. Verify Min SDK's FontRegistry (ttf-parser + ab_glyph) parses both compiled fonts cleanly!
        let mut reg = FontRegistry::new();
        assert!(reg.register_static("GlyphForgeStatic", Box::leak(static_ttf.into_boxed_slice())).is_some(), "Min SDK should parse compiled static TTF");
        assert!(reg.register_static("GlyphForgeVF", Box::leak(var_ttf.into_boxed_slice())).is_some(), "Min SDK should parse compiled variable TTF");
    }

    #[test]
    fn codemode_executes_and_rolls_back_atomically() {
        let mut proj = crate::opentype::seed_demo_project();
        let rep = crate::codemode::execute_script(&mut proj, crate::codemode::default_demo_script());
        assert!(rep.ok, "Code Mode demo script failed: {:?}", rep.error);
        assert!(rep.ops_executed >= 6);
        assert!(rep.mcp_roundtrips_saved >= 5);

        let before_adv = proj.glyphs["A"].layers["Regular"].advance_width;
        let bad = crate::codemode::execute_script(&mut proj, "stem_delta(50)\nnonexistent_fn(123)");
        assert!(!bad.ok);
        assert!(bad.rolled_back);
        assert_eq!(proj.glyphs["A"].layers["Regular"].advance_width, before_adv);
    }

    #[test]
    fn ot_layout_compiles_gdef_gpos_gsub() {
        let mut proj = crate::opentype::seed_demo_project();
        proj.opentype_fea = concat!(
            "feature liga {\n",
            "  sub A O by dollar;\n",
            "} liga;\n",
            "feature ss01 {\n",
            "  sub A by O;\n",
            "} ss01;\n",
        )
        .to_string();

        let ttf = crate::ttf_compiler::compile_static_ttf(&proj, "Regular");
        let num_tables = u16::from_be_bytes([ttf[4], ttf[5]]) as usize;
        let mut tags = Vec::new();
        for i in 0..num_tables {
            let off = 12 + i * 16;
            tags.push(std::str::from_utf8(&ttf[off..off + 4]).unwrap().to_string());
        }
        assert!(tags.contains(&"GDEF".to_string()), "Expected GDEF table");
        assert!(tags.contains(&"GPOS".to_string()), "Expected GPOS table");
        assert!(tags.contains(&"GSUB".to_string()), "Expected GSUB table");
    }

    #[test]
    fn importers_roundtrip_vfj_and_ttf() {
        let orig = crate::opentype::seed_demo_project();
        let vfj = crate::opentype::export_vfj_json(&orig);
        let parsed = crate::importers::import_vfj_json(&vfj).expect("parse vfj");
        assert_eq!(parsed.glyphs.len(), orig.glyphs.len());
        assert!(parsed.glyphs["A"].layers["Regular"].all_contours().len() >= 2);

        let ttf = crate::ttf_compiler::compile_static_ttf(&orig, "Regular");
        let parsed_ttf = crate::importers::import_ttf_bytes(&ttf).expect("parse ttf");
        assert!(parsed_ttf.glyphs.len() >= 3);
        assert!(parsed_ttf.glyphs.contains_key("A"));
    }
    #[test]
    fn gap3_font_map_and_interactive_canvas_tools() {
        use crate::font_map::{filter_counts, query_font_map, FontMapFilter};
        use crate::studio_ui::{ActiveTool, WorkspaceTab, TAG_CANVAS_SURFACE};
        use min_engine::scene::WidgetTag;

        let mut rt = GlyphForgeRuntime::new();
        // 1. Font Map Smart Filters & Search
        let counts = filter_counts(&rt.app.project, "Regular");
        assert_eq!(counts[0], (FontMapFilter::All, rt.app.project.glyphs.len()));
        let q = query_font_map(&rt.app.project, "Regular", FontMapFilter::All, "dollar");
        assert_eq!(q, vec!["dollar".to_string()]);

        // Switch to Font Map tab, render, and verify visible glyph cells populated
        rt.app.tab = WorkspaceTab::FontMap;
        rt.app.build_scene(&mut rt.scene, 1440.0, 900.0);
        assert!(!rt.app.font_map_visible_glyphs.is_empty());

        // 2. Pen Tool: click 4 points on canvas -> creates a new closed contour
        rt.app.tab = WorkspaceTab::GlyphStudio;
        rt.app.active_glyph = "A".into();
        rt.app.active_master = "Regular".into();
        rt.app.build_scene(&mut rt.scene, 1440.0, 900.0);
        let c_before = rt.app.project.glyphs["A"].layers["Regular"].all_contours().len();
        rt.app.tool = ActiveTool::PenPreview;
        let t = rt.app.last_canvas_transform;
        let p0 = t.to_screen(Pt::new(100.0, 100.0));
        let p1 = t.to_screen(Pt::new(300.0, 100.0));
        let p2 = t.to_screen(Pt::new(300.0, 300.0));
        assert!(rt.app.handle_canvas_press(p0.0, p0.1));
        assert!(rt.app.handle_canvas_press(p1.0, p1.1));
        assert!(rt.app.handle_canvas_press(p2.0, p2.1));
        assert!(rt.app.handle_canvas_press(p0.0, p0.1)); // closes contour
        let c_after_pen = rt.app.project.glyphs["A"].layers["Regular"].all_contours().len();
        assert_eq!(c_after_pen, c_before + 1, "Pen tool should add a new contour");

        // 3. Knife Tool: slice horizontally across the new 100..300 square -> splits into 2 contours!
        rt.app.tool = ActiveTool::Knife;
        let k0 = t.to_screen(Pt::new(50.0, 200.0));
        let k1 = t.to_screen(Pt::new(350.0, 200.0));
        assert!(rt.app.handle_canvas_press(k0.0, k0.1));
        assert!(rt.app.handle_drag(WidgetTag(TAG_CANVAS_SURFACE), k1.0, k1.1));
        assert!(rt.app.handle_canvas_release(k1.0, k1.1));
        let c_after_knife = rt.app.project.glyphs["A"].layers["Regular"].all_contours().len();
        assert!(c_after_knife > c_after_pen, "Knife tool should split intersected contour(s)");

        // 4. Power Brush Tool: drag calligraphy stroke -> expands into closed contour
        rt.app.tool = ActiveTool::PowerBrush;
        let b0 = t.to_screen(Pt::new(500.0, 100.0));
        let b1 = t.to_screen(Pt::new(650.0, 350.0));
        let b2 = t.to_screen(Pt::new(800.0, 100.0));
        assert!(rt.app.handle_canvas_press(b0.0, b0.1));
        assert!(rt.app.handle_drag(WidgetTag(TAG_CANVAS_SURFACE), b1.0, b1.1));
        assert!(rt.app.handle_drag(WidgetTag(TAG_CANVAS_SURFACE), b2.0, b2.1));
        assert!(rt.app.handle_canvas_release(b2.0, b2.1));
        let c_after_brush = rt.app.project.glyphs["A"].layers["Regular"].all_contours().len();
        assert_eq!(c_after_brush, c_after_knife + 1, "Power Brush should expand a new contour");

        // 5. Inline Kerning Tool: drag on canvas -> updates kerning pair live
        rt.app.tool = ActiveTool::Kerning;
        rt.app.kern_pair_right = "O".into();
        let k_before = *rt.app.project.kerning_pairs.get(&("A".into(), "O".into())).unwrap_or(&0);
        let kd0 = t.to_screen(Pt::new(600.0, 400.0));
        let kd1 = t.to_screen(Pt::new(520.0, 400.0)); // drag left (-80u)
        assert!(rt.app.handle_canvas_press(kd0.0, kd0.1));
        assert!(rt.app.handle_drag(WidgetTag(TAG_CANVAS_SURFACE), kd1.0, kd1.1));
        assert!(rt.app.handle_canvas_release(kd1.0, kd1.1));
        let k_after = *rt.app.project.kerning_pairs.get(&("A".into(), "O".into())).unwrap_or(&0);
        assert!(k_after < k_before, "Inline kerning drag left should tighten pair");
    }
    #[test]
    fn gap4_unicode_db_corpus_autokern_and_ufo_glyphs_woff_io() {
        use crate::formats_io::{
            export_glyphspackage, export_ufo_v3, import_glyphspackage,
            import_ufo_v3,
        };
        use crate::glyph_db::{auto_assign_unicodes, canonical_name_for_unicode, unicode_for_name};
        use crate::autofit::{auto_kern, auto_space_font};
        use crate::kerning::SpacingAlgorithm;
        use crate::model::Glyph;

        // 1. Built-in Unicode & AGL/Tamil DB
        assert_eq!(unicode_for_name("dollar"), Some(0x0024));
        assert_eq!(unicode_for_name("rupeeindian"), Some(0x20B9));
        assert_eq!(unicode_for_name("uni0B95"), Some(0x0B95));
        assert_eq!(canonical_name_for_unicode(0x0B95), "uni0B95");
        assert_eq!(canonical_name_for_unicode(0x0041), "A");

        let mut proj = crate::opentype::seed_demo_project();
        proj.glyphs.insert("uni0B95".into(), Glyph::new("uni0B95", None));
        let assigned = auto_assign_unicodes(&mut proj);
        assert_eq!(assigned, 1);
        assert_eq!(proj.glyphs["uni0B95"].unicode, Some(0x0B95));

        // 2. Corpus-weighted Auto-Space & Auto-Kern
        let spaced = auto_space_font(&mut proj, "Regular", 90.0, SpacingAlgorithm::NeuralHeuristic);
        assert!(spaced >= 3);
        let kerned = auto_kern(&mut proj, "Regular", 140.0, SpacingAlgorithm::NeuralHeuristic).written;
        assert!(kerned >= 1);

        // 3. UFO v3 round-trip
        let tmp = std::env::temp_dir().join("glyphforge_gap4_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let ufo_dir = tmp.join("DemoTest.ufo");
        let ufo_n = export_ufo_v3(&proj, "Regular", &ufo_dir).expect("export ufo");
        assert!(ufo_n >= 3);
        let ufo_back = import_ufo_v3(&ufo_dir).expect("import ufo");
        assert_eq!(ufo_back.glyphs.len(), ufo_n);
        assert!(ufo_back.glyphs.contains_key("A"));

        // 4. Glyphs 3 .glyphspackage round-trip
        let gp_dir = tmp.join("DemoTest.glyphspackage");
        let gp_n = export_glyphspackage(&proj, "Regular", &gp_dir).expect("export glyphspackage");
        assert!(gp_n >= 3);
        let gp_back = import_glyphspackage(&gp_dir).expect("import glyphspackage");
        assert_eq!(gp_back.glyphs.len(), gp_n);
        assert!(gp_back.glyphs.contains_key("A"));

        // 5. Pure-Rust WOFF 1.0 binary encoding
        let ttf = crate::ttf_compiler::compile_static_ttf(&proj, "Regular");
        let woff1 = crate::woff::encode_woff1(&ttf).expect("encode woff1");
        assert_eq!(&woff1[0..4], b"wOFF");
        assert!(woff1.len() < ttf.len());

        let _ = std::fs::remove_dir_all(&tmp);
    }
    #[test]
    fn hinted_ttf_and_cff_otf_compilers() {
        let proj = crate::opentype::seed_demo_project();
        let hinted = crate::ttf_compiler::compile_static_ttf_hinted(&proj, "Regular");
        assert_eq!(&hinted[0..4], &[0x00, 0x01, 0x00, 0x00]);
        let n_h = u16::from_be_bytes([hinted[4], hinted[5]]) as usize;
        let mut h_tags = Vec::new();
        for i in 0..n_h {
            let off = 12 + i * 16;
            h_tags.push(std::str::from_utf8(&hinted[off..off + 4]).unwrap().to_string());
        }
        assert!(h_tags.contains(&"cvt ".to_string()));
        assert!(h_tags.contains(&"fpgm".to_string()));
        assert!(h_tags.contains(&"prep".to_string()));
        assert!(h_tags.contains(&"gasp".to_string()));

        let otf = crate::otf_cff::compile_static_otf(&proj, "Regular");
        assert_eq!(&otf[0..4], b"OTTO", "OTF must start with OTTO SFNT tag");
        let n_o = u16::from_be_bytes([otf[4], otf[5]]) as usize;
        let mut o_tags = Vec::new();
        for i in 0..n_o {
            let off = 12 + i * 16;
            o_tags.push(std::str::from_utf8(&otf[off..off + 4]).unwrap().to_string());
        }
        assert!(o_tags.contains(&"CFF ".to_string()));
        assert!(o_tags.contains(&"GDEF".to_string()));
        assert!(o_tags.contains(&"GPOS".to_string()));
    }
}
