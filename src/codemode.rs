//! **GlyphForge Code Mode** — Cloudflare Code Mode–inspired alternative to verbose MCP tool calling.
//!
//! Instead of loading dozens of JSON-RPC MCP tool schemas into an LLM's context window and paying
//! one round-trip per glyph or edit, Code Mode exposes a single compact TypeScript SDK declaration
//! (`glyphforge.d.ts`) and executes an entire multi-step script in-process inside one atomic,
//! undo-safe transaction—returning structured JSON results and microsecond timings.

use std::fmt::Write as _;
use std::fs;
use std::time::Instant;

use crate::geometry::{
    apply_ink_traps, apply_oblique, apply_smart_corners, apply_stem_delta, audit_glyph_problems,
    detect_stems,
};
use crate::importers::{import_ttf_bytes, import_vfj_json};
use crate::kerning::{auto_space_layer, suggest_kerning_pair, SpacingAlgorithm};
use crate::model::{FontProject, GlyphLayer};
use crate::opentype::{benchmark_1000_project, export_vfj_json, generate_opentype_fea};
use crate::ttf_compiler::{compile_static_ttf, try_compile_variable_otf, try_compile_variable_ttf, try_compile_variable_ttf_unhinted};
use crate::variations::interpolate_glyph_at_weight;

/// Structured report returned by a single Code Mode execution.
#[derive(Clone, Debug)]
pub struct CodeModeReport {
    pub ok: bool,
    pub ops_executed: usize,
    pub glyphs_touched: usize,
    pub elapsed_us: f64,
    pub rolled_back: bool,
    pub mcp_roundtrips_saved: usize,
    pub logs: Vec<String>,
    pub exports: Vec<(String, usize)>,
    pub error: Option<String>,
}

impl CodeModeReport {
    /// Serialize the report as clean, compact JSON for agents or UI inspection.
    pub fn to_json(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "{{");
        let _ = writeln!(s, "  \"ok\": {},", self.ok);
        let _ = writeln!(s, "  \"ops_executed\": {},", self.ops_executed);
        let _ = writeln!(s, "  \"glyphs_touched\": {},", self.glyphs_touched);
        let _ = writeln!(s, "  \"elapsed_us\": {:.2},", self.elapsed_us);
        let _ = writeln!(s, "  \"rolled_back\": {},", self.rolled_back);
        let _ = writeln!(s, "  \"mcp_roundtrips_saved\": {},", self.mcp_roundtrips_saved);
        if let Some(ref err) = self.error {
            let _ = writeln!(s, "  \"error\": \"{}\",", escape_json(err));
        }
        let _ = write!(s, "  \"exports\": [");
        for (i, (path, bytes)) in self.exports.iter().enumerate() {
            if i > 0 {
                let _ = write!(s, ", ");
            }
            let _ = write!(
                s,
                "{{\"path\": \"{}\", \"bytes\": {}}}",
                escape_json(path),
                bytes
            );
        }
        let _ = writeln!(s, "],");
        let _ = write!(s, "  \"logs\": [");
        for (i, line) in self.logs.iter().enumerate() {
            if i > 0 {
                let _ = write!(s, ", ");
            }
            let _ = write!(s, "\"{}\"", escape_json(line));
        }
        let _ = writeln!(s, "]");
        let _ = write!(s, "}}");
        s
    }
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}

/// Compact TypeScript-style SDK declaration exposed to AI agents (replaces 45+ MCP tool schemas).
pub fn typescript_sdk_declaration() -> &'static str {
    r#"// GlyphForge Code Mode: one command per line, or several with `;` between. A failing command undoes the whole script.
declare namespace gf {
  function open_project(path: string): void;   // native lossless .gforge
  function save_project(path: string): number; // native lossless .gforge
  function open_vfj(path: string): void;
  function open_ttf(path: string): void;
  function open(path: string): void;           // any supported font or project
  function save_as(path: string): number;      // .glyphs .glyphspackage .ufo .designspace .pfb .pfa
  function find_glyphs(search: string): void;   // e.g. 'script:arabic tag:"needs review" not width:>600 or issue:any'; also name:*.sc colour:red width:400..600 filter:name; saved with action("save_filter")
  function action_found(search: string, id: string, values?: string): void; // an action on every glyph the search finds
  function list_profiles(): void;              // named sets of exports, and the files each writes; made with action("save_profile", ...)
  function export_profile(name: string, folder?: string): number; // all files of a profile, or none when one fails; its own folder is made inside `folder`
  function list_filters(): void;               // saved filters, how many glyphs each finds, and the tags in use
  function font_info(): void;                  // names, metrics, masters, zones, palettes
  function list_glyphs(contains?: string): void;
  function glyph_info(glyph?: string): void;   // width, bounds, components, anchors, hints, colour layers
  function get_outline(glyph: string, master?: string): void;       // absolute path, y up
  function set_outline(glyph: string, master: string, path: string): void; // "M x y L x y Q .. C .. Z"
  // Designing against a reference: read its build, draw your own, check it reads right.
  function skeleton(glyph: string, from?: string): void; // pieces, counters, ends, joins and middle lines of a glyph; from = a font file or a picture (png), else the open font
  function draw(glyph: string, strokes: string, widths: string, caps?: "round" | "", master?: string): void; // strokes = "M x y L x y; M ... C ..." middle lines; widths = "90" or "Thin=30 Regular=90 Black=180"; every master, or only `master` with its own lines
  function anatomy(reference: string, letters: string): void; // how letters of another font look, in words and ratios only: proportions, stroke thickness and contrast, parts, ends, counters. No lines to trace
  function start_proposal(): void;              // glyph changes from here on are only offered
  function propose(note: string): void;         // end it: the glyphs stay as they were, with the change to accept or discard
  function proposals(): void;                   // what is waiting; accept with action("accept_proposal")
  function next_proposal(): void;               // select the next glyph with a waiting proposal, by name and around the end; an error when none waits
  function previous_proposal(): void;           // the one before
  function check(): void;                        // release checks of the whole font: fail: and warn: lines
  function collisions(text?: string, options?: string): void; // marks and dots that run into other ink in shaped text, also inside composed glyphs: overlap in units and where; no text = samples of the font's scripts; "every" = each letter with each mark of its script and all composed glyphs, "gap=20" = also what is nearer than that, and shaping options as for proof
  function joins(room?: number, options?: string): void; // Arabic and other right-to-left joining letters whose strokes do not meet in height or thickness, worst first; room = units they may differ (default 0.4% of the em)
  function history(source: string, glyph?: string, master?: string): void; // commits that changed one glyph in the git history of a UFO, designspace, .glyphspackage, .glyphs or .gforge source
  function history_show(source: string, commit: string, glyph?: string, master?: string, png?: string): void; // that older drawing as text, beside the present one; png = a picture of both
  function history_restore(source: string, commit: string, glyph?: string, master?: string): void; // put the older drawing back in the open font (save to keep it)
  function encoding(name: string, missing?: "missing"): void; // the slots of an encoding: latin1, win1252, macroman, adobe, or a file (FontLab .enc, a Unicode mapping, a PostScript vector, or a name per line)
  function add_encoding(name: string, slot?: string): void;    // create the missing glyphs of an encoding, empty; slot = only the one with this code or glyph name
  function compat(glyph?: string): void;        // why masters do not interpolate: counts, contour order, node kinds, start point, direction; `match_masters` repairs; contours and nodes count from 0; no glyph = the whole font
  function insert_point(glyph: string, contour: number, segment: number, t: number, master?: string): void; // split a segment at t (0..1), shape unchanged; segments run between on-curve nodes, from 0; no master = every master that matches the default one
  function drag_segment(glyph: string, contour: number, segment: number, t: number, dx: number, dy: number, master?: string): void; // pull the point at t of a segment: a curve bends and its ends stay, a straight line moves with its ends
  function curve_segment(glyph: string, contour: number, segment: number, master?: string): void; // a straight segment gets two handles, to be bent
  function break_path(glyph: string, contour: number, node: number, master?: string): void; // a closed path opens at this point, an open one falls in two; no master = every drawing that matches
  function join_ends(glyph: string, contour: number, node: number, other_contour: number, other_node: number, master?: string): void; // two ends of open paths: one point when they are in the same place, else a straight line; the same end pair of one path closes it
  function set_start_point(glyph: string, contour: number, node: number, master?: string): void; // the contour begins at this point; an open path only at an end
  function extend_path(glyph: string, contour: number, path: string, master?: string): void; // segments after the end of an open path: "L x y Q .. C ..", Z closes it; one master
  function align_points(glyph: string, points: string, how: "left" | "center" | "right" | "top" | "middle" | "bottom" | "across" | "down", master?: string): void; // points = "0:1 0:3" (contour:node), "1" for a whole contour, or "all"; across and down space them evenly
  function transform_points(glyph: string, points: string, scale_x: number, scale_y: number, degrees: number, master?: string): void; // scale, then turn counter-clockwise, about the middle of the named points
  function suggest(glyph: string, contour: number, node: number, x?: number, y?: number, reach?: number, master?: string): void; // where a point could go: edges and centres of other contours, stem widths of the glyph, halfway between its neighbours, tangents; within reach (default 20) of x,y or of where it is; counted from 0
  function move_point(glyph: string, contour: number, node: number, x: number, y: number, master?: string): void; // a point goes there with its handles; a smooth point stays smooth (set_point it to "corner" first to move one handle alone)
  function list_points(glyph: string, master?: string): void; // every contour and node with its number and kind, for the commands below
  function set_point(glyph: string, contour: number, node: number, kind: "smooth" | "corner", master?: string): void; // smooth puts the handles in line; no master = every drawing that matches
  function kerning(filter?: string, master?: string): void;   // kerning groups and pairs with their value in the master; "(own)" is not the default's
  function kern_audit(master?: string): void;   // up to 20 suspicious pairs, worst first: unknown glyphs, collisions, gaps far from the median, exceptions equal to their class
  function review(reference: string, letters?: string): void; // per glyph: score, strokes missing or extra, percent of outline copied; worst first
  function sheet(path: string, letters: string, reference?: string, marks?: string, size?: number): void; // PNG of every weight; grey reference beside yours; marks are combined with each letter
  function compare(path: string, glyph?: string): void; // widths, bearings and outlines against another font file, matched by code point
  function get_instructions(what?: string, master?: string): void; // TrueType program of a glyph, or "fpgm", "prep", "cvt"; change them with the tt_ actions
  function get_tt_hints(glyph?: string): void;  // hint commands with remarks, and the points by number; change them with action("tt_hint"), tt_set_hint, tt_move_hint, tt_unhint, tt_hints_auto
  function hinted(glyph: string, pixelsPerEm: number, mode?: "smooth" | "full"): void; // points in pixels after the instructions ran, * = off-curve; "*" = every glyph
  function proof(text: string, pngPath: string, pixelsPerEm?: number, features?: string): void; // look at the result; "|" = new line, "/name " = glyph, features "ss01 -liga lang=ta"; an empty text = a sample for "lang=ar" or "script=arabic", or for every script of the font; "waterfall" or "waterfall=12,24,48" = several sizes; "width=900" breaks lines
  function proof_pdf(text: string, pdfPath: string, points?: number, options?: string): void; // the same as pages of vector outlines, 36 points if not given; also "page=a4", a3, a5, letter or 400x300 in points, "landscape"
  function shape_steps(text: string, options?: string): void; // follow a text through the features: every lookup that matched, in order, with its rules, skipped glyphs and the glyphs with positions before (-) and after (+); options "ss01 -liga lang=ta script=taml"; ends with a check against the app's shaper
  function get_features(): void;               // all features as OpenType feature code
  function set_features(code: string): void;   // replace them; mistakes are reported with their line
  function load_features(path: string): void;  // the same from a .fea file, with the files it includes from its folder
  function trace(glyph: string, imagePath: string, bottom?: number, top?: number): void; // PNG, JPEG, TIFF, PGM or PPM
  function import_svg(glyph: string, path: string, height?: number | "frame=1000" | "own", bottom?: number, master?: string): void; // shapes of an SVG, PDF, AI or EPS file as editable outlines ("logo.pdf#2" = page 2); height = of the ink (default cap height), of the drawing area with frame=, or own size
  function background(glyph: string, imagePath: string, bottom?: number, top?: number): void; // a picture to draw over, never exported
  function export_instance(location: string, path: string): number; // "wght=550 wdth=90", static .ttf or .otf
  function export_instances(folder: string): number;                // every named instance
  function shortcuts(contains?: string): void; // keyboard shortcuts of the window: command = keys
  function set_shortcut(command: string, keys: string, take?: "take"): void; // ("tool_knife", "Ctrl+Shift+K, F6"), ("rotate 45", "F7"); "" for none; a key in use is refused unless "take"
  function reset_shortcuts(command?: string): void;
  function import_shortcuts(path: string): void;
  function export_shortcuts(path: string): void;
  function list_actions(): void;               // every action id with its values
  function action(id: string, values?: string): void;     // on the selected glyph, all masters
  function action_all(id: string, values?: string): void; // on every glyph
  function list_features(): void;
  function add_rule(tag: string, rule: string): void;     // "f i -> f_i", "a -> a.alt", "A V = -60", "sub a' b by c"
  function remove_feature(tag: string): void;
  function remove_overlap(scope?: "all"): void;
  function select(glyph: string, master?: string): void;
  function seed_benchmark(glyphCount: number): void;
  function export_svg(glyph: string, path: string, master?: string): number; // one glyph as an SVG picture, y up, for looking at it
  function glyph_ascii(glyph: string, master?: string, columns?: number): void; // the glyph as text: # inside, . outside, one row per line, top first; for a model without pictures
  function new_font(family: string, glyphs?: string): void; // an empty font: one master, Regular, 1000 units; glyphs = names separated by spaces, each made empty, or `latin` for letters, digits, punctuation and accents
  function stem_delta(du: number): void;
  function smart_corners(radius: number, g2: number): void;
  function ink_traps(depth: number, width: number): void;
  function oblique(angleDeg: number): void;
  function auto_space(targetSb: number): void;
  function auto_kern(left: string, right: string): number;
  function sigma_interp(wght: number): number;
  function audit(glyph?: string): { issues: number }; // of the whole font; with a glyph, every finding of the outline and where it is, * = action("audit_fix") repairs it
  function export_vfj(path: string): number;
  function export_fea(path: string): number;
  function export_ttf(master: string, path: string): number;
  function export_ttf_hinted(master: string, path: string): number;
  function export_otf(master: string, path: string): number;
  function export_type1(master: string, path: string): number; // .pfb, or .pfa for the ASCII form
  function export_woff(master: string, path: string): number;
  function export_woff2(master: string, path: string): number;
  function export_ufo(master: string, dir_path: string): number;
  function open_ufo(dir_path: string): void;
  function export_glyphspackage(master: string, dir_path: string): number;
  function open_glyphspackage(dir_path: string): void;
  function auto_assign_unicodes(): number;
  function auto_space_font(master: string, target_sb: number): number;   // composed glyphs follow their base; marks, and sides that join the next letter, stay
  function auto_kern_corpus(master: string, target_gap?: number): number;   // letters, digits and punctuation per script, by groups, joined letters only where they do not join; 0 takes the room from the font; values that are there are kept
  function export_vf(path: string, "unhinted"?): number; // variable font: hinted .ttf, or .otf with cubic outlines; .woff2 packs it (name.otf.woff2 for cubic)
  // The same commands on every glyph:
  // for_each_glyph { stem_delta(6); auto_space(105); }
}"#
}

