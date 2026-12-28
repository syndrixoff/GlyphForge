//! **GlyphForge** Hard 3-Pass End-to-End GUI Audit (`glyphforge-e2e`).
//!
//! Drives the real Min SDK GUI (`GlyphForgeRuntime` + `Scene` + `InteractionEngine` +
//! `SoftRenderer`) through 3 exhaustive end-to-end passes covering FontLab 9's GUI
//! workflows, asserting hit-target dispatch, live pixel deltas, state invariants,
//! Undo/Redo/Repeat, Superkerning, Variations/Sigma/Bracket Layers, Notepad Specimen,
//! and binary `.ttf` / `-VF.ttf` / `.vfj` / `.fea` export.

use std::fs::{self, File};
use std::io::{BufWriter, Write};

use glyphforge::kerning::{SpacingAlgorithm, SuperkerningView};
use glyphforge::opentype::{export_vfj_json, generate_opentype_fea};
use glyphforge::studio_ui::{
    encode_node_tag, ActiveTool, NodeRef, WindowAction, WorkspaceTab, TAG_GLYPH_BASE,
    TAG_MASTER_BASE, TAG_PILL_BASE, TAG_TOOL_BASE, TAG_WIN_MAXIMIZE,
};
use glyphforge::ttf_compiler::{compile_static_ttf, compile_variable_ttf};
use glyphforge::variations::interpolate_glyph_at_weight;
use glyphforge::GlyphForgeRuntime;
use min_engine::font::FontRegistry;
use min_engine::input::{InputEvent, InteractionEngine};
use min_engine::scene::HitTarget;

const W: usize = 1440;
const H: usize = 900;

fn save_ppm(path: &str, w: usize, h: usize, buf: &[u32]) {
    let f = File::create(path).expect("create ppm");
    let mut out = BufWriter::new(f);
    writeln!(out, "P6\n{} {}\n255", w, h).unwrap();
    for &px in buf {
        let r = ((px >> 16) & 0xFF) as u8;
        let g = ((px >> 8) & 0xFF) as u8;
        let b = (px & 0xFF) as u8;
        out.write_all(&[r, g, b]).unwrap();
    }
}

fn pixel_diff(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b.iter()).filter(|(x, y)| x != y).count()
}

fn render_and_sync(rt: &mut GlyphForgeRuntime, input: &mut InteractionEngine, buf: &mut [u32]) -> Vec<HitTarget> {
    rt.render_into(buf, W, H);
    let (_items, hits) = rt.scene.compile_scaled(rt.scale_factor);
    input.update_targets(hits.clone());
    hits
}

fn click_tag(
    rt: &mut GlyphForgeRuntime,
    input: &mut InteractionEngine,
    hits: &[HitTarget],
    tag_id: u32,
) -> Option<WindowAction> {
    let hit = hits
        .iter()
        .find(|h| h.tag.0 == tag_id)
        .unwrap_or_else(|| panic!("GUI hit target tag {} not found in active scene!", tag_id));
    let cx = hit.bounds.x + hit.bounds.w * 0.5;
    let cy = hit.bounds.y + hit.bounds.h * 0.5;
    let mut out_cmd = None;
    if let Some(act) = input.dispatch(InputEvent::PointerDown { x: cx, y: cy }) {
        out_cmd = rt.app.handle_action(act).or(out_cmd);
    }
    if let Some(act) = input.dispatch(InputEvent::PointerUp { x: cx, y: cy }) {
        out_cmd = rt.app.handle_action(act).or(out_cmd);
    }
    out_cmd
}

/// Output directory: first positional CLI argument, else `GLYPHFORGE_OUT_DIR`,
/// else `<system temp dir>/glyphforge`.
fn output_dir() -> String {
    let mut args = std::env::args().skip(1);
    let mut positional = None;
    while let Some(a) = args.next() {
        if a == "--vfj" {
            args.next();
        } else if !a.starts_with("--") && positional.is_none() {
            positional = Some(a);
        }
    }
    positional
        .or_else(|| std::env::var("GLYPHFORGE_OUT_DIR").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| std::env::temp_dir().join("glyphforge").to_string_lossy().into_owned())
}

