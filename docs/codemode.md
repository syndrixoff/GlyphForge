# Code Mode commands

This page is the output of `glyphforge-codemode --sdk`. How to use the commands is explained in the [AI guide](ai-guide.md); the ids for `action` are in [Actions](actions.md).

Older commands such as `stem_delta` and `sigma_interp` still work. For new scripts prefer `action`, `open` and `save_as`.

```ts
// GlyphForge Code Mode: one command per line, or several with `;` between. A failing command undoes the whole script.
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
}
```