/// Default demonstration script shown in the GlyphForge Code Mode studio tab.
pub fn default_demo_script() -> &'static str {
    r#"// Runs as one step: a failing line undoes everything
for_each_glyph {
  stem_delta(6)
  smart_corners(14, 0.72)
  auto_space(105)
}
auto_kern("A", "O")
sigma_interp(600)
audit()
"#
}

/// Commands with their line numbers; `true` for the body of a `for_each_glyph`.
type Block = (bool, Vec<(usize, String)>);

/// Split a script into commands. A new line or `;` ends a command, except inside brackets'
/// quotes, so quoted text may span lines. `//` and `#` start comments.
fn split_script(script: &str) -> Result<Vec<Block>, String> {
    let mut blocks: Vec<Block> = vec![(false, Vec::new())];
    let (mut now, mut started) = (String::new(), 1);
    let mut quote: Option<(char, usize)> = None;
    let mut line = 1;
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            line += 1;
        }
        if let Some((q, _)) = quote {
            now.push(c);
            if let Some(n) = chars.next_if(|n| c == '\\' && matches!(n, '"' | '\'')) {
                now.push(n);
            } else if c == q {
                quote = None;
            }
            continue;
        }
        let comment = (c == '/' && chars.peek() == Some(&'/')) || (c == '#' && now.trim().is_empty());
        if comment {
            while chars.peek().is_some_and(|n| *n != '\n') {
                chars.next();
            }
            continue;
        }
        let opens = c == '{' && now.trim() == "for_each_glyph";
        if opens || matches!(c, '\n' | ';' | '}') {
            let done = std::mem::take(&mut now);
            let done = done.trim();
            if opens {
                blocks.push((true, Vec::new()));
            } else if c == '\n' && done == "for_each_glyph" {
                now = done.to_string(); // the bracket may stand on the next line
            } else if let (false, Some(b)) = (done.is_empty(), blocks.last_mut()) {
                b.1.push((started, done.to_string()));
            }
            if c == '}' {
                blocks.push((false, Vec::new()));
            }
            continue;
        }
        if now.trim().is_empty() && !c.is_whitespace() {
            started = line;
        }
        if c == '"' || (c == '\'' && now.trim_end().ends_with(['(', ','])) {
            quote = Some((c, line));
        }
        now.push(c);
    }
    if let Some((_, line)) = quote {
        return Err(format!("line {}: a quote is opened but never closed", line));
    }
    if let (false, Some(b)) = (now.trim().is_empty(), blocks.last_mut()) {
        b.1.push((started, now.trim().to_string()));
    }
    Ok(blocks)
}

/// Split call arguments at commas outside quotes and drop the quotes. `\"` and `\'` in a
/// quoted text stand for the quote itself; any other backslash stays.
fn split_args(raw: &str) -> Vec<String> {
    // Stand for escaped quotes until the outer ones are gone. No text can hold these.
    const HELD: [(char, char); 2] = [('"', '\u{FDD0}'), ('\'', '\u{FDD1}')];
    let mut parts = vec![String::new()];
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if quote.is_some() && c == '\\' {
            if let Some(h) = chars.peek().and_then(|n| HELD.iter().find(|h| h.0 == *n)) {
                chars.next();
                parts.last_mut().into_iter().for_each(|p| p.push(h.1));
                continue;
            }
        }
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || (c == '\'' && parts.last().is_some_and(|p| p.trim().is_empty())) => quote = Some(c),
            None if c == ',' => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(p) = parts.last_mut() {
            p.push(c);
        }
    }
    let bare = |a: &String| a.trim().trim_matches('"').trim_matches('\'').to_string();
    parts.iter().map(|a| HELD.iter().fold(bare(a), |t, h| t.replace(h.1, &h.0.to_string()))).collect()
}

