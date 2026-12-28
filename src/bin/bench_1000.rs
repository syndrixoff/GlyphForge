//! **GlyphForge 1,000-Glyph Variable Font + Code Mode Benchmark** (`glyphforge-bench`).
//!
//! 1. Generates a compatible 1,000-glyph, 3-master (`Thin 100`, `Regular 400`, `Black 900`)
//!    native FontLab 9 `.vfj` file (`Bench1000.vfj`) using **Code Mode**.
//! 2. Times GlyphForge's in-process **Code Mode** 1,000-glyph batch pipeline (`stem_delta`,
//!    `auto_space`, `audit`) — zero MCP round-trips, atomic undo.
//! 3. Times GlyphForge's pure-Rust binary Variable Font (`.ttf`) compilation on all 1,000 glyphs
//!    (`Bench1000-GlyphForge-VF.ttf`).

use std::fs;
use std::time::Instant;

use glyphforge::codemode::execute_script;
use glyphforge::model::FontProject;
use glyphforge::opentype::{benchmark_1000_project, export_vfj_json};
use glyphforge::ttf_compiler::compile_variable_ttf;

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

/// `--editor <font>`: how long the app needs for each page and for one edit, in milliseconds.
fn editor(path: &str) {
    use glyphforge::studio_ui::{GlyphForgeApp, WorkspaceTab};
    let mut app = GlyphForgeApp::new();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    if let Err(e) = app.open_project_path(path) {
        println!("{}", e);
        return;
    }
    println!("{} glyphs\nopen: {:.0}", app.project.glyphs.len(), ms(t));
    if app.project.glyphs.contains_key("a") {
        app.active_glyph = "a".into();
    }
    let median = |f: &mut dyn FnMut()| {
        let mut all: Vec<f64> = (0..7).map(|_| { let t = Instant::now(); f(); ms(t) }).collect();
        all.sort_by(f64::total_cmp);
        all[3]
    };
    let mut scene = min_engine::scene::Scene::new();
    for tab in [WorkspaceTab::FontMap, WorkspaceTab::GlyphStudio, WorkspaceTab::Superkerning, WorkspaceTab::Features, WorkspaceTab::VariationsSigma, WorkspaceTab::NotepadSpecimen] {
        app.tab = tab;
        println!("page {:?}: {:.2}", tab, median(&mut || app.build_scene(&mut scene, 1440.0, 900.0)));
    }
    let glyph = app.active_glyph.clone();
    println!("remember one edit for undo: {:.2}", median(&mut || {
        app.project.push_undo();
        if let Some(l) = app.project.glyphs.get_mut(&glyph).and_then(|g| g.layers.values_mut().next()) {
            l.advance_width += 1.0;
        }
    }));
    println!("undo: {:.2}", median(&mut || assert!(app.project.undo())));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--editor") {
        return editor(args.get(i + 1).map_or("", |s| s));
    }
    let out_dir_owned = output_dir();
    let out_dir = out_dir_owned.as_str();
    fs::create_dir_all(out_dir).unwrap_or_else(|e| panic!("cannot create output directory {}: {}", out_dir, e));
    let vfj_path = format!("{}/Bench1000.vfj", out_dir);
    let vf_path = format!("{}/Bench1000-GlyphForge-VF.ttf", out_dir);

    // 1. Seed 1,000-glyph 3-master variable font project
    let t_seed = Instant::now();
    let mut project = benchmark_1000_project(1000);
    let seed_ms = t_seed.elapsed().as_secs_f64() * 1000.0;

    // 2. Serialize native FontLab 9 .vfj (1,000 glyphs x 3 masters)
    let t_vfj = Instant::now();
    let vfj_text = export_vfj_json(&project);
    fs::write(&vfj_path, &vfj_text).expect("write Bench1000.vfj");
    let vfj_ms = t_vfj.elapsed().as_secs_f64() * 1000.0;

    // 3. Compile 1,000-glyph 3-master Variable Font (.ttf) in pure Rust
    let t_vf = Instant::now();
    let vf_bytes = compile_variable_ttf(&project);
    fs::write(&vf_path, &vf_bytes).expect("write Bench1000-GlyphForge-VF.ttf");
    let vf_ms = t_vf.elapsed().as_secs_f64() * 1000.0;

    // 4. Execute a 1,000-glyph Code Mode batch pipeline (3,001 ops in 1 atomic transaction)
    let script = r#"
for_each_glyph {
  stem_delta(4)
  auto_space(95)
}
audit()
"#;
    let mut cm_project: FontProject = project.clone();
    let report = execute_script(&mut cm_project, script);

    // Re-compile VF after Code Mode edits
    let t_vf2 = Instant::now();
    let vf_bytes2 = compile_variable_ttf(&cm_project);
    let vf2_ms = t_vf2.elapsed().as_secs_f64() * 1000.0;

    println!("{{");
    println!("  \"glyphs\": {},", project.glyphs.len());
    println!("  \"masters\": 3,");
    println!("  \"seed_ms\": {:.3},", seed_ms);
    println!("  \"vfj_export_ms\": {:.3},", vfj_ms);
    println!("  \"vfj_bytes\": {},", vfj_text.len());
    println!("  \"vf_compile_ms\": {:.3},", vf_ms);
    println!("  \"vf_bytes\": {},", vf_bytes.len());
    println!("  \"codemode_batch_ms\": {:.3},", report.elapsed_us / 1000.0);
    println!("  \"codemode_ops\": {},", report.ops_executed);
    println!("  \"codemode_mcp_roundtrips_saved\": {},", report.mcp_roundtrips_saved);
    println!("  \"vf_recompile_ms\": {:.3},", vf2_ms);
    println!("  \"vf_recompile_bytes\": {},", vf_bytes2.len());
    println!("  \"vfj_path\": \"{}\",", vfj_path);
    println!("  \"vf_path\": \"{}\"", vf_path);
    println!("}}");

    // Touch project to avoid unused_mut warning
    project.family_name.shrink_to_fit();
}
