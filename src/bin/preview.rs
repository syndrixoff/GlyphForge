//! Headless **GlyphForge** Studio Preview & Exporter (`glyphforge-preview`).
//!
//! Renders high-resolution Min SDK UI frames of all 4 GlyphForge workspaces
//! (Glyph Studio, Variations & Sigma, Superkerning, Notepad Specimen) and writes
//! a valid FontLab 9 `.vfj` JSON + OpenType `.fea` export.

use std::fs::{self, File};
use std::io::{BufWriter, Write};

use glyphforge::opentype::{export_vfj_json, generate_opentype_fea};
use glyphforge::font_map::FontMapFilter;
use glyphforge::importers::import_vfj_json;
use glyphforge::studio_ui::{file_guard::Ask, ActiveTool, WorkspaceTab};
use glyphforge::theme::ThemeMode;
use glyphforge::ttf_compiler::{compile_static_ttf, compile_variable_ttf};
use glyphforge::GlyphForgeRuntime;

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

/// FontLab `.vfj` input for `--gap3`: `--vfj <path>`, else `GLYPHFORGE_VFJ`.
fn vfj_input() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == "--vfj")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| std::env::var("GLYPHFORGE_VFJ").ok().filter(|v| !v.is_empty()))
}

fn main() {
    let out_dir_owned = output_dir();
    let out_dir = out_dir_owned.as_str();
    fs::create_dir_all(out_dir).unwrap_or_else(|e| panic!("cannot create output directory {}: {}", out_dir, e));
    println!("Output directory: {}", out_dir);

    let w = 1440usize;
    let h = 900usize;
    let mut buf = vec![0u32; w * h];
    let mut rt = GlyphForgeRuntime::new();
    rt.set_scale_factor(1.0);
    // Draw text the built-in fonts lack with installed ones, as the window does. Making a host
    // installs them for the process; it opens nothing.
    #[cfg(feature = "desktop")]
    drop(min_host::HostApp::new(glyphforge::desktop::GlyphForgeDesktop::new()));

    if std::env::args().any(|a| a == "--gap3") {
        // The FontLab source is optional: without it this section is skipped cleanly.
        let Some(vfj_path) = vfj_input() else {
            println!("Skipped --gap3: no .vfj given (pass `--vfj <file.vfj>` or set GLYPHFORGE_VFJ)");
            return;
        };
        let vfj_src = match fs::read_to_string(&vfj_path) {
            Ok(src) => src,
            Err(e) => {
                println!("Skipped --gap3: cannot read {}: {}", vfj_path, e);
                return;
            }
        };
        let proj = match import_vfj_json(&vfj_src) {
            Ok(p) => p,
            Err(e) => {
                println!("Skipped --gap3: cannot import {}: {}", vfj_path, e);
                return;
            }
        };
        let glyph_count = proj.glyphs.len();
        rt.app.active_master = proj.default_master_name();
        rt.app.project = proj;
        rt.app.active_glyph = "A".into();

        // Frame 1: Dark Mode Font Map filtered to Tamil (976 glyphs loaded!)
        rt.app.theme_mode = ThemeMode::Dark;
        rt.app.tab = WorkspaceTab::FontMap;
        rt.app.font_map_filter = FontMapFilter::Tamil;
        rt.app.font_map_page = 0;
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/glyphforge_gap3_fontmap_dark.ppm", out_dir), w, h, &buf);
        println!(
            "Rendered Gap #3 Font Map ({} glyphs, Tamil filter) in {:.2} ms",
            glyph_count,
            rt.app.last_render_us as f32 / 1000.0
        );

        // Frame 2: Light Mode Glyph Studio with live Inline Kerning (A + V) + Knife/Brush demo
        rt.app.theme_mode = ThemeMode::Light;
        rt.app.tab = WorkspaceTab::GlyphStudio;
        rt.app.active_glyph = "A".into();
        rt.app.tool = ActiveTool::Kerning;
        rt.app.kern_pair_right = "V".into();
        rt.app.project.kerning_pairs.insert(("A".into(), "V".into()), -100);
        rt.app.zoom = 0.82;
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/glyphforge_gap3_tools_light.ppm", out_dir), w, h, &buf);
        println!(
            "Rendered Gap #3 Inline Kerning Studio (Light Mode) in {:.2} ms",
            rt.app.last_render_us as f32 / 1000.0
        );
        return;
    }

    // Optional real font for the pages below: `GLYPHFORGE_PREVIEW_FONT=<any font or project>`.
    if let Some(path) = std::env::var("GLYPHFORGE_PREVIEW_FONT").ok().filter(|v| !v.is_empty()) {
        match glyphforge::formats_io::open_any(std::path::Path::new(&path)) {
            Ok(p) => {
                rt.app.active_master = p.default_master_name();
                rt.app.active_glyph = if p.glyphs.contains_key("a") {
                    "a".to_string()
                } else if let Some((n, _)) = p.glyphs.iter().find(|(_, g)| g.unicode == Some(0x61)) {
                    n.clone()
                } else if let Some((n, _)) = p.glyphs.iter().find(|(_, g)| g.unicode == Some(0x41)) {
                    n.clone()
                } else {
                    p.glyphs.keys().find(|n| n.as_str() != ".notdef").or_else(|| p.glyphs.keys().next()).cloned().unwrap_or_default()
                };
                rt.app.project = p;
            }
            Err(e) => println!("GLYPHFORGE_PREVIEW_FONT: {}", e),
        }
    }

    let tabs = [
        ("glyphforge_5_features.ppm", WorkspaceTab::Features),
        ("glyphforge_6_actions.ppm", WorkspaceTab::Actions),
        ("glyphforge_7_fontmap.ppm", WorkspaceTab::FontMap),
        ("glyphforge_8_codemode.ppm", WorkspaceTab::CodeMode),
        ("glyphforge_20_recent.ppm", WorkspaceTab::GlyphStudio),
        ("glyphforge_21_proposal.ppm", WorkspaceTab::GlyphStudio),
        ("glyphforge_22_metaballs.ppm", WorkspaceTab::GlyphStudio),
        ("glyphforge_1_studio.ppm", WorkspaceTab::GlyphStudio),
        ("glyphforge_2_variations_sigma.ppm", WorkspaceTab::VariationsSigma),
        ("glyphforge_3_superkerning.ppm", WorkspaceTab::Superkerning),
        ("glyphforge_4_notepad.ppm", WorkspaceTab::NotepadSpecimen),
    ];

    for (name, tab) in tabs {
        rt.app.tab = tab;
        // A search for the Font Map: `GLYPHFORGE_PREVIEW_SEARCH='script:arabic width:>600'`.
        if tab == WorkspaceTab::FontMap {
            rt.app.font_map_query = std::env::var("GLYPHFORGE_PREVIEW_SEARCH").unwrap_or_default();
        }
        // Some glyphs opened one after another show as tabs.
        if name == "glyphforge_20_recent.ppm" {
            let start = rt.app.active_glyph.clone();
            for g in rt.app.project.glyphs.keys().take(3).cloned().chain([start]).collect::<Vec<_>>() {
                rt.app.show_glyph(g);
                rt.render_into(&mut buf, w, h);
            }
        }
        // A proposed change waits over the glyph.
        let proposed = name == "glyphforge_21_proposal.ppm";
        if proposed {
            if let Some(g) = rt.app.project.glyphs.get_mut(&rt.app.active_glyph) {
                let mut layers = g.layers.clone();
                for n in layers.values_mut().flat_map(|l| &mut l.elements).flat_map(|e| &mut e.contours).flat_map(|c| &mut c.nodes) {
                    n.pt.x = n.pt.x * 1.12 + n.pt.y * 0.08;
                }
                g.proposal = Some(Box::new(glyphforge::model::Proposal { note: "wider, leaning a little".into(), layers, from: g.layers.clone() }));
            }
        }
        // A glyph drawn with balls.
        let balls = name == "glyphforge_22_metaballs.ppm";
        let kept = balls.then(|| rt.app.project.glyphs.get(&rt.app.active_glyph).map(|g| g.layers.clone())).flatten();
        let tool = rt.app.tool;
        if balls {
            rt.app.tool = glyphforge::studio_ui::ActiveTool::Contour;
            if let Some(g) = rt.app.project.glyphs.get_mut(&rt.app.active_glyph) {
                g.layers.values_mut().for_each(|l| l.elements.clear());
            }
            let names = [rt.app.active_glyph.clone()];
            for b in ["350 350 260", "760 420 190", "620 900 230", "350 350 100 -1", "1010 1000 110"] {
                let _ = glyphforge::actions::run(&mut rt.app.project, "metaball", b, &names);
            }
        }
        rt.render_into(&mut buf, w, h);
        rt.app.tool = tool;
        if let (Some(layers), Some(g)) = (kept, rt.app.project.glyphs.get_mut(&rt.app.active_glyph)) {
            g.layers = layers;
        }
        if proposed {
            rt.app.project.glyphs.values_mut().for_each(|g| g.proposal = None);
        }
        let full = format!("{}/{}", out_dir, name);
        save_ppm(&full, w, h, &buf);
        println!(
            "Rendered {} ({}x{}) in {:.2} ms",
            name,
            w,
            h,
            rt.app.last_render_us as f32 / 1000.0
        );
    }


    // Feature steps of `GLYPHFORGE_PREVIEW_TEXT`: step `GLYPHFORGE_PREVIEW_STEP`
    let text = std::env::var("GLYPHFORGE_PREVIEW_TEXT").unwrap_or_else(|_| "AVATAR office".into());
    rt.app.follow_text(&text, "");
    rt.render_into(&mut buf, w, h);
    let at = std::env::var("GLYPHFORGE_PREVIEW_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    rt.app.show_step(at);
    rt.render_into(&mut buf, w, h);
    save_ppm(&format!("{}/glyphforge_23_steps.ppm", out_dir), w, h, &buf);
    println!("Rendered glyphforge_23_steps.ppm");
    rt.app.steps.on = false;

    // The Hints and Colour tools, with something to show
    let (tool, project) = (rt.app.tool, rt.app.project.clone());
    rt.app.tab = WorkspaceTab::GlyphStudio;
    let glyph = [rt.app.active_glyph.clone()];
    for (name, tool, id, text) in [
        ("glyphforge_16_sketch.ppm", ActiveTool::Sketch, "sketch_line", "120 200,100 180,300 260,600 420,760 640,800 860,720 960,500 940,260 800,60 560,0 340,40 220,90"),
        ("glyphforge_9_hints_auto.ppm", ActiveTool::Hints, "clear_hints", ""),
        ("glyphforge_10_hints.ppm", ActiveTool::Hints, "autohint", ""),
        ("glyphforge_11_colour_empty.ppm", ActiveTool::Colour, "color_clear", ""),
        ("glyphforge_12_colour.ppm", ActiveTool::Colour, "color_split", ""),
        ("glyphforge_15_gradient.ppm", ActiveTool::Colour, "color_gradient", "0 linear 0 2"),
    ] {
        rt.app.tool = tool;
        let mut done = glyphforge::actions::run(&mut rt.app.project, id, text, &glyph);
        // Colours need a glyph with several shapes.
        for g in ["percent", "colon", "dollar"] {
            if done.is_err() && rt.app.project.glyphs.contains_key(g) {
                rt.app.active_glyph = g.into();
                done = glyphforge::actions::run(&mut rt.app.project, id, text, &[g.into()]);
            }
        }
        if name.contains("_12") || name.contains("_15") {
            rt.app.colors.layer = Some(0);
        }
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
        println!("Rendered {} ({:?})", name, done);
    }
    (rt.app.tool, rt.app.project) = (tool, project.clone());
    rt.app.active_glyph = glyph[0].clone();

    // Tunni lines and audit marks: `GLYPHFORGE_PREVIEW_SVG` is drawn instead of an uneven arch
    let own = std::env::var("GLYPHFORGE_PREVIEW_SVG").ok().and_then(|p| fs::read(p).ok());
    let arch = b"<svg><path d='M0 100C0 60 10 0 50 0s51 40 51 100H71C71 60 70 30 50 31S30 60 30 100H15z'/></svg>".to_vec();
    if let Some(g) = rt.app.project.glyphs.get_mut(&glyph[0]) {
        g.layers.values_mut().for_each(|l| l.elements.clear());
    }
    let drawn = glyphforge::svg_import::import_into(&mut rt.app.project, &glyph[0], None, &own.unwrap_or(arch), glyphforge::svg_import::Fit::Ink(1400.0), 0.0);
    rt.app.tool = ActiveTool::Contour;
    rt.app.thickness_rainbow = false;
    for (name, tag) in [("glyphforge_23_tunni.ppm", 2361), ("glyphforge_24_audit.ppm", 2362)] {
        rt.app.handle_action(min_engine::input::InputAction::Click { tag: min_engine::scene::WidgetTag(tag) });
        rt.app.selected_nodes = if tag == 2361 { [3, 6].map(|node_idx| glyphforge::studio_ui::NodeRef { elem_idx: 0, contour_idx: 0, node_idx }).to_vec() } else { Vec::new() };
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
        println!("Rendered {} ({:?})", name, drawn);
        rt.app.handle_action(min_engine::input::InputAction::Click { tag: min_engine::scene::WidgetTag(tag) });
    }
    rt.app.thickness_rainbow = true;
    rt.app.project = project.clone();

    rt.app.tool = ActiveTool::Instructions;
    rt.app.tab = WorkspaceTab::GlyphStudio;
    rt.render_into(&mut buf, w, h);
    save_ppm(&format!("{}/glyphforge_19_instructions.ppm", out_dir), w, h, &buf);
    // Hint commands as arrows; `GLYPHFORGE_PREVIEW_HINTS` adds some to the automatic ones
    let more = std::env::var("GLYPHFORGE_PREVIEW_HINTS").unwrap_or_default();
    for (id, text) in [("tt_hints_auto", "both"), ("tt_hint", more.as_str())] {
        println!("{:?}", glyphforge::actions::run(&mut rt.app.project, id, text, &glyph));
    }
    rt.app.instruct.ppem = 14;
    for (name, tag) in [("glyphforge_26_hint_commands.ppm", 1120), ("glyphforge_27_hint_picked.ppm", 1142), ("glyphforge_28_hint_placing.ppm", 1123)] {
        rt.app.handle_action(min_engine::input::InputAction::Click { tag: min_engine::scene::WidgetTag(tag) });
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
    }
    rt.app.instruct = Default::default();
    rt.app.command = Default::default();
    rt.app.project = project.clone();
    rt.app.tool = tool;

    // The export card with profiles, while one of them runs
    for text in ["Web = formats:woff2 instances:all folder:web page:yes", "Desktop = formats:otf,ttf"] {
        let _ = glyphforge::actions::run(&mut rt.app.project, "save_profile", text, &[]);
    }
    let folder = std::mem::replace(&mut rt.app.export_dir, format!("{}/exports", out_dir));
    rt.app.handle_action(min_engine::input::InputAction::Click { tag: min_engine::scene::WidgetTag(glyphforge::studio_ui::export_ui::TAG_PROFILE_RUN) });
    for name in ["glyphforge_29_exporting.ppm", "glyphforge_30_exported.ppm"] {
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
        rt.app.finish_exports();
    }
    println!("{}", rt.app.status_hint);
    rt.app.export_dir = folder;

    // The palette with its keys, and while a command waits for one: `GLYPHFORGE_PREVIEW_PALETTE` is typed in it
    rt.app.handle_shortcut(true, false, "p");
    rt.app.insert_text(&std::env::var("GLYPHFORGE_PREVIEW_PALETTE").unwrap_or("merge".into()));
    for (name, key) in [("glyphforge_26_palette.ppm", ""), ("glyphforge_27_set_key.ppm", "F2"), ("glyphforge_28_taken_key.ppm", "Ctrl+H")] {
        if let Ok(k) = glyphforge::keymap::Chord::parse(key) {
            rt.app.key_down(k);
        }
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
    }
    rt.app.handle_nav_key("escape");
    rt.app.keys.waiting = None;

    // The other masters behind the glyph
    rt.app.shell.all_masters = true;
    rt.render_into(&mut buf, w, h);
    save_ppm(&format!("{}/glyphforge_23_all_masters.ppm", out_dir), w, h, &buf);
    rt.app.shell.all_masters = false;

    // Glyph axes and smart components, when the font has them
    let smart = |rt: &GlyphForgeRuntime, own: bool| {
        let p = &rt.app.project;
        p.glyphs.values().filter(|g| if own { !g.smart.axes.is_empty() } else { g.layers.values().any(|l| glyphforge::smart::uses(p, l)) }).max_by_key(|g| g.unicode).map(|g| g.name.clone())
    };
    let before = rt.app.active_glyph.clone();
    for (name, own) in [("glyphforge_26_glyph_axes.ppm", true), ("glyphforge_27_smart_components.ppm", false)] {
        let Some(g) = smart(&rt, own) else { continue };
        rt.app.active_glyph = g;
        rt.render_into(&mut buf, w, h);
        if own {
            let mid = rt.app.project.glyphs[&rt.app.active_glyph].smart.axes.iter().map(|a| (a.name.clone(), a.min + (a.max - a.min) * 0.4)).collect();
            rt.app.smart.place = mid;
        }
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
    }
    rt.app.active_glyph = before;

    // Suggestions while a point is dragged: near a stem width and the top of another contour
    {
        use min_engine::input::InputAction::Press;
        let kept = rt.app.project.clone();
        let name = rt.app.active_glyph.clone();
        if let Some(g) = rt.app.project.glyphs.get_mut(&name) {
            for l in g.layers.values_mut() {
                let bars = [(80.0, 170.0, 700.0), (420.0, 560.0, 705.0)].map(|(a, b, t)| glyphforge::model::Contour::rect(a, 0.0, b, t));
                l.elements = vec![glyphforge::model::Element::outline("o", bars.to_vec())];
            }
        }
        rt.app.tool = ActiveTool::Contour;
        rt.render_into(&mut buf, w, h);
        let r = glyphforge::studio_ui::NodeRef { elem_idx: 0, contour_idx: 1, node_idx: 2 };
        let tag = glyphforge::studio_ui::encode_node_tag(r);
        rt.app.handle_action(Press { tag });
        let (x, y) = rt.app.canvas_point(512.0, 697.0);
        rt.app.handle_drag(tag, x, y);
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/glyphforge_28_suggestions.ppm", out_dir), w, h, &buf);
        rt.app.handle_action(min_engine::input::InputAction::Click { tag });
        rt.app.project = kept;
        rt.app.project.info.grid = glyphforge::grid::parse("100 5");
        rt.app.show_grid = true;
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/glyphforge_29_grid.ppm", out_dir), w, h, &buf);
        rt.app.show_grid = false;
        rt.app.project.info.grid = None;
        rt.app.tool = tool;
    }

    // The question before unsaved work is dropped, and a new font
    let kept = (rt.app.project.clone(), rt.app.active_glyph.clone(), rt.app.active_master.clone(), rt.app.tab, rt.app.status_hint.clone());
    rt.app.project.family_name.push_str(" 2");
    rt.app.leave_for(Ask::New);
    rt.render_into(&mut buf, w, h);
    save_ppm(&format!("{}/glyphforge_24_unsaved.ppm", out_dir), w, h, &buf);
    rt.app.answer(1);
    rt.render_into(&mut buf, w, h);
    save_ppm(&format!("{}/glyphforge_25_new_font.ppm", out_dir), w, h, &buf);
    (rt.app.project, rt.app.active_glyph, rt.app.active_master, rt.app.tab, rt.app.status_hint) = kept;

    // Compare mode: `GLYPHFORGE_COMPARE_PATH` names fonts to lay over the open one, separated by `:`
    for path in std::env::var("GLYPHFORGE_COMPARE_PATH").unwrap_or_default().split(':').filter(|p| !p.is_empty()) {
        match rt.app.add_reference(path) {
            Ok(()) => {
                rt.render_into(&mut buf, w, h);
                save_ppm(&format!("{}/glyphforge_17_compare.ppm", out_dir), w, h, &buf);
                println!("Rendered glyphforge_17_compare.ppm with {}", path);
                rt.app.tab = WorkspaceTab::FontMap;
                rt.render_into(&mut buf, w, h);
                save_ppm(&format!("{}/glyphforge_18_beside.ppm", out_dir), w, h, &buf);
                rt.app.tab = WorkspaceTab::GlyphStudio;
            }
            Err(e) => println!("{}: {}", path, e),
        }
    }
    rt.app.compare = Default::default();

    // A master that holds only a few glyphs, before and after the glyph is drawn in it
    let home = rt.app.active_master.clone();
    let place = rt.app.project.axes.first().map(|a| format!("Between {}={}", a.tag, ((a.default + a.max) * 0.5).round()));
    for (name, id, text) in [
        ("glyphforge_13_master_gap.ppm", "add_partial_master", place.unwrap_or_default()),
        ("glyphforge_14_master_drawn.ppm", "add_layer", format!("{} Between", glyph[0])),
    ] {
        let done = glyphforge::actions::run(&mut rt.app.project, id, &text, &glyph);
        if done.is_ok() {
            rt.app.active_master = "Between".into();
        }
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
        println!("Rendered {} ({:?})", name, done);
    }
    (rt.app.active_master, rt.app.project) = (home, project);

    // Render Light Mode Studio + Variations frames for dual-theme showcase
    rt.app.theme_mode = ThemeMode::Light;
    for (name, tab) in [
        ("glyphforge_light_studio.ppm", WorkspaceTab::GlyphStudio),
        ("glyphforge_light_notepad.ppm", WorkspaceTab::NotepadSpecimen),
    ] {
        rt.app.tab = tab;
        rt.render_into(&mut buf, w, h);
        save_ppm(&format!("{}/{}", out_dir, name), w, h, &buf);
        println!("Rendered {} ({}x{}) in {:.2} ms", name, w, h, rt.app.last_render_us as f32 / 1000.0);
    }
    rt.app.theme_mode = ThemeMode::Dark;

    let vfj_path = format!("{}/GlyphForgeDemo.vfj", out_dir);
    let fea_path = format!("{}/GlyphForgeDemo.fea", out_dir);
    fs::write(&vfj_path, export_vfj_json(&rt.app.project)).expect("write vfj");
    fs::write(&fea_path, generate_opentype_fea(&rt.app.project)).expect("write fea");
    let static_ttf_path = format!("{}/GlyphForgeDemo-Regular.ttf", out_dir);
    let var_ttf_path = format!("{}/GlyphForgeDemo-VF.ttf", out_dir);
    let static_bytes = compile_static_ttf(&rt.app.project, "Regular");
    let var_bytes = compile_variable_ttf(&rt.app.project);
    fs::write(&static_ttf_path, &static_bytes).expect("write static ttf");
    fs::write(&var_ttf_path, &var_bytes).expect("write var ttf");
    println!(
        "Exported .vfj, .fea, GlyphForgeDemo-Regular.ttf ({} B), and GlyphForgeDemo-VF.ttf ({} B)",
        static_bytes.len(),
        var_bytes.len()
    );
}