/// The master a command names. A name the font lacks would quietly lose whatever is stored per
/// master, so only "nothing", `*` and `Regular` stand for the default one.
pub(crate) fn master_arg(project: &FontProject, arg: Option<&String>) -> Result<String, String> {
    let asked = arg.map_or("", |s| s.as_str());
    if project.masters.iter().any(|m| m.name == asked) {
        Ok(asked.to_string())
    } else if matches!(asked, "" | "*" | "Regular") {
        Ok(project.default_master_name())
    } else {
        Err(format!("no master named `{}`; the font has: {}", asked, project.masters.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ")))
    }
}

/// A size, or `usual` when none is given.
fn size_arg(arg: Option<&String>, usual: f32) -> Result<f32, String> {
    match arg.map_or("", |s| s.trim()) {
        "" => Ok(usual),
        v => v.parse().map_err(|_| format!("`{}` is not a size; options come after the size", v)),
    }
}

struct ExecState {
    active_glyph: String,
    active_master: String,
    ops_executed: usize,
    glyphs_touched: usize,
    logs: Vec<String>,
    exports: Vec<(String, usize)>,
    /// The glyphs as they were at `start_proposal`.
    proposing: Option<std::collections::BTreeMap<String, crate::model::Glyph>>,
    /// The links as they stood after the last command.
    links: crate::links::Watch,
}

fn run_single(
    stmt: &str,
    proj: &mut FontProject,
    st: &mut ExecState,
    in_loop: bool,
) -> Result<(), String> {
    let s = stmt.trim().trim_end_matches(';').trim();
    if s.is_empty() || s.starts_with("//") || s.starts_with('#') {
        return Ok(());
    }
    let open = s
        .find('(')
        .ok_or_else(|| format!("Expected call syntax `fn(args)` in `{}`", s))?;
    let close = s
        .rfind(')')
        .ok_or_else(|| format!("Missing closing `)` in `{}`", s))?;
    let fname = s[..open].trim().trim_start_matches("gf.");
    let raw_args = s[open + 1..close].trim();
    let args: Vec<String> = if raw_args.is_empty() {
        Vec::new()
    } else {
        split_args(raw_args)
    };

    st.ops_executed += 1;
    match fname {
        "save_project" => {
            let path = args
                .first()
                .ok_or_else(|| "save_project requires a file path".to_string())?;
            let n = crate::project_io::save_project(proj, std::path::Path::new(path))?;
            st.exports.push((path.clone(), n));
            st.logs.push(format!(
                "save_project({}) -> {} B, {} glyphs, {} kerning pairs",
                path,
                n,
                proj.glyphs.len(),
                proj.kerning_pairs.len()
            ));
        }
        "open_project" => {
            let path = args
                .first()
                .ok_or_else(|| "open_project requires a file path".to_string())?;
            let loaded = crate::project_io::load_project(std::path::Path::new(path))?;
            let gc = loaded.glyphs.len();
            let kp = loaded.kerning_pairs.len();
            let kc = loaded.kerning_classes.len();
            *proj = loaded;
            adopt_loaded_project(proj, st);
            st.glyphs_touched += gc;
            st.logs.push(format!(
                "open_project({}) -> {} glyphs, {} kerning pairs, {} kern classes, {} masters",
                path,
                gc,
                kp,
                kc,
                proj.masters.len()
            ));
        }
        "open_vfj" => {
            let path = args.first().ok_or_else(|| "open_vfj requires a file path".to_string())?;
            let src = fs::read_to_string(path).map_err(|e| format!("open_vfj read failed: {}", e))?;
            let loaded = import_vfj_json(&src)?;
            let gc = loaded.glyphs.len();
            let kc = loaded.kerning_classes.len();
            *proj = loaded;
            adopt_loaded_project(proj, st);
            st.glyphs_touched += gc;
            st.logs.push(format!("open_vfj({}) -> {} glyphs, {} kern classes", path, gc, kc));
        }
        "open_ttf" => {
            let path = args.first().ok_or_else(|| "open_ttf requires a file path".to_string())?;
            let bytes = fs::read(path).map_err(|e| format!("open_ttf read failed: {}", e))?;
            let loaded = import_ttf_bytes(&bytes)?;
            let gc = loaded.glyphs.len();
            let kp = loaded.kerning_pairs.len();
            *proj = loaded;
            adopt_loaded_project(proj, st);
            st.glyphs_touched += gc;
            st.logs.push(format!(
                "open_ttf({}) -> {} glyphs, {} kerning pairs, master `{}`",
                path, gc, kp, st.active_master
            ));
        }
        "select" => {
            if let Some(g) = args.first() {
                st.active_glyph = g.clone();
            }
            if let Some(m) = args.get(1) {
                st.active_master = m.clone();
            }
            if !in_loop {
                st.logs
                    .push(format!("select({}, {})", st.active_glyph, st.active_master));
            }
        }
        "export_svg" => {
            let name = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let master = args.get(2).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_master.clone());
            let path = args.get(1).ok_or("export_svg requires (glyph, path, master?)")?;
            let l = proj.glyphs.get(&name).and_then(|g| g.layers.get(&master)).ok_or_else(|| format!("export_svg: no layer `{}` in `{}`", master, name))?;
            let f = crate::ttf_compiler::flatten_layer_components(proj, l, &master);
            let m = proj.master(&master).map(|m| m.metrics.clone()).unwrap_or_default();
            let width = f.advance_width.max(1.0);
            let (top, bottom) = (m.ascender, m.descender.min(0.0));
            let height = top - bottom;
            let d = crate::contour_ops::to_path(&f.all_contours());
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\">\n<rect width=\"100%\" height=\"100%\" fill=\"white\"/>\n<path transform=\"translate(0 {top}) scale(1 -1)\" fill=\"black\" fill-rule=\"nonzero\" d=\"{d}\"/>\n</svg>\n",
                w = width, h = height, top = top, d = d
            );
            crate::export::write_file(std::path::Path::new(path), svg.as_bytes()).map_err(|e| format!("export_svg: {}", e))?;
            st.exports.push((path.clone(), svg.len()));
            st.logs.push(format!("export_svg({}, {}) -> {} B", name, path, svg.len()));
        }
        "glyph_ascii" => {
            let name = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let master = args.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_master.clone());
            let cols: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(40).clamp(8, 120);
            let l = proj.glyphs.get(&name).and_then(|g| g.layers.get(&master)).ok_or_else(|| format!("glyph_ascii: no layer `{}` in `{}`", master, name))?;
            let f = crate::ttf_compiler::flatten_layer_components(proj, l, &master);
            let m = proj.master(&master).map(|m| m.metrics.clone()).unwrap_or_default();
            let polys: Vec<Vec<(f32, f32)>> = f.all_contours().iter().map(|c| crate::geometry::flatten_contour(c, 8).iter().map(|p| (p.x, p.y)).collect()).collect();
            let (top, bottom) = (m.ascender, m.descender.min(0.0));
            let width = f.advance_width.max(1.0);
            // One character cell is about 2 by 1 units of the em, so the picture keeps its proportions.
            let cell_w = width / cols as f32;
            let cell_h = cell_w * 2.0;
            let rows = ((top - bottom) / cell_h).ceil().max(1.0) as usize;
            let mut text = String::new();
            for r in 0..rows {
                let y = top - (r as f32 + 0.5) * cell_h;
                for c in 0..cols {
                    let x = (c as f32 + 0.5) * cell_w;
                    // Nonzero winding: inside if the crossings of a ray to the right wind around the point.
                    let mut wind = 0i32;
                    for poly in &polys {
                        let n = poly.len();
                        for i in 0..n {
                            let (x1, y1) = poly[i];
                            let (x2, y2) = poly[(i + 1) % n];
                            if (y1 <= y) != (y2 <= y) {
                                let xi = x1 + (y - y1) * (x2 - x1) / (y2 - y1);
                                if xi > x { wind += if y2 > y1 { 1 } else { -1 }; }
                            }
                        }
                    }
                    text.push(if wind != 0 { '#' } else { '.' });
                }
                text.push('\n');
            }
            st.logs.push(format!("glyph_ascii({}, {}): {} columns x {} rows, one cell is {:.0} by {:.0} units\n{}", name, master, cols, rows, cell_w, cell_h, text));
        }
        "new_font" => {
            let family = args.first().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).ok_or("new_font needs a family name")?;
            let mut names: Vec<String> = args.get(1).map_or(Vec::new(), |s| s.split_whitespace().map(String::from).collect());
            if names == ["latin"] {
                names = crate::glyph_db::latin_start();
            }
            *proj = crate::model::new_blank_font(&family, &names);
            st.active_glyph = names.first().cloned().unwrap_or_else(|| "A".to_string());
            st.active_master = "Regular".to_string();
            st.logs.push(format!("new_font({}) -> {} empty glyph(s), one master", family, names.len()));
        }
        "seed_benchmark" => {
            let count: usize = args.first().and_then(|v| v.parse().ok()).unwrap_or(1000);
            *proj = benchmark_1000_project(count);
            st.active_glyph = proj
                .glyphs
                .keys()
                .next()
                .cloned()
                .unwrap_or_else(|| "A".to_string());
            st.glyphs_touched += proj.glyphs.len();
            st.logs.push(format!(
                "seed_benchmark({}) -> {} glyphs x 3 masters",
                count,
                proj.glyphs.len()
            ));
        }
        "stem_delta" => {
            let du: f32 = args.first().and_then(|v| v.parse().ok()).unwrap_or(10.0);
            if let Some(layer) = get_layer_mut(proj, &st.active_glyph, &st.active_master) {
                apply_stem_delta(layer, du);
                st.glyphs_touched += 1;
                if !in_loop {
                    let stems = detect_stems(layer).len();
                    st.logs.push(format!(
                        "stem_delta({:+.1}u) on {} ({} stems)",
                        du, st.active_glyph, stems
                    ));
                }
            }
        }
        "smart_corners" => {
            let radius: f32 = args.first().and_then(|v| v.parse().ok()).unwrap_or(16.0);
            let g2: f32 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(0.72);
            if let Some(layer) = get_layer_mut(proj, &st.active_glyph, &st.active_master) {
                for el in &mut layer.elements {
                    for c in &mut el.contours {
                        *c = apply_smart_corners(c, radius, g2);
                    }
                }
                st.glyphs_touched += 1;
                if !in_loop {
                    st.logs.push(format!(
                        "smart_corners(r={:.1}, g2={:.2}) on {}",
                        radius, g2, st.active_glyph
                    ));
                }
            }
        }
        "ink_traps" => {
            let depth: f32 = args.first().and_then(|v| v.parse().ok()).unwrap_or(24.0);
            let width: f32 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(14.0);
            if let Some(layer) = get_layer_mut(proj, &st.active_glyph, &st.active_master) {
                for el in &mut layer.elements {
                    for c in &mut el.contours {
                        *c = apply_ink_traps(c, depth, width, 105.0);
                    }
                }
                st.glyphs_touched += 1;
                if !in_loop {
                    st.logs.push(format!(
                        "ink_traps(d={:.1}, w={:.1}) on {}",
                        depth, width, st.active_glyph
                    ));
                }
            }
        }
        "remove_overlap" => {
            // remove_overlap() works on the active glyph, remove_overlap("all") on the whole font.
            let all = args.first().map(|a| a == "all").unwrap_or(false);
            let names: Vec<String> = if all { proj.glyphs.keys().cloned().collect() } else { vec![st.active_glyph.clone()] };
            let (mut changed, mut worst) = (0usize, 0.0f64);
            let mut off: Vec<String> = Vec::new();
            for name in &names {
                let Some(g) = proj.glyphs.get_mut(name) else { continue };
                let mut hit = false;
                for layer in g.layers.values_mut() {
                    let before: Vec<_> = layer.elements.iter().flat_map(|e| e.contours.iter().cloned()).collect();
                    if crate::boolean::remove_overlap(layer) {
                        let after: Vec<_> = layer.elements.iter().flat_map(|e| e.contours.iter().cloned()).collect();
                        let (a, b) = (crate::boolean::filled_area(&before, 1.0), crate::boolean::filled_area(&after, 1.0));
                        if a > 1.0 {
                            let dev = ((a - b) / a).abs() * 100.0;
                            worst = worst.max(dev);
                            if dev > 0.2 && off.len() < 12 {
                                off.push(format!("{} {:.1}%", name, dev));
                            }
                        }
                        hit = true;
                    }
                }
                changed += usize::from(hit);
            }
            st.glyphs_touched += changed;
            if !in_loop {
                st.logs.push(format!(
                    "remove_overlap({}) -> {} of {} glyphs changed, largest area change {:.3}%{}",
                    if all { "all" } else { st.active_glyph.as_str() },
                    changed,
                    names.len(),
                    worst,
                    if off.is_empty() { String::new() } else { format!(" (check: {})", off.join(", ")) }
                ));
            }
        }
        "oblique" => {
            let deg: f32 = args.first().and_then(|v| v.parse().ok()).unwrap_or(10.0);
            if let Some(layer) = get_layer_mut(proj, &st.active_glyph, &st.active_master) {
                apply_oblique(layer, deg, 0.96);
                st.glyphs_touched += 1;
                if !in_loop {
                    st.logs
                        .push(format!("oblique({:.1} deg) on {}", deg, st.active_glyph));
                }
            }
        }
        "auto_space" => {
            let target_sb: f32 = args.first().and_then(|v| v.parse().ok()).unwrap_or(100.0);
            if let Some(layer) = get_layer_mut(proj, &st.active_glyph, &st.active_master) {
                let (lsb, rsb) = auto_space_layer(layer, target_sb, SpacingAlgorithm::Optical);
                st.glyphs_touched += 1;
                if !in_loop {
                    st.logs.push(format!(
                        "auto_space({}) -> LSB {:.0}, RSB {:.0}",
                        st.active_glyph, lsb, rsb
                    ));
                }
            }
        }
        "auto_kern" => {
            let left = args.first().cloned().unwrap_or_else(|| "A".into());
            let right = args.get(1).cloned().unwrap_or_else(|| "O".into());
            let pair_val = match (
                proj.glyphs
                    .get(&left)
                    .and_then(|g| g.layers.get(st.active_master.as_str())),
                proj.glyphs
                    .get(&right)
                    .and_then(|g| g.layers.get(st.active_master.as_str())),
            ) {
                (Some(la), Some(lb)) => {
                    let dirs = crate::kern_groups::Directions::new(proj);
                    let (a, b) = if dirs.pair(proj, &left, &right) { (lb, la) } else { (la, lb) };
                    let k = suggest_kerning_pair(a, b, 110.0, SpacingAlgorithm::Optical);
                    proj.set_kern(&st.active_master, (left.clone(), right.clone()), k);
                    Some(k)
                }
                _ => None,
            };
            if let Some(k) = pair_val {
                st.logs.push(format!("auto_kern({}, {}) = {}u", left, right, k));
            }
        }
        "sigma_interp" => {
            let wght: f32 = args.first().and_then(|v| v.parse().ok()).unwrap_or(600.0);
            if let Some(g) = proj.glyphs.get(st.active_glyph.as_str()) {
                if let Some(interp) = interpolate_glyph_at_weight(g, wght) {
                    if !in_loop {
                        st.logs.push(format!(
                            "sigma_interp({}, wght={:.0}) -> adv {:.1}u",
                            st.active_glyph, wght, interp.advance_width
                        ));
                    }
                }
            }
        }
        "audit" if args.first().is_some_and(|a| !a.is_empty()) => {
            let l = proj.glyphs.get(&args[0]).and_then(|g| g.layers.get(&st.active_master)).ok_or_else(|| format!("audit: no layer `{}` in `{}`", st.active_master, args[0]))?;
            let found = crate::audit::marks(l);
            st.logs.push(format!("audit({}, {}) -> {} findings, {} safe to repair", args[0], st.active_master, found.len(), found.iter().filter(|m| m.safe).count()));
            st.logs.extend(found.iter().map(|m| format!("  {}{} at {:.0},{:.0} (contour {}, node {}): {}", if m.safe { "* " } else { "" }, m.code, m.at.x, m.at.y, m.contour, m.node, m.message)));
        }
        "audit" => {
            // Only real problems count (a clean glyph contributes nothing).
            let mut total_issues = 0usize;
            let mut flagged_glyphs = 0usize;
            let mut by_code: std::collections::BTreeMap<&'static str, usize> = Default::default();
            let mut untidy: std::collections::BTreeMap<&'static str, usize> = Default::default();
            for g in proj.glyphs.values() {
                if let Some(layer) = g.layers.get(st.active_master.as_str()) {
                    let problems = audit_glyph_problems(layer);
                    for m in crate::audit::marks(layer).iter().filter(|m| !problems.iter().any(|p| p.code == m.code)) {
                        *untidy.entry(m.code).or_default() += 1;
                    }
                    total_issues += problems.len();
                    flagged_glyphs += usize::from(!problems.is_empty());
                    for p in problems {
                        *by_code.entry(p.code).or_default() += 1;
                    }
                }
            }
            let breakdown: Vec<String> =
                by_code.iter().map(|(code, n)| format!("{} {}", code, n)).collect();
            st.logs.push(format!(
                "audit({} glyphs, master={}) -> {} issues in {} glyphs{}",
                proj.glyphs.len(),
                st.active_master,
                total_issues,
                flagged_glyphs,
                if breakdown.is_empty() { String::new() } else { format!(" ({})", breakdown.join("; ")) }
            ));
            if !untidy.is_empty() {
                st.logs.push(format!("  also to look at: {}. audit(glyph) shows where; action_all(\"audit_fix\") repairs what is safe", untidy.iter().map(|(c, n)| format!("{} {}", c, n)).collect::<Vec<_>>().join("; ")));
            }
        }
        "export_vfj" => {
            let path = args
                .first()
                .ok_or_else(|| "export_vfj requires a file path".to_string())?;
            let vfj = export_vfj_json(proj);
            crate::export::write_file(std::path::Path::new(path), vfj.as_bytes()).map_err(|e| format!("export_vfj: {}", e))?;
            st.exports.push((path.clone(), vfj.len()));
            st.logs.push(format!("export_vfj({}) -> {} B", path, vfj.len()));
            st.logs.extend(crate::formats_io::not_kept(proj, std::path::Path::new("x.vfj")).iter().map(|n| format!("export_vfj: this format does not keep {}", n)));
        }
        "export_fea" => {
            let path = args
                .first()
                .ok_or_else(|| "export_fea requires a file path".to_string())?;
            let fea = generate_opentype_fea(proj);
            crate::export::write_file(std::path::Path::new(path), fea.as_bytes()).map_err(|e| format!("export_fea: {}", e))?;
            st.exports.push((path.clone(), fea.len()));
            st.logs.push(format!("export_fea({}) -> {} B", path, fea.len()));
        }
        "load_features" | "set_features" => {
            // A path to a .fea file, or the code itself.
            let arg = args.first().ok_or_else(|| format!("{} requires feature code", fname))?;
            let line = if fname == "load_features" { crate::fea::replace_from_file(proj, std::path::Path::new(arg)).map_err(|e| format!("load_features: {}", e))? } else { crate::fea::replace(proj, arg)? };
            st.logs.push(format!("{} -> {}", fname, line));
        }
        "get_features" => st.logs.push(crate::fea::source_text(proj, true)),
        "import_svg" | "import_art" => {
            let [name, path, ..] = &args[..] else { return Err("import_svg requires (glyph, path, height?, bottom?, master?)".into()) };
            let cap = proj.master(&st.active_master).map_or(700.0, |m| m.metrics.cap_height);
            let given = |i: usize| args.get(i).filter(|a| !a.is_empty());
            let fit = given(2).map_or(Ok(crate::svg_import::Fit::Ink(cap)), |h| crate::svg_import::Fit::parse(h))?;
            let bottom = given(3).map_or(Ok(0.0), |b| b.parse::<f32>().map_err(|_| format!("import_svg: `{}` is not a number", b)))?;
            let msg = crate::vector_import::import(proj, name, given(4).map(|m| m.as_str()), path, fit, bottom).map_err(|e| format!("import_svg: {}", e))?;
            st.glyphs_touched += 1;
            st.logs.push(msg);
        }
        "trace" => {
            let [name, path, ..] = &args[..] else { return Err("trace requires (glyph, image path, bottom, top)".into()) };
            let bytes = fs::read(path).map_err(|e| format!("trace: {}", e))?;
            let cap = proj.master(&st.active_master).map_or(700.0, |m| m.metrics.cap_height);
            let at = |i: usize, d: f32| args.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
            let msg = crate::actions::trace_into(proj, name, &st.active_master, &bytes, at(2, 0.0), at(3, cap))?;
            st.glyphs_touched += 1;
            st.logs.push(msg);
        }
        "background" => {
            let [name, path, ..] = &args[..] else { return Err("background requires (glyph, image path, bottom, top)".into()) };
            let bytes = fs::read(path).map_err(|e| format!("background: {}", e))?;
            let cap = proj.master(&st.active_master).map_or(700.0, |m| m.metrics.cap_height);
            let at = |i: usize, d: f32| args.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
            let msg = crate::actions::set_background(proj, name, &bytes, at(2, 0.0), at(3, cap))?;
            st.logs.push(msg);
        }
        "export_instance" => {
            let [at, path] = &args[..] else { return Err("export_instance requires (location, path)".into()) };
            let (at, name) = crate::instances::parse_location(at)?;
            let n = crate::instances::export_static(proj, &at, &name, std::path::Path::new(path))?;
            st.exports.push((path.clone(), n));
            st.logs.push(format!("export_instance({}) -> {} B", path, n));
            st.logs.extend(export_warnings(proj, None));
        }
        "export_instances" => {
            let dir = args.first().ok_or("export_instances requires a folder")?;
            for (path, n) in crate::instances::export_all(proj, std::path::Path::new(dir))? {
                st.logs.push(format!("{} -> {} B", path, n));
                st.exports.push((path, n));
            }
            st.logs.extend(export_warnings(proj, None));
        }
        "auto_assign_unicodes" => {
            let n = crate::glyph_db::auto_assign_unicodes(proj);
            st.logs.push(format!("auto_assign_unicodes() -> {} glyphs updated", n));
        }
        "auto_space_font" => {
            let master = &master_arg(proj, args.first())?;
            let sb: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(90.0);
            let n = crate::autofit::auto_space_font(proj, master, sb, SpacingAlgorithm::NeuralHeuristic);
            st.glyphs_touched += n;
            st.logs.push(format!("auto_space_font({}, {:.0}) -> {} glyphs spaced", master, sb, n));
        }
        "auto_kern_corpus" => {
            let master = &master_arg(proj, args.first())?;
            let gap: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let done = crate::autofit::auto_kern(proj, master, gap, SpacingAlgorithm::NeuralHeuristic);
            st.logs.push(format!("auto_kern_corpus({}, {:.0}) -> {} pairs kerned, {} groups made, {} values kept", master, gap, done.written, done.groups, done.kept));
            if done.left_out > 0 {
                st.logs.push(format!("auto_kern_corpus: {} weaker pairs were left out", done.left_out));
            }
        }
        "export_ufo" => {
            let master = &master_arg(proj, args.first())?;
            let dir = args.get(1).ok_or_else(|| "export_ufo requires (master, dir_path)".to_string())?;
            let n = crate::formats_io::export_ufo_v3(proj, master, std::path::Path::new(dir))?;
            st.exports.push((dir.clone(), n));
            st.logs.push(format!("export_ufo({}, {}) -> {} glyphs", master, dir, n));
        }
        "open_ufo" => {
            let dir = args.first().ok_or_else(|| "open_ufo requires dir_path".to_string())?;
            let mut imported = crate::formats_io::import_ufo_v3(std::path::Path::new(dir))?;
            crate::fea::adopt_from(&mut imported, std::path::Path::new(dir), None);
            let gc = imported.glyphs.len();
            let kp = imported.kerning_pairs.len();
            *proj = imported;
            adopt_loaded_project(proj, st);
            st.glyphs_touched += gc;
            st.logs.push(format!("open_ufo({}) -> {} glyphs, {} kerning pairs", dir, gc, kp));
        }
        "export_glyphspackage" => {
            let master = &master_arg(proj, args.first())?;
            let dir = args.get(1).ok_or_else(|| "export_glyphspackage requires (master, dir_path)".to_string())?;
            let n = crate::formats_io::export_glyphspackage(proj, master, std::path::Path::new(dir))?;
            st.exports.push((dir.clone(), n));
            st.logs.push(format!("export_glyphspackage({}, {}) -> {} glyphs", master, dir, n));
        }
        "open_glyphspackage" => {
            let dir = args.first().ok_or_else(|| "open_glyphspackage requires dir_path".to_string())?;
            let imported = crate::formats_io::import_glyphspackage(std::path::Path::new(dir))?;
            let gc = imported.glyphs.len();
            *proj = imported;
            adopt_loaded_project(proj, st);
            st.glyphs_touched += gc;
            st.logs.push(format!("open_glyphspackage({}) -> {} glyphs", dir, gc));
        }
        "export_woff" => {
            let master = &master_arg(proj, args.first())?;
            let path = args.get(1).ok_or_else(|| "export_woff requires (master, path)".to_string())?;
            let ttf = crate::ttf_compiler::compile_static_ttf(proj, master);
            let woff = crate::woff::encode_woff1(&ttf)?;
            crate::export::write_file(std::path::Path::new(path), &woff).map_err(|e| format!("export_woff: {}", e))?;
            st.exports.push((path.clone(), woff.len()));
            st.logs.push(format!("export_woff({}, {}) -> {} B", master, path, woff.len()));
            st.logs.extend(export_warnings(proj, Some(master)));
        }
        "export_woff2" => {
            let master = &master_arg(proj, args.first())?;
            let path = args.get(1).ok_or_else(|| "export_woff2 requires (master, path)".to_string())?;
            let n = crate::woff::export_woff2_file(proj, master, std::path::Path::new(path))?;
            st.exports.push((path.clone(), n));
            st.logs.push(format!("export_woff2({}, {}) -> {} B", master, path, n));
            st.logs.extend(export_warnings(proj, Some(master)));
        }
        "export_ttf_hinted" => {
            let master = &master_arg(proj, args.first())?;
            let path = args.get(1).ok_or_else(|| "export_ttf_hinted requires (master, path)".to_string())?;
            let bytes = crate::ttf_compiler::compile_static_ttf_hinted(proj, master);
            crate::export::write_file(std::path::Path::new(path), &bytes).map_err(|e| format!("export_ttf_hinted: {}", e))?;
            st.exports.push((path.clone(), bytes.len()));
            st.logs.push(format!("export_ttf_hinted({}, {}) -> {} B", master, path, bytes.len()));
            st.logs.extend(export_warnings(proj, Some(master)));
        }
        "export_otf" => {
            let master = &master_arg(proj, args.first())?;
            let path = args.get(1).ok_or_else(|| "export_otf requires (master, path)".to_string())?;
            let bytes = crate::otf_cff::compile_static_otf(proj, master);
            crate::export::write_file(std::path::Path::new(path), &bytes).map_err(|e| format!("export_otf: {}", e))?;
            st.exports.push((path.clone(), bytes.len()));
            st.logs.push(format!("export_otf({}, {}) -> {} B", master, path, bytes.len()));
            st.logs.extend(export_warnings(proj, Some(master)));
        }
        "export_type1" => {
            let master = &master_arg(proj, args.first())?;
            let path = args.get(1).ok_or_else(|| "export_type1 requires (master, path)".to_string())?;
            let n = crate::postscript::export_type1(proj, master, std::path::Path::new(path))?;
            st.exports.push((path.clone(), n));
            st.logs.push(format!("export_type1({}, {}) -> {} B", master, path, n));
            st.logs.extend(export_warnings(proj, Some(master)));
        }
        "export_ttf" => {
            let master = master_arg(proj, args.first())?;
            let path = args
                .get(1)
                .ok_or_else(|| "export_ttf requires (master, path)".to_string())?;
            let bytes = compile_static_ttf(proj, &master);
            crate::export::write_file(std::path::Path::new(path), &bytes).map_err(|e| format!("export_ttf: {}", e))?;
            st.exports.push((path.clone(), bytes.len()));
            st.logs
                .push(format!("export_ttf({}, {}) -> {} B", master, path, bytes.len()));
            st.logs.extend(export_warnings(proj, Some(&master)));
        }
        "open" => {
            let path = args.first().ok_or_else(|| "open requires a file path".to_string())?;
            let loaded = crate::formats_io::open_any(std::path::Path::new(path)).map_err(|e| format!("open: {}", e))?;
            let (gc, mc, kc) = (loaded.glyphs.len(), loaded.masters.len(), loaded.kerning_pairs.len());
            *proj = loaded;
            adopt_loaded_project(proj, st);
            st.glyphs_touched += gc;
            let color = proj.color.summary();
            let color = if color.is_empty() { color } else { format!(", {}", color) };
            st.logs.push(format!("open({}) -> {} glyphs, {} masters, {} kerning pairs{}", path, gc, mc, kc, color));
        }
        "save_as" => {
            let path = args.first().ok_or_else(|| "save_as requires a file path".to_string())?;
            let n = crate::formats_io::save_source(proj, &st.active_master, std::path::Path::new(path))
                .map_err(|e| format!("save_as: {}", e))?
                .ok_or_else(|| format!("save_as: `{}` is not a source format (use .glyphs, .glyphspackage, .ufo, .designspace, .pfb or .pfa)", path))?;
            st.exports.push((path.clone(), n));
            st.logs.push(format!("save_as({}) -> {} glyphs", path, n));
            st.logs.extend(crate::formats_io::source_warning(proj).map(|w| format!("warning: {w}")));
            st.logs.extend(crate::font_info::left_behind(proj, std::path::Path::new(path)).map(|t| format!("note: {t}")));
            st.logs.extend(crate::formats_io::not_kept(proj, std::path::Path::new(path)).iter().map(|n| format!("save_as: this format does not keep {}", n)));
        }
        "action" | "action_all" => {
            // action("id", "values") edits the active glyph, action_all(...) every glyph.
            let id = args.first().ok_or_else(|| "action requires (id, values)".to_string())?;
            let names: Vec<String> = if fname == "action_all" { proj.glyphs.keys().cloned().collect() } else { vec![st.active_glyph.clone()] };
            let at = proj.masters.iter().position(|m| m.name == st.active_master);
            let msg = crate::actions::run_alone(proj, id, args.get(1).map(|s| s.as_str()).unwrap_or(""), &names)?;
            if let Some(i) = at.filter(|_| id == "rename_master") {
                st.active_master = proj.masters[i].name.clone();
            }
            if !proj.masters.iter().any(|m| m.name == crate::smart::home(proj, &st.active_master)) {
                st.active_master = proj.default_master_name();
            }
            if let Some(g) = crate::actions::goes_to(proj, id, &st.active_glyph) {
                st.active_glyph = g;
            }
            st.glyphs_touched += names.len();
            if !in_loop {
                st.logs.push(msg);
            }
        }
        "find_glyphs" => {
            let q = args.first().ok_or("find_glyphs requires a search")?;
            let found = crate::filters::find(proj, q, &st.active_master).map_err(|e| format!("find_glyphs: {}", e))?;
            st.logs.push(format!("find_glyphs({}) in {} -> {} glyphs: {}", q, st.active_master, found.len(), found.join(", ")));
        }
        "action_found" => {
            let [q, id, ..] = &args[..] else { return Err("action_found requires (search, id, values?)".into()) };
            let names = crate::filters::find(proj, q, &st.active_master).map_err(|e| format!("action_found: {}", e))?;
            if names.is_empty() {
                st.logs.push(format!("action_found({}): no glyph matches, nothing done", q));
                return Ok(());
            }
            let msg = crate::actions::run_alone(proj, id, args.get(2).map_or("", |s| s), &names)?;
            st.glyphs_touched += names.len();
            st.logs.push(msg);
        }
        "shortcuts" | "set_shortcut" | "reset_shortcuts" | "import_shortcuts" | "export_shortcuts" => st.logs.extend(crate::keymap::script(fname, &args)?),
        "list_profiles" => {
            for f in &proj.profiles {
                st.logs.push(format!("{} -> {}", f.text(), f.files(proj).map_or_else(|e| format!("cannot run: {}", e), |v| format!("{} files: {}", v.len(), v.join(", ")))));
            }
            st.logs.push(format!("{} export profiles", proj.profiles.len()));
        }
        "export_profile" => {
            let name = args.first().filter(|s| !s.is_empty()).ok_or("export_profile requires (name, folder?)")?;
            let done = crate::export::Order::Profile { name: name.clone(), dir: args.get(1).map_or(".", |s| s).into() }.run(proj)?;
            for (path, n) in done.files {
                st.logs.push(format!("{} -> {} B", path.display(), n));
                st.exports.push((path.display().to_string(), n));
            }
            st.logs.extend(done.notes);
        }
        "list_filters" => {
            for f in &proj.filters {
                let found = crate::filters::find(proj, &f.query, &st.active_master);
                st.logs.push(format!("{} = {} -> {}", f.name, f.query, found.map_or_else(|e| e, |v| format!("{} glyphs", v.len()))));
            }
            let mut tags = std::collections::BTreeMap::<&str, usize>::new();
            proj.glyphs.values().flat_map(|g| &g.tags).for_each(|t| *tags.entry(t).or_default() += 1);
            st.logs.push(format!("{} filters; tags in use: {}", proj.filters.len(), if tags.is_empty() { "none".to_string() } else { tags.iter().map(|(t, n)| format!("{} ({})", t, n)).collect::<Vec<_>>().join(", ") }));
        }
        "list_actions" => {
            for a in crate::actions::ACTIONS {
                st.logs.push(format!("{} ({}) — {}{}", a.id, a.params, a.help, if a.default.is_empty() { String::new() } else { format!(" Example: {}", a.default) }));
            }
        }
        "font_info" => {
            st.logs.push(format!("glyphs: {}, kerning pairs: {}, classes: {}", proj.glyphs.len(), proj.kerning_pairs.len(), proj.kerning_classes.len()));
            for a in crate::actions::ACTIONS.iter().filter(|a| a.group == "Font info") {
                if let Some(v) = crate::actions::current_value(proj, a.id) {
                    st.logs.push(format!("{}: {}", a.id, v));
                }
            }
            for m in &proj.masters {
                let at: Vec<String> = m.location.iter().map(|(k, v)| format!("{}={}", k, v)).collect();
                st.logs.push(format!("master {}: {}", m.name, at.join(" ")));
            }
            for (m, h) in &proj.hinting {
                st.logs.push(format!("hinting {}: zones [{}], stems {} {} (0 = automatic)", m, h.zones_text(), h.std_h, h.std_v));
            }
            for (i, p) in proj.color.palettes.iter().enumerate() {
                let colors: Vec<String> = p.iter().take(64).map(|c| crate::color_fonts::hex_text(*c)).collect();
                st.logs.push(format!("palette {}: {} colours: {}{}", i, p.len(), colors.join(" "), if p.len() > 64 { " …" } else { "" }));
            }
        }
        "list_glyphs" => {
            // list_glyphs("text") keeps names containing the text; at most 500 are listed.
            let want = args.first().cloned().unwrap_or_default();
            let names: Vec<String> = proj
                .ordered_glyphs()
                .into_iter()
                .filter(|(n, _)| n.contains(&want))
                .map(|(n, g)| g.unicode.map(|u| format!("{} U+{:04X}", n, u)).unwrap_or_else(|| n.clone()))
                .collect();
            st.logs.push(format!("{} glyphs: {}{}", names.len(), names[..names.len().min(500)].join(", "), if names.len() > 500 { ", …" } else { "" }));
        }
        "glyph_info" => {
            let name = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let g = proj.glyphs.get(&name).ok_or_else(|| format!("glyph_info: no glyph named `{}`", name))?;
            let cps: Vec<String> = g.all_unicodes().iter().map(|u| format!("U+{:04X}", u)).collect();
            st.logs.push(format!("{}: {}", name, if cps.is_empty() { "no code point".to_string() } else { cps.join(" ") }));
            let meta = crate::glyph_meta::words(proj, &name);
            if !meta.is_empty() {
                st.logs.push(meta);
            }
            st.logs.extend(g.smart.axes.iter().map(|a| g.smart.axis_line(a)));
            if !g.tags.is_empty() {
                st.logs.push(format!("tags: {}", g.tags.join(", ")));
            }
            for (m, l) in &g.layers {
                let f = crate::ttf_compiler::flatten_layer_components(proj, l, m);
                let anchors: Vec<String> = l.anchors.iter().map(|a| format!("{}({:.0},{:.0})", a.name, a.pt.x, a.pt.y)).collect();
                let parts: Vec<String> = l.elements.iter().filter_map(|e| {
                    let at = if e.location.is_empty() { String::new() } else { format!("({})", crate::smart::place_text(&e.location)) };
                    Some(format!("{}@{:.0},{:.0}{}", e.component_ref.as_ref()?, e.offset.x, e.offset.y, at))
                }).collect();
                st.logs.push(format!(
                    "{}: width {:.0}, bounds {:?}, {} contours, {} nodes, components [{}], anchors [{}]",
                    m,
                    l.advance_width,
                    f.bounds().map(|b| [b.0, b.1, b.2, b.3]),
                    f.all_contours().len(),
                    f.all_contours().iter().map(|c| c.nodes.len()).sum::<usize>(),
                    parts.join(" "),
                    anchors.join(" ")
                ));
                for (i, s) in l.sketch.iter().enumerate() {
                    st.logs.push(format!("{}: sketch line {}: {}", m, i, crate::sketch::text(s)));
                }
                if crate::effects::has_filters(l) {
                    st.logs.push(format!("{}: live filters: {}", m, crate::effects::describe(l).join("; ")));
                }
                if !l.hints.is_empty() {
                    st.logs.push(format!("{}: hints {}", m, l.hints.iter().map(|h| h.text()).collect::<Vec<_>>().join(", ")));
                }
            }
            if let Some(layers) = proj.color.layers.get(&name) {
                let list: Vec<String> = layers.iter().enumerate().map(|(i, l)| format!("{}: {} {}", i, l.glyph, if l.plain().is_some_and(|c| c != crate::color_fonts::TEXT_COLOR) { format!("colour {}", l.text()) } else { l.text() })).collect();
                st.logs.push(format!("colour layers, bottom first: {}", list.join(", ")));
            }
        }
        "get_outline" | "set_outline" => {
            let name = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let master = args.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_master.clone());
            if fname == "get_outline" {
                let l = proj.glyphs.get(&name).and_then(|g| g.layers.get(&master)).ok_or_else(|| format!("get_outline: no layer `{}` in `{}`", master, name))?;
                // The drawing, so that set_outline can take it back without filtering twice.
                let f = crate::ttf_compiler::flatten_layer_components(proj, &crate::effects::drawn(l), &master);
                st.logs.push(format!("{} {}: {}", name, master, crate::contour_ops::to_path(&f.all_contours())));
                if crate::effects::has_filters(l) {
                    st.logs.push(format!("live filters, not in this path (export_svg shows the result): {}", crate::effects::describe(l).join("; ")));
                }
            } else {
                let contours = crate::contour_ops::parse_path(args.get(2).ok_or("set_outline requires (glyph, master, path)")?)?;
                let l = get_layer_mut(proj, &name, &master).ok_or_else(|| format!("set_outline: no layer `{}` in `{}`", master, name))?;
                let dropped: usize = l.elements.iter().map(|e| e.filters.len()).sum();
                l.elements = vec![crate::model::Element::outline("Outline", contours)];
                if dropped > 0 {
                    st.logs.push(format!("set_outline: {} live filter(s) of the replaced elements are gone", dropped));
                }
                st.glyphs_touched += 1;
                st.logs.push(format!("set_outline({}, {}) -> {} contours", name, master, l.all_contours().len()));
            }
        }
        "compare" => {
            let path = args.first().filter(|s| !s.is_empty()).ok_or("compare requires (path, glyph?)")?;
            let other = crate::compare::Reference::open(path)?;
            let one = args.get(1).filter(|s| !s.is_empty() && *s != "*");
            let names: Vec<&String> = one.map_or_else(|| proj.glyphs.keys().collect(), |n| vec![n]);
            let found: Vec<String> = names.iter().filter_map(|n| crate::compare::difference(proj, n, &st.active_master, &other).map(|d| format!("{}: {}", n, d))).collect();
            st.logs.push(format!("compare with {}: {} of {} glyphs differ (yours / theirs, units of this font)", other.name, found.len(), names.len()));
            st.logs.extend(found.into_iter().take(200));
        }
        "skeleton" => {
            let what = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let from = args.get(1).map_or("", |s| s);
            st.logs.extend(crate::study::describe(proj, &what, &st.active_master, from)?);
        }
        "anatomy" => {
            let (path, which) = match (args.first(), args.get(1)) {
                (Some(a), Some(b)) if !a.is_empty() => (a, b),
                _ => return Err("anatomy requires (reference, letters)".into()),
            };
            st.logs.extend(crate::study::anatomy(proj, &st.active_master, path, which)?);
        }
        "compat" => {
            let one = args.first().filter(|s| !s.is_empty());
            if let Some(name) = one {
                let g = proj.glyphs.get(name).ok_or_else(|| format!("compat: no glyph `{}`", name))?;
                let why = crate::variations::why_incompatible(proj, g);
                st.logs.extend(if why.is_empty() { vec![format!("compat {}: ok", name)] } else { why });
            } else {
                // A line per glyph, with its first difference.
                let bad: Vec<String> = proj.glyphs.values().filter_map(|g| {
                    let why = crate::variations::why_incompatible(proj, g);
                    let more = if why.len() > 1 { format!(" (+{})", why.len() - 1) } else { String::new() };
                    why.first().map(|w| format!("{}: {}{}", g.name, w, more))
                }).collect();
                st.logs.push(format!("compat: {} of {} glyphs differ between masters", bad.len(), proj.glyphs.len()));
                st.logs.extend(bad.iter().take(30).cloned());
                if bad.len() > 30 {
                    st.logs.push(format!("and {} more", bad.len() - 30));
                }
            }
        }
        "kerning" => {
            let master = master_arg(proj, args.get(1))?;
            st.logs.extend(crate::kern_groups::listing(proj, &master, args.first().map_or("", String::as_str)));
        }
        "kern_audit" => {
            let master = master_arg(proj, args.first())?;
            st.logs.extend(crate::kerning::kern_audit(proj, &master));
        }
        "suggest" | "move_point" => {
            let usage = format!("{} requires (glyph, contour, node, x, y{})", fname, if fname == "suggest" { ", reach?, master?): x and y can be left out" } else { ", master?" });
            let glyph = args.first().filter(|s| !s.is_empty()).ok_or(usage.clone())?;
            let whole = |i: usize| args.get(i).and_then(|s| s.parse::<usize>().ok()).ok_or(usage.clone());
            let number = |i: usize| args.get(i).filter(|s| !s.is_empty()).map(|s| s.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() < 1e5).ok_or(usage.clone())).transpose();
            let (contour, node) = (whole(1)?, whole(2)?);
            let to = match (number(3)?, number(4)?) {
                (None, None) => None,
                (Some(x), Some(y)) => Some(crate::model::Pt::new(x, y)),
                _ => return Err(usage),
            };
            let asked = args.get(if fname == "suggest" { 6 } else { 5 });
            // Also a drawing on the axes of the glyph, such as `Regular @ width=100`.
            let own = asked.filter(|k| proj.glyphs.get(glyph).is_some_and(|g| g.layers.contains_key(*k))).cloned();
            let key = own.map_or_else(|| master_arg(proj, asked), Ok)?;
            if fname == "suggest" {
                st.logs.extend(crate::suggest::report(proj, glyph, &key, contour, node, to, number(5)?.unwrap_or(20.0).max(0.0)).map_err(|e| format!("suggest: {}", e))?);
            } else {
                let l = proj.glyphs.get_mut(glyph).and_then(|g| g.layers.get_mut(&key)).ok_or_else(|| format!("move_point: no layer `{}` in `{}`", key, glyph))?;
                let to = to.ok_or(usage)?;
                let was = crate::suggest::move_point(l, contour, node, to).map_err(|e| format!("move_point: {}", e))?;
                st.glyphs_touched += 1;
                st.logs.push(format!("move_point {} in {}: {},{} -> {},{}", glyph, key, was.x, was.y, to.x, to.y));
            }
        }
        n if crate::path_commands::NAMES.contains(&n) => {
            st.logs.extend(crate::path_commands::run(proj, n, &args)?);
            st.glyphs_touched += usize::from(n != "list_points");
        }
        "insert_point" => {
            let usage = "insert_point requires (glyph, contour, segment, t, master?)";
            let name = args.first().filter(|s| !s.is_empty()).ok_or(usage)?;
            let contour: usize = args.get(1).and_then(|s| s.parse().ok()).ok_or(usage)?;
            let segment: usize = args.get(2).and_then(|s| s.parse().ok()).ok_or(usage)?;
            let t: f32 = args.get(3).and_then(|s| s.parse().ok()).ok_or(usage)?;
            let asked = args.get(4).filter(|s| !s.is_empty() && *s != "*");
            let main = master_arg(proj, asked)?;
            let g = proj.glyphs.get_mut(name).ok_or_else(|| format!("insert_point: no glyph `{}`", name))?;
            let base = g.layers.get(&main).cloned().ok_or_else(|| format!("insert_point: `{}` is not drawn in {}", name, main))?;
            let (mut done, mut skipped) = (Vec::new(), Vec::new());
            for m in &proj.masters {
                let Some(l) = g.layers.get_mut(&m.name).filter(|_| asked.is_none() || m.name == main) else { continue };
                if m.name != main && !crate::variations::can_interpolate(&base, l) {
                    skipped.push(m.name.clone());
                    continue;
                }
                let p = crate::variations::insert_point(l, contour, segment, t).map_err(|e| format!("insert_point: {} in {}", e, m.name))?;
                done.push(format!("{}={:.0},{:.0}", m.name, p.x, p.y));
            }
            st.glyphs_touched += 1;
            st.logs.push(format!("insert_point {}: {}{}", name, done.join(" "), if skipped.is_empty() { String::new() } else { format!("; skipped, not compatible: {}", skipped.join(", ")) }));
        }
        "check" => st.logs.extend(crate::checks::check(proj)),
        "start_proposal" => st.proposing = Some(proj.glyphs.clone()),
        "propose" => {
            let note = args.first().map_or("", |s| s).to_string();
            let before = st.proposing.take().ok_or("propose: call start_proposal() first")?;
            let (mut offered, mut replaced) = (Vec::new(), Vec::new());
            for (name, g) in &mut proj.glyphs {
                let Some(old) = before.get(name).filter(|old| old.layers != g.layers) else { continue };
                let layers = std::mem::replace(&mut g.layers, old.layers.clone());
                if let Some(waiting) = g.proposal.replace(Box::new(crate::model::Proposal { note: note.clone(), layers, from: old.layers.clone() })) {
                    replaced.push(format!("{} ({})", name, waiting.note));
                }
                offered.push(name.clone());
            }
            st.logs.push(if offered.is_empty() { "propose: nothing changed".to_string() } else { format!("proposed changes to {}: the designer accepts or discards them", offered.join(", ")) });
            if !replaced.is_empty() {
                st.logs.push(format!("this replaces what was waiting for {}", replaced.join(", ")));
            }
        }
        "next_proposal" | "previous_proposal" => {
            let said = crate::actions::run(proj, fname, "", std::slice::from_ref(&st.active_glyph))?;
            st.active_glyph = crate::actions::goes_to(proj, fname, &st.active_glyph).unwrap_or_default();
            st.logs.push(said);
        }
        "proposals" => {
            let all: Vec<String> = proj.glyphs.values().filter_map(|g| g.proposal.as_ref().map(|p| format!("{}: {}{}", g.name, p.note, if p.still_fits(&g.layers) { "" } else { " (the glyph changed since)" }))).collect();
            st.logs.extend(if all.is_empty() { vec!["no proposals".to_string()] } else { all });
        }
        "review" => {
            let path = args.first().filter(|s| !s.is_empty()).ok_or("review requires (reference, letters?)")?;
            let which = args.get(1).map_or("*", |s| s);
            st.logs.extend(crate::study::review_report(proj, &st.active_master, path, which)?);
        }
        "draw" => {
            let (glyph, strokes, widths) = match (args.first(), args.get(1), args.get(2)) {
                (Some(a), Some(b), Some(c)) => (a, b, c),
                _ => return Err("draw requires (glyph, strokes, widths, \"round\"?, master?)".into()),
            };
            let only = args.get(4).map(|s| s.as_str()).filter(|s| !s.is_empty());
            let said = crate::study::draw(proj, glyph, strokes, widths, args.get(3).is_some_and(|a| a == "round"), only)?;
            st.glyphs_touched += 1;
            st.logs.push(said);
        }
        "sheet" => {
            let path = args.first().filter(|s| !s.is_empty()).ok_or("sheet requires (path, letters, reference?, marks?, size?)")?;
            let text = args.get(1).ok_or("sheet requires (path, letters, reference?, marks?, size?)")?;
            let (reference, marks) = (args.get(2).map_or("", |s| s), args.get(3).map_or("", |s| s));
            let px: f32 = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(96.0);
            let (img, notes) = crate::study::sheet(proj, text, marks, reference, px)?;
            let png = crate::proof::encode_png(&img);
            crate::export::write_file(std::path::Path::new(path), &png).map_err(|e| format!("sheet: {}", e))?;
            st.exports.push((path.clone(), png.len()));
            st.logs.push(format!("sheet({}) -> {} x {} px", path, img.width, img.height));
            st.logs.extend(notes);
        }
        "get_instructions" => {
            let what = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let master = args.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_master.clone());
            let text = crate::tt_code::program_text(proj, &what, &master)?;
            let kind = if proj.instructions.is_some() { "own" } else { "automatic" };
            st.logs.push(format!("{} ({}):\n{}", what, kind, text.trim_end()));
        }
        "get_tt_hints" => {
            let name = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            st.logs.push(crate::tt_commands::list_text(proj, &name)?);
        }
        "hinted" => {
            let name = args.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let ppem: i32 = args.get(1).and_then(|v| v.parse().ok()).filter(|v| (1..=2000).contains(v)).ok_or("hinted requires (glyph, pixels per em)")?;
            let mode = if args.get(2).is_some_and(|m| m == "full") { crate::tt_interp::Mode::Full } else { crate::tt_interp::Mode::Smooth };
            let mut view = crate::tt_code::Preview::new(proj, &st.active_master, ppem, mode);
            st.logs.extend(view.error());
            let names: Vec<&String> = if name == "*" { proj.glyphs.keys().collect() } else { vec![&name] };
            for n in names {
                let (h, _) = view.glyph(proj, n, None).ok_or_else(|| format!("hinted: no glyph named `{}`", n))?;
                let px = |v: i32| format!("{:.6}", v as f32 / 64.0).trim_end_matches('0').trim_end_matches('.').to_string();
                let one = |c: &Vec<crate::tt_interp::Point>| c.iter().map(|p| format!("{},{}{}", px(p.x), px(p.y), if p.on { "" } else { "*" })).collect::<Vec<_>>().join(" ");
                let error = h.error.as_ref().map_or(String::new(), |(at, e)| format!(" (stops at byte {}: {})", at, e));
                st.logs.push(format!("{} at {} px: advance {}{}: {}", n, ppem, px(h.advance), error, h.contours.iter().map(one).collect::<Vec<_>>().join(" | ")));
            }
        }
        "proof" => {
            let text = args.first().ok_or_else(|| "proof requires (text, path, size)".to_string())?;
            let path = args.get(1).ok_or_else(|| "proof requires (text, path, size)".to_string())?;
            let px: f32 = size_arg(args.get(2), 72.0)?;
            let (img, note) = crate::proof::picture(proj, &st.active_master, text, px, &crate::proof::ShapeOptions::parse(args.get(3).map_or("", |s| s))?)?;
            let png = crate::proof::encode_png(&img);
            crate::export::write_file(std::path::Path::new(path), &png).map_err(|e| format!("proof: {}", e))?;
            st.exports.push((path.clone(), png.len()));
            st.logs.push(format!("proof({}) -> {} x {} px", path, img.width, img.height));
            st.logs.extend(Some(note).filter(|n| !n.is_empty()));
        }
        "proof_pdf" => {
            let (Some(text), Some(path)) = (args.first(), args.get(1).filter(|s| !s.is_empty())) else { return Err("proof_pdf requires (text, path, size?, options?)".into()) };
            let size: f32 = size_arg(args.get(2), 36.0)?;
            let (said, bytes) = crate::pdf::save(proj, &st.active_master, text, path, size, args.get(3).map_or("", |s| s))?;
            st.exports.push((path.clone(), bytes));
            st.logs.push(said);
        }
        "collisions" => {
            let look = crate::collisions::Look::parse(args.get(1).map_or("", |s| s))?;
            let found = crate::collisions::find(proj, &st.active_master, args.first().map_or("", |s| s), &look)?;
            st.logs.push(format!("collisions() -> {} places", found.len()));
            st.logs.extend(crate::collisions::lines(&found, &look, 60));
        }
        "encoding" => {
            let what = args.first().ok_or("encoding requires (name or file, \"missing\"?)")?;
            let only = args.get(1).is_some_and(|a| a == "missing");
            st.logs.extend(crate::encodings::Encoding::open(what)?.lines(proj, only));
        }
        "add_encoding" => {
            let what = args.first().ok_or("add_encoding requires (name or file, code or glyph name?)")?;
            let added = crate::encodings::Encoding::open(what)?.add_missing(proj, args.get(1).map(String::as_str))?;
            st.glyphs_touched += added.len();
            st.logs.push(format!("add_encoding({}) -> {} glyphs added: {}", what, added.len(), added.join(" ")));
        }
        "history" => {
            let source = std::path::PathBuf::from(args.first().ok_or("history requires (source, glyph?, master?)")?);
            let glyph = args.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let master = args.get(2).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_master.clone());
            let (list, more) = crate::history::commits(&source, &glyph, &master)?;
            st.logs.push(format!("history({}) -> {} commits changed this drawing{}", glyph, list.len(), if more { ", older ones not looked at" } else { "" }));
            st.logs.extend(list.iter().map(crate::history::Commit::line));
        }
        "history_show" => {
            let [source, rev, rest @ ..] = &args[..] else { return Err("history_show requires (source, commit, glyph?, master?, png?)".into()) };
            let glyph = rest.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let master = rest.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_master.clone());
            let old = crate::history::drawing(std::path::Path::new(source), rev, &glyph, &master)?;
            st.logs.push(format!("{glyph} in {rev}:"));
            st.logs.extend(crate::history::describe(&old));
            match proj.glyphs.get(&glyph).and_then(|g| g.layers.get(&master)) {
                Some(now) if crate::history::describe(now) == crate::history::describe(&old) => st.logs.push("the open font has the same drawing".into()),
                Some(now) => {
                    st.logs.push("now:".into());
                    st.logs.extend(crate::history::describe(now));
                }
                None => st.logs.push("the open font has no such drawing".into()),
            }
            if let Some(path) = rest.get(2).filter(|s| !s.is_empty()) {
                let png = crate::proof::encode_png(&crate::history::picture(proj, &old, &glyph, &master)?);
                crate::export::write_file(std::path::Path::new(path), &png).map_err(|e| format!("history_show: {}", e))?;
                st.exports.push((path.clone(), png.len()));
                st.logs.push(format!("picture: the old drawing in black over the present one in grey -> {path}"));
            }
        }
        "history_restore" => {
            let [source, rev, rest @ ..] = &args[..] else { return Err("history_restore requires (source, commit, glyph?, master?)".into()) };
            let glyph = rest.first().filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_glyph.clone());
            let master = rest.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| st.active_master.clone());
            let said = crate::history::restore(proj, std::path::Path::new(source), rev, &glyph, &master)?;
            st.glyphs_touched += 1;
            st.logs.push(said);
        }
        "joins" => {
            let room = size_arg(args.first(), crate::joins::usual_room(proj, &st.active_master))?;
            let (bad, pairs) = crate::joins::find(proj, &st.active_master, room, &crate::proof::ShapeOptions::parse(args.get(1).map_or("", |s| s))?)?;
            st.logs.extend(crate::joins::lines(&bad, pairs, 60));
        }
        "shape_steps" => {
            let text = args.first().ok_or("shape_steps requires (text, options?)")?;
            let opt = crate::proof::ShapeOptions::parse(args.get(1).map_or("", |s| s))?;
            let runs = crate::shape_steps::trace(&crate::shape_steps::Shaping::new(proj, &st.active_master), proj, text, &opt)?;
            st.logs.extend(crate::shape_steps::lines(&runs));
        }
        "list_features" => {
            let list = crate::features::feature_list(&proj.layout);
            st.logs.push(format!("list_features() -> {} features", list.len()));
            for f in &list {
                st.logs.push(format!(
                    "  {} {} · {} lookups · {}",
                    if f.pos { "pos" } else { "sub" },
                    f.tag,
                    f.lookups.len(),
                    if f.scripts.is_empty() { "unused".to_string() } else { f.scripts.join(" ") }
                ));
            }
        }
        "add_rule" => {
            let [tag, rule] = &args[..] else {
                return Err("add_rule requires a feature tag and a rule, such as add_rule(\"liga\", \"f i -> f_i\")".to_string());
            };
            let msg = crate::features::add_rule(proj, tag, rule).map_err(|e| format!("add_rule: {}", e))?;
            st.logs.push(format!("add_rule({}, {}) -> {}", tag, rule, msg));
        }
        "remove_feature" => {
            let tag = args.first().ok_or_else(|| "remove_feature requires a feature tag".to_string())?;
            let mut removed = 0;
            while let Some(f) = crate::features::feature_list(&proj.layout).into_iter().find(|f| &f.tag == tag) {
                crate::features::remove_feature(&mut proj.layout, f.pos, f.index);
                removed += 1;
            }
            st.logs.push(format!("remove_feature({}) -> {} removed", tag, removed));
        }
        "export_vf" => {
            let path = args
                .first()
                .ok_or_else(|| "export_vf requires a file path".to_string())?;
            // The name decides: `.otf` has cubic outlines (`CFF2`), `.woff2` and `.woff` are packed.
            let ends = |e: &str| path.to_ascii_lowercase().ends_with(e);
            let font = if ends(".otf") || ends(".otf.woff2") || ends(".otf.woff") {
                try_compile_variable_otf(proj)
            } else if args.get(1).is_some_and(|a| a == "unhinted") {
                try_compile_variable_ttf_unhinted(proj)
            } else {
                try_compile_variable_ttf(proj)
            };
            let bytes = match font {
                Ok(f) if ends(".woff2") => crate::woff::encode_woff2(&f),
                Ok(f) if ends(".woff") => crate::woff::encode_woff1(&f),
                other => other,
            }
            .map_err(|e| format!("export_vf: {}", e))?;
            crate::export::write_file(std::path::Path::new(path), &bytes).map_err(|e| format!("export_vf: {}", e))?;
            st.exports.push((path.clone(), bytes.len()));
            st.logs.push(format!("export_vf({}) -> {} B", path, bytes.len()));
            st.logs.extend(crate::ttf_compiler::avar2_warning(proj).map(|w| format!("warning: {w}")));
            let max = if path.to_ascii_lowercase().contains(".otf") { crate::checks::MAX_COORD_CFF2 } else { crate::checks::MAX_COORD };
            st.logs.extend(crate::checks::export_warnings(proj, None, max).into_iter().map(|w| format!("warning: {w}")));
            let still = crate::variations::unmatched(proj);
            if !still.is_empty() {
                st.logs.push(format!("warning: {} glyph(s) do not vary, their masters have different points: {}", still.len(), still[..still.len().min(20)].join(", ")));
            }
        }
        other => {
            return Err(format!("Unknown Code Mode function `{}`", other));
        }
    }
    Ok(())
}