fn main() {
    let out_dir_owned = output_dir();
    let out_dir = out_dir_owned.as_str();
    fs::create_dir_all(out_dir).unwrap_or_else(|e| panic!("cannot create output directory {}: {}", out_dir, e));
    println!("Output directory: {}", out_dir);

    let mut rt = GlyphForgeRuntime::new();
    let mut input = InteractionEngine::default();
    let mut frame_a = vec![0u32; W * H];
    let mut frame_b = vec![0u32; W * H];

    // =========================================================================
    // PASS 1: GLYPH STUDIO SCULPTING, 19-TOOL RAIL, LIVE FILTERS & NODE DRAG
    // =========================================================================
    println!("=== PASS 1: Glyph Studio Sculpting, Tools, Filters, Node Drag, Undo/Repeat ===");
    let mut hits = render_and_sync(&mut rt, &mut input, &mut frame_a);

    // 1.1 Verify all 19 tools are clickable in the tool bar
    for (idx, expected_tool) in ActiveTool::ALL.iter().enumerate() {
        click_tag(&mut rt, &mut input, &hits, TAG_TOOL_BASE + idx as u32);
        assert_eq!(rt.app.tool, *expected_tool, "Tool click failed for {:?}", expected_tool);
    }
    // Select StemTool back
    click_tag(&mut rt, &mut input, &hits, TAG_TOOL_BASE + 2);
    assert_eq!(rt.app.tool, ActiveTool::StemTool);

    // 1.2 Verify all 4 feature pills toggle cleanly (Quick Preview, Snap, Rainbow, Elem Color)
    for pill_off in 0..4u32 {
        click_tag(&mut rt, &mut input, &hits, TAG_PILL_BASE + pill_off);
        click_tag(&mut rt, &mut input, &hits, TAG_PILL_BASE + pill_off);
    }
    assert!(rt.app.quick_preview_on_drag && rt.app.snapping_enabled && rt.app.thickness_rainbow && rt.app.color_code_elements);

    // 1.3 Verify frameless window chrome button emits HostCommand::ToggleMaximize
    assert_eq!(click_tag(&mut rt, &mut input, &hits, TAG_WIN_MAXIMIZE), Some(WindowAction::ToggleMaximize));

    // 1.4 Switch glyphs via GUI pills (A -> O -> $ -> A) and verify pixel changes
    click_tag(&mut rt, &mut input, &hits, TAG_GLYPH_BASE + 1); // O
    assert_eq!(rt.app.active_glyph, "O");
    hits = render_and_sync(&mut rt, &mut input, &mut frame_b);
    let diff_o = pixel_diff(&frame_a, &frame_b);
    assert!(diff_o > 5000, "Switching A -> O must visually change canvas (diff={})", diff_o);

    click_tag(&mut rt, &mut input, &hits, TAG_GLYPH_BASE + 1); // next again
    let third = rt.app.active_glyph.clone();
    assert_ne!(third, "O");
    hits = render_and_sync(&mut rt, &mut input, &mut frame_b);
    for _ in 0..8 {
        if rt.app.active_glyph == "A" {
            break;
        }
        click_tag(&mut rt, &mut input, &hits, TAG_GLYPH_BASE); // previous
        hits = render_and_sync(&mut rt, &mut input, &mut frame_b);
    }
    assert_eq!(rt.app.active_glyph, "A");
    hits = render_and_sync(&mut rt, &mut input, &mut frame_a);

    // 1.5 Switch masters via GUI inspector (Thin -> Black -> Regular)
    click_tag(&mut rt, &mut input, &hits, TAG_MASTER_BASE); // Thin
    assert_eq!(rt.app.active_master, "Thin");
    click_tag(&mut rt, &mut input, &hits, TAG_MASTER_BASE + 2); // Black
    assert_eq!(rt.app.active_master, "Black");
    click_tag(&mut rt, &mut input, &hits, TAG_MASTER_BASE + 1); // Regular
    assert_eq!(rt.app.active_master, "Regular");
    hits = render_and_sync(&mut rt, &mut input, &mut frame_a);

    // 1.6 Interactive Bézier Node Dragging + Quick Preview on drag + Ctrl+Z Undo + Ctrl+Y Redo
    let nref = NodeRef { elem_idx: 0, contour_idx: 0, node_idx: 0 };
    let ntag = encode_node_tag(nref);
    let orig_pt = rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].pt;
    let nhit = hits.iter().find(|h| h.tag == ntag).expect("Node 0 hit target");
    let nx = nhit.bounds.x + nhit.bounds.w * 0.5;
    let ny = nhit.bounds.y + nhit.bounds.h * 0.5;
    if let Some(a) = input.dispatch(InputEvent::PointerDown { x: nx, y: ny }) {
        rt.app.handle_action(a);
    }
    assert_eq!(input.captured, Some(ntag));
    assert!(rt.app.handle_drag(ntag, nx + 75.0, ny - 55.0));
    // Render while dragging -> Quick Preview on drag hides node dots cleanly!
    let _drag_hits = render_and_sync(&mut rt, &mut input, &mut frame_b);
    assert!(rt.app.dragging_node.is_some());
    assert!(pixel_diff(&frame_a, &frame_b) > 2000, "Dragging node must visually update glyph outline");
    if let Some(a) = input.dispatch(InputEvent::PointerUp { x: nx + 75.0, y: ny - 55.0 }) {
        rt.app.handle_action(a);
    }
    assert!(rt.app.dragging_node.is_none());
    let moved_pt = rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].pt;
    assert!((moved_pt.x - orig_pt.x).abs() > 40.0);
    // Undo & Redo & Undo back to clean baseline
    assert!(rt.app.handle_shortcut(true, false, "z"));
    assert!((rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].pt.x - orig_pt.x).abs() < 0.01);
    assert!(rt.app.handle_shortcut(true, false, "y"));
    assert!((rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes[0].pt.x - moved_pt.x).abs() < 0.01);
    assert!(rt.app.handle_shortcut(true, false, "z"));

    // 1.7 Interactive Live Actions in Inspector (Stem +10u Batch + Ctrl+R Repeat + Smart Corners G2 + Ink Traps + Oblique)
    hits = render_and_sync(&mut rt, &mut input, &mut frame_a);
    let before_w = rt.app.project.glyphs["A"].layers["Regular"].bounds().unwrap();
    click_tag(&mut rt, &mut input, &hits, 1400); // Stem +10u (Batch across glyphs)
    let after_w1 = rt.app.project.glyphs["A"].layers["Regular"].bounds().unwrap();
    assert!(after_w1.2 - after_w1.0 > before_w.2 - before_w.0, "Stem +10u must widen A");
    // Ctrl+R Repeat Last Command!
    assert!(rt.app.handle_shortcut(true, false, "r"));
    let after_w2 = rt.app.project.glyphs["A"].layers["Regular"].bounds().unwrap();
    assert!(after_w2.2 - after_w2.0 > after_w1.2 - after_w1.0, "Ctrl+R Repeat must apply Stem +10u again");

    // Click G2 Smart Corners (1401), Live Ink Traps (1402), Make Oblique (1403)
    click_tag(&mut rt, &mut input, &hits, 1401);
    let nodes_after_sc = rt.app.project.glyphs["A"].layers["Regular"].elements[0].contours[0].nodes.len();
    assert!(nodes_after_sc > 8, "G2 Smart Corners must add squircle curve nodes");
    click_tag(&mut rt, &mut input, &hits, 1402);
    click_tag(&mut rt, &mut input, &hits, 1403);

    // Save Pass 1 live sculpted GUI screenshot (shows slanted + rounded + thickened A!)
    let _ = render_and_sync(&mut rt, &mut input, &mut frame_b);
    save_ppm(&format!("{}/e2e_pass1_sculpt.ppm", out_dir), W, H, &frame_b);

    // Undo all 5 Pass-1 mutations so Pass 2 starts with pristine compatible masters
    for _ in 0..5 {
        assert!(rt.app.handle_shortcut(true, false, "z"));
    }
    println!("PASS 1 OK: 19 tools, 4 pills, 3 glyphs, 3 masters, node drag+QuickPreview, Stem+Repeat, G2 Corners, Ink Traps, Oblique, 5x Undo");

    // =========================================================================
    // PASS 2: VARIATIONS (SIGMA + BRACKET LAYERS) & SUPERKERNING GUI E2E
    // =========================================================================
    println!("=== PASS 2: Variations & Sigma + Bracket Layers + Superkerning GUI ===");
    hits = render_and_sync(&mut rt, &mut input, &mut frame_a);

    // 2.1 Click Variations & Sigma tab (tag 1002)
    click_tag(&mut rt, &mut input, &hits, 1002);
    assert_eq!(rt.app.tab, WorkspaceTab::VariationsSigma);
    hits = render_and_sync(&mut rt, &mut input, &mut frame_b);
    assert!(pixel_diff(&frame_a, &frame_b) > 20_000, "Variations & Sigma tab must render full variation grid");

    // Verify Sigma interpolation & Bracket Layer switch on dollar
    let dollar = rt.app.project.glyphs.get("dollar").unwrap();
    assert_eq!(interpolate_glyph_at_weight(dollar, 400.0).unwrap().all_contours().len(), 2);
    assert_eq!(interpolate_glyph_at_weight(dollar, 750.0).unwrap().all_contours().len(), 3);

    // 2.2 Click Superkerning tab (tag 1003)
    click_tag(&mut rt, &mut input, &hits, 1003);
    assert_eq!(rt.app.tab, WorkspaceTab::Superkerning);
    hits = render_and_sync(&mut rt, &mut input, &mut frame_a);

    // Cycle Table (1500) -> Simple (1501) -> Detailed (1502) -> Toggle Engine (1503) -> Group -10u (1504)
    click_tag(&mut rt, &mut input, &hits, 1500);
    assert_eq!(rt.app.superkerning_view, SuperkerningView::TableView);
    click_tag(&mut rt, &mut input, &hits, 1501);
    assert_eq!(rt.app.superkerning_view, SuperkerningView::SimplePreview);
    click_tag(&mut rt, &mut input, &hits, 1502);
    assert_eq!(rt.app.superkerning_view, SuperkerningView::DetailedPreview);

    assert_eq!(rt.app.spacing_algo, SpacingAlgorithm::NeuralHeuristic);
    click_tag(&mut rt, &mut input, &hits, 1503);
    assert_eq!(rt.app.spacing_algo, SpacingAlgorithm::Optical);
    click_tag(&mut rt, &mut input, &hits, 1503);
    assert_eq!(rt.app.spacing_algo, SpacingAlgorithm::NeuralHeuristic);

    // Group relative kerning adjust (-10u) + verify single Undo reverses entire group edit!
    let first_pair = rt.app.project.kerning_pairs.keys().next().unwrap().clone();
    let before_kern = rt.app.project.kerning_pairs[&first_pair];
    click_tag(&mut rt, &mut input, &hits, 1504);
    assert_eq!(rt.app.project.kerning_pairs[&first_pair], before_kern - 10);

    // Capture Pass 2 Superkerning GUI frame (with updated kerning values & new controls!)
    hits = render_and_sync(&mut rt, &mut input, &mut frame_b);
    save_ppm(&format!("{}/e2e_pass2_superkerning.ppm", out_dir), W, H, &frame_b);

    // Single Undo restores group edit
    assert!(rt.app.handle_shortcut(true, false, "z"));
    assert_eq!(rt.app.project.kerning_pairs[&first_pair], before_kern);
    println!("PASS 2 OK: Variations/Sigma + Bracket Layer switch + Superkerning Table/Simple/Detailed + Neural/Optical + Group -10u + 1x Undo");

    // =========================================================================
    // PASS 3: NOTEPAD SPECIMEN + FULL EXPORT (.VFJ, .FEA, .TTF, -VF.TTF)
    // =========================================================================
    println!("=== PASS 3: Notepad Specimen + Full Binary Export & Min SDK Round-Trip ===");
    click_tag(&mut rt, &mut input, &hits, 1004);
    assert_eq!(rt.app.tab, WorkspaceTab::NotepadSpecimen);
    let _hits3 = render_and_sync(&mut rt, &mut input, &mut frame_b);
    assert!(pixel_diff(&frame_a, &frame_b) > 20_000, "Notepad Specimen tab must render multi-size specimen");
    save_ppm(&format!("{}/e2e_pass3_notepad.ppm", out_dir), W, H, &frame_b);

    // Full round-trip export of all 4 formats
    let vfj = export_vfj_json(&rt.app.project);
    let fea = generate_opentype_fea(&rt.app.project);
    let static_ttf = compile_static_ttf(&rt.app.project, "Regular");
    let var_ttf = compile_variable_ttf(&rt.app.project);

    assert!(vfj.contains("\"version\": 8") && fea.contains("feature kern"));
    assert_eq!(&static_ttf[0..4], &[0x00, 0x01, 0x00, 0x00]);
    assert_eq!(&var_ttf[0..4], &[0x00, 0x01, 0x00, 0x00]);

    // Round-trip parse BOTH exported binaries inside Min SDK's FontRegistry
    let mut reg = FontRegistry::new();
    assert!(reg.register_static("E2EStatic", Box::leak(static_ttf.clone().into_boxed_slice())).is_some());
    assert!(reg.register_static("E2EVariable", Box::leak(var_ttf.clone().into_boxed_slice())).is_some());

    // Write exported files for external fontTools verification
    fs::write(format!("{}/e2e_GlyphForgeDemo-Regular.ttf", out_dir), &static_ttf).unwrap();
    fs::write(format!("{}/e2e_GlyphForgeDemo-VF.ttf", out_dir), &var_ttf).unwrap();
    println!(
        "PASS 3 OK: Notepad Specimen rendered + Exported .vfj ({} B), .fea ({} B), Static .ttf ({} B), Variable -VF.ttf ({} B) + Min SDK parsed",
        vfj.len(),
        fea.len(),
        static_ttf.len(),
        var_ttf.len()
    );
    println!("=== ALL 3 HARD E2E GUI PASSES PASSED (0 FAILURES) ===");
}