/// Execute a Code Mode script atomically against `project`.
///
/// If any instruction fails, the entire project is rolled back to its pre-script snapshot.
pub fn execute_script(project: &mut FontProject, script: &str) -> CodeModeReport {
    let t0 = Instant::now();
    let backup = project.clone();
    project.push_undo();

    let mut st = ExecState {
        active_glyph: project
            .glyphs
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "A".to_string()),
        active_master: "Regular".to_string(),
        ops_executed: 0,
        glyphs_touched: 0,
        logs: Vec::new(),
        exports: Vec::new(),
        proposing: None,
        links: crate::links::Watch::new(project),
    };

    let mut error: Option<String> = None;
    match split_script(script) {
        Err(e) => error = Some(e),
        Ok(blocks) => {
            for (loops, body) in blocks {
                let at = |line: usize, e: String| if script.trim().contains('\n') { format!("line {}: {}", line, e) } else { e };
                if !loops {
                    for (line, stmt) in &body {
                        if let Err(e) = run_single(stmt, project, &mut st, false) {
                            error = Some(at(*line, e));
                            break;
                        }
                        follow_links(project, &mut st);
                    }
                } else {
                    let all_names: Vec<String> = project.glyphs.keys().cloned().collect();
                    let before_ops = st.ops_executed;
                    'outer: for gname in &all_names {
                        st.active_glyph = gname.clone();
                        for (line, stmt) in &body {
                            if let Err(e) = run_single(stmt, project, &mut st, true) {
                                error = Some(at(*line, e));
                                break 'outer;
                            }
                        }
                    }
                    if error.is_none() {
                        follow_links(project, &mut st);
                        st.logs.push(format!("for_each_glyph ({} glyphs x {} ops = {} ops)", all_names.len(), body.len(), st.ops_executed - before_ops));
                    }
                }
                if error.is_some() {
                    break;
                }
            }
        }
    }

    if error.is_none() && st.proposing.is_some() {
        error = Some("start_proposal was not ended with propose(note)".into());
    }
    let elapsed_us = t0.elapsed().as_secs_f64() * 1e6;
    if let Some(err) = error {
        *project = backup;
        CodeModeReport {
            ok: false,
            ops_executed: st.ops_executed,
            glyphs_touched: 0,
            elapsed_us,
            rolled_back: true,
            mcp_roundtrips_saved: 0,
            logs: st.logs,
            exports: Vec::new(),
            error: Some(err),
        }
    } else {
        CodeModeReport {
            ok: true,
            ops_executed: st.ops_executed,
            glyphs_touched: st.glyphs_touched,
            elapsed_us,
            rolled_back: false,
            mcp_roundtrips_saved: st.ops_executed.saturating_sub(1),
            logs: st.logs,
            exports: st.exports,
            error: None,
        }
    }
}

/// Linked glyphs follow what the last command did. A proposal is no change yet.
fn follow_links(proj: &mut FontProject, st: &mut ExecState) {
    if st.proposing.is_none() {
        let said = st.links.settle(proj).text();
        if !said.is_empty() {
            st.logs.push(said);
        }
    }
}

fn export_warnings(proj: &FontProject, master: Option<&str>) -> Vec<String> {
    crate::checks::export_warnings(proj, master, crate::checks::MAX_COORD).into_iter().map(|w| format!("warning: {w}")).collect()
}

/// After a project was replaced by an import: point the script at a glyph and a master
/// that exist in it (imports keep the file's real master names).
fn adopt_loaded_project(proj: &mut FontProject, st: &mut ExecState) {
    st.logs.extend(std::mem::take(&mut proj.notes).iter().map(|n| format!("warning: {n}")));
    st.active_glyph = proj
        .glyphs
        .keys()
        .next()
        .cloned()
        .unwrap_or_else(|| "A".to_string());
    if !proj.masters.iter().any(|m| m.name == st.active_master) {
        st.active_master = proj.default_master_name();
    }
    st.links = crate::links::Watch::new(proj);
}

fn get_layer_mut<'a>(
    project: &'a mut FontProject,
    glyph: &str,
    master: &str,
) -> Option<&'a mut GlyphLayer> {
    project
        .glyphs
        .get_mut(glyph)
        .and_then(|g| g.layers.get_mut(master))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_master_the_font_lacks_is_not_exported() {
        let mut p = crate::opentype::seed_demo_project();
        assert_eq!(master_arg(&p, None).unwrap(), p.default_master_name());
        assert_eq!(master_arg(&p, Some(&"*".to_string())).unwrap(), p.default_master_name());
        let report = execute_script(&mut p, "export_ttf(\"Heavy\", \"/nonexistent/x.ttf\")");
        assert!(report.error.unwrap_or_default().contains("no master named"));
    }

    #[test]
    fn escaped_quotes_stay_in_the_text() {
        assert_eq!(split_args(r#""tag:\"needs, review\"", 'it\'s', "C:\fonts\n""#), ["tag:\"needs, review\"", "it's", r"C:\fonts\n"]);
        let mut p = crate::opentype::seed_demo_project();
        let r = execute_script(&mut p, "select(\"A\")\naction(\"tag_add\", \"needs review\")\nfind_glyphs(\"tag:\\\"needs review\\\"\")");
        assert!(r.ok && r.logs.last().unwrap().contains("-> 1 glyph"), "{:?} {:?}", r.error, r.logs);
    }

    #[test]
    fn scripts_split_at_lines_and_semicolons_but_not_in_quotes() {
        let b = split_script("open(\"a;b.ttf\"); audit() // done; not this\nfor_each_glyph { stem_delta(6); auto_space(105) }\n# note\nset_features(\"feature liga {\n sub f i by f_i;\n} liga;\")\nadd_rule(calt, sub a' b by c)").unwrap();
        let text: Vec<(bool, Vec<(usize, &str)>)> = b.iter().map(|(l, v)| (*l, v.iter().map(|(n, s)| (*n, s.as_str())).collect())).collect();
        assert_eq!(text, vec![
            (false, vec![(1, "open(\"a;b.ttf\")"), (1, "audit()")]),
            (true, vec![(2, "stem_delta(6)"), (2, "auto_space(105)")]),
            (false, vec![(4, "set_features(\"feature liga {\n sub f i by f_i;\n} liga;\")"), (7, "add_rule(calt, sub a' b by c)")]),
        ]);
        assert!(split_script("audit()\nselect(\"A)").unwrap_err().starts_with("line 2"));
        let mut p = crate::opentype::seed_demo_project();
        let r = execute_script(&mut p, "audit()\nnope()");
        assert!(r.error.unwrap().starts_with("line 2: "));
    }

    #[test]
    fn a_point_goes_into_every_master_or_the_named_one() {
        let mut p = crate::opentype::seed_demo_project();
        let main = p.default_master_name();
        let count = |p: &FontProject, m: &str| p.glyphs["A"].layers[m].all_contours()[0].nodes.len();
        let names: Vec<String> = p.masters.iter().map(|m| m.name.clone()).collect();
        let before: Vec<usize> = names.iter().map(|m| count(&p, m)).collect();
        let r = execute_script(&mut p, "insert_point(A, 0, 1, 0.5)\ncompat(A)\nkern_audit()");
        assert!(r.error.is_none(), "{:?}", r.error);
        assert!(names.iter().zip(&before).all(|(m, b)| count(&p, m) == b + 1));
        assert!(r.logs.iter().any(|l| l.contains("compat A: ok")), "{:?}", r.logs);
        let r = execute_script(&mut p, &format!("insert_point(A, 0, 1, 0.5, {})\ncompat(A)", main));
        assert!(r.logs.iter().any(|l| l.contains("node count")), "{:?}", r.logs);
        assert!(execute_script(&mut p, "insert_point(A, 99, 0, 0.5)").error.unwrap().contains("no contour 99"));
    }
}
